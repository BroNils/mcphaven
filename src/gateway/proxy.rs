use std::{sync::Arc, time::Instant};

use anyhow::Context;
use axum::{
    body::{self, Body},
    extract::{Path, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;
use url::Url;

use super::headers;
use crate::{
    oauth,
    registry::{Server, Transport},
    state::Haven,
    util,
};

/// Large enough for tools that take files as base64, small enough that a mistake cannot exhaust the memory.
pub const LARGEST_REQUEST: usize = 32 * 1024 * 1024;
const ACCEL_BUFFERING: HeaderName = HeaderName::from_static("x-accel-buffering");

pub async fn handle(
    State(haven): State<Arc<Haven>>,
    Path((key, name)): Path<(String, String)>,
    method: Method,
    request_headers: HeaderMap,
    request_body: Body,
) -> Response {
    let server = {
        let registry = haven.registry();
        // A wrong key and an unknown name look the same from outside.
        if !util::same_secret(&key, &registry.key) {
            return StatusCode::NOT_FOUND.into_response();
        }
        registry.servers.get(&name).filter(|server| server.spec.enabled).cloned()
    };
    let Some(server) = server else { return StatusCode::NOT_FOUND.into_response() };
    if !matches!(method, Method::POST | Method::GET | Method::DELETE) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    if !origin_allowed(&request_headers, &haven.config.public_url) {
        return StatusCode::FORBIDDEN.into_response();
    }
    // The body is kept so that the request can be repeated once with a renewed token.
    let Ok(request_body) = body::to_bytes(request_body, LARGEST_REQUEST).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };

    let started = Instant::now();
    let answer = forward(&haven, &server, method, headers::from_client(&request_headers), request_body).await;
    let succeeded =
        answer.as_ref().is_ok_and(|answer| !answer.status().is_server_error() && answer.status() != StatusCode::UNAUTHORIZED);
    server.live.stats.record(started.elapsed(), succeeded);

    match answer {
        Ok(answer) if answer.status() == StatusCode::UNAUTHORIZED => {
            // Passing on the 401 would make the client start a login of its own.
            let text = format!("mcphaven: “{name}” needs a login. Open {} and connect it.\n", haven.config.public_url);
            (StatusCode::BAD_GATEWAY, text).into_response()
        }
        Ok(answer) => relay(answer),
        Err(error) => {
            tracing::warn!(server = name, "{error:#}");
            (StatusCode::BAD_GATEWAY, format!("mcphaven: “{name}” cannot be reached.\n")).into_response()
        }
    }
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
                server.live.set_needs_login(answer.status() == StatusCode::UNAUTHORIZED);
                return Ok(answer);
            }
            // The login server is out of reach, which says nothing about the login.
            Err(error) if !server.live.needs_login() => return Err(error),
            Err(_) => {}
        }
    }
    server.live.set_needs_login(true);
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

fn relay(answer: reqwest::Response) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = answer.status();
    *response.headers_mut() = headers::from_server(answer.headers());
    response.headers_mut().insert(ACCEL_BUFFERING, HeaderValue::from_static("no"));
    *response.body_mut() = Body::from_stream(answer.bytes_stream());
    response
}

/// Browsers send `Origin`; MCP clients do not. A foreign page must not reach a server through the person's browser.
fn origin_allowed(headers: &HeaderMap, public_url: &Url) -> bool {
    headers.get(header::ORIGIN).is_none_or(|origin| origin.as_bytes() == public_url.origin().ascii_serialization().as_bytes())
}
