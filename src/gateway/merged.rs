//! All servers behind one address. Clients see one server whose tools are called `<server>__<tool>`, so a server that is
//! added later is simply there. Definitions, arguments and results pass through as they are.
//!
//! This speaks the protocol with sessions. Newer clients fall back to it when they are refused.

use std::{
    collections::{HashMap, VecDeque},
    fmt::Write,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Json,
    body::{self, Body},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
};
use futures_util::stream;
use serde_json::{Value, json};
use tokio::sync::Mutex as AsyncMutex;

use super::proxy::{self, LARGEST_REQUEST};
use crate::{
    activity::{Outcome, Request},
    registry::{Key, Server, Transport},
    state::Haven,
    upstream::{LEGACY, Session},
    util,
};

const SESSION: HeaderName = HeaderName::from_static("mcp-session-id");
const HANDSHAKE_FREE: &str = "2026-07-28";
/// Between the name of a server, which has no underscores, and that of its tool.
const SEPARATOR: &str = "__";
/// Seconds after which a quiet client counts as gone. It loses nothing but the state of its servers.
const QUIET: u64 = 2 * 60 * 60;
const MOST_CLIENTS: usize = 1000;
/// For the first words between the gateway and a server.
const LARGEST_GREETING: usize = 1024 * 1024;
/// Clients cut long instructions off, so every server gets a fair share.
const LONGEST_INSTRUCTIONS: usize = 400;

/// The clients that use the merged address.
#[derive(Default)]
pub struct Clients {
    /// By the name of the key and the session id.
    present: Mutex<HashMap<(String, String), Arc<Client>>>,
    /// The latest sessions that clients have ended themselves.
    ended: Mutex<VecDeque<String>>,
}

/// With one server, once it has begun, and where that was. A server that now is somewhere else, or runs in another way,
/// knows nothing about it.
type Conversation = Arc<AsyncMutex<Option<(Arc<Session>, Transport)>>>;

