use std::{
    sync::{Arc, atomic::Ordering},
    time::Instant,
};

use anyhow::Context;
use axum::{
    Json,
    body::{self, Body},
    extract::{Path, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use url::Url;

use super::{
    events, headers, merged,
    message::Message,
    tap::Witness,
    tools::{self, Verdict},
};
use crate::{
    activity::{Outcome, Request},
    notify, oauth,
    registry::{Server, Transport},
    state::Haven,
    util,
};

/// Large enough for tools that take files as base64, small enough that a mistake cannot exhaust the memory.
pub const LARGEST_REQUEST: usize = 32 * 1024 * 1024;
const LONGEST_EXPLANATION: usize = 16 * 1024;
const SESSION: HeaderName = HeaderName::from_static("mcp-session-id");
const ACCEL_BUFFERING: HeaderName = HeaderName::from_static("x-accel-buffering");

pub async fn handle(
    State(haven): State<Arc<Haven>>,
    Path((key, name)): Path<(String, String)>,
    method: Method,
    request_headers: HeaderMap,
    request_body: Body,
) -> Response {
    serve(&haven, &key, &name, method, &request_headers, request_body).await
}

/// `/mcp/<server>` with the key in a header. Without that header the last part is the key itself, and stands for all servers.
pub async fn handle_short(
    State(haven): State<Arc<Haven>>,
    Path(name): Path<String>,
    method: Method,
    request_headers: HeaderMap,
    request_body: Body,
) -> Response {
    match headers::presented_key(&request_headers) {
        Some(key) => serve(&haven, key, &name, method, &request_headers, request_body).await,
        None => all_servers(&haven, &name, method, &request_headers, request_body).await,
    }
}

/// `/mcp` with the key in a header.
pub async fn handle_all(
    State(haven): State<Arc<Haven>>,
    method: Method,
    request_headers: HeaderMap,
    request_body: Body,
) -> Response {
    match headers::presented_key(&request_headers) {
        Some(key) => all_servers(&haven, key, method, &request_headers, request_body).await,
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn all_servers(haven: &Arc<Haven>, key: &str, method: Method, request_headers: &HeaderMap, request_body: Body) -> Response {
    // Clients of the protocol say that they want events. Anyone else who asks gets the list for a configuration file.
    let wants_events = |headers: &HeaderMap| {
        headers.get(header::ACCEPT).and_then(|kinds| kinds.to_str().ok()).is_some_and(|kinds| kinds.contains("text/event-stream"))
    };
    if method == Method::GET && !wants_events(request_headers) {
        return super::list::answer(haven, key);
    }
    merged::serve(haven, key, method, request_headers, request_body).await
}

async fn serve(
    haven: &Arc<Haven>,
    presented: &str,
    name: &str,
    method: Method,
    request_headers: &HeaderMap,
    request_body: Body,
) -> Response {
    let found = {
        let registry = haven.registry();
        registry.key(presented).filter(|(_, key)| key.opens(name)).and_then(|(key_name, key)| {
            key.last_used.store(util::now(), Ordering::Relaxed);
            let server = registry.servers.get(name).filter(|server| server.spec.enabled)?;
            Some((Arc::clone(server), key_name.to_owned()))
        })
    };
    // A wrong key, a key for other servers and an unknown name look the same from outside.
    let Some((server, key_name)) = found else { return StatusCode::NOT_FOUND.into_response() };
    if !matches!(method, Method::POST | Method::GET | Method::DELETE) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    if !origin_allowed(request_headers, &haven.config.public_url) {
        return StatusCode::FORBIDDEN.into_response();
    }
    // The body is kept so that the request can be repeated once with a renewed token.
    let Ok(request_body) = body::to_bytes(request_body, LARGEST_REQUEST).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let mut request_headers = headers::from_client(request_headers);
    let (request_body, filters) = match tools::judge(&server, &method, &request_body) {
        Verdict::Refuse(answer) => return Json(answer).into_response(),
        Verdict::Unreadable => return (StatusCode::BAD_REQUEST, "expected JSON").into_response(),
        Verdict::Pass => (request_body, false),
        Verdict::Checked { request, filters } => (request, filters),
    };
    let message = if method == Method::POST { Message::read(&request_body) } else { Message::default() };
    let is_action = message.is_action();
    let request = Request { key: key_name, server: name.to_owned(), what: message.what() };
    if filters || is_action {
        // Compressed answers could not be read.
        request_headers.remove(header::ACCEPT_ENCODING);
    }

    let has_session = request_headers.contains_key(SESSION);
    let started = Instant::now();
    let answer = forward(haven, &server, method, request_headers, request_body.clone()).await;
    let answer = settle(haven, &server, answer).await;
    let elapsed = started.elapsed();
    let problem = match &answer {
        Ok(answer) if answer.status().is_server_error() => Some(format!("the server answered {}", answer.status())),
        Ok(_) => None,
        Err(reason) => Some(reason.clone()),
    };
    server.live.stats.record(elapsed, problem.is_none());
    if let Some(problem) = problem {
        tracing::warn!(server = name, "{problem}");
        haven.activity.record(request, elapsed, Outcome::Failed, Some(problem));
    } else if let Ok(answer) = answer.as_ref()
        && is_action
        && !answer.status().is_success()
    {
        // A session that has ended is nothing to worry about: the client begins a new one and asks again.
        if !(has_session && answer.status() == StatusCode::NOT_FOUND) {
            haven.activity.record(request, elapsed, Outcome::Failed, Some(format!("the server answered {}", answer.status())));
        }
    } else if is_action && let Ok(answer) = answer {
        return relay_call(haven, &server, request, started, answer, ());
    }
    match answer {
        Ok(answer) => {
            let filtered = filters.then(|| Arc::clone(&server));
            relay(answer, |answer| match filtered {
                Some(server) => Body::from_stream(tools::filter(&server, answer)),
                None => Body::from_stream(answer.bytes_stream()),
            })
        }
        Err(reason) => (StatusCode::BAD_GATEWAY, format!("mcphaven: “{name}” does not work: {reason}\n")).into_response(),
    }
}

/// Turns an answer that is no use to a client into words that are.
pub(super) async fn settle(
    haven: &Haven,
    server: &Server,
    answer: anyhow::Result<reqwest::Response>,
) -> Result<reqwest::Response, String> {
    let answer = answer.map_err(|error| format!("{error:#}"))?;
    if answer.status() == StatusCode::UNAUTHORIZED {
        // Passing on the 401 would make the client start a login of its own.
        return Err(format!("it needs a login. Open {} and connect it", haven.page_of(&server.spec.name)));
    }
    // The runner explains itself in words, which are worth more than the status.
    if answer.status().is_server_error() && matches!(server.spec.transport, Transport::Local { .. }) {
        let words = util::read_at_most(answer, LONGEST_EXPLANATION).await;
        return Err(words.map_or_else(|error| format!("{error:#}"), |words| String::from_utf8_lossy(&words).into_owned()));
    }
    Ok(answer)
}

/// Passes the answer to an action on, and writes down how it ended.
pub(super) fn relay_call(
    haven: &Arc<Haven>,
    server: &Arc<Server>,
    request: Request,
    started: Instant,
    answer: reqwest::Response,
    held: impl Send + 'static,
) -> Response {
    let witness = Witness::new(haven, server, request, started, events::is_event_stream(answer.headers()));
    relay(answer, |answer| Body::from_stream(witness.watch(answer.bytes_stream(), held)))
}

/// Where a request goes and what identifies the gateway there.
pub struct Target {
    pub url: Url,
    pub headers: HeaderMap,
}

impl Target {
    fn of(haven: &Haven, server: &Server) -> anyhow::Result<Self> {
        match &server.spec.transport {
            Transport::Http { url, headers, .. } => {
                let headers = headers.iter().map(|(name, value)| Ok((name.parse()?, value.parse()?)));
                Ok(Self { url: url.clone(), headers: headers.collect::<anyhow::Result<_>>().context("invalid header")? })
            }
            Transport::Local { .. } => haven.runner.as_ref().context("no runner is configured")?.target(&server.spec.name),
        }
    }
}

/// Sends one request to the server, renewing an expired login on the way.
pub async fn forward(
    haven: &Arc<Haven>,
    server: &Arc<Server>,
    method: Method,
    mut request_headers: HeaderMap,
    request_body: Bytes,
) -> anyhow::Result<reqwest::Response> {
    let target = Target::of(haven, server)?;
    request_headers.extend(target.headers);
    let send = |authorization: Option<HeaderValue>| {
        let mut headers = request_headers.clone();
        if let Some(authorization) = authorization {
            headers.insert(header::AUTHORIZATION, authorization);
        }
        haven.http.request(method.clone(), target.url.clone()).headers(headers).body(request_body.clone()).send()
    };

    let mut credentials = server.live.credentials.load_full();
    if let Some(expired) = credentials.as_ref().filter(|credentials| credentials.is_expired()) {
        credentials = Some(oauth::renew(haven, server, expired).await?);
    }
    let answer = send(credentials.as_ref().map(|credentials| credentials.header())).await.map_err(|error| explain(&error))?;
    if answer.status() != StatusCode::UNAUTHORIZED {
        if answer.status().is_success() && server.live.needs_login() {
            server.live.set_needs_login(false);
        }
        return Ok(answer);
    }
    // The server may have revoked a token that still looked valid.
    if let Some(rejected) = credentials.filter(|credentials| credentials.can_renew()) {
        match oauth::renew(haven, server, &rejected).await {
            Ok(renewed) => {
                let answer = send(Some(renewed.header())).await.map_err(|error| explain(&error))?;
                if answer.status() == StatusCode::UNAUTHORIZED {
                    notify::login_ended(haven, server);
                } else {
                    server.live.set_needs_login(false);
                }
                return Ok(answer);
            }
            // The login server is out of reach, which says nothing about the login.
            Err(error) if !server.live.needs_login() => return Err(error),
            Err(_) => {}
        }
    }
    notify::login_ended(haven, server);
    Ok(answer)
}

/// The useful part of a connection error: where it happened and the innermost cause.
fn explain(error: &reqwest::Error) -> anyhow::Error {
    let mut cause: &dyn std::error::Error = error;
    while let Some(deeper) = cause.source() {
        cause = deeper;
    }
    let host = error.url().and_then(Url::host_str).unwrap_or("the server");
    let step = match () {
        () if error.is_connect() => "cannot connect to",
        () if error.is_redirect() => "cannot use",
        () => "lost the connection to",
    };
    anyhow::anyhow!("{step} {host}: {cause}")
}

fn relay(answer: reqwest::Response, body: impl FnOnce(reqwest::Response) -> Body) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = answer.status();
    *response.headers_mut() = headers::from_server(answer.headers());
    response.headers_mut().insert(ACCEL_BUFFERING, HeaderValue::from_static("no"));
    // The body may become shorter on the way.
    response.headers_mut().remove(header::CONTENT_LENGTH);
    *response.body_mut() = body(answer);
    response
}

/// Browsers send `Origin`; MCP clients do not. A foreign page must not reach a server through the person's browser.
pub(super) fn origin_allowed(headers: &HeaderMap, public_url: &Url) -> bool {
    headers.get(header::ORIGIN).is_none_or(|origin| origin.as_bytes() == public_url.origin().ascii_serialization().as_bytes())
}
