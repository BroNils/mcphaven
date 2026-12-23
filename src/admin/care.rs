//! What keeps the gateway itself in good order: messages about trouble, and backups.

use std::sync::Arc;

use axum::{
    Json,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use url::Url;

use super::servers;
use crate::{error::ApiError, notify, registry::Store, state::Haven, util};

type Shared = State<Arc<Haven>>;

#[derive(Deserialize)]
pub struct Target {
    url: Url,
}

/// Saves where messages go, once one has arrived there.
pub async fn notify_at(State(haven): Shared, Json(target): Json<Target>) -> Result<StatusCode, ApiError> {
    if !matches!(target.url.scheme(), "https" | "http") {
        return Err(ApiError::Invalid("The address has to start with https://.".into()));
    }
    let hello = notify::send(&haven, &target.url, "mcphaven will tell you here when a server stops working.").await;
    hello.map_err(|error| ApiError::Upstream(format!("The test message did not get through: {error:#}.")))?;
    set_target(&haven, Some(target.url)).await
}

pub async fn stop_notifying(State(haven): Shared) -> Result<StatusCode, ApiError> {
    set_target(&haven, None).await
}

async fn set_target(haven: &Arc<Haven>, target: Option<Url>) -> Result<StatusCode, ApiError> {
    haven
        .update(|registry| {
            registry.notify = target;
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}

#[derive(Deserialize)]
pub struct Choice {
    only: bool,
}

/// Decides whether the password still opens the dashboard.
pub async fn only_passkeys(State(haven): Shared, Json(choice): Json<Choice>) -> Result<StatusCode, ApiError> {
    haven
        .update(|registry| {
            if choice.only && registry.passkeys.is_empty() {
                return Err(ApiError::Invalid("Add a passkey first.".into()));
            }
            registry.only_passkeys = choice.only;
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}

pub async fn backup(State(haven): Shared) -> Result<Response, ApiError> {
    let name = format!("attachment; filename=\"mcphaven-{}.bin\"", util::date(util::now()));
    let headers = [(header::CONTENT_TYPE, "application/octet-stream".to_owned()), (header::CONTENT_DISPOSITION, name)];
    Ok((headers, haven.backup().await?).into_response())
}

#[derive(Deserialize)]
pub struct Backup {
    /// Base64.
    file: String,
    /// `MCPHAVEN_SECRET` of the gateway that wrote it, if that was another one.
    secret: Option<String>,
    /// Of this gateway.
    password: String,
}

/// Replaces everything with what is in a backup. Logins that work now are kept, and so is who may sign in. The password is
/// asked once more, because a backup could bring other keys and passkeys along.
pub async fn restore(State(haven): Shared, Json(backup): Json<Backup>) -> Result<StatusCode, ApiError> {
    haven.sessions.check_password(&haven, &backup.password).await?;
    let secret = backup.secret.filter(|secret| !secret.is_empty());
    let sealed = STANDARD.decode(backup.file).map_err(|_| ApiError::Invalid("This file is damaged.".into()))?;
    let restored = Store::open_backup(&sealed, secret.as_deref().unwrap_or(&haven.config.secret));
    let mut restored = restored.map_err(|error| {
        tracing::warn!("{error:#}");
        ApiError::Invalid("This is not a backup, or it belongs to a gateway with another MCPHAVEN_SECRET.".into())
    })?;
    haven
        .update(|registry| {
            restored.keep_logins_of(registry);
            restored.keep_owner_of(registry);
            *registry = restored;
            Ok(())
        })
        .await?;
    servers::check_all(haven).await;
    Ok(StatusCode::NO_CONTENT)
}
