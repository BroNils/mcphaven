//! The gateway as a client: how it talks to a server when no client's request is passed on as it is.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, bail};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use bytes::Bytes;
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::{
    gateway,
    registry::{Server, Transport},
    state::Haven,
    util,
};

pub const LEGACY: &str = "2025-11-25";
const MODERN: &str = "2026-07-28";
const SESSION: HeaderName = HeaderName::from_static("mcp-session-id");

/// How a server says that it does not know a method.
pub const UNKNOWN_METHOD: i64 = -32601;
/// How long a server may take to hear that nobody is listening any more.
const GOODBYE: Duration = Duration::from_secs(5);

/// An error that the server itself reported.
pub struct Refusal {
    /// Of JSON-RPC.
    pub code: Option<i64>,
    pub reason: String,
}

/// A conversation with one server, in whichever version of the protocol it speaks.
pub struct Session {
    headers: HeaderMap,
    /// What the newer, handshake-free protocol wants to have with every request.
    meta: Option<Value>,
    /// What the server says about itself.
    pub about: Value,
}

impl Session {
    pub async fn open(haven: &Arc<Haven>, server: &Arc<Server>, budget: &mut usize) -> anyhow::Result<Self> {
        let client = json!({ "name": "mcphaven", "version": env!("CARGO_PKG_VERSION") });
        // No capabilities, because nobody is here to answer questions.
        let hello = json!({ "protocolVersion": LEGACY, "capabilities": {}, "clientInfo": client });
        let mut session = Self { headers: HeaderMap::new(), meta: None, about: Value::Null };
        match session.ask_first(haven, server, "initialize", hello, budget).await? {
            Ok(about) => {
                let version = about["protocolVersion"].as_str().unwrap_or(LEGACY);
                session.headers.insert("mcp-protocol-version", version.parse()?);
                session.about = about;
                let ready = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
                session.send(haven, server, ready).await?;
            }
            // Servers that speak only the newer protocol reject `initialize`.
            Err(refusal) => {
                session.headers.insert("mcp-protocol-version", HeaderValue::from_static(MODERN));
                session.meta = Some(json!({
                    "io.modelcontextprotocol/protocolVersion": MODERN,
                    "io.modelcontextprotocol/clientInfo": client,
                    "io.modelcontextprotocol/clientCapabilities": {},
                }));
                let about = session.ask_first(haven, server, "server/discover", json!({}), budget).await?;
                session.about = about.map_err(|_| anyhow::anyhow!(refusal.reason))?;
            }
        }
        Ok(session)
    }

    /// Returns the result, or the server's own error as the inner `Err`.
    pub async fn ask(
        &self,
        haven: &Arc<Haven>,
        server: &Arc<Server>,
        method: &str,
        params: Value,
        budget: &mut usize,
    ) -> anyhow::Result<Result<Value, Refusal>> {
        let question = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        understand(server, self.send(haven, server, question).await?, budget).await
    }

    /// Like `ask`, and keeps the session that the server may open with its answer.
    async fn ask_first(
        &mut self,
        haven: &Arc<Haven>,
        server: &Arc<Server>,
        method: &str,
        params: Value,
        budget: &mut usize,
    ) -> anyhow::Result<Result<Value, Refusal>> {
        let question = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let answer = self.send(haven, server, question).await?;
        if let Some(id) = answer.headers().get(SESSION) {
            self.headers.insert(SESSION, id.clone());
        }
        understand(server, answer, budget).await
    }

    /// Sends a message as part of this conversation.
    pub async fn send(&self, haven: &Arc<Haven>, server: &Arc<Server>, mut message: Value) -> anyhow::Result<reqwest::Response> {
        let mut headers = self.headers.clone();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(header::ACCEPT, HeaderValue::from_static("application/json, text/event-stream"));
        if let Some(Value::Object(meta)) = &self.meta {
            headers.insert("mcp-method", HeaderValue::try_from(message["method"].as_str().unwrap_or_default())?);
            if let Some(name) = message.pointer("/params/name").and_then(Value::as_str) {
                headers.insert("mcp-name", HeaderValue::try_from(name)?);
            }
            for (name, value) in meta {
                message["params"]["_meta"][name] = value.clone();
            }
        }
        gateway::forward(haven, server, Method::POST, headers, message.to_string().into()).await
    }

    /// Whether the server keeps something for this conversation that can expire.
    pub fn can_expire(&self) -> bool {
        self.headers.contains_key(SESSION)
    }

    /// Says goodbye, so that nothing is kept for a client that does not come back.
    pub async fn close(&self, haven: &Arc<Haven>, server: &Arc<Server>) {
        if self.can_expire() {
            let goodbye = gateway::forward(haven, server, Method::DELETE, self.headers.clone(), Bytes::new());
            let _ = tokio::time::timeout(GOODBYE, goodbye).await;
        }
    }
}

async fn understand(server: &Server, answer: reqwest::Response, budget: &mut usize) -> anyhow::Result<Result<Value, Refusal>> {
    let status = answer.status();
    if status == StatusCode::UNAUTHORIZED {
        bail!("a login is needed");
    }
    if status.is_server_error() && matches!(server.spec.transport, Transport::Local { .. }) {
        bail!("{}", String::from_utf8_lossy(&util::read_at_most(answer, *budget).await?));
    }
    let mut message = match read_message(answer, budget).await {
        Ok(message) => message,
        Err(_) if !status.is_success() => {
            return Ok(Err(Refusal { code: None, reason: format!("the server answered {status}") }));
        }
        Err(error) => return Err(error),
    };
    if message["error"].is_object() {
        let reason = message["error"]["message"].as_str().unwrap_or("the server reported an error").to_owned();
        return Ok(Err(Refusal { code: message["error"]["code"].as_i64(), reason }));
    }
    Ok(Ok(message["result"].take()))
}

/// Reads the reply to a request from a plain JSON body or from an event stream that may stay open afterwards.
async fn read_message(answer: reqwest::Response, budget: &mut usize) -> anyhow::Result<Value> {
    if !gateway::is_event_stream(answer.headers()) {
        let body = util::read_at_most(answer, *budget).await?;
        *budget -= body.len();
        return serde_json::from_slice(&body).context("the server did not answer with MCP");
    }
    let mut stream = answer.bytes_stream();
    let mut line = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        *budget = budget.checked_sub(chunk.len()).context("the server sends too much")?;
        for part in chunk.split_inclusive(|&byte| byte == b'\n') {
            line.extend_from_slice(part);
            if !part.ends_with(b"\n") {
                continue;
            }
            let message = line.strip_prefix(b"data:").and_then(|data| serde_json::from_slice::<Value>(data).ok());
            if let Some(message) = message.filter(|message| message.get("result").or(message.get("error")).is_some()) {
                return Ok(message);
            }
            line.clear();
        }
    }
    bail!("the server hung up without an answer")
}
