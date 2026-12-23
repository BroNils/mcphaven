//! Local servers: programs that speak MCP over stdin and stdout, offered to the gateway over HTTP.
//!
//! They are other people's code, so they run in a container of their own. The gateway tells the runner what to
//! run; the runner never learns about logins or other servers' addresses.

mod client;
mod fence;
mod home;
mod login;
mod process;
mod program;
mod shortcut;

pub use client::{Definition, LocalAnswer, LocalRequest, Programs, RunnerClient, Status};
pub use login::open;

use std::{
    collections::BTreeMap,
    convert::Infallible,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::Context;
use arc_swap::ArcSwap;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{delete, get, post, put},
};
use futures_util::{Stream, StreamExt, future, stream};
use serde_json::{Map, Value, json};
use tokio::{
    net::TcpListener,
    sync::{Mutex, OwnedMutexGuard},
    time,
};

use crate::{config::RunnerConfig, gateway::LARGEST_REQUEST, serve, util};
use home::Homes;
use process::{Call, Process};
use program::Program;

/// First protocol version without a handshake. Its version strings are dates, so they compare as text.
const HANDSHAKE_FREE: &str = "2026-07-28";
/// How long answers may take to leave after all programs have stopped.
const LAST_CALL: Duration = Duration::from_secs(1);
const SESSION: HeaderName = HeaderName::from_static("mcp-session-id");

struct Runner {
    config: RunnerConfig,
    homes: Homes,
    programs: ArcSwap<BTreeMap<String, Arc<Program>>>,
    /// Held while the list of programs changes. Programs that are no longer on it, but may still be quitting.
    leaving: Mutex<Vec<Arc<Program>>>,
    /// Processes of all programs together, and who may add one.
    running: Arc<AtomicUsize>,
    room: Arc<Mutex<()>>,
}

pub async fn run(config: RunnerConfig) -> anyhow::Result<()> {
    if config.local_network == Some(false) {
        let advice = "cannot keep local servers out of the local network. MCPHAVEN_LOCAL_NETWORK=true lets them in";
        fence::put_up().await.context(advice)?;
    }
    let listener = TcpListener::bind(config.listen).await?;
    tracing::info!("runner listening on {}", config.listen);
    let (router, stop) = router(config)?;
    let mut server = tokio::spawn(axum::serve(listener, router).with_graceful_shutdown(serve::shutdown_signal()).into_future());
    serve::shutdown_signal().await;
    // The programs first: clients that listen to them would otherwise keep the runner from stopping.
    stop.await;
    let _ = time::timeout(LAST_CALL, &mut server).await;
    Ok(())
}

/// The runner's HTTP interface, and a future that stops every program.
pub fn router(config: RunnerConfig) -> anyhow::Result<(Router, impl Future<Output = ()>)> {
    let homes = Homes::open_all(config.programs_dir.clone())?;
    let runner = Arc::new(Runner {
        config,
        homes,
        programs: ArcSwap::default(),
        leaving: Mutex::default(),
        running: Arc::default(),
        room: Arc::default(),
    });
    tokio::spawn(stop_idle(Arc::downgrade(&runner)));
    let router = Router::new()
        .route("/programs", put(replace))
        .route("/programs/{name}/log", get(log))
        .route("/programs/{name}/restart", post(restart))
        .route("/programs/{name}/login", delete(forget_login))
        .route("/programs/{name}/local", post(local).layer(DefaultBodyLimit::max(LARGEST_REQUEST)))
        .route("/homes/{home}", delete(remove_home))
        .route("/status", get(status))
        .route("/mcp/{name}", post(handle).get(listen).delete(close).layer(DefaultBodyLimit::max(LARGEST_REQUEST)))
        .layer(middleware::from_fn_with_state(Arc::clone(&runner), authorize))
        .route("/open/{token}", post(open_page))
        .route("/healthz", get(async || "ok"))
        .with_state(Arc::clone(&runner));
    let stop = async move {
        future::join_all(runner.programs.load_full().values().map(|program| program.retire())).await;
    };
    Ok((router, stop))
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
    let mut leaving = runner.leaving.lock().await;
    leaving.retain(|program| !program.has_left());
    let current = runner.programs.load_full();
    let next: BTreeMap<_, _> = wanted
        .into_iter()
        .map(|(name, definition)| {
            let kept = current.get(&name).filter(|program| program.definition == definition).cloned();
            let program = kept.unwrap_or_else(|| {
                let mut earlier = current.values().chain(leaving.iter().rev());
                let predecessor = earlier.find(|program| program.definition.home == definition.home).cloned();
                Arc::new(Program::new(definition, predecessor))
            });
            (name, program)
        })
        .collect();
    let dropped = current.values().filter(|old| !next.values().any(|new| Arc::ptr_eq(old, new)));
    let dropped: Vec<_> = dropped.cloned().collect();
    runner.programs.store(Arc::new(next));
    leaving.extend(dropped.iter().cloned());
    // Programs may take a while to quit, and nobody has to wait for that.
    tokio::spawn(async move { future::join_all(dropped.iter().map(|program| program.retire())).await });
    StatusCode::NO_CONTENT
}