#[derive(Default)]
struct Client {
    last_used: AtomicU64,
    /// The client's own conversation with every server it has used. Locked while one begins.
    sessions: Mutex<HashMap<String, Conversation>>,
    /// Which server works on which request, for when the client changes its mind.
    at_work: Mutex<HashMap<String, String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Clients {
    /// The client with this session. An unknown one is taken in: after a restart of the gateway, clients that cannot begin
    /// anew just go on.
    fn get(&self, key: &str, id: &str) -> Option<Arc<Client>> {
        let mut clients = lock(&self.present);
        let place = (key.to_owned(), id.to_owned());
        if clients.len() >= MOST_CLIENTS && !clients.contains_key(&place) {
            return None;
        }
        let client = Arc::clone(clients.entry(place).or_default());
        client.last_used.store(util::now(), Ordering::Relaxed);
        Some(client)
    }

    fn end(&self, key: &str, id: &str) -> Option<Arc<Client>> {
        let mut ended = lock(&self.ended);
        ended.truncate(MOST_CLIENTS - 1);
        ended.push_front(id.to_owned());
        lock(&self.present).remove(&(key.to_owned(), id.to_owned()))
    }

    fn has_ended(&self, id: &str) -> bool {
        lock(&self.ended).iter().any(|ended| ended == id)
    }
}

/// Forgets clients that have not been heard of for long, and says goodbye to their servers.
pub fn forget_quiet(haven: &Arc<Haven>) {
    let quiet: Vec<_> = {
        let is_quiet = |client: &Client| client.last_used.load(Ordering::Relaxed) + QUIET < util::now();
        lock(&haven.clients.present).extract_if(|_, client| is_quiet(client)).map(|(_, client)| client).collect()
    };
    for client in quiet {
        // Not waited for: one of its servers may be out of reach.
        client.leave(haven);
    }
}

pub async fn serve(haven: &Arc<Haven>, presented: &str, method: Method, headers: &HeaderMap, body: Body) -> Response {
    let found = {
        let registry = haven.registry();
        registry.key(presented).map(|(name, key)| {
            key.last_used.store(util::now(), Ordering::Relaxed);
            (name.to_owned(), key.clone())
        })
    };
    let Some((key_name, key)) = found else { return StatusCode::NOT_FOUND.into_response() };
    if !proxy::origin_allowed(headers, &haven.config.public_url) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let session = headers.get(SESSION).and_then(|id| id.to_str().ok()).filter(|id| (16..=128).contains(&id.len()));
    if session.is_some_and(|id| haven.clients.has_ended(id)) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match method {
        Method::POST => {}
        Method::GET => return news(haven),
        Method::DELETE => {
            if let Some(client) = session.and_then(|id| haven.clients.end(&key_name, id)) {
                client.leave(haven);
            }
            return StatusCode::NO_CONTENT.into_response();
        }
        _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
    let version = headers.get("mcp-protocol-version").and_then(|version| version.to_str().ok());
    if version.is_some_and(|version| version >= HANDSHAKE_FREE) {
        return (StatusCode::BAD_REQUEST, "this address needs the initialize handshake").into_response();
    }
    let Ok(body) = body::to_bytes(body, LARGEST_REQUEST).await else { return StatusCode::PAYLOAD_TOO_LARGE.into_response() };
    let Ok(message @ Value::Object(_)) = serde_json::from_slice::<Value>(&body) else {
        return (StatusCode::BAD_REQUEST, "expected one JSON-RPC message").into_response();
    };
    let id = message["id"].clone();
    if message["method"] == "initialize" {
        return greet(haven, &key, &message);
    }
    let Some(session) = session else {
        return (StatusCode::BAD_REQUEST, "send initialize first, and then the session id it returns").into_response();
    };
    let Some(client) = haven.clients.get(&key_name, session) else {
        return (StatusCode::SERVICE_UNAVAILABLE, "too many clients").into_response();
    };
    if id.is_null() || message.get("method").is_none() {
        if message["method"] == "notifications/cancelled" {
            client.cancel(haven, message).await;
        }
        return StatusCode::ACCEPTED.into_response();
    }
    let result = match message["method"].as_str().unwrap_or_default() {
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools(haven, &key) }),
        "tools/call" => return call(haven, &key_name, &key, &client, message).await,
        method => {
            let error = json!({ "code": -32601, "message": format!("{method} is not available at this address") });
            return Json(json!({ "jsonrpc": "2.0", "id": id, "error": error })).into_response();
        }
    };
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

fn greet(haven: &Haven, key: &Key, message: &Value) -> Response {
    let wanted = message.pointer("/params/protocolVersion").and_then(Value::as_str).unwrap_or(LEGACY);
    let result = json!({
        "protocolVersion": wanted.min(LEGACY),
        "capabilities": { "tools": { "listChanged": true } },
        "serverInfo": { "name": "mcphaven", "version": env!("CARGO_PKG_VERSION") },
        "instructions": instructions(haven, key),
    });
    let mut response = Json(json!({ "jsonrpc": "2.0", "id": message["id"], "result": result })).into_response();
    let id = HeaderValue::try_from(util::random_token::<24>()).expect("a token is a valid header");
    response.headers_mut().insert(SESSION, id);
    response
}

fn open_servers(haven: &Haven, key: &Key) -> Vec<Arc<Server>> {
    let registry = haven.registry();
    let servers = registry.servers.values().filter(|server| server.spec.enabled && key.opens(&server.spec.name));
    servers.cloned().collect()
}

fn instructions(haven: &Haven, key: &Key) -> String {
    let mut text = "Tools of several servers. A tool's name begins with its server's name.\n".to_owned();
    for server in open_servers(haven, key) {
        let definitions = server.live.definitions.load();
        let instructions = definitions.instructions.as_ref();
        if let Some(instructions) = instructions.filter(|text| definitions.shows_instructions(&server, text)) {
            let start: String = instructions.trim().chars().take(LONGEST_INSTRUCTIONS).collect();
            let _ = write!(text, "\n{}{SEPARATOR}*: {start}\n", server.spec.name);
        }
    }
    text
}

fn tools(haven: &Haven, key: &Key) -> Vec<Value> {
    let mut all = Vec::new();
    for server in open_servers(haven, key) {
        let definitions = server.live.definitions.load();
        for tool in definitions.latest.iter().filter(|tool| definitions.shows(&server, tool)) {
            let mut tool = tool.clone();
            tool["name"] = format!("{}{SEPARATOR}{}", server.spec.name, tool["name"].as_str().unwrap_or_default()).into();
            all.push(tool);
        }
    }
    all
}

/// Tells the client whenever the list of tools has changed.
fn news(haven: &Haven) -> Response {
    let events = stream::unfold(haven.tools_news(), async |mut news| {
        news.changed().await.ok()?;
        let message = json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" });
        Some((Event::default().event("message").json_data(message), news))
    });
    Sse::new(events).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))).into_response()
}

