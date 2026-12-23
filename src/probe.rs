//! Asks a server who it is and which tools it has, the way an MCP client would.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, bail};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use bytes::Bytes;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time;

use crate::{
    gateway, notify,
    registry::{Server, Transport},
    state::Haven,
    util,
};

const LEGACY: &str = "2025-11-25";
const MODERN: &str = "2026-07-28";
/// The first start of a local server downloads its package.
const PATIENCE: Duration = Duration::from_secs(90);
const MOST_PAGES: usize = 20;
/// For all answers of one check together. The largest servers describe their tools in a few hundred kilobytes.
const LARGEST_CHECK: usize = 4 * 1024 * 1024;

#[derive(Serialize)]
pub struct Probe {
    pub checked_at: u64,
    #[serde(flatten)]
    pub outcome: Outcome,
}

impl Probe {
    pub fn has_failed(&self) -> bool {
        matches!(self.outcome, Outcome::Failed { .. })
    }
}

#[derive(Serialize)]
#[serde(tag = "outcome", rename_all = "lowercase")]
pub enum Outcome {
    Ready { title: Option<String>, version: Option<String>, tools: Vec<Tool> },
    Failed { reason: String },
}

#[derive(Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

/// Checks a server and remembers the result.
pub async fn run(haven: &Arc<Haven>, server: &Arc<Server>) {
    let checked = time::timeout(PATIENCE, look(haven, server)).await;
    let outcome = match checked.unwrap_or_else(|_| Err(anyhow::anyhow!("no answer within {} seconds", PATIENCE.as_secs()))) {
        Ok(ready) => ready,
        Err(error) => Outcome::Failed { reason: format!("{error:#}") },
    };
    let problem = if let Outcome::Failed { reason } = &outcome { Some(reason.as_str()) } else { None };
    notify::checked(haven, server, problem);
    server.live.probe.store(Some(Arc::new(Probe { checked_at: util::now(), outcome })));
}

async fn look(haven: &Arc<Haven>, server: &Arc<Server>) -> anyhow::Result<Outcome> {
    let mut session = Session { haven, server, headers: HeaderMap::new(), meta: json!({}), budget: LARGEST_CHECK };
    let outcome = ask(&mut session).await;
    session.close().await;
    outcome
}

async fn ask(session: &mut Session<'_>) -> anyhow::Result<Outcome> {
    let client = json!({ "name": "mcphaven", "version": env!("CARGO_PKG_VERSION") });
    let hello = json!({ "protocolVersion": LEGACY, "capabilities": {}, "clientInfo": client });
    let about = match session.call("initialize", hello).await? {
        Ok(result) => {
            let version = result["protocolVersion"].as_str().unwrap_or(LEGACY);
            session.headers.insert("mcp-protocol-version", version.parse()?);
            session.notify("notifications/initialized").await?;
            result
        }
        // Servers that speak only the newer, handshake-free protocol reject `initialize`.
        Err(refusal) => {
            session.headers.insert("mcp-protocol-version", HeaderValue::from_static(MODERN));
            session.meta = json!({
                "io.modelcontextprotocol/protocolVersion": MODERN,
                "io.modelcontextprotocol/clientInfo": client,
                "io.modelcontextprotocol/clientCapabilities": {},
            });
            session.call("server/discover", json!({})).await?.map_err(|_| anyhow::anyhow!(refusal))?
        }
    };

    let mut tools = Vec::new();
    let mut cursor = Value::Null;
    for _ in 0..MOST_PAGES {
        let page = if cursor.is_null() { json!({}) } else { json!({ "cursor": cursor }) };
        // A server without tools may not know the method.
        let Ok(mut page) = session.call("tools/list", page).await? else { break };
        tools.extend(serde_json::from_value::<Vec<Tool>>(page["tools"].take()).context("the tool list is malformed")?);
        cursor = page["nextCursor"].take();
        if cursor.is_null() {
            break;
        }
    }
    let info = &about["serverInfo"];
    let text = |field: &str| info[field].as_str().map(str::to_owned);
    Ok(Outcome::Ready { title: text("title").or_else(|| text("name")), version: text("version"), tools })
}

struct Session<'a> {
    haven: &'a Arc<Haven>,
    server: &'a Arc<Server>,
    headers: HeaderMap,
    meta: Value,
    /// How many more bytes the server may send.
    budget: usize,
}

impl Session<'_> {
    /// Returns the result, or the server's own error message as the inner `Err`.
    async fn call(&mut self, method: &'static str, mut params: Value) -> anyhow::Result<Result<Value, String>> {
        if self.meta.as_object().is_some_and(|meta| !meta.is_empty()) {
            params["_meta"] = self.meta.clone();
        }
        let answer = self.send(method, &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })).await?;
        let status = answer.status();
        if status == StatusCode::UNAUTHORIZED {
            bail!("a login is needed");
        }
        if let Some(session) = answer.headers().get("mcp-session-id") {
            self.headers.insert("mcp-session-id", session.clone());
        }
        if status == StatusCode::BAD_GATEWAY && matches!(self.server.spec.transport, Transport::Local { .. }) {
            bail!("{}", String::from_utf8_lossy(&util::read_at_most(answer, self.budget).await?));
        }
        let mut message = match read_message(answer, &mut self.budget).await {
            Ok(message) => message,
            Err(_) if !status.is_success() => return Ok(Err(format!("the server answered {status}"))),
            Err(error) => return Err(error),
        };
        if message["error"].is_object() {
            return Ok(Err(message["error"]["message"].as_str().unwrap_or("the server reported an error").to_owned()));
        }
        Ok(Ok(message["result"].take()))
    }

    async fn notify(&mut self, method: &'static str) -> anyhow::Result<()> {
        self.send(method, &json!({ "jsonrpc": "2.0", "method": method })).await.map(drop)
    }

    /// Says goodbye, so that nothing is kept for a client that does not come back.
    async fn close(&self) {
        if self.headers.contains_key("mcp-session-id") {
            let _ = gateway::forward(self.haven, self.server, Method::DELETE, self.headers.clone(), Bytes::new()).await;
        }
    }

    async fn send(&self, method: &'static str, message: &Value) -> anyhow::Result<reqwest::Response> {
        let mut headers = self.headers.clone();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(header::ACCEPT, HeaderValue::from_static("application/json, text/event-stream"));
        headers.insert(HeaderName::from_static("mcp-method"), HeaderValue::from_static(method));
        gateway::forward(self.haven, self.server, Method::POST, headers, message.to_string().into()).await
    }
}

/// Reads the reply to a request from a plain JSON body or from an event stream that may stay open afterwards.
async fn read_message(answer: reqwest::Response, budget: &mut usize) -> anyhow::Result<Value> {
    let content_type = answer.headers().get(header::CONTENT_TYPE).and_then(|value| value.to_str().ok()).unwrap_or("");
    if !content_type.starts_with("text/event-stream") {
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