async fn log(State(runner): State<Arc<Runner>>, Path(name): Path<String>) -> Result<Json<Vec<String>>, StatusCode> {
    Ok(Json(runner.program(&name)?.log.lines()))
}

async fn restart(State(runner): State<Arc<Runner>>, Path(name): Path<String>) -> Result<StatusCode, StatusCode> {
    let program = runner.program(&name)?;
    program.stop().await;
    // Without a version in the command, this is how one gets the newest.
    program.forget_shortcut();
    Ok(StatusCode::NO_CONTENT)
}

async fn status(State(runner): State<Arc<Runner>>) -> Json<BTreeMap<String, Status>> {
    let mut all = BTreeMap::new();
    for (name, program) in runner.programs.load_full().iter() {
        let processes = *program.alive.lock().await;
        all.insert(name.clone(), Status { login: program.login().map(String::from), processes });
    }
    Json(all)
}

async fn forget_login(State(runner): State<Arc<Runner>>, Path(name): Path<String>) -> Result<StatusCode, StatusCode> {
    runner.program(&name)?.set_login(None);
    Ok(StatusCode::NO_CONTENT)
}

/// A program asks for a page to be opened. What it sends is shown to the person, never fetched.
async fn open_page(State(runner): State<Arc<Runner>>, Path(token): Path<String>, page: String) -> StatusCode {
    let programs = runner.programs.load();
    let program = programs.values().find(|program| util::same_secret(&token, &program.open_token));
    let (Some(program), Some(page)) = (program, login::page(&page)) else { return StatusCode::NOT_FOUND };
    program.set_login(Some(page));
    StatusCode::NO_CONTENT
}

async fn local(State(runner): State<Arc<Runner>>, Path(name): Path<String>, Json(request): Json<LocalRequest>) -> Response {
    if let Err(status) = runner.program(&name) {
        return status.into_response();
    }
    match login::request(request, runner.config.listen.port()).await {
        Ok(answer) => Json(answer).into_response(),
        Err(error) => (StatusCode::BAD_GATEWAY, format!("{error:#}")).into_response(),
    }
}

async fn remove_home(State(runner): State<Arc<Runner>>, Path(home): Path<String>) -> Response {
    // Its files can go once the program has.
    for program in runner.leaving.lock().await.iter().filter(|program| program.definition.home == home) {
        program.retire().await;
    }
    match runner.homes.remove(&home).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => (StatusCode::BAD_GATEWAY, format!("{error:#}")).into_response(),
    }
}

/// One MCP message from a client.
async fn handle(State(runner): State<Arc<Runner>>, Path(name): Path<String>, headers: HeaderMap, body: Bytes) -> Response {
    let Ok(program) = runner.program(&name) else { return StatusCode::NOT_FOUND.into_response() };
    let Ok(Value::Object(message)) = serde_json::from_slice(&body) else {
        return (StatusCode::BAD_REQUEST, "expected one JSON-RPC message").into_response();
    };
    let version = headers.get("mcp-protocol-version").and_then(|value| value.to_str().ok());
    let is_modern = version.is_some_and(|version| version >= HANDSHAKE_FREE);
    if program.is_shared() {
        return match program.shared_process(&runner).await {
            Ok(process) => handle_shared(&process, message, is_modern).await,
            Err(error) => trouble(&error),
        };
    }
    if is_modern {
        // Any 4xx that is not one of the newer protocol's own errors tells the client to use the handshake. It is needed to
        // tell clients apart.
        return (StatusCode::BAD_REQUEST, "this server needs the initialize handshake").into_response();
    }
    if message.get("method").is_some_and(|method| method == "initialize") {
        let session = match program.open_session(&runner, message).await {
            Ok(session) => session,
            Err(error) => return trouble(&error),
        };
        let mut response = Json(session.answer).into_response();
        response.headers_mut().extend(session.id.and_then(|id| Some((SESSION, HeaderValue::try_from(id).ok()?))));
        return response;
    }
    match session(&program, &headers) {
        Ok(process) => pass_on(&process, message).await,
        Err(refusal) => refusal,
    }
}

fn session(program: &Program, headers: &HeaderMap) -> Result<Arc<Process>, Response> {
    let Some(id) = headers.get(SESSION).and_then(|id| id.to_str().ok()) else {
        return Err((StatusCode::BAD_REQUEST, "send initialize first, and then the session id it returns").into_response());
    };
    // The protocol's way to say: this session has ended, begin a new one.
    program.session(id).ok_or_else(|| (StatusCode::NOT_FOUND, "this session has ended").into_response())
}

fn trouble(error: &anyhow::Error) -> Response {
    let status = if error.is::<Full>() { StatusCode::SERVICE_UNAVAILABLE } else { StatusCode::BAD_GATEWAY };
    (status, format!("{error:#}")).into_response()
}

