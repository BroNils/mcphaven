//! Keeps tools the person has hidden away from clients. This is the only part of the gateway that looks into messages,
//! and it does so only for servers that have hidden tools.

use std::{collections::BTreeSet, io, sync::Arc};

use axum::http::Method;
use bytes::Bytes;
use futures_util::{Stream, StreamExt, stream};
use serde_json::{Value, json};

use crate::{registry::Server, util};

/// Tool lists are far smaller. Longer answers and lines are refused, because they are held in memory.
const LARGEST_LIST: usize = 8 * 1024 * 1024;

pub enum Verdict {
    /// Nothing about this request concerns hidden tools.
    Pass,
    /// The answer can list tools, so it has to go through `filter`.
    Filter,
    /// The client called a hidden tool. It gets the answer it would get for one that does not exist.
    Refuse(Value),
    /// The server might understand what the gateway does not, so this cannot be passed on.
    Unreadable,
}

pub fn judge(server: &Server, method: &Method, request: &[u8]) -> Verdict {
    let hidden = &server.spec.hidden_tools;
    if hidden.is_empty() {
        return Verdict::Pass;
    }
    match *method {
        // A client that lost its connection picks up earlier answers this way.
        Method::GET => return Verdict::Filter,
        Method::POST => {}
        _ => return Verdict::Pass,
    }
    let Ok(message) = serde_json::from_slice::<Value>(request) else { return Verdict::Unreadable };
    let messages = message.as_array().map_or(std::slice::from_ref(&message), Vec::as_slice);
    for message in messages {
        let name = message.pointer("/params/name").and_then(Value::as_str).unwrap_or_default();
        if message["method"] == "tools/call" && hidden.contains(name) {
            let error = json!({ "code": -32602, "message": format!("Unknown tool: {name}") });
            return Verdict::Refuse(json!({ "jsonrpc": "2.0", "id": message["id"], "error": error }));
        }
    }
    if messages.iter().any(|message| message["method"] == "tools/list") { Verdict::Filter } else { Verdict::Pass }
}

/// Removes hidden tools from an answer: a JSON document, or an event stream with one in every event.
pub fn filter(server: &Arc<Server>, answer: reqwest::Response, is_stream: bool) -> impl Stream<Item = io::Result<Bytes>> + use<> {
    let server = Arc::clone(server);
    if !is_stream {
        let whole = async move {
            let body = util::read_at_most(answer, LARGEST_LIST).await.map_err(io::Error::other)?;
            Ok(without_hidden(&server.spec.hidden_tools, &body).unwrap_or(body).into())
        };
        return stream::once(whole).left_stream();
    }
    let events = stream::unfold(Some((answer.bytes_stream(), Vec::new(), server)), async |state| {
        let (mut chunks, mut buffer, server) = state?;
        let hidden = &server.spec.hidden_tools;
        loop {
            match chunks.next().await {
                Some(Ok(chunk)) if buffer.len() + chunk.len() <= LARGEST_LIST => {
                    buffer.extend_from_slice(&chunk);
                    let mut whole = Vec::new();
                    while let Some(end) = end_of_event(&buffer) {
                        let rest = buffer.split_off(end);
                        whole.extend(rewrite_event(hidden, &buffer));
                        buffer = rest;
                    }
                    if !whole.is_empty() {
                        return Some((Ok(whole.into()), Some((chunks, buffer, server))));
                    }
                }
                Some(Ok(_)) => return Some((Err(io::Error::other("the server sends too much")), None)),
                Some(Err(error)) => return Some((Err(io::Error::other(error)), None)),
                None => return Some((Ok(rewrite_event(hidden, &buffer).into()), None)),
            }
        }
    });
    events.right_stream()
}

/// Where the first event ends: after an empty line.
fn end_of_event(buffer: &[u8]) -> Option<usize> {
    let mut start = 0;
    for (end, _) in buffer.iter().enumerate().filter(|(_, byte)| **byte == b'\n') {
        if matches!(&buffer[start..end], b"" | b"\r") {
            return Some(end + 1);
        }
        start = end + 1;
    }
    None
}

/// An event can spread its data over several lines, which belong together.
fn rewrite_event(hidden: &BTreeSet<String>, event: &[u8]) -> Vec<u8> {
    let is_data = |line: &&[u8]| line.starts_with(b"data:");
    let lines = || event.split_inclusive(|&byte| byte == b'\n');
    let data: Vec<_> = lines().filter(is_data).map(|line| line["data:".len()..].trim_ascii()).collect();
    let Some(message) = without_hidden(hidden, &data.join(&b'\n')) else { return event.to_vec() };
    let others = lines().filter(|line| !is_data(line) && !line.trim_ascii().is_empty());
    let mut rewritten = others.collect::<Vec<_>>().concat();
    rewritten.extend_from_slice(&[b"data: ", message.as_slice(), b"\n\n"].concat());
    rewritten
}

/// The message without hidden tools, or `None` when it does not list any tools.
fn without_hidden(hidden: &BTreeSet<String>, message: &[u8]) -> Option<Vec<u8>> {
    let mut message: Value = serde_json::from_slice(message).ok()?;
    let messages = match &mut message {
        Value::Array(messages) => messages.as_mut_slice(),
        single => std::slice::from_mut(single),
    };
    let mut lists = messages.iter_mut().filter_map(|message| message.pointer_mut("/result/tools")?.as_array_mut()).peekable();
    lists.peek()?;
    lists.for_each(|tools| tools.retain(|tool| tool["name"].as_str().is_none_or(|name| !hidden.contains(name))));
    serde_json::to_vec(&message).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_tools_disappear_from_lists_and_nothing_else_changes() {
        let hidden = ["b".to_owned()].into();
        let rewrite = |event: &str| String::from_utf8(rewrite_event(&hidden, event.as_bytes())).unwrap();
        let expected = "id: 1\ndata: {\"id\":1,\"result\":{\"nextCursor\":\"x\",\"tools\":[{\"name\":\"a\"}]}}\n\n";
        let list = r#"{"id":1,"result":{"tools":[{"name":"a"},{"name":"b"}],"nextCursor":"x"}}"#;
        assert_eq!(rewrite(&format!("id: 1\ndata: {list}\n\n")), expected);
        let (start, end) = list.split_at(8);
        assert_eq!(rewrite(&format!("data:{start}\r\nid: 1\r\ndata: {end}\r\n\r\n")).replace("\r\n", "\n"), expected);
        for other in ["event: message\ndata: {\"result\":{\"content\":[]}}\n\n", ": keep-alive\n\n", "data: text\n\n", ""] {
            assert_eq!(rewrite(other), other);
        }
    }

    #[test]
    fn events_end_with_an_empty_line() {
        assert_eq!(end_of_event(b"data: 1\n\ndata: 2\n\n"), Some(9));
        assert_eq!(end_of_event(b"data: 1\r\n\r\nx"), Some(11));
        assert_eq!(end_of_event(b"data: 1\ndata: 2\n"), None);
    }
}
