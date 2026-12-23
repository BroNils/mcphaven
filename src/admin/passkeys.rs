//! Signing in with a fingerprint, a face or a security key instead of a password.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
};

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::Response,
};
use serde::{Deserialize, Serialize};
use url::Url;
use webauthn_rs::{
    Webauthn, WebauthnBuilder,
    prelude::{
        CreationChallengeResponse, Passkey, PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential,
        RegisterPublicKeyCredential, RequestChallengeResponse, Uuid,
    },
};

use super::session;
use crate::{error::ApiError, registry::slug, state::Haven, util};

type Shared = State<Arc<Haven>>;

const PATIENCE: u64 = 5 * 60;
/// Anyone can begin to sign in, so what is remembered about it has a limit. Beyond that the oldest is forgotten: refusing
/// would let strangers lock the owner out.
const MOST_PENDING: usize = 5000;

pub struct Passkeys {
    /// Missing when browsers would not allow passkeys at this address: they want a name, and HTTPS.
    ceremony: Option<Webauthn>,
    /// By an id that only the browser knows, oldest first, with the time until which it is good.
    pending: Mutex<VecDeque<(String, u64, Pending)>>,
}

enum Pending {
    New(PasskeyRegistration),
    SignIn(PasskeyAuthentication),
}

impl Passkeys {
    pub fn new(address: &Url) -> Self {
        let ceremony = address.domain().filter(|name| address.scheme() == "https" || *name == "localhost");
        let ceremony = ceremony.and_then(|name| {
            let builder = WebauthnBuilder::new(name, address).map(|builder| builder.rp_name("mcphaven"));
            builder.and_then(WebauthnBuilder::build).inspect_err(|error| tracing::warn!("no passkeys: {error}")).ok()
        });
        Self { ceremony, pending: Mutex::default() }
    }

    pub fn are_possible(&self) -> bool {
        self.ceremony.is_some()
    }

    fn ceremony(&self) -> Result<&Webauthn, ApiError> {
        let problem = "Passkeys need a domain name with HTTPS, and this gateway is reached in another way.";
        self.ceremony.as_ref().ok_or_else(|| ApiError::Invalid(problem.into()))
    }

    fn remember(&self, pending: Pending) -> String {
        let mut all = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        while all.len() >= MOST_PENDING || all.front().is_some_and(|(_, until, _)| *until <= util::now()) {
            all.pop_front();
        }
        let id = util::random_token::<24>();
        all.push_back((id.clone(), util::now() + PATIENCE, pending));
        id
    }

    /// Every challenge can be answered once.
    fn take(&self, id: &str) -> Result<Pending, ApiError> {
        let mut all = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let found = all.iter().position(|(known, ..)| known == id).and_then(|place| all.remove(place));
        let (.., pending) = found.filter(|(_, until, _)| *until > util::now()).ok_or_else(refused)?;
        Ok(pending)
    }
}

fn refused() -> ApiError {
    ApiError::Denied("That did not work. Try again.".into())
}

#[derive(Serialize)]
pub struct Challenge<T> {
    id: String,
    #[serde(flatten)]
    options: T,
}

#[derive(Deserialize)]
pub struct Answer<T> {
    id: String,
    credential: T,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
pub struct Confirmed {
    pub password: String,
}

/// A browser that was left open must not be enough to let someone in for good, so the password is asked once more.
pub async fn begin(
    State(haven): Shared,
    Json(confirmed): Json<Confirmed>,
) -> Result<Json<Challenge<CreationChallengeResponse>>, ApiError> {
    haven.sessions.check_password(&haven, &confirmed.password).await?;
    let known = haven.registry().passkeys.values().map(|passkey| passkey.cred_id().clone()).collect();
    // There is one owner, who needs no name.
    let started = haven.passkeys.ceremony()?.start_passkey_registration(Uuid::from_u128(1), "mcphaven", "mcphaven", Some(known));
    let (options, state) = started.map_err(|error| ApiError::Internal(error.into()))?;
    Ok(Json(Challenge { id: haven.passkeys.remember(Pending::New(state)), options }))
}

pub async fn add(State(haven): Shared, Json(answer): Json<Answer<RegisterPublicKeyCredential>>) -> Result<StatusCode, ApiError> {
    let Pending::New(state) = haven.passkeys.take(&answer.id)? else { return Err(refused()) };
    let passkey = haven.passkeys.ceremony()?.finish_passkey_registration(&answer.credential, &state);
    let passkey = passkey.map_err(|error| {
        tracing::warn!("a new passkey was refused: {error}");
        refused()
    })?;
    haven
        .update(|registry| {
            let wanted = Some(slug(&answer.name)).filter(|name| !name.is_empty()).unwrap_or_else(|| "passkey".into());
            let free = |name: &String| !registry.passkeys.contains_key(name);
            let mut names = (1..).map(|number| if number == 1 { wanted.clone() } else { format!("{wanted}-{number}") });
            let name = names.find(free).expect("numbers do not end");
            registry.passkeys.insert(name, passkey);
            Ok(StatusCode::CREATED)
        })
        .await
}

pub async fn remove(State(haven): Shared, Path(name): Path<String>) -> Result<StatusCode, ApiError> {
    haven
        .update(|registry| {
            registry.passkeys.remove(&name).ok_or_else(|| ApiError::Invalid(format!("There is no passkey named “{name}”.")))?;
            // Otherwise nobody could sign in any more.
            registry.only_passkeys &= !registry.passkeys.is_empty();
            Ok(StatusCode::NO_CONTENT)
        })
        .await
}

pub async fn begin_sign_in(State(haven): Shared) -> Result<Json<Challenge<RequestChallengeResponse>>, ApiError> {
    let passkeys: Vec<Passkey> = haven.registry().passkeys.values().cloned().collect();
    if passkeys.is_empty() {
        return Err(refused());
    }
    let started = haven.passkeys.ceremony()?.start_passkey_authentication(&passkeys);
    let (options, state) = started.map_err(|error| ApiError::Internal(error.into()))?;
    Ok(Json(Challenge { id: haven.passkeys.remember(Pending::SignIn(state)), options }))
}

pub async fn sign_in(State(haven): Shared, Json(answer): Json<Answer<PublicKeyCredential>>) -> Result<Response, ApiError> {
    let Pending::SignIn(state) = haven.passkeys.take(&answer.id)? else { return Err(refused()) };
    let result = haven.passkeys.ceremony()?.finish_passkey_authentication(&answer.credential, &state);
    let result = result.map_err(|error| {
        tracing::warn!("a passkey was refused: {error}");
        refused()
    })?;
    // It may have been removed since the challenge was given.
    let known = haven.registry().passkeys.values().any(|passkey| passkey.cred_id() == result.cred_id());
    if !known {
        return Err(refused());
    }
    if result.needs_update() {
        let updated = haven.update(|registry| {
            for passkey in registry.passkeys.values_mut() {
                passkey.update_credential(&result);
            }
            Ok(())
        });
        updated.await?;
    }
    Ok(session::begin(&haven))
}
