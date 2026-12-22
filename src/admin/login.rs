//! Logins of local servers: the page they want to show, the way back to them, and the browser in the dashboard.

use std::sync::Arc;

use axum::{
    Json,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;

use super::servers;
use crate::{
    error::ApiError,
    runner::{LocalAnswer, LocalRequest, RunnerClient},
    state::Haven,
};

type Shared = State<Arc<Haven>>;

fn runner(haven: &Haven) -> Result<&RunnerClient, ApiError> {
    haven.runner.as_ref().ok_or_else(|| ApiError::Invalid("This gateway was set up without a runner.".into()))
}

/// Passes a request on to a page that the program offers on its `localhost`.
pub async fn local(
    State(haven): Shared,
    Path(name): Path<String>,
    Json(request): Json<LocalRequest>,
) -> Result<Json<LocalAnswer>, ApiError> {
    haven.server(&name)?;
    let answer = runner(&haven)?.local(&name, &request).await;
    answer.map(Json).map_err(|error| ApiError::Upstream(format!("The server did not take the login: {error:#}.")))
}

/// The person is done with the login page. The server is looked at again, which shows whether it worked.
pub async fn done(State(haven): Shared, Path(name): Path<String>) -> Result<StatusCode, ApiError> {
    let server = haven.server(&name)?;
    runner(&haven)?.forget_login(&name).await.map_err(|error| ApiError::Upstream(format!("{error:#}.")))?;
    servers::check_later(&haven, vec![server]);
    Ok(StatusCode::NO_CONTENT)
}

/// Everything under `/api/browser` goes to the browser's container, which knows what to do with it.
pub async fn browser(
    State(haven): Shared,
    method: Method,
    path: Option<Path<String>>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let browser = haven.browser.as_ref().ok_or_else(|| ApiError::Invalid("This gateway was set up without a browser.".into()))?;
    let path = path.map_or_else(String::new, |Path(path)| path);
    let answer = browser.send(method, &path, body).await.map_err(|error| {
        tracing::warn!("{error:#}");
        ApiError::Upstream("The browser does not answer. Check that its container is running.".into())
    })?;
    if answer.status() == StatusCode::BAD_GATEWAY {
        return Err(ApiError::Upstream(answer.text().await.unwrap_or_default()));
    }
    let status = answer.status();
    let mut headers = HeaderMap::new();
    headers.extend(answer.headers().get(header::CONTENT_TYPE).map(|kind| (header::CONTENT_TYPE, kind.clone())));
    // Otherwise a proxy in front of the gateway could hold pictures back.
    headers.insert("x-accel-buffering", header::HeaderValue::from_static("no"));
    Ok((status, headers, Body::from_stream(answer.bytes_stream())).into_response())
}
