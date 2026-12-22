use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use futures_util::future;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{task::JoinHandle, time};

use super::input::{self, Draft};
use crate::{
    error::ApiError,
    gateway::Summary,
    oauth,
    probe::{self, Probe},
    registry::{OAuthClient, Registry, Server, ServerSpec, Transport, slug},
    runner::{Definition, Programs},
    state::Haven,
    util,
};

/// Seconds until a server that did not work is checked again.
const SECOND_LOOK: u64 = 5 * 60;

type Shared = State<Arc<Haven>>;
type Answer<T = StatusCode> = Result<T, ApiError>;

#[derive(Serialize)]
pub struct StateView {
    /// Address of every server, up to its name.
    endpoint: String,
    /// `None` when the gateway was set up without a runner.
    runner_online: Option<bool>,
    servers: Vec<ServerView>,
}

#[derive(Serialize)]
struct ServerView {
    name: String,
    enabled: bool,
    transport: Value,
    needs_login: bool,
    logged_in: bool,
    probe: Option<Arc<Probe>>,
    stats: Summary,
}

pub async fn state(State(haven): Shared) -> Json<StateView> {
    let registry = haven.registry();
    let endpoint = haven.config.public_url.join(&format!("mcp/{}/", registry.key)).expect("a key is a valid path");
    Json(StateView {
        endpoint: endpoint.into(),
        runner_online: haven.runner.as_ref().map(|_| haven.runner_online()),
        servers: registry.servers.values().map(|server| view(server)).collect(),
    })
}

fn view(server: &Server) -> ServerView {
    ServerView {
        name: server.spec.name.clone(),
        enabled: server.spec.enabled,
        transport: without_secrets(&server.spec.transport),
        needs_login: server.live.needs_login(),
        logged_in: server.live.credentials.load().is_some(),
        probe: server.live.probe.load_full(),
        stats: server.live.stats.summary(),
    }
}

/// Header and environment values stay on the server. The dashboard gets their names only.
fn without_secrets(transport: &Transport) -> Value {
    let names = |values: &BTreeMap<String, String>| values.keys().cloned().collect::<Vec<_>>();
    match transport {
        Transport::Http { url, headers, client } => {
            json!({ "kind": "http", "url": url, "headers": names(headers), "client_id": client.as_ref().map(|client| &client.id) })
        }
        Transport::Local { command, args, env } => {
            json!({ "kind": "local", "command": command, "args": args, "env": names(env) })
        }
    }
}

/// Makes the old address useless, for when it got into the wrong hands.
pub async fn replace_key(State(haven): Shared) -> Answer {
    haven
        .update(|registry| {
            registry.key = util::random_token::<24>();
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}

#[derive(Deserialize)]
pub struct Pasted {
    text: String,
}

/// Turns whatever a server's documentation offers for copying into servers that can be added.
pub async fn read(Json(pasted): Json<Pasted>) -> Answer<Json<Vec<Draft>>> {
    input::read(&pasted.text).map(Json).map_err(ApiError::Invalid)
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
                registry.put(ServerSpec { name: name.clone(), enabled: true, transport: draft.transport });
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
    transport: Option<TransportEdit>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum TransportEdit {
    Http { url: url::Url, headers: SecretEdits, client_id: Option<String>, client_secret: Option<String> },
    Local { command: String, args: Vec<String>, env: SecretEdits },
}

/// `null` keeps the value the gateway already has. Names that are missing are removed.
type SecretEdits = BTreeMap<String, Option<String>>;

pub async fn edit(State(haven): Shared, Path(name): Path<String>, Json(edit): Json<Edit>) -> Answer {
    let name = haven
        .update(|registry| {
            let old = registry.servers.get(&name).cloned().ok_or_else(|| ApiError::UnknownServer(name.clone()))?;
            let mut spec = old.spec.clone();
            spec.enabled = edit.enabled.unwrap_or(spec.enabled);
            if let Some(transport) = edit.transport {
                spec.transport = apply(transport, &old.spec.transport);
                check_headers(&spec.transport)?;
            }
            if let Some(wanted) = edit.name.filter(|wanted| slug(wanted) != name) {
                spec.name = free_name(registry, &wanted)?;
                registry.servers.remove(&name);
                registry.servers.insert(spec.name.clone(), old);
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
        TransportEdit::Local { command, args, env } => {
            let old_env = match old {
                Transport::Local { env, .. } => Some(env),
                Transport::Http { .. } => None,
            };
            Transport::Local { command, args, env: merge(env, old_env) }
        }
    }
}

pub async fn remove(State(haven): Shared, Path(name): Path<String>) -> Answer {
    haven
        .update(|registry| registry.servers.remove(&name).map(drop).ok_or_else(|| ApiError::UnknownServer(name.clone())))
        .await?;
    after_change(haven, Vec::new()).await;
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

/// Tells the runner about the change, then looks at the servers it concerns without making the person wait.
async fn after_change(haven: Arc<Haven>, names: Vec<String>) {
    sync_runner(&haven).await;
    let servers = names.iter().filter_map(|name| haven.server(name).ok()).filter(|server| server.spec.enabled).collect();
    check_later(&haven, servers);
}

fn check_later(haven: &Arc<Haven>, servers: Vec<Arc<Server>>) -> JoinHandle<()> {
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
/// nothing. Also looks again at servers that did not work: the network or the runner may just have been late.
pub async fn look_after(haven: Arc<Haven>) {
    let mut turns = time::interval(Duration::from_secs(15));
    let mut second_look: Option<JoinHandle<()>> = None;
    loop {
        turns.tick().await;
        let runner_is_back = sync_runner(&haven).await;
        if second_look.as_ref().is_some_and(|look| !look.is_finished()) {
            continue;
        }
        let again = |server: &&Arc<Server>| {
            let failed = server.live.probe.load().as_ref().is_some_and(|probe| {
                let is_due = probe.checked_at + SECOND_LOOK <= util::now();
                probe.has_failed() && (is_due || runner_is_back && matches!(server.spec.transport, Transport::Local { .. }))
            });
            failed && server.spec.enabled && !server.live.needs_login()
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
            Transport::Local { command, args, env } => {
                let definition = Definition { command: command.clone(), args: args.clone(), env: env.clone() };
                Some((server.spec.name.clone(), definition))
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
