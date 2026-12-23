use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use futures_util::future;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{task::JoinHandle, time};

use super::{
    input::{self, Draft},
    keys::{self, KeyView},
};
use crate::{
    activity::{self, Entry, Outcome},
    catalog,
    definitions::{self, Changes},
    error::ApiError,
    gateway::{self, Summary},
    oauth,
    probe::{self, Probe},
    registry::{OAuthClient, Registry, Server, ServerSpec, Transport, new_home, slug},
    runner::{self, Definition, Programs},
    state::Haven,
    util,
};

/// Seconds until a server that did not work is checked again.
const SECOND_LOOK: u64 = 5 * 60;
/// How many failures the page of a server shows.
const FAILURES: usize = 10;
/// And the page with everything.
const ENTRIES: usize = 300;
/// Seconds between two looks at a server that works, so that trouble is noticed before someone needs it.
const ROUND: u64 = 30 * 60;

type Shared = State<Arc<Haven>>;
type Answer<T = StatusCode> = Result<T, ApiError>;

#[derive(Serialize)]
pub struct StateView {
    /// Address of every server, up to its name.
    endpoint: String,
    /// `None` when the gateway was set up without a runner.
    runner_online: Option<bool>,
    has_browser: bool,
    keys: Vec<KeyView>,
    /// Which service gets messages about trouble. The rest of the address is a secret.
    notify: Option<String>,
    servers: Vec<ServerView>,
}

#[derive(Serialize)]
#[expect(clippy::struct_excessive_bools, reason = "each answers a question of its own")]
struct ServerView {
    name: String,
    enabled: bool,
    transport: Value,
    needs_login: bool,
    logged_in: bool,
    probe: Option<Arc<Probe>>,
    hidden_tools: BTreeSet<String>,
    /// The page on which a local server wants the person to log in.
    login_page: Option<String>,
    /// Running processes of a local server.
    processes: Option<usize>,
    stats: Summary,
    failures: Vec<Entry>,
    /// The tools as the server shows them, also those that clients do not get to see.
    tools: Vec<ToolView>,
    guard: bool,
    /// What the server has changed since the person last looked.
    changes: Option<Changes>,
}

#[derive(Serialize)]
struct ToolView {
    name: Value,
    title: Value,
    description: Value,
}

pub async fn state(State(haven): Shared) -> Json<StateView> {
    let status = haven.local_status().await;
    let registry = haven.registry();
    Json(StateView {
        endpoint: haven.endpoint().into(),
        runner_online: haven.runner.as_ref().map(|_| haven.runner_online()),
        has_browser: haven.browser.is_some(),
        keys: registry.keys.iter().map(keys::view).collect(),
        notify: registry.notify.as_ref().and_then(|target| target.host_str().map(str::to_owned)),
        servers: registry.servers.values().map(|server| view(&haven, server, status.get(&server.spec.name))).collect(),
    })
}

fn view(haven: &Haven, server: &Server, status: Option<&runner::Status>) -> ServerView {
    let definitions = server.live.definitions.load();
    let tool = |tool: &Value| ToolView {
        name: tool["name"].clone(),
        title: tool["title"].clone(),
        description: tool["description"].clone(),
    };
    let name = &server.spec.name;
    ServerView {
        tools: definitions.latest.iter().map(tool).collect(),
        guard: server.spec.guard,
        changes: definitions.changes.clone(),
        name: server.spec.name.clone(),
        enabled: server.spec.enabled,
        transport: without_secrets(&server.spec.transport),
        needs_login: server.live.needs_login(),
        logged_in: server.live.credentials.load().is_some(),
        probe: server.live.probe.load_full(),
        hidden_tools: server.spec.hidden_tools.clone(),
        login_page: status.and_then(|status| status.login.clone()),
        processes: status.map(|status| status.processes),
        stats: server.live.stats.summary(),
        failures: haven.activity.latest(FAILURES, |entry| entry.server == *name && entry.outcome == Outcome::Failed),
    }
}

