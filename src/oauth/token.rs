use std::{sync::Arc, time::Duration};

use anyhow::{Context, bail};
use axum::http::{HeaderValue, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::time;
use url::Url;

use crate::{
    notify,
    registry::{OAuthClient, Server},
    state::Haven,
    util,
};

/// Renew this many seconds early, so that a token does not expire on its way to the server.
const MARGIN: u64 = 60;
/// A refresh token that is not used for weeks may expire, so idle logins are renewed about this often.
const IDLE_RENEWAL: u64 = 12 * 60 * 60;
/// Generous for tokens and metadata, which take a few kilobytes.
pub(super) const LARGEST_ANSWER: usize = 256 * 1024;

/// What a login produced.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Credentials {
    pub(super) access_token: String,
    pub(super) refresh_token: Option<String>,
    /// Unix time. Unknown when the login server did not say.
    pub(super) expires_at: Option<u64>,
    pub(super) grant: Grant,
}

/// The part of a login that stays the same when its tokens are renewed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Grant {
    pub token_endpoint: Url,
    pub client: OAuthClient,
    pub resource: String,
    /// Whether the login server is on the internet, and has to stay there.
    #[serde(default)]
    pub is_public: bool,
}

#[derive(Deserialize)]
struct TokenAnswer {
    access_token: String,
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<serde_json::Number>,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum TokenError {
    /// The login server gave a definite no. Only a new login helps.
    #[error("the login server refused: {0}")]
    Refused(String),
    #[error(transparent)]
    Unavailable(#[from] anyhow::Error),
}

impl Credentials {
    pub fn header(&self) -> HeaderValue {
        let mut value = HeaderValue::try_from(format!("Bearer {}", self.access_token)).expect("checked when received");
        value.set_sensitive(true);
        value
    }

    pub fn is_expired(&self) -> bool {
        self.can_renew() && self.expires_at.is_some_and(|expires_at| expires_at <= util::now() + MARGIN)
    }

    pub fn can_renew(&self) -> bool {
        self.refresh_token.is_some()
    }

    fn is_idle(&self) -> bool {
        self.can_renew() && self.expires_at.is_some_and(|expires_at| expires_at + IDLE_RENEWAL <= util::now())
    }
}

impl Grant {
    /// Asks the token endpoint for tokens. `fields` says what is offered in return: a code or a refresh token.
    pub(super) async fn request(&self, haven: &Haven, fields: &[(&str, &str)]) -> Result<Credentials, TokenError> {
        let mut form = vec![("client_id", self.client.id.as_str()), ("resource", &self.resource)];
        form.extend(self.client.secret.as_deref().map(|secret| ("client_secret", secret)));
        form.extend(fields);
        let answer = haven
            .client_for(self.is_public)
            .post(self.token_endpoint.clone())
            .timeout(Duration::from_secs(20))
            .header("accept", "application/json")
            .form(&form)
            .send()
            .await
            .context("cannot reach the login server")?;
        let status = answer.status();
        let text = util::read_at_most(answer, LARGEST_ANSWER).await.context("cannot read the login server's answer")?;
        if matches!(status, StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return Err(TokenError::Refused(reason(&text)));
        }
        if !status.is_success() {
            return Err(anyhow::anyhow!("the login server answered {status}").into());
        }
        let answer: TokenAnswer = serde_json::from_slice(&text).context("the login server sent no token")?;
        HeaderValue::try_from(&answer.access_token).context("the login server sent an unusable token")?;
        // Some servers send the lifetime as a fraction.
        let lifetime = answer.expires_in.and_then(|seconds| seconds.as_f64()).map(Duration::try_from_secs_f64);
        Ok(Credentials {
            access_token: answer.access_token,
            refresh_token: answer.refresh_token,
            expires_at: lifetime.and_then(Result::ok).map(|lifetime| util::now() + lifetime.as_secs()),
            grant: self.clone(),
        })
    }
}

/// The standard error fields, which are safe to show. The rest of the answer could echo what was sent.
fn reason(answer: &[u8]) -> String {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Refusal {
        error: String,
        error_description: String,
    }
    let Refusal { error, error_description } = serde_json::from_slice(answer).unwrap_or_default();
    match (error.is_empty(), error_description.is_empty()) {
        (true, _) => "no reason given".into(),
        (false, true) => error,
        (false, false) => format!("{error} ({error_description})"),
    }
}

/// Replaces tokens that no longer work. Requests that arrive together share one renewal.
pub async fn renew(haven: &Arc<Haven>, server: &Arc<Server>, spent: &Arc<Credentials>) -> anyhow::Result<Arc<Credentials>> {
    let (haven, server, spent) = (Arc::clone(haven), Arc::clone(server), Arc::clone(spent));
    // A task of its own: if the client hangs up halfway, a rotated refresh token must still be saved.
    tokio::spawn(async move { renew_once(&haven, &server, &spent).await }).await?
}

async fn renew_once(haven: &Arc<Haven>, server: &Server, spent: &Arc<Credentials>) -> anyhow::Result<Arc<Credentials>> {
    let turn = server.live.renewal.lock().await;
    match server.live.credentials.load_full() {
        Some(current) if Arc::ptr_eq(&current, spent) => {}
        Some(current) => return Ok(current),
        None => bail!("the login was removed"),
    }
    let Some(refresh_token) = &spent.refresh_token else { bail!("this login cannot be renewed") };
    let fields = [("grant_type", "refresh_token"), ("refresh_token", refresh_token)];
    match spent.grant.request(haven, &fields).await {
        Ok(mut renewed) => {
            // No new refresh token means the old one stays valid.
            renewed.refresh_token = renewed.refresh_token.or_else(|| spent.refresh_token.clone());
            let renewed = Arc::new(renewed);
            if let Err(error) = haven.save_credentials(server, Some(Arc::clone(&renewed)), &turn).await {
                tracing::error!(server = server.spec.name, "renewed login works but is not saved: {error:#}");
            }
            Ok(renewed)
        }
        Err(error) => {
            if matches!(error, TokenError::Refused(_)) {
                notify::login_ended(haven, server);
            }
            Err(error.into())
        }
    }
}

/// Renews logins nobody has used for a while, so they are still alive when someone does.
pub async fn keep_alive(haven: Arc<Haven>) {
    let mut turns = time::interval(Duration::from_mins(15));
    loop {
        turns.tick().await;
        let servers: Vec<_> = haven.registry().servers.values().cloned().collect();
        for server in servers {
            let idle = server.live.credentials.load_full().filter(|credentials| credentials.is_idle());
            if server.live.needs_login() {
                continue;
            }
            if let Some(credentials) = idle
                && let Err(error) = renew(&haven, &server, &credentials).await
            {
                tracing::warn!(server = server.spec.name, "cannot renew an idle login: {error:#}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::reason;

    #[test]
    fn refusals_show_only_the_standard_fields() {
        assert_eq!(reason(br#"{"error":"invalid_grant","token":"secret"}"#), "invalid_grant");
        assert_eq!(reason(br#"{"error":"a","error_description":"b"}"#), "a (b)");
        assert_eq!(reason(b"<html>secret</html>"), "no reason given");
    }
}
