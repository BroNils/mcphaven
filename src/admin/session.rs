use std::{sync::Arc, time::Duration};

use axum::{
    Json,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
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

    fn is_valid(&self, headers: &HeaderMap) -> bool {
        let cookies = headers.get_all(header::COOKIE).iter().filter_map(|value| value.to_str().ok());
        let mut cookies = cookies.flat_map(|value| value.split("; ")).filter_map(|cookie| cookie.split_once('='));
        let Some((_, value)) = cookies.find(|(name, _)| *name == self.name()) else { return false };
        let Some((expires, signature)) = value.split_once('.') else { return false };
        util::same_secret(signature, &self.sign(expires)) && expires.parse::<u64>().is_ok_and(|expires| expires > util::now())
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

pub async fn open(State(haven): State<Arc<Haven>>, Json(sign_in): Json<SignIn>) -> Result<Response, ApiError> {
    let sessions = &haven.sessions;
    let _place = sessions.places.try_acquire().map_err(|_| ApiError::TooManyAttempts)?;
    if !util::same_secret(&sign_in.password, &haven.config.password) {
        time::sleep(PENALTY).await;
        return Err(ApiError::WrongPassword);
    }
    let expires = (util::now() + LIFETIME).to_string();
    let value = format!("{expires}.{}", sessions.sign(&expires));
    Ok((StatusCode::NO_CONTENT, [(header::SET_COOKIE, sessions.cookie(&value, LIFETIME))]).into_response())
}

pub async fn close(State(haven): State<Arc<Haven>>) -> Response {
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, haven.sessions.cookie("", 0))]).into_response()
}

pub async fn required(State(haven): State<Arc<Haven>>, request: Request, next: Next) -> Result<Response, ApiError> {
    if !haven.sessions.is_valid(request.headers()) {
        return Err(ApiError::Unauthorized);
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    Ok(response)
}