/// Header and environment values stay on the server. The dashboard gets their names only.
fn without_secrets(transport: &Transport) -> Value {
    let names = |values: &BTreeMap<String, String>| values.keys().cloned().collect::<Vec<_>>();
    match transport {
        Transport::Http { url, headers, client } => {
            json!({ "kind": "http", "url": url, "headers": names(headers), "client_id": client.as_ref().map(|client| &client.id) })
        }
        Transport::Local { command, args, env, shared, .. } => {
            json!({ "kind": "local", "command": command, "args": args, "env": names(env), "shared": shared })
        }
    }
}

#[derive(Deserialize)]
pub struct Pasted {
    text: String,
}

/// Turns whatever a server's documentation offers for copying into servers that can be added.
pub async fn read(Json(pasted): Json<Pasted>) -> Answer<Json<Vec<Draft>>> {
    input::read(&pasted.text).map(Json).map_err(ApiError::Invalid)
}

#[derive(Deserialize)]
pub struct Search {
    q: String,
}

pub async fn catalog(State(haven): Shared, Query(search): Query<Search>) -> Answer<Json<Vec<catalog::Entry>>> {
    let found = catalog::search(&haven, &search.q).await;
    found.map(Json).map_err(|error| ApiError::Upstream(format!("The catalog does not answer: {error:#}.")))
}

pub async fn add(State(haven): Shared, Json(drafts): Json<Vec<Draft>>) -> Answer {
    let has_runner = haven.runner.is_some();
    let names = haven
        .update(|registry| {
            let mut names = Vec::new();
            for draft in drafts {
                let name = free_name(registry, &draft.name)?;
                if matches!(draft.transport, Transport::Local { .. }) && !has_runner {
                    return Err(ApiError::Invalid(
                        "This gateway was set up without a runner, so it cannot run local servers.".into(),
                    ));
                }
                check_headers(&draft.transport)?;
                let (hidden_tools, guard) = (BTreeSet::new(), false);
                registry.put(ServerSpec { name: name.clone(), enabled: true, hidden_tools, guard, transport: draft.transport });
                names.push(name);
            }
            Ok(names)
        })
        .await?;
    after_change(haven, names).await;
    Ok(StatusCode::CREATED)
}

fn free_name(registry: &Registry, wanted: &str) -> Answer<String> {
    let name = slug(wanted);
    if name.is_empty() {
        return Err(ApiError::Invalid("Give the server a name with at least one letter or digit.".into()));
    }
    if registry.servers.contains_key(&name) {
        return Err(ApiError::Invalid(format!("There already is a server named “{name}”.")));
    }
    Ok(name)
}

fn check_headers(transport: &Transport) -> Answer<()> {
    let Transport::Http { headers, .. } = transport else { return Ok(()) };
    let valid = |(name, value): (&String, &String)| {
        name.parse::<axum::http::HeaderName>().is_ok() && value.parse::<axum::http::HeaderValue>().is_ok()
    };
    match headers.iter().find(|header| !valid(*header)) {
        Some((name, _)) => Err(ApiError::Invalid(format!("“{name}” is not a valid header."))),
        None => Ok(()),
    }
}

