//! Keys for clients.

use std::{
    collections::BTreeSet,
    sync::{Arc, atomic::Ordering},
};

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};

use crate::{
    error::ApiError,
    registry::{Key, Registry, slug},
    state::Haven,
};

type Shared = State<Arc<Haven>>;
type Answer = Result<StatusCode, ApiError>;

#[derive(Serialize)]
pub struct KeyView {
    name: String,
    /// The dashboard needs it for the addresses and commands it offers for copying.
    secret: String,
    servers: Option<BTreeSet<String>>,
    /// Unix time, since the gateway started.
    last_used: Option<u64>,
}

pub fn view((name, key): (&String, &Key)) -> KeyView {
    let last_used = key.last_used.load(Ordering::Relaxed);
    KeyView {
        name: name.clone(),
        secret: key.secret.clone(),
        servers: key.servers.clone(),
        last_used: (last_used > 0).then_some(last_used),
    }
}

#[derive(Deserialize)]
pub struct Wanted {
    name: String,
    servers: Option<BTreeSet<String>>,
}

pub async fn add(State(haven): Shared, Json(wanted): Json<Wanted>) -> Answer {
    haven
        .update(|registry| {
            let name = free_name(registry, &wanted.name)?;
            check_servers(registry, wanted.servers.as_ref())?;
            registry.keys.insert(name, Key::new(wanted.servers));
            Ok(StatusCode::CREATED)
        })
        .await
}

pub async fn edit(State(haven): Shared, Path(name): Path<String>, Json(wanted): Json<Wanted>) -> Answer {
    haven
        .update(|registry| {
            check_servers(registry, wanted.servers.as_ref())?;
            let mut key = registry.keys.remove(&name).ok_or_else(|| unknown(&name))?;
            key.servers = wanted.servers;
            registry.keys.insert(free_name(registry, &wanted.name)?, key);
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}

/// Makes the old secret useless, for when it got into the wrong hands.
pub async fn replace(State(haven): Shared, Path(name): Path<String>) -> Answer {
    haven
        .update(|registry| {
            let key = registry.keys.get_mut(&name).ok_or_else(|| unknown(&name))?;
            *key = Key::new(key.servers.take());
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}

pub async fn remove(State(haven): Shared, Path(name): Path<String>) -> Answer {
    let removed = haven.update(|registry| registry.keys.remove(&name).ok_or_else(|| unknown(&name)));
    removed.await.map(|_| StatusCode::NO_CONTENT)
}

fn unknown(name: &str) -> ApiError {
    ApiError::Invalid(format!("There is no key named “{name}”."))
}

fn free_name(registry: &Registry, wanted: &str) -> Result<String, ApiError> {
    let name = slug(wanted);
    if name.is_empty() {
        return Err(ApiError::Invalid("Give the key a name with at least one letter or digit.".into()));
    }
    if registry.keys.contains_key(&name) {
        return Err(ApiError::Invalid(format!("There already is a key named “{name}”.")));
    }
    Ok(name)
}

fn check_servers(registry: &Registry, servers: Option<&BTreeSet<String>>) -> Result<(), ApiError> {
    let missing = servers.into_iter().flatten().find(|name| !registry.servers.contains_key(*name));
    missing.map_or(Ok(()), |name| Err(ApiError::UnknownServer(name.clone())))
}
