//! Local servers: programs that speak MCP over stdin and stdout, offered to the gateway over HTTP.
//!
//! They are other people's code, so they run in a container of their own. The gateway tells the runner what to
//! run; the runner never learns about logins or other servers' addresses.

mod client;
mod process;
mod program;

pub use client::{Definition, Programs, RunnerClient};

use std::{collections::BTreeMap, convert::Infallible, sync::Arc, time::Duration};

use arc_swap::ArcSwap;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, post, put},
};
use futures_util::{StreamExt, future, stream};
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::Mutex, time};

use crate::{config::RunnerConfig, gateway::LARGEST_REQUEST, serve, util};
use process::{Call, Process};
use program::Program;

/// First protocol version without a handshake. Its version strings are dates, so they compare as text.
const HANDSHAKE_FREE: &str = "2026-07-28";

struct Runner {
    config: RunnerConfig,
    programs: ArcSwap<BTreeMap<String, Arc<Program>>>,
    /// Held while the list of programs changes.
    change: Mutex<()>,
}

pub async fn run(config: RunnerConfig) -> anyhow::Result<()> {
    let listener = TcpListener::bind(config.listen).await?;
    tracing::info!("runner listening on {}", config.listen);
    let (router, stop) = router(config);
    axum::serve(listener, router).with_graceful_shutdown(serve::shutdown_signal()).await?;
    stop.await;
    Ok(())
}

/// The runner's HTTP interface, and a future that stops every program.
pub fn router(config: RunnerConfig) -> (Router, impl Future<Output = ()>) {
    let runner = Arc::new(Runner { config, programs: ArcSwap::default(), change: Mutex::default() });
    tokio::spawn(stop_idle(Arc::downgrade(&runner)));
    let router = Router::new()
        .route("/programs", put(replace))
        .route("/programs/{name}/log", get(log))
        .route("/programs/{name}/restart", post(restart))
        .route("/mcp/{name}", post(handle).layer(DefaultBodyLimit::max(LARGEST_REQUEST)))
        .layer(middleware::from_fn_with_state(Arc::clone(&runner), authorize))
        .route("/healthz", get(async || "ok"))
        .with_state(Arc::clone(&runner));
    let stop = async move {
        future::join_all(runner.programs.load_full().values().map(|program| program.retire())).await;
    };
    (router, stop)
}

async fn authorize(State(runner): State<Arc<Runner>>, request: Request, next: Next) -> Response {
    let sent = request.headers().get(header::AUTHORIZATION).and_then(|value| value.to_str().ok());
    match sent.and_then(|value| value.strip_prefix("Bearer ")) {
        Some(token) if util::same_secret(token, &runner.config.token) => next.run(request).await,
        _ => StatusCode::UNAUTHORIZED.into_response(),
    }
}

/// Makes the runner run exactly these programs. Unchanged ones keep running, so repeating the call is harmless.
async fn replace(State(runner): State<Arc<Runner>>, Json(wanted): Json<Programs>) -> StatusCode {
    let _turn = runner.change.lock().await;
    let current = runner.programs.load_full();
    let next: BTreeMap<_, _> = wanted
        .into_iter()
        .map(|(name, definition)| {
            let kept = current.get(&name).filter(|program| program.definition == definition).cloned();
            (name, kept.unwrap_or_else(|| Arc::new(Program::new(definition))))
        })
        .collect();
    let dropped = current.iter().filter(|(name, old)| !next.get(*name).is_some_and(|new| Arc::ptr_eq(old, new)));
    let dropped: Vec<_> = dropped.map(|(_, program)| Arc::clone(program)).collect();
    runner.programs.store(Arc::new(next));
    // Programs may take a while to quit, and nobody has to wait for that.
    tokio::spawn(async move { future::join_all(dropped.iter().map(|program| program.retire())).await });
    StatusCode::NO_CONTENT
}

async fn log(State(runner): State<Arc<Runner>>, Path(name): Path<String>) -> Result<Json<Vec<String>>, StatusCode> {
    Ok(Json(runner.program(&name)?.log.lines()))
}

