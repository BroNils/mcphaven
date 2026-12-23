//! Keeps tools away from clients: those the person has hidden, and those that have changed while the person wants to be
//! asked first. Only then are messages rewritten. All others pass as they are.

use std::{io, sync::Arc};

use axum::http::Method;
use bytes::Bytes;
use futures_util::{Stream, StreamExt, stream};
use serde_json::{Value, json};

use super::events;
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
    if server.spec.hidden_tools.is_empty() && !server.spec.guard {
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
    let definitions = server.live.definitions.load();
    for message in messages {
        let name = message.pointer("/params/name").and_then(Value::as_str).unwrap_or_default();
        if message["method"] == "tools/call" && !definitions.allows_call(server, name) {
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
            Ok(without_hidden(&server, &body).unwrap_or(body).into())
        };
        return stream::once(whole).left_stream();
    }
    let events = stream::unfold(Some((answer.bytes_stream(), Vec::new(), server)), async |state| {
        let (mut chunks, mut buffer, server) = state?;
        loop {
            match chunks.next().await {
                Some(Ok(chunk)) if buffer.len() + chunk.len() <= LARGEST_LIST => {
                    buffer.extend_from_slice(&chunk);
                    let mut whole = Vec::new();
                    while let Some(end) = events::end(&buffer) {
                        let rest = buffer.split_off(end);
                        whole.extend(rewrite_event(&server, &buffer));
                        buffer = rest;
                    }
                    if !whole.is_empty() {
                        return Some((Ok(whole.into()), Some((chunks, buffer, server))));
                    }
                }
                Some(Ok(_)) => return Some((Err(io::Error::other("the server sends too much")), None)),
                Some(Err(error)) => return Some((Err(io::Error::other(error)), None)),
                None => return Some((Ok(rewrite_event(&server, &buffer).into()), None)),
            }
        }
    });
    events.right_stream()
}

fn rewrite_event(server: &Server, event: &[u8]) -> Vec<u8> {
    let Some(message) = without_hidden(server, &events::data(event)) else { return event.to_vec() };
    let others = events::lines(event).filter(|line| !events::is_data(line) && !line.trim_ascii().is_empty());
    let mut rewritten = others.collect::<Vec<_>>().concat();
    rewritten.extend_from_slice(&[b"data: ", message.as_slice(), b"\n\n"].concat());
    rewritten
}

/// The message without hidden tools, or `None` when it does not list any tools.
fn without_hidden(server: &Server, message: &[u8]) -> Option<Vec<u8>> {
    let mut message: Value = serde_json::from_slice(message).ok()?;
    let messages = match &mut message {
        Value::Array(messages) => messages.as_mut_slice(),
        single => std::slice::from_mut(single),
    };
    let mut lists = messages.iter_mut().filter_map(|message| message.pointer_mut("/result/tools")?.as_array_mut()).peekable();
    lists.peek()?;
    let definitions = server.live.definitions.load();
    lists.for_each(|tools| tools.retain(|tool| definitions.shows(server, tool)));
    serde_json::to_vec(&message).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_tools_disappear_from_lists_and_nothing_else_changes() {
        let spec = serde_json::json!({ "name": "x", "enabled": true, "hidden_tools": ["b"], "kind": "http", "url": "https://x" });
        let server = Server { spec: serde_json::from_value(spec).unwrap(), live: Arc::default() };
        let rewrite = |event: &str| String::from_utf8(rewrite_event(&server, event.as_bytes())).unwrap();
        let expected = "id: 1\ndata: {\"id\":1,\"result\":{\"nextCursor\":\"x\",\"tools\":[{\"name\":\"a\"}]}}\n\n";
        let list = r#"{"id":1,"result":{"tools":[{"name":"a"},{"name":"b"}],"nextCursor":"x"}}"#;
        assert_eq!(rewrite(&format!("id: 1\ndata: {list}\n\n")), expected);
        let (start, end) = list.split_at(8);
        assert_eq!(rewrite(&format!("data:{start}\r\nid: 1\r\ndata: {end}\r\n\r\n")).replace("\r\n", "\n"), expected);
        for other in ["event: message\ndata: {\"result\":{\"content\":[]}}\n\n", ": keep-alive\n\n", "data: text\n\n", ""] {
            assert_eq!(rewrite(other), other);
        }
    }
}
