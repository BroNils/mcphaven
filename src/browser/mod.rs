//! A browser that is shown in the dashboard. Local servers that want their person to log in expect a browser next to them,
//! and here it is: Chromium in a container of its own, seen as a series of pictures and moved with plain requests.
//!
//! It exists only while someone looks at it, and starts empty every time.

mod chromium;
mod client;
mod session;

pub use client::BrowserClient;

use std::{convert::Infallible, sync::Arc};

use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use bytes::{BufMut, Bytes, BytesMut};
use futures_util::stream;
use serde::Deserialize;
use tokio::{net::TcpListener, sync::Mutex};

use crate::{config::BrowserConfig, gateway::presented_key, serve, util};
use session::{Input, Session, View};

/// Room for the largest page that the runner passes on, in Base64.
pub const LARGEST_INPUT: usize = 12 * 1024 * 1024;

struct Service {
    config: BrowserConfig,
    /// One at a time: it is one person's browser, and Chromium is large.
    session: Mutex<Option<Session>>,
}

pub async fn run(config: BrowserConfig) -> anyhow::Result<()> {
    let listener = TcpListener::bind(config.listen).await?;
    tracing::info!("browser listening on {}", config.listen);
    axum::serve(listener, router(config)).with_graceful_shutdown(serve::shutdown_signal()).await?;
    Ok(())
}

pub fn router(config: BrowserConfig) -> Router {
    let service = Arc::new(Service { config, session: Mutex::default() });
    Router::new()
        .route("/", post(open).delete(close))
        .route("/screen", get(screen))
        .route("/input", post(input).layer(DefaultBodyLimit::max(LARGEST_INPUT)))
        .layer(middleware::from_fn_with_state(Arc::clone(&service), authorize))
        .route("/healthz", get(async || "ok"))
        .with_state(service)
}

async fn authorize(State(service): State<Arc<Service>>, request: Request, next: Next) -> Response {
    match presented_key(request.headers()) {
        Some(token) if util::same_secret(token, &service.config.token) => next.run(request).await,
        _ => StatusCode::UNAUTHORIZED.into_response(),
    }
}

#[derive(Deserialize)]
struct Open {
    url: url::Url,
    width: u32,
    height: u32,
}

/// Starts a new, empty browser at a page. A browser that was still open is closed.
async fn open(State(service): State<Arc<Service>>, Json(open): Json<Open>) -> Response {
    let mut slot = service.session.lock().await;
    slot.take();
    if !matches!(open.url.scheme(), "http" | "https") {
        return (StatusCode::BAD_GATEWAY, "this is not the address of a web page").into_response();
    }
    match Session::start(&service.config.chromium, &open.url, (open.width, open.height)).await {
        Ok(session) => {
            *slot = Some(session);
            StatusCode::NO_CONTENT.into_response()
        }
        Err(error) => {
            tracing::error!("{error:#}");
            (StatusCode::BAD_GATEWAY, format!("the browser did not start: {error:#}")).into_response()
        }
    }
}

async fn close(State(service): State<Arc<Service>>) -> StatusCode {
    service.session.lock().await.take();
    StatusCode::NO_CONTENT
}

async fn input(State(service): State<Arc<Service>>, Json(inputs): Json<Vec<Input>>) -> StatusCode {
    let session = service.session.lock().await;
    if session.as_ref().is_some_and(|session| session.send(inputs)) { StatusCode::NO_CONTENT } else { StatusCode::GONE }
}

/// Everything there is to see, for as long as the browser runs. Each part is one letter, its length, and its content:
/// `p` for a picture, `s` for the state as JSON, `r` for a request to `localhost` that the dashboard has to answer.
async fn screen(State(service): State<Arc<Service>>) -> Response {
    let Some(view) = service.session.lock().await.as_ref().map(Session::view) else { return StatusCode::GONE.into_response() };
    let parts = stream::unfold(view, async |mut view: View| {
        let (kind, content) = view.next().await?;
        let mut part = BytesMut::with_capacity(content.len() + 5);
        part.put_u8(kind);
        part.put_u32(u32::try_from(content.len()).ok()?);
        part.put(content);
        Some((Ok::<Bytes, Infallible>(part.freeze()), view))
    });
    ([(header::CONTENT_TYPE, "application/octet-stream")], Body::from_stream(parts)).into_response()
}
