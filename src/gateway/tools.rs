//! Keeps tools away from clients: those the person has hidden, and those that have changed while the person wants to be
//! asked first. Only then are messages rewritten. All others pass as they are.

use std::{io, sync::Arc};

use axum::http::{Method, header};
use bytes::Bytes;
use futures_util::{Stream, StreamExt, stream};
use serde_json::{Value, json};

use super::events;
use crate::{registry::Server, util};

/// Tool lists are far smaller. Longer answers and lines are refused, because they are held in memory.
const LARGEST_LIST: usize = 8 * 1024 * 1024;

pub enum Verdict {
    /// Nothing about this request concerns tools that are kept back.
    Pass,
    /// The request is written anew, so that the server cannot read it in another way than the gateway did. The answer may
    /// also have to go through `filter`.
    Checked { request: Bytes, filters: bool },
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
        Method::GET => return Verdict::Checked { request: Bytes::new(), filters: true },
        Method::POST => {}
        _ => return Verdict::Pass,
    }
    let Ok(message) = serde_json::from_slice::<Value>(request) else { return Verdict::Unreadable };
    let messages = message.as_array().map_or(std::slice::from_ref(&message), Vec::as_slice);
    let definitions = server.live.definitions.load();
    for message in messages {
        if has_lookalike(message, &["method", "params"]) || has_lookalike(&message["params"], &["name"]) {
            return Verdict::Unreadable;
        }
        let name = message.pointer("/params/name").and_then(Value::as_str).unwrap_or_default();
        if message["method"] == "tools/call" && !definitions.allows_call(server, name) {
            let error = json!({ "code": -32602, "message": format!("Unknown tool: {name}") });
            return Verdict::Refuse(json!({ "jsonrpc": "2.0", "id": message["id"], "error": error }));
        }
    }
    let tells = |message: &Value| matches!(message["method"].as_str(), Some("tools/list" | "initialize" | "server/discover"));
    Verdict::Checked { request: message.to_string().into(), filters: messages.iter().any(tells) }
}

/// Some servers do not care whether a name is written in capitals.
fn has_lookalike(message: &Value, names: &[&str]) -> bool {
    let is_lookalike = |key: &String| names.iter().any(|name| key != name && key.eq_ignore_ascii_case(name));
    message.as_object().is_some_and(|message| message.keys().any(is_lookalike))
}

/// Keeps back what clients should not see: a JSON document, or an event stream with one in every event. What the gateway
/// cannot read is not passed on, because a client might be able to.
pub fn filter(server: &Arc<Server>, answer: reqwest::Response) -> impl Stream<Item = io::Result<Bytes>> + use<> {
    let server = Arc::clone(server);
    let is_success = answer.status().is_success();
    let is_encoded = answer.headers().get(header::CONTENT_ENCODING).is_some_and(|encoding| encoding != "identity");
    if is_encoded || !events::is_event_stream(answer.headers()) {
        let whole = async move {
            let body = util::read_at_most(answer, LARGEST_LIST).await.map_err(io::Error::other)?;
            match rewrite(&server, &body) {
                Some(body) if !is_encoded => Ok(body.into()),
                // The status says enough.
                _ if !is_success => Ok(Bytes::new()),
                _ => Err(unreadable()),
            }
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
                        let Some(event) = rewrite_event(&server, &buffer) else { return Some((Err(unreadable()), None)) };
                        whole.extend(event);
                        buffer = rest;
                    }
                    if !whole.is_empty() {
                        return Some((Ok(whole.into()), Some((chunks, buffer, server))));
                    }
                }
                Some(Ok(_)) => return Some((Err(io::Error::other("the server sends too much")), None)),
                Some(Err(error)) => return Some((Err(io::Error::other(error)), None)),
                None => return Some((rewrite_event(&server, &buffer).map(Bytes::from).ok_or_else(unreadable), None)),
            }
        }
    });
    events.right_stream()
}

fn unreadable() -> io::Error {
    io::Error::other("the server's answer is not readable, and it could contain tools that are kept back")
}

fn rewrite_event(server: &Server, event: &[u8]) -> Option<Vec<u8>> {
    if events::is_ambiguous(event) {
        return None;
    }
    let data = events::data(event);
    if data.is_empty() {
        return Some(event.to_vec());
    }
    let message = rewrite(server, &data)?;
    let others = events::lines(event).filter(|line| !events::is_data(line) && !line.trim_ascii().is_empty());
    let mut rewritten = others.collect::<Vec<_>>().concat();
    rewritten.extend_from_slice(&[b"data: ", message.as_slice(), b"\n\n"].concat());
    Some(rewritten)
}

