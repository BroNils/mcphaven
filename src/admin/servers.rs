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
use futures_util::{StreamExt, future, stream};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{task::JoinHandle, time};

use super::{
    input::{self, Draft},
    keys::{self, KeyView},
    passkeys::Confirmed,
};
use crate::{
    activity::{self, Entry, Outcome},
    catalog,
    definitions::{self, Changes, Definitions},
    error::ApiError,
    gateway::{self, Summary},
    oauth,
    packages::{self, Update},
    probe::{self, Probe},
    registry::{LoginOptions, OAuthClient, Registry, Server, ServerSpec, Transport, new_home, slug},
    runner::{self, Definition, Programs},
    state::Haven,
    util,
};

/// Seconds until a server that did not work is checked again.
const SECOND_LOOK: u64 = 5 * 60;
/// Time between two looks at the state of things.
const TURN: Duration = Duration::from_secs(15);
/// How many local servers are looked at together.
const LOCAL_AT_ONCE: usize = 3;
const DAY: u64 = 24 * 60 * 60;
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
    version: &'static str,
    passkeys: Vec<String>,
    passkeys_possible: bool,
    only_passkeys: bool,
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
    /// A newer version of a local server's package, or the only one if the command names none.
    update: Option<Update>,
    /// Running processes of a local server.
    processes: Option<usize>,
    stats: Summary,
    failures: Vec<Entry>,
    /// The tools as the server shows them, also those that clients do not get to see.
    tools: Vec<ToolView>,
    guard: bool,
    /// What the server has changed since the person last looked.
    changes: Option<ChangesView>,
}

#[derive(Serialize)]
struct ChangesView {
    at: u64,
    added: BTreeSet<String>,
    removed: Vec<String>,
    changed: Vec<ChangeView>,
}

#[derive(Serialize)]
struct ChangeView {
    name: String,
    before: Value,
    after: Value,
}