/// A process that all clients use has been greeted already, and each client is told what it said then.
async fn handle_shared(process: &Arc<Process>, message: Map<String, Value>, is_modern: bool) -> Response {
    if let Some(greeting) = process.greeting() {
        if is_modern {
            return (StatusCode::BAD_REQUEST, "this server needs the initialize handshake").into_response();
        }
        match message.get("method").and_then(Value::as_str) {
            Some("initialize") => {
                let mut greeting = greeting.clone();
                settle_version(&mut greeting, message.get("params").and_then(|params| params.get("protocolVersion")));
                return Json(json!({ "jsonrpc": "2.0", "id": message.get("id"), "result": greeting })).into_response();
            }
            Some("notifications/initialized") | None => return StatusCode::ACCEPTED.into_response(),
            _ => {}
        }
    }
    pass_on(process, message).await
}

async fn pass_on(process: &Arc<Process>, message: Map<String, Value>) -> Response {
    let method = message.get("method").and_then(Value::as_str).unwrap_or_default();
    if method == "notifications/cancelled" {
        process.cancel(message);
        return StatusCode::ACCEPTED.into_response();
    }
    if method.is_empty() || !message.contains_key("id") {
        process.notify(&Value::Object(message));
        return StatusCode::ACCEPTED.into_response();
    }
    // What can take long, or lead to questions.
    if matches!(method, "tools/call" | "prompts/get" | "resources/read" | "subscriptions/listen") {
        return stream_answer(Process::call(process, message, true));
    }
    match Process::call(process, message, false).answer().await {
        Some(answer) => Json(answer).into_response(),
        None => (StatusCode::BAD_GATEWAY, "the program stopped before it answered").into_response(),
    }
}

/// A client's stream for messages that belong to no request, such as news about changed tools.
async fn listen(State(runner): State<Arc<Runner>>, Path(name): Path<String>, headers: HeaderMap) -> Response {
    let Ok(program) = runner.program(&name) else { return StatusCode::NOT_FOUND.into_response() };
    if program.is_shared() {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    match session(&program, &headers) {
        Ok(process) => events(stream::unfold(process.listen(), async |mut news| Some((news.recv().await?, news)))),
        Err(refusal) => refusal,
    }
}

/// A client says that it is done.
async fn close(State(runner): State<Arc<Runner>>, Path(name): Path<String>, headers: HeaderMap) -> StatusCode {
    let Ok(program) = runner.program(&name) else { return StatusCode::NOT_FOUND };
    let Some(id) = headers.get(SESSION).and_then(|id| id.to_str().ok()) else { return StatusCode::METHOD_NOT_ALLOWED };
    if program.close_session(id).await { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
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
    events(stream::unfold(Some(call), async |call| {
        let mut call = call?;
        let message = match call.next().await {
            Some(message) => message,
            None => call.failure()?,
        };
        let finished = message.get("method").is_none();
        Some((message, (!finished).then_some(call)))
    }))
}

fn events(messages: impl Stream<Item = Value> + Send + 'static) -> Response {
    let events = messages.map(|message| Event::default().event("message").json_data(message));
    let events = events.map(|event| Ok::<_, Infallible>(event.expect("a JSON value serializes")));
    let keep_alive = KeepAlive::new().interval(Duration::from_secs(15));
    Sse::new(events).keep_alive(keep_alive).into_response()
}

/// No place is left for another process.
#[derive(Debug, thiserror::Error)]
#[error("all {0} places for local servers are in use. Close a client, or raise MCPHAVEN_MAX_PROCESSES")]
struct Full(usize);

impl Runner {
    fn program(&self, name: &str) -> Result<Arc<Program>, StatusCode> {
        self.programs.load().get(name).cloned().ok_or(StatusCode::NOT_FOUND)
    }

    /// Makes sure that one more process fits. Many clients leave without a word, so when it gets tight, the process that
    /// has been quiet for longest has to go. Its client begins a new session when it comes back.
    async fn make_room(&self) -> anyhow::Result<OwnedMutexGuard<()>> {
        let turn = Arc::clone(&self.room).lock_owned().await;
        while self.running.load(Ordering::SeqCst) >= self.config.max_processes {
            let programs = self.programs.load_full();
            let quiet = programs
                .values()
                .flat_map(|program| program.dispensable(self.config.idle).into_iter().map(move |place| (program, place)));
            let quietest = quiet.max_by_key(|(_, (_, idle))| *idle);
            let Some((program, (place, _))) = quietest else { return Err(Full(self.config.max_processes).into()) };
            program.leave(&place).await;
        }
        Ok(turn)
    }
}

/// Gives the memory of unused programs back.
async fn stop_idle(runner: std::sync::Weak<Runner>) {
    let mut turns = time::interval(Duration::from_secs(30));
    loop {
        turns.tick().await;
        let Some(runner) = runner.upgrade() else { return };
        for (name, program) in runner.programs.load_full().iter() {
            let stopped = program.stop_idle(runner.config.idle).await;
            if stopped > 0 {
                tracing::info!(program = name, "stopped {stopped} idle processes");
            }
        }
    }
}
