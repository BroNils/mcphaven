//! Keeps tools the person has hidden away from clients. This is the only part of the gateway that looks into messages,
//! and it does so only for servers that have hidden tools.

use std::{collections::BTreeSet, io, sync::Arc};

use bytes::Bytes;
use futures_util::{Stream, StreamExt, stream};
use serde_json::{Value, json};

use crate::{registry::Server, util};

/// Tool lists are far smaller. Longer answers and lines are refused, because they are held in memory.
const LARGEST_LIST: usize = 8 * 1024 * 1024;

pub enum Verdict {
    /// Nothing about this request concerns hidden tools.
    Pass,
    /// The answer lists tools, so it has to go through `filter`.
    Filter,
    /// The client called a hidden tool. It gets the answer it would get for one that does not exist.
    Refuse(Value),
}

pub fn judge(server: &Server, request: &[u8]) -> Verdict {
    let hidden = &server.spec.hidden_tools;
    if hidden.is_empty() {
        return Verdict::Pass;
    }
    let Ok(message) = serde_json::from_slice::<Value>(request) else { return Verdict::Pass };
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

/// Removes hidden tools from an answer: a JSON document, or an event stream with one JSON document per `data:` line.
pub fn filter(server: &Arc<Server>, answer: reqwest::Response, is_stream: bool) -> impl Stream<Item = io::Result<Bytes>> + use<> {
    let server = Arc::clone(server);
    if !is_stream {
        let whole = async move {
            let body = util::read_at_most(answer, LARGEST_LIST).await.map_err(io::Error::other)?;
            Ok(without_hidden(&server.spec.hidden_tools, &body).unwrap_or(body).into())
        };
        return stream::once(whole).left_stream();
    }
    let state = (answer.bytes_stream(), Vec::new(), server);
    let lines = stream::unfold(Some(state), async |state| {
        let (mut chunks, mut rest, server) = state?;
        loop {
            match chunks.next().await {
                Some(Ok(chunk)) if rest.len() + chunk.len() <= LARGEST_LIST => {
                    rest.extend_from_slice(&chunk);
                    let Some(end) = rest.iter().rposition(|&byte| byte == b'\n') else { continue };
                    let unfinished = rest.split_off(end + 1);
                    let lines = rest.split_inclusive(|&byte| byte == b'\n');
                    let lines: Vec<u8> = lines.flat_map(|line| rewrite_line(&server.spec.hidden_tools, line)).collect();
                    return Some((Ok(lines.into()), Some((chunks, unfinished, server))));
                }
                Some(Ok(_)) => return Some((Err(io::Error::other("the server sends too much")), None)),
                Some(Err(error)) => return Some((Err(io::Error::other(error)), None)),
                None => return Some((Ok(rewrite_line(&server.spec.hidden_tools, &rest).into()), None)),
            }
        }
    });
    lines.right_stream()
}

fn rewrite_line(hidden: &BTreeSet<String>, line: &[u8]) -> Vec<u8> {
    let message = line.strip_prefix(b"data:").and_then(|data| without_hidden(hidden, data));
    message.map_or_else(|| line.to_vec(), |message| [b"data: ", message.as_slice(), b"\n"].concat())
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
        let line = b"data: {\"id\":1,\"result\":{\"tools\":[{\"name\":\"a\"},{\"name\":\"b\"}],\"nextCursor\":\"x\"}}\n";
        let expected = "data: {\"id\":1,\"result\":{\"nextCursor\":\"x\",\"tools\":[{\"name\":\"a\"}]}}\n";
        assert_eq!(String::from_utf8(rewrite_line(&hidden, line)).unwrap(), expected);
        for other in [b"event: message\n".as_slice(), b"\n", b"data: {\"result\":{\"content\":[]}}\n", b": keep-alive\n"] {
            assert_eq!(rewrite_line(&hidden, other), other);
        }
    }
}
