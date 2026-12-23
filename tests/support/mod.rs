//! A gateway on a real port, and stand-ins for the servers it talks to.
#![allow(dead_code, reason = "each test file uses a part of this")]

use std::{
    collections::HashSet,
    env,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use axum::{
    Form, Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use mcphaven::{
    browser,
    config::{BrowserConfig, RunnerConfig, ServeConfig},
    runner, serve,
    state::Haven,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{net::TcpListener, time};

pub const PASSWORD: &str = "correct horse battery";
const RUNNER_TOKEN: &str = "runner-token-runner-token-runner-token";
const BROWSER_TOKEN: &str = "browser-token-browser-token-browser-token";

pub async fn listen(router: impl FnOnce(SocketAddr) -> Router) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = router(address);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    address
}

pub struct Gateway {
    pub haven: Arc<Haven>,
    pub url: String,
    pub http: reqwest::Client,
    folder: TempDir,
}

impl Gateway {
    pub async fn start() -> Self {
        Self::open(tempfile::tempdir().unwrap(), Duration::from_secs(600)).await
    }

    /// A second gateway process on the same state file.
    pub async fn restart(self) -> Self {
        Self::open(self.folder, Duration::from_secs(600)).await
    }

    pub async fn open(folder: TempDir, idle: Duration) -> Self {
        Self::with(folder, idle, |_| {}).await
    }

    pub async fn with(folder: TempDir, idle: Duration, adjust: impl FnOnce(&mut ServeConfig)) -> Self {
        let programs_dir = folder.path().join("programs");
        let runner = listen(|listen| {
            runner::router(RunnerConfig {
                listen,
                token: RUNNER_TOKEN.into(),
                idle,
                programs_dir,
                max_processes: 4,
                local_network: None,
            })
            .unwrap()
            .0
        })
        .await;
        let browser = match env::var_os("MCPHAVEN_CHROMIUM") {
            Some(chromium) => {
                let config = |listen| BrowserConfig { listen, token: BROWSER_TOKEN.into(), chromium: chromium.into() };
                Some(listen(|listen| browser::router(config(listen))).await)
            }
            None => None,
        };
        let mut haven = None;
        let address = listen(|listen| {
            let mut config = ServeConfig {
                listen,
                public_url: format!("http://{listen}").parse().unwrap(),
                data_dir: folder.path().into(),
                secret: "secret-secret-secret-secret-secret".into(),
                password: PASSWORD.into(),
                runner_url: Some(format!("http://{runner}").parse().unwrap()),
                runner_token: Some(RUNNER_TOKEN.into()),
                browser_url: browser.map(|browser| format!("http://{browser}").parse().unwrap()),
                browser_token: Some(BROWSER_TOKEN.into()),
                catalog_url: format!("http://{listen}/no-catalog/").parse().unwrap(),
                npm_url: format!("http://{listen}/no-npm/").parse().unwrap(),
                pypi_url: format!("http://{listen}/no-pypi/").parse().unwrap(),
                package_age: 3,
                allow_password: false,
            };
            adjust(&mut config);
            haven = Some(Haven::open(config).unwrap());
            serve::router(haven.clone().unwrap())
        })
        .await;
        let gateway = Self { haven: haven.unwrap(), url: format!("http://{address}"), http: client(), folder };
        let signed_in = gateway.post("/api/session", json!({ "password": PASSWORD })).await;
        assert_eq!(signed_in.status(), StatusCode::NO_CONTENT);
        gateway
    }

    pub async fn post(&self, path: &str, body: Value) -> reqwest::Response {
        self.http.post(format!("{}{path}", self.url)).json(&body).send().await.unwrap()
    }

    pub async fn put(&self, path: &str, body: Value) -> reqwest::Response {
        self.http.put(format!("{}{path}", self.url)).json(&body).send().await.unwrap()
    }

    pub async fn add(&self, name: &str, transport: Value) {
        let mut draft = transport;
        draft["name"] = json!(name);
        assert_eq!(self.post("/api/servers", json!([draft])).await.status(), StatusCode::CREATED);
    }

    pub async fn state(&self) -> Value {
        self.http.get(format!("{}/api/state", self.url)).send().await.unwrap().json().await.unwrap()
    }

    pub async fn server(&self, name: &str) -> Value {
        let state = self.state().await;
        state["servers"].as_array().unwrap().iter().find(|server| server["name"] == name).unwrap().clone()
    }

    /// Waits until the gateway has looked at a server.
    pub async fn checked(&self, name: &str) -> Value {
        for _ in 0..300 {
            let server = self.server(name).await;
            if !server["probe"].is_null() {
                return server;
            }
            time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{name} was never checked");
    }

    /// For clients that cannot send a header.
    pub async fn address(&self, name: &str) -> String {
        format!("{}/mcp/{}/{name}", self.url, self.key("default").await)
    }

    pub async fn key(&self, name: &str) -> String {
        let state = self.state().await;
        let key = state["keys"].as_array().unwrap().iter().find(|key| key["name"] == name).unwrap();
        key["secret"].as_str().unwrap().to_owned()
    }

    /// Does what the person's browser does during a login.
    pub async fn log_in(&self, name: &str) -> reqwest::Response {
        let answer: Value = self.post(&format!("/api/servers/{name}/login"), json!({})).await.json().await.unwrap();
        self.http.get(answer["page"].as_str().unwrap()).send().await.unwrap()
    }
}

/// Keeps cookies the way a browser does, as far as the tests need it.
fn client() -> reqwest::Client {
    reqwest::Client::builder().cookie_store(true).build().unwrap()
}

/// An MCP server behind a login. Every refresh token works once, and using one again ends the login.
pub struct Guarded {
    pub url: String,
    pub state: Arc<GuardedState>,
}

#[derive(Default)]
pub struct GuardedState {
    base: Mutex<String>,
    issued: AtomicU32,
    valid: Mutex<HashSet<String>>,
    refresh: Mutex<Option<String>>,
    pub renewals: AtomicU32,
    pub seen: Mutex<Vec<HeaderMap>>,
}

impl GuardedState {
    /// Makes the access token stop working, as if it had expired.
    pub fn expire(&self) {
        self.valid.lock().unwrap().clear();
    }

    /// Accepts a token that was created by hand.
    pub fn allow(&self, token: &str) {
        self.valid.lock().unwrap().insert(token.to_owned());
    }

    pub fn end_login(&self) {
        self.expire();
        *self.refresh.lock().unwrap() = None;
    }

    fn issue(&self) -> Value {
        let number = self.issued.fetch_add(1, Ordering::SeqCst);
        let (access, refresh) = (format!("access-{number}"), format!("refresh-{number}"));
        self.valid.lock().unwrap().insert(access.clone());
        *self.refresh.lock().unwrap() = Some(refresh.clone());
        json!({ "access_token": access, "refresh_token": refresh, "token_type": "Bearer", "expires_in": 3600 })
    }
}

impl Guarded {
    pub async fn start() -> Self {
        let state = Arc::new(GuardedState::default());
        let address = listen(|address| {
            *state.base.lock().unwrap() = format!("http://{address}");
            Router::new()
                .route("/team/mcp", post(guarded_mcp))
                .route("/.well-known/oauth-protected-resource/team/mcp", get(resource))
                .route("/.well-known/oauth-authorization-server", get(login_server))
                .route("/register", post(async || (StatusCode::CREATED, Json(json!({ "client_id": "haven-1" })))))
                .route("/authorize", get(authorize))
                .route("/token", post(token))
                .with_state(Arc::clone(&state))
        })
        .await;
        Self { url: format!("http://{address}/team/mcp"), state }
    }
}

type Shared = State<Arc<GuardedState>>;

async fn resource(State(state): Shared) -> Json<Value> {
    let base = state.base.lock().unwrap().clone();
    Json(json!({ "resource": format!("{base}/team/mcp"), "authorization_servers": [base], "scopes_supported": ["mcp"] }))
}

async fn login_server(State(state): Shared) -> Json<Value> {
    let base = state.base.lock().unwrap().clone();
    let endpoint = |name: &str| format!("{base}/{name}");
    Json(json!({
        "issuer": base,
        "authorization_endpoint": endpoint("authorize"),
        "token_endpoint": endpoint("token"),
        "registration_endpoint": endpoint("register"),
    }))
}

async fn authorize(query: axum::extract::RawQuery) -> Response {
    let query: std::collections::HashMap<_, _> = url::form_urlencoded::parse(query.0.unwrap().as_bytes()).into_owned().collect();
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(query["scope"], "mcp");
    // The challenge travels in the code, so that the token endpoint can check the verifier.
    let target = format!("{}?code={}&state={}", query["redirect_uri"], query["code_challenge"], query["state"]);
    axum::response::Redirect::to(&target).into_response()
}

async fn token(State(state): Shared, Form(form): Form<std::collections::HashMap<String, String>>) -> Response {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use sha2::{Digest, Sha256};
    assert!(form["resource"].ends_with("/team/mcp"));
    let accepted = if form["grant_type"] == "authorization_code" {
        form["code"] == URL_SAFE_NO_PAD.encode(Sha256::digest(&form["code_verifier"]))
    } else {
        state.renewals.fetch_add(1, Ordering::SeqCst);
        // Slow enough for requests that arrive together to overlap.
        time::sleep(Duration::from_millis(100)).await;
        let current = state.refresh.lock().unwrap().take();
        current.as_ref() == Some(&form["refresh_token"])
    };
    if accepted {
        Json(state.issue()).into_response()
    } else {
        (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_grant" }))).into_response()
    }
}

async fn guarded_mcp(State(state): Shared, headers: HeaderMap, Json(message): Json<Value>) -> Response {
    let sent = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "))
        .unwrap_or("")
        .to_owned();
    state.seen.lock().unwrap().push(headers);
    if !state.valid.lock().unwrap().contains(&sent) {
        return (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Bearer")]).into_response();
    }
    answer(&message)
}

/// A minimal MCP server with one tool, `echo`.
pub fn answer(message: &Value) -> Response {
    let result = match message["method"].as_str().unwrap() {
        "initialize" => json!({
            "protocolVersion": "2025-11-25", "capabilities": { "tools": {} }, "serverInfo": { "name": "guarded", "version": "1.2.3" },
        }),
        "tools/list" => {
            json!({ "tools": [{ "name": "echo", "description": "Says it again", "inputSchema": { "type": "object" } }] })
        }
        "tools/call" => json!({ "content": [{ "type": "text", "text": message["params"]["arguments"]["text"] }] }),
        _ => return StatusCode::ACCEPTED.into_response(),
    };
    Json(json!({ "jsonrpc": "2.0", "id": message["id"], "result": result })).into_response()
}