/// The message without what is kept back, or `None` when it cannot be read.
fn rewrite(server: &Server, message: &[u8]) -> Option<Vec<u8>> {
    if message.trim_ascii().is_empty() {
        return Some(message.to_vec());
    }
    let mut message: Value = serde_json::from_slice(message).ok()?;
    let messages = match &mut message {
        Value::Array(messages) => messages.as_mut_slice(),
        single => std::slice::from_mut(single),
    };
    let definitions = server.live.definitions.load();
    for result in messages.iter_mut().filter_map(|message| message.get_mut("result")?.as_object_mut()) {
        if let Some(Value::Array(tools)) = result.get_mut("tools") {
            tools.retain(|tool| definitions.shows(server, tool));
        }
        if let Some(Value::String(instructions)) = result.get("instructions")
            && !definitions.shows_instructions(server, instructions)
        {
            result.remove("instructions");
        }
    }
    serde_json::to_vec(&message).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_tools_disappear_from_lists_and_nothing_else_changes() {
        let spec = serde_json::json!({ "name": "x", "enabled": true, "hidden_tools": ["b"], "kind": "http", "url": "https://x" });
        let server = Server { spec: serde_json::from_value(spec).unwrap(), live: Arc::default() };
        let rewrite = |event: &str| rewrite_event(&server, event.as_bytes()).map(|event| String::from_utf8(event).unwrap());
        let expected = "id: 1\ndata: {\"id\":1,\"result\":{\"nextCursor\":\"x\",\"tools\":[{\"name\":\"a\"}]}}\n\n";
        let list = r#"{"id":1,"result":{"tools":[{"name":"a"},{"name":"b"}],"nextCursor":"x"}}"#;
        assert_eq!(rewrite(&format!("id: 1\ndata: {list}\n\n")).unwrap(), expected);
        let (start, end) = list.split_at(8);
        assert_eq!(rewrite(&format!("data:{start}\r\nid: 1\r\ndata: {end}\r\n\r\n")).unwrap().replace("\r\n", "\n"), expected);
        for other in ["event: message\ndata: {\"result\":{\"content\":[]}}\n\n", ": keep-alive\n\n", "id: 1\ndata:\n\n", ""] {
            assert_eq!(rewrite(other).unwrap(), other);
        }
        // Clients differ in what they make of these, so none gets to see them.
        for odd in [
            "data: text\n\n".to_owned(),
            format!("data: {}\n\n", list.replace("\"b\"", "\"b\\ud800\"")),
            format!("data: {}\n\n", list.replace("\"id\":1", "\"id\":1e999")),
            format!("data: {list}\r\rdata: 1\n\n"),
            format!("\u{feff}data: {list}\n\n"),
        ] {
            assert_eq!(rewrite(&odd), None, "{odd}");
        }
    }

    #[test]
    fn hidden_tools_cannot_be_called_in_disguise() {
        let spec = serde_json::json!({ "name": "x", "enabled": true, "hidden_tools": ["b"], "kind": "http", "url": "https://x" });
        let server = Server { spec: serde_json::from_value(spec).unwrap(), live: Arc::default() };
        let judge = |request: &str| judge(&server, &Method::POST, request.as_bytes());
        let call = r#"{"id":1,"method":"tools/call","params":{"name":"b"}}"#;
        assert!(matches!(judge(call), Verdict::Refuse(_)));
        assert!(matches!(judge(&format!("[{call}]")), Verdict::Refuse(_)));
        for lookalike in [
            r#"{"method":"ping","Method":"tools/call","params":{"name":"b"}}"#,
            r#"{"method":"tools/call","params":{"Name":"b","name":"a"}}"#,
        ] {
            assert!(matches!(judge(lookalike), Verdict::Unreadable), "{lookalike}");
        }
        // Whichever of the two a server would take, it gets only the one that was checked.
        let Verdict::Checked { request, .. } = judge(r#"{"method":"tools/call","params":{"name":"b","name":"a"}}"#) else {
            panic!()
        };
        assert_eq!(request, r#"{"method":"tools/call","params":{"name":"a"}}"#);
    }
}