/// Fields that are left out stay as they are.
#[derive(Deserialize)]
pub struct Edit {
    name: Option<String>,
    enabled: Option<bool>,
    hidden_tools: Option<BTreeSet<String>>,
    guard: Option<bool>,
    transport: Option<TransportEdit>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum TransportEdit {
    Http { url: url::Url, headers: SecretEdits, client_id: Option<String>, client_secret: Option<String> },
    Local { command: String, args: Vec<String>, env: SecretEdits, shared: bool },
}

/// `null` keeps the value the gateway already has. Names that are missing are removed.
type SecretEdits = BTreeMap<String, Option<String>>;

pub async fn edit(State(haven): Shared, Path(name): Path<String>, Json(edit): Json<Edit>) -> Answer {
    let name = haven
        .update(|registry| {
            let old = registry.servers.get(&name).cloned().ok_or_else(|| ApiError::UnknownServer(name.clone()))?;
            let mut spec = old.spec.clone();
            spec.enabled = edit.enabled.unwrap_or(spec.enabled);
            spec.hidden_tools = edit.hidden_tools.unwrap_or(spec.hidden_tools);
            spec.guard = edit.guard.unwrap_or(spec.guard);
            if let Some(transport) = edit.transport {
                spec.transport = apply(transport, &old.spec.transport);
                check_headers(&spec.transport)?;
            }
            if let Some(wanted) = edit.name.filter(|wanted| slug(wanted) != name) {
                spec.name = free_name(registry, &wanted)?;
                registry.rename(&name, &spec.name);
            }
            let name = spec.name.clone();
            registry.put(spec);
            Ok(name)
        })
        .await?;
    after_change(haven, vec![name]).await;
    Ok(StatusCode::NO_CONTENT)
}

fn apply(edit: TransportEdit, old: &Transport) -> Transport {
    let merge = |edits: SecretEdits, old: Option<&BTreeMap<String, String>>| {
        let kept = |name: &String| old.and_then(|old| old.get(name)).cloned();
        edits
            .into_iter()
            .filter_map(|(name, value)| Some((value.or_else(|| kept(&name))?, name)))
            .map(|(value, name)| (name, value))
            .collect()
    };
    match edit {
        TransportEdit::Http { url, headers, client_id, client_secret } => {
            let (old_headers, old_client) = match old {
                Transport::Http { headers, client, .. } => (Some(headers), client.as_ref()),
                Transport::Local { .. } => (None, None),
            };
            let client = client_id.filter(|id| !id.is_empty()).map(|id| {
                let kept = old_client.filter(|old| old.id == id).and_then(|old| old.secret.clone());
                OAuthClient { id, secret: client_secret.filter(|secret| !secret.is_empty()).or(kept) }
            });
            Transport::Http { url, headers: merge(headers, old_headers), client }
        }
        TransportEdit::Local { command, args, env, shared } => {
            let (old_env, home) = match old {
                Transport::Local { env, home, .. } => (Some(env), home.clone()),
                Transport::Http { .. } => (None, new_home()),
            };
            Transport::Local { command, args, env: merge(env, old_env), home, shared }
        }
    }
}

pub async fn remove(State(haven): Shared, Path(name): Path<String>) -> Answer {
    let removed = haven.update(|registry| registry.remove(&name).ok_or_else(|| ApiError::UnknownServer(name.clone()))).await?;
    after_change(Arc::clone(&haven), Vec::new()).await;
    if let (Some(runner), Transport::Local { home, .. }) = (&haven.runner, &removed.spec.transport)
        && let Err(error) = runner.remove_home(home).await
    {
        tracing::warn!("the files of “{name}” are left behind: {error:#}");
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn check(State(haven): Shared, Path(name): Path<String>) -> Answer {
    let server = haven.server(&name)?;
    probe::run(&haven, &server).await;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn login(State(haven): Shared, Path(name): Path<String>) -> Answer<Json<Value>> {
    let server = haven.server(&name)?;
    let page = oauth::start(&haven, &server).await?;
    Ok(Json(json!({ "page": page })))
}

pub async fn logout(State(haven): Shared, Path(name): Path<String>) -> Answer {
    let server = haven.server(&name)?;
    let turn = server.live.renewal.lock().await;
    haven.save_credentials(&server, None, &turn).await?;
    drop(turn);
    probe::run(&haven, &server).await;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn log(State(haven): Shared, Path(name): Path<String>) -> Answer<Json<Vec<String>>> {
    haven.server(&name)?;
    let Some(runner) = &haven.runner else { return Ok(Json(Vec::new())) };
    runner.log(&name).await.map(Json).map_err(|error| runner_problem(&error))
}

pub async fn restart(State(haven): Shared, Path(name): Path<String>) -> Answer {
    let server = haven.server(&name)?;
    if let Some(runner) = &haven.runner {
        runner.restart(&name).await.map_err(|error| runner_problem(&error))?;
    }
    probe::run(&haven, &server).await;
    Ok(StatusCode::NO_CONTENT)
}

fn runner_problem(error: &anyhow::Error) -> ApiError {
    tracing::warn!("{error:#}");
    ApiError::Upstream("The runner does not answer. Check that its container is running.".into())
}

/// The person has looked at what a server changed, and is fine with it.
pub async fn accept_tools(State(haven): Shared, Path(name): Path<String>) -> Answer {
    definitions::accept(&haven, &*haven.server(&name)?);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Wanted {
    server: Option<String>,
    key: Option<String>,
    #[serde(default)]
    failed: bool,
}

pub async fn activity(State(haven): Shared, Query(wanted): Query<Wanted>) -> Json<Vec<Entry>> {
    let fits = |wanted: &Option<String>, name: &str| wanted.as_ref().is_none_or(|wanted| wanted == name);
    Json(haven.activity.latest(ENTRIES, |entry| {
        fits(&wanted.server, &entry.server)
            && fits(&wanted.key, &entry.key)
            && (!wanted.failed || entry.outcome == Outcome::Failed)
    }))
}

pub async fn forget_activity(State(haven): Shared) -> StatusCode {
    haven.activity.forget();
    StatusCode::NO_CONTENT
}

/// Tells the runner about the change, then looks at the servers it concerns without making the person wait.
async fn after_change(haven: Arc<Haven>, names: Vec<String>) {
    sync_runner(&haven).await;
    // Which servers a client sees may have changed as well.
    haven.tools_changed();
    definitions::save_later(&haven);
    let servers = names.iter().filter_map(|name| haven.server(name).ok()).filter(|server| server.spec.enabled).collect();
    check_later(&haven, servers);
}

pub fn check_later(haven: &Arc<Haven>, servers: Vec<Arc<Server>>) -> JoinHandle<()> {
    let haven = Arc::clone(haven);
    tokio::spawn(async move {
        future::join_all(servers.iter().map(|server| probe::run(&haven, server))).await;
    })
}

/// Looks at every server once, after the gateway has started.
pub async fn check_all(haven: Arc<Haven>) {
    let names = haven.registry().servers.keys().cloned().collect();
    after_change(haven, names).await;
}

/// Keeps the runner informed, because it forgets everything when it restarts and hearing the same thing twice changes
/// nothing. Also looks at the servers from time to time, and sooner at those that did not work: the network or the runner
/// may just have been late.
pub async fn look_after(haven: Arc<Haven>) {
    let mut turns = time::interval(Duration::from_secs(15));
    let mut second_look: Option<JoinHandle<()>> = None;
    loop {
        turns.tick().await;
        let runner_is_back = sync_runner(&haven).await;
        activity::save(&haven).await;
        gateway::forget_quiet(&haven).await;
        if second_look.as_ref().is_some_and(|look| !look.is_finished()) {
            continue;
        }
        let again = |server: &&Arc<Server>| {
            let is_local = matches!(server.spec.transport, Transport::Local { .. });
            let is_due = server.live.probe.load().as_ref().is_some_and(|probe| {
                let age = util::now().saturating_sub(probe.checked_at);
                // Looking at a local server starts it, so one that works is left alone.
                if probe.has_failed() { age >= SECOND_LOOK || runner_is_back && is_local } else { age >= ROUND && !is_local }
            });
            is_due && server.spec.enabled && !server.live.needs_login()
        };
        let servers = haven.registry().servers.values().filter(again).cloned().collect();
        second_look = Some(check_later(&haven, servers));
    }
}

/// Returns whether the runner has come back since the last time.
async fn sync_runner(haven: &Haven) -> bool {
    let Some(runner) = &haven.runner else { return false };
    let registry = haven.registry_owned();
    let programs =
        registry.servers.values().filter(|server| server.spec.enabled).filter_map(|server| match &server.spec.transport {
            Transport::Local { command, args, env, home, shared } => {
                let (command, args, env, home) = (command.clone(), args.clone(), env.clone(), home.clone());
                Some((server.spec.name.clone(), Definition { command, args, env, home, shared: *shared }))
            }
            Transport::Http { .. } => None,
        });
    let outcome = runner.replace(&programs.collect::<Programs>()).await;
    if let (Err(error), true) = (&outcome, haven.runner_online()) {
        tracing::warn!("{error:#}");
    }
    let was_online = haven.set_runner_online(outcome.is_ok());
    outcome.is_ok() && !was_online
}