impl ChangesView {
    fn of(definitions: &Definitions) -> Option<Self> {
        let Changes { at, added, removed, changed } = definitions.changes.clone()?;
        let after = |name: &String| definitions.now(name).unwrap_or_default();
        let changed = changed.into_iter().map(|(name, before)| ChangeView { after: after(&name), name, before });
        Some(Self { at, added, removed: removed.into_keys().collect(), changed: changed.collect() })
    }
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
        version: env!("CARGO_PKG_VERSION"),
        passkeys: registry.passkeys.keys().cloned().collect(),
        passkeys_possible: haven.passkeys.are_possible(),
        only_passkeys: registry.only_passkeys,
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
        update: server.live.update.load().as_deref().filter(|update| update.is_news()).cloned(),
        changes: ChangesView::of(&definitions),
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
        Transport::Http { url, headers, client, login } => {
            let client_id = client.as_ref().map(|client| &client.id);
            json!({ "kind": "http", "url": url, "headers": names(headers), "client_id": client_id, "login": login })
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

pub async fn add(State(haven): Shared, Json(mut drafts): Json<Vec<Draft>>) -> Answer {
    let has_runner = haven.runner.is_some();
    // From the start, a local server runs the version it was added with.
    future::join_all(drafts.iter_mut().map(|draft| pin(&haven, &mut draft.transport))).await;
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

/// Names the version in a command that would take the newest one at every start. Without an answer from the registry the
/// command stays as it is, and the page of the server says so.
async fn pin(haven: &Haven, transport: &mut Transport) {
    if let Ok(Some(Update { current: None, version, .. })) = packages::look(haven, transport).await
        && let Some(pinned) = packages::at_version(transport, &version)
    {
        *transport = pinned;
    }
}

pub async fn look_for_updates(State(haven): Shared) -> StatusCode {
    packages::look_for_updates(&haven).await;
    StatusCode::NO_CONTENT
}

/// Changes to the version that was offered.
pub async fn update(State(haven): Shared, Path(name): Path<String>) -> Answer {
    let server = haven.server(&name)?;
    let offered = server
        .live
        .update
        .load_full()
        .filter(|offered| offered.is_news())
        .ok_or_else(|| ApiError::Invalid("There is no newer version.".into()))?;
    haven
        .update(|registry| {
            let mut spec = haven.server(&name)?.spec.clone();
            let transport = packages::at_version(&spec.transport, &offered.version);
            spec.transport = transport.ok_or_else(|| ApiError::Invalid("This command names no package.".into()))?;
            registry.put(spec);
            Ok(())
        })
        .await?;
    server.live.update.store(None);
    after_change(haven, vec![name]).await;
    Ok(StatusCode::NO_CONTENT)
}

/// All servers in the format other programs read, with their keys. Whoever leaves takes everything along. The dashboard
/// shows these keys nowhere else, so it asks for the password once more.
pub async fn export(State(haven): Shared, Json(confirmed): Json<Confirmed>) -> Answer<Json<Value>> {
    haven.sessions.check_password(&haven, &confirmed.password).await?;
    let registry = haven.registry();
    let servers = registry.servers.values().map(|server| {
        let entry = match &server.spec.transport {
            Transport::Http { url, headers, .. } => json!({ "type": "http", "url": url, "headers": headers }),
            Transport::Local { command, args, env, .. } => json!({ "command": command, "args": args, "env": env }),
        };
        (server.spec.name.clone(), entry)
    });
    Ok(Json(json!({ "mcpServers": servers.collect::<serde_json::Map<_, _>>() })))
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
    Http {
        url: url::Url,
        headers: SecretEdits,
        client_id: Option<String>,
        client_secret: Option<String>,
        #[serde(default)]
        login: LoginOptions,
    },
    Local {
        command: String,
        args: Vec<String>,
        env: SecretEdits,
        shared: bool,
    },
}

/// `null` keeps the value the gateway already has. Names that are missing are removed.
type SecretEdits = BTreeMap<String, Option<String>>;

pub async fn edit(State(haven): Shared, Path(name): Path<String>, Json(edit): Json<Edit>) -> Answer {
    let (name, has_moved) = haven
        .update(|registry| {
            let old = registry.servers.get(&name).cloned().ok_or_else(|| ApiError::UnknownServer(name.clone()))?;
            let mut spec = old.spec.clone();
            spec.enabled = edit.enabled.unwrap_or(spec.enabled);
            spec.hidden_tools = edit.hidden_tools.unwrap_or(spec.hidden_tools);
            spec.guard = edit.guard.unwrap_or(spec.guard);
            if let Some(transport) = edit.transport {
                spec.transport = apply(transport, &old.spec.transport)?;
                check_headers(&spec.transport)?;
            }
            if let Some(wanted) = edit.name.filter(|wanted| slug(wanted) != name) {
                spec.name = free_name(registry, &wanted)?;
                registry.rename(&name, &spec.name);
            }
            let (name, has_moved) = (spec.name.clone(), spec.transport != old.spec.transport);
            registry.put(spec);
            Ok((name, has_moved))
        })
        .await?;
    if has_moved && let Ok(server) = haven.server(&name) {
        // What was offered may have been for another package.
        server.live.update.store(None);
        let haven = Arc::clone(&haven);
        tokio::spawn(async move { packages::look_for_update(&haven, &server).await });
    }
    after_change(haven, vec![name]).await;
    Ok(StatusCode::NO_CONTENT)
}

fn apply(edit: TransportEdit, old: &Transport) -> Answer<Transport> {
    let merge = |edits: SecretEdits, old: Option<&BTreeMap<String, String>>| {
        let kept = |name: &String| old.and_then(|old| old.get(name)).cloned();
        edits
            .into_iter()
            .filter_map(|(name, value)| Some((value.or_else(|| kept(&name))?, name)))
            .map(|(value, name)| (name, value))
            .collect()
    };
    match edit {
        TransportEdit::Http { url, headers, client_id, client_secret, login } => {
            let (old_headers, old_client) = match old {
                Transport::Http { headers, client, .. } => (Some(headers), client.as_ref()),
                Transport::Local { .. } => (None, None),
            };
            // The dashboard shows a key to nobody, so it must not send one to another address either.
            let stays = matches!(old, Transport::Http { url: old, .. } if old.origin() == url.origin());
            if let Some(name) = headers.iter().find(|(_, value)| value.is_none() && !stays).map(|(name, _)| name) {
                return Err(ApiError::Invalid(format!("Enter “{name}” again, because the address leads somewhere else now.")));
            }
            let client = client_id.filter(|id| !id.is_empty()).map(|id| {
                let kept = old_client.filter(|old| old.id == id).and_then(|old| old.secret.clone());
                OAuthClient { id, secret: client_secret.filter(|secret| !secret.is_empty()).or(kept) }
            });
            Ok(Transport::Http { url, headers: merge(headers, old_headers), client, login })
        }
        TransportEdit::Local { command, args, env, shared } => {
            let (old_env, home) = match old {
                Transport::Local { env, home, .. } => (Some(env), home.clone()),
                Transport::Http { .. } => (None, new_home()),
            };
            Ok(Transport::Local { command, args, env: merge(env, old_env), home, shared })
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

#[derive(Deserialize)]
pub struct Seen {
    /// Which changes the person has looked at. There may be newer ones.
    at: u64,
}

/// The person has looked at what a server changed, and is fine with it.
pub async fn accept_tools(State(haven): Shared, Path(name): Path<String>, Json(seen): Json<Seen>) -> Answer {
    if !definitions::accept(&haven, &*haven.server(&name)?, seen.at) {
        return Err(ApiError::Invalid("The server has changed something else in the meantime. Look again.".into()));
    }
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
        // Local servers need a process each, and there are only so many places. The others do not wait for them.
        let is_local = |server: &Arc<Server>| matches!(server.spec.transport, Transport::Local { .. });
        let (local, remote): (Vec<_>, Vec<_>) = servers.into_iter().partition(is_local);
        let look = |server: Arc<Server>| {
            let haven = Arc::clone(&haven);
            async move { probe::run(&haven, &server).await }
        };
        future::join(
            future::join_all(remote.into_iter().map(look)),
            stream::iter(local).for_each_concurrent(LOCAL_AT_ONCE, look),
        )
        .await;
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
    let mut second_look: Option<JoinHandle<()>> = None;
    let mut looked_for_updates = 0;
    let mut pause = Duration::ZERO;
    loop {
        time::sleep(pause).await;
        let runner_is_back = sync_runner(&haven).await;
        // After a restart of the machine, the runner is often there a moment later than the gateway.
        let is_waiting = haven.runner.is_some() && !haven.runner_online();
        pause = if is_waiting { Duration::from_secs(1) } else { TURN };
        activity::save(&haven).await;
        gateway::forget_quiet(&haven);
        if looked_for_updates + DAY < util::now() {
            looked_for_updates = util::now();
            let haven = Arc::clone(&haven);
            tokio::spawn(async move { packages::look_for_updates(&haven).await });
        }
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
