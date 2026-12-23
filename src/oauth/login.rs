use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, bail};
use axum::{
    Json,
    extract::{Query, State},
    response::{IntoResponse, Redirect, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use url::Url;

use super::{
    discovery,
    token::{Grant, LARGEST_ANSWER},
};
use crate::{
    error::ApiError,
    probe,
    registry::{OAuthClient, Server, Transport},
    state::Haven,
    util,
};

/// How long a person can take to log in.
const PATIENCE: u64 = 15 * 60;

/// Logins that were started and are waiting for the browser to come back, by their `state` value.
#[derive(Default)]
pub struct PendingLogins(Mutex<HashMap<String, PendingLogin>>);

struct PendingLogin {
    server: String,
    address: Url,
    grant: Grant,
    issuer: String,
    verifier: String,
    started: u64,
}

/// Prepares a login and returns the page the person has to visit.
pub async fn start(haven: &Haven, server: &Server) -> Result<Url, ApiError> {
    let Transport::Http { url, client, login, .. } = &server.spec.transport else {
        return Err(ApiError::Invalid("Local servers get their keys as environment variables.".into()));
    };
    let failed = |error: anyhow::Error| ApiError::Upstream(format!("Cannot start the login: {error:#}."));
    let mut endpoints = discovery::discover(haven, url).await.map_err(failed)?;
    if let Some(scope) = login.scope.as_ref().filter(|scope| !scope.is_empty()) {
        endpoints.scope = Some(scope.clone());
    }
    let client = match client {
        Some(client) => client.clone(),
        None => register(haven, &endpoints).await.map_err(failed)?,
    };

    let state = util::random_token::<24>();
    let verifier = util::random_token::<48>();
    let mut page = endpoints.login.authorization_endpoint;
    let mut extra = login.parameters.clone();
    if page.host_str() == Some("accounts.google.com") {
        // Google gives a refresh token only this way.
        extra.entry("access_type".into()).or_insert_with(|| "offline".into());
        extra.entry("prompt".into()).or_insert_with(|| "consent".into());
    }
    page.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &client.id)
        .append_pair("redirect_uri", redirect_uri(haven).as_str())
        .append_pair("state", &state)
        .append_pair("code_challenge", &URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier)))
        .append_pair("code_challenge_method", "S256")
        .append_pair("resource", &endpoints.resource)
        .extend_pairs(endpoints.scope.map(|scope| ("scope", scope)))
        .extend_pairs(&extra);

    let mut pending = haven.logins.0.lock().await;
    pending.retain(|_, login| login.started + PATIENCE > util::now());
    let login = PendingLogin {
        server: server.spec.name.clone(),
        address: url.clone(),
        grant: Grant {
            token_endpoint: endpoints.login.token_endpoint,
            client,
            resource: endpoints.resource,
            is_public: endpoints.is_public,
        },
        issuer: endpoints.login.issuer,
        verifier,
        started: util::now(),
    };
    pending.insert(state, login);
    Ok(page)
}

#[derive(Deserialize)]
struct Registered {
    client_id: String,
    client_secret: Option<String>,
}

/// Gets an identity at the login server: by pointing at our own metadata document, or by registering.
async fn register(haven: &Haven, endpoints: &discovery::Endpoints) -> anyhow::Result<OAuthClient> {
    if endpoints.login.client_id_metadata_document_supported && haven.config.public_url.scheme() == "https" {
        return Ok(OAuthClient { id: metadata_url(haven).into(), secret: None });
    }
    let Some(endpoint) = &endpoints.login.registration_endpoint else {
        bail!("this login server wants a client ID. Create one there and enter it in the server's settings");
    };
    let mut metadata = client_description(haven);
    if let Some(scope) = &endpoints.scope {
        metadata["scope"] = json!(scope);
    }
    let answer = haven
        .client_for(endpoints.is_public)
        .post(endpoint.clone())
        .json(&metadata)
        .send()
        .await
        .context("cannot reach the login server")?;
    if !answer.status().is_success() {
        bail!("the login server refused to register mcphaven ({})", answer.status());
    }
    let answer = util::read_at_most(answer, LARGEST_ANSWER).await.context("cannot read the login server's answer")?;
    let registered: Registered = serde_json::from_slice(&answer).context("the login server sent no client ID")?;
    Ok(OAuthClient { id: registered.client_id, secret: registered.client_secret })
}

fn client_description(haven: &Haven) -> Value {
    json!({
        "client_name": "mcphaven",
        "client_uri": haven.config.public_url,
        "redirect_uris": [redirect_uri(haven)],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    })
}

/// The document that identifies this gateway to login servers that support client ID metadata documents.
pub async fn client_metadata(State(haven): State<Arc<Haven>>) -> Json<Value> {
    let mut description = client_description(&haven);
    description["client_id"] = json!(metadata_url(&haven));
    Json(description)
}

fn metadata_url(haven: &Haven) -> Url {
    haven.config.public_url.join("oauth/client.json").expect("a fixed path joins any address")
}

fn redirect_uri(haven: &Haven) -> Url {
    haven.config.public_url.join("oauth/callback").expect("a fixed path joins any address")
}

#[derive(Deserialize)]
pub struct Callback {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
    iss: Option<String>,
}

/// Where the login server sends the browser afterwards. The unguessable `state` ties it to a login started here.
pub async fn callback(State(haven): State<Arc<Haven>>, Query(callback): Query<Callback>) -> Response {
    let login = match &callback.state {
        Some(state) => haven.logins.0.lock().await.remove(state),
        None => None,
    };
    let Some(login) = login.filter(|login| login.started + PATIENCE > util::now()) else {
        return back_to_dashboard(&[("problem", "This login has expired. Start it again.")]);
    };
    let name = login.server.clone();
    match finish(&haven, login, callback).await {
        Ok(()) => back_to_dashboard(&[("server", &name)]),
        Err(error) => {
            tracing::warn!(server = name, "login failed: {error:#}");
            back_to_dashboard(&[("server", &name), ("problem", &format!("The login did not work: {error:#}."))])
        }
    }
}

async fn finish(haven: &Arc<Haven>, login: PendingLogin, callback: Callback) -> anyhow::Result<()> {
    if callback.iss.is_some_and(|issuer| issuer != login.issuer) {
        bail!("the answer came from a different login server");
    }
    if let Some(error) = callback.error {
        bail!("{}", callback.error_description.unwrap_or(error));
    }
    let code = callback.code.context("the login server sent no code")?;
    let redirect_uri = redirect_uri(haven);
    let fields = [
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", redirect_uri.as_str()),
        ("code_verifier", &login.verifier),
    ];
    let credentials = login.grant.request(haven, &fields).await?;
    let server = haven.server(&login.server)?;
    if !matches!(&server.spec.transport, Transport::Http { url, .. } if *url == login.address) {
        bail!("the server's address changed in the meantime");
    }
    let turn = server.live.renewal.lock().await;
    haven.save_credentials(&server, Some(Arc::new(credentials)), &turn).await?;
    drop(turn);
    probe::run(haven, &server).await;
    Ok(())
}

fn back_to_dashboard(parameters: &[(&str, &str)]) -> Response {
    let query = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(parameters).finish();
    Redirect::to(&format!("/?{query}")).into_response()
}