async fn call(haven: &Arc<Haven>, key_name: &str, key: &Key, client: &Arc<Client>, mut message: Value) -> Response {
    let id = message["id"].clone();
    let full_name = message.pointer("/params/name").and_then(Value::as_str).unwrap_or_default().to_owned();
    let found = full_name.split_once(SEPARATOR).and_then(|(server, tool)| {
        let registry = haven.registry();
        let server = registry.servers.get(server).filter(|server| server.spec.enabled && key.opens(server.spec.name.as_str()))?;
        server.live.definitions.load().allows_call(server, tool).then(|| (Arc::clone(server), tool.to_owned()))
    });
    let Some((server, tool)) = found else {
        let error = json!({ "code": -32602, "message": format!("Unknown tool: {full_name}") });
        return Json(json!({ "jsonrpc": "2.0", "id": id, "error": error })).into_response();
    };
    message["params"]["name"] = tool.clone().into();
    let request = Request { key: key_name.to_owned(), server: server.spec.name.clone(), what: tool };

    let started = Instant::now();
    let at_work = AtWork::on(client, id.to_string(), &server);
    let answer = client.send(haven, &server, message).await;
    let answer = proxy::settle(haven, &server, answer).await;
    server.live.stats.record(started.elapsed(), answer.is_ok());
    match answer {
        Ok(answer) if answer.status().is_success() => {
            let mut response = proxy::relay_call(haven, &server, request, started, answer, at_work);
            // It is about the conversation between the gateway and the server.
            response.headers_mut().remove(SESSION);
            response
        }
        problem => {
            let reason = match problem {
                Ok(answer) => format!("the server answered {}", answer.status()),
                Err(reason) => reason,
            };
            tracing::warn!(server = server.spec.name, "{reason}");
            haven.activity.record(request, started.elapsed(), Outcome::Failed, Some(reason.clone()));
            // As the result of the tool, because that is what the model gets to read.
            let text = format!("mcphaven: “{}” does not work: {reason}", server.spec.name);
            let result = json!({ "content": [{ "type": "text", "text": text }], "isError": true });
            Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
        }
    }
}

/// A request that a server is working on, until its answer has passed.
struct AtWork(Arc<Client>, String);

impl AtWork {
    fn on(client: &Arc<Client>, request: String, server: &Server) -> Self {
        lock(&client.at_work).insert(request.clone(), server.spec.name.clone());
        Self(Arc::clone(client), request)
    }
}

impl Drop for AtWork {
    fn drop(&mut self) {
        lock(&self.0.at_work).remove(&self.1);
    }
}

impl Client {
    async fn send(&self, haven: &Arc<Haven>, server: &Arc<Server>, message: Value) -> anyhow::Result<reqwest::Response> {
        let place = Arc::clone(lock(&self.sessions).entry(server.spec.name.clone()).or_default());
        let begin = async |old: Option<&Arc<Session>>| {
            let mut slot = place.lock().await;
            let known = slot.as_ref().filter(|(_, place)| *place == server.spec.transport).map(|(session, _)| session);
            if let Some(session) = known.filter(|session| old.is_none_or(|old| !Arc::ptr_eq(session, old))) {
                return anyhow::Ok(Arc::clone(session));
            }
            let mut budget = LARGEST_GREETING;
            let session = Arc::new(Session::open(haven, server, &mut budget).await?);
            *slot = Some((Arc::clone(&session), server.spec.transport.clone()));
            Ok(session)
        };
        let session = begin(None).await?;
        let answer = session.send(haven, server, message.clone()).await?;
        // The server has forgotten the conversation, and has not looked at the request. Some say so with a 400.
        if matches!(answer.status(), StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST) {
            let session = begin(Some(&session)).await?;
            return session.send(haven, server, message).await;
        }
        Ok(answer)
    }

    async fn cancel(&self, haven: &Arc<Haven>, message: Value) {
        let Some(id) = message.pointer("/params/requestId").map(Value::to_string) else { return };
        let Some(name) = lock(&self.at_work).get(&id).cloned() else { return };
        let session = lock(&self.sessions).get(&name).cloned();
        if let (Some(session), Ok(server)) = (session, haven.server(&name))
            && let Some((session, _)) = session.lock().await.clone()
        {
            let _ = session.send(haven, &server, message).await;
        }
    }

    /// Says goodbye to its servers, in tasks of their own.
    fn leave(&self, haven: &Arc<Haven>) {
        for (name, session) in lock(&self.sessions).drain() {
            let haven = Arc::clone(haven);
            tokio::spawn(async move {
                if let (Some((session, place)), Ok(server)) = (session.lock().await.take(), haven.server(&name))
                    && place == server.spec.transport
                {
                    session.close(&haven, &server).await;
                }
            });
        }
    }
}