async fn restart(State(runner): State<Arc<Runner>>, Path(name): Path<String>) -> Result<StatusCode, StatusCode> {
    runner.program(&name)?.stop().await;
    Ok(StatusCode::NO_CONTENT)
}

/// One MCP message from a client. Many clients share one process; `Process` keeps their messages apart.
async fn handle(State(runner): State<Arc<Runner>>, Path(name): Path<String>, headers: HeaderMap, body: Bytes) -> Response {
    let Ok(program) = runner.program(&name) else { return StatusCode::NOT_FOUND.into_response() };
    let Ok(Value::Object(message)) = serde_json::from_slice(&body) else {
        return (StatusCode::BAD_REQUEST, "expected one JSON-RPC message").into_response();
    };
    let process = match program.process().await {
        Ok(process) => process,
        Err(error) => return (StatusCode::BAD_GATEWAY, format!("{error:#}")).into_response(),
    };
    let method = message.get("method").and_then(Value::as_str).unwrap_or_default().to_owned();
    if let Some(greeting) = &process.greeting {
        let version = headers.get("mcp-protocol-version").and_then(|value| value.to_str().ok());
        if version.is_some_and(|version| version >= HANDSHAKE_FREE) {
            // Any 4xx that is not one of the newer protocol's own errors tells the client to use the handshake.
            return (StatusCode::BAD_REQUEST, "this server needs the initialize handshake").into_response();
        }
        match method.as_str() {
            "initialize" => {
                let mut greeting = greeting.clone();
                settle_version(&mut greeting, message.get("params").and_then(|params| params.get("protocolVersion")));
                return Json(json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": greeting })).into_response();
            }
            // The one handshake the process needs already happened.
            "notifications/initialized" => return StatusCode::ACCEPTED.into_response(),
            "notifications/cancelled" => {
                process.cancel(message);
                return StatusCode::ACCEPTED.into_response();
            }
            _ => {}
        }
    }
    if method.is_empty() || !message.contains_key("id") {
        if !method.is_empty() {
            process.notify(&Value::Object(message));
        }
        return StatusCode::ACCEPTED.into_response();
    }
    let mut call = Process::call(&process, message);
    if matches!(method.as_str(), "tools/call" | "subscriptions/listen") {
        return stream_answer(call);
    }
    match call.answer().await {
        Some(answer) => Json(answer).into_response(),
        None => (StatusCode::BAD_GATEWAY, "the program stopped before it answered").into_response(),
    }
}

/// Settles on the older of two protocol versions. Clients hang up when they are offered one they do not know.
fn settle_version(greeting: &mut Value, wanted: Option<&Value>) {
    if let Some(wanted) = wanted.and_then(Value::as_str)
        && greeting["protocolVersion"].as_str().is_some_and(|offered| wanted < offered)
    {
        greeting["protocolVersion"] = wanted.into();
    }
}

/// Answers as an event stream. Tools can take minutes, and proxies on the way give up on a silent connection.
fn stream_answer(call: Call) -> Response {
    let events = stream::unfold(Some(call), async |call| {
        let mut call = call?;
        let message = call.next().await?;
        let finished = message.get("method").is_none();
        Some((message, (!finished).then_some(call)))
    });
    let events = events.map(|message| Event::default().event("message").json_data(message));
    let keep_alive = KeepAlive::new().interval(Duration::from_secs(15));
    let events = events.map(|event| Ok::<_, Infallible>(event.expect("a JSON value serializes")));
    Sse::new(events).keep_alive(keep_alive).into_response()
}

impl Runner {
    fn program(&self, name: &str) -> Result<Arc<Program>, StatusCode> {
        self.programs.load().get(name).cloned().ok_or(StatusCode::NOT_FOUND)
    }
}

/// Gives the memory of unused programs back.
async fn stop_idle(runner: std::sync::Weak<Runner>) {
    let mut turns = time::interval(Duration::from_secs(30));
    loop {
        turns.tick().await;
        let Some(runner) = runner.upgrade() else { return };
        for (name, program) in runner.programs.load_full().iter() {
            if program.stop_if_idle(runner.config.idle).await {
                tracing::info!(program = name, "stopped after being idle");
            }
        }
    }
}
