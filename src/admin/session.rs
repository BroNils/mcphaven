use std::{sync::Arc, time::Duration};

use axum::{
    Json,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use tokio::{sync::Semaphore, time};

use crate::{config::ServeConfig, error::ApiError, state::Haven, util};

const LIFETIME: u64 = 30 * 24 * 60 * 60;
/// A wrong password holds one of a few places for this long. That bounds guessing to 32 per second, whoever guesses,
/// and the memory that waiting guesses take. The right password never waits. A flood can still take every place, so
/// the reverse proxy should limit how often one address may try.
const PENALTY: Duration = Duration::from_millis(500);
const PLACES: usize = 16;

/// Signed sign-in cookies. Nothing is stored, and changing the password or the secret ends every session.
pub struct Sessions {
    signer: Hmac<Sha256>,
    places: Semaphore,
    /// Browsers accept `__Host-` cookies only over HTTPS, which a test on localhost does not have.
    secure: bool,
}

impl Sessions {
    pub fn new(config: &ServeConfig) -> Self {
        let mut signer = Hmac::new_from_slice(config.secret.as_bytes()).expect("HMAC takes keys of any length");
        signer.update(b"session");
        signer.update(config.password.as_bytes());
        Self { signer, places: Semaphore::new(PLACES), secure: config.public_url.scheme() == "https" }
    }

    fn sign(&self, expires: &str) -> String {
        util::encode(self.signer.clone().chain_update(expires).finalize().into_bytes())
    }

    /// Whether this is the owner's password. Being wrong takes time.
    pub async fn check_password(&self, haven: &Haven, password: &str) -> Result<(), ApiError> {
        let _place = self.places.try_acquire().map_err(|_| ApiError::TooManyAttempts)?;
        if !util::same_secret(password, &haven.config.password) {
            time::sleep(PENALTY).await;
            return Err(ApiError::WrongPassword);
        }
        Ok(())
    }

    fn is_valid(&self, headers: &HeaderMap, since: u64) -> bool {
        let cookies = headers.get_all(header::COOKIE).iter().filter_map(|value| value.to_str().ok());
        let mut cookies = cookies.flat_map(|value| value.split("; ")).filter_map(|cookie| cookie.split_once('='));
        let Some((_, value)) = cookies.find(|(name, _)| *name == self.name()) else { return false };
        let Some((expires, signature)) = value.split_once('.') else { return false };
        util::same_secret(signature, &self.sign(expires))
            && expires.parse::<u64>().is_ok_and(|expires| {
                // The cookie says when it ends, and all last equally long.
                expires > util::now() && expires - LIFETIME.min(expires) >= since
            })
    }

    fn cookie(&self, value: &str, lifetime: u64) -> String {
        let secure = if self.secure { "; Secure" } else { "" };
        format!("{}={value}; Path=/; Max-Age={lifetime}; HttpOnly; SameSite=Strict{secure}", self.name())
    }

    fn name(&self) -> &'static str {
        if self.secure { "__Host-haven" } else { "haven" }
    }
}

#[derive(Deserialize)]
pub struct SignIn {
    password: String,
}

/// What the sign-in page has to offer. Anyone may know this.
#[derive(Serialize)]
pub struct Ways {
    password: bool,
    passkey: bool,
}

pub async fn ways(State(haven): State<Arc<Haven>>) -> Json<Ways> {
    let registry = haven.registry();
    let passkey = haven.passkeys.are_possible() && !registry.passkeys.is_empty();
    Json(Ways { passkey, password: !(passkey && registry.only_passkeys) || haven.config.allow_password })
}

pub async fn open(State(haven): State<Arc<Haven>>, Json(sign_in): Json<SignIn>) -> Result<Response, ApiError> {
    if !ways(State(Arc::clone(&haven))).await.password {
        return Err(ApiError::Denied("Sign in with a passkey.".into()));
    }
    haven.sessions.check_password(&haven, &sign_in.password).await?;
    Ok(begin(&haven))
}

/// Lets the browser in that has just proved that it is the owner's.
pub fn begin(haven: &Haven) -> Response {
    let expires = (util::now() + LIFETIME).to_string();
    let value = format!("{expires}.{}", haven.sessions.sign(&expires));
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, haven.sessions.cookie(&value, LIFETIME))]).into_response()
}

/// Ends all sessions but the one that asks for it.
pub async fn close_others(State(haven): State<Arc<Haven>>) -> Result<Response, ApiError> {
    haven
        .update(|registry| {
            registry.sessions_since = util::now();
            Ok(())
        })
        .await?;
    Ok(begin(&haven))
}

pub async fn close(State(haven): State<Arc<Haven>>) -> Response {
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, haven.sessions.cookie("", 0))]).into_response()
}

pub async fn required(State(haven): State<Arc<Haven>>, request: Request, next: Next) -> Result<Response, ApiError> {
    let since = haven.registry().sessions_since;
    if !haven.sessions.is_valid(request.headers(), since) {
        return Err(ApiError::Unauthorized);
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    Ok(response)
}
