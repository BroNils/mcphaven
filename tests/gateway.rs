mod support;

use std::sync::{Arc, atomic::Ordering};

use axum::{
    Router,
    http::{HeaderMap, StatusCode},
    routing::any,
};
use futures_util::future;
use rmcp::{ServiceExt, model::CallToolRequestParams, transport::StreamableHttpClientTransport};
use serde_json::{Value, json};
use support::{Gateway, Guarded, listen};

fn echo(text: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "echo", "arguments": { "text": text } } })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_login_through_the_browser_opens_the_server() {
    let (gateway, guarded) = (Gateway::start().await, Guarded::start().await);
    gateway.add("team", json!({ "kind": "http", "url": guarded.url })).await;
    assert_eq!(gateway.checked("team").await["needs_login"], true);

    let page = gateway.log_in("team").await;
    assert_eq!(page.url().query(), Some("server=team"), "the browser ends up on the dashboard, without a problem");

    let server = gateway.server("team").await;
    assert_eq!((&server["needs_login"], &server["logged_in"]), (&json!(false), &json!(true)));
    assert_eq!(server["probe"]["outcome"], "ready");
    assert_eq!(server["probe"]["tools"][0]["name"], "echo");

    // The official client, which knows nothing about the login.
    let client = ().serve(StreamableHttpClientTransport::from_uri(gateway.address("team").await)).await.unwrap();
    let arguments = json!({ "text": "hello" }).as_object().cloned().unwrap();
    let answer = client.call_tool(CallToolRequestParams::new("echo").with_arguments(arguments)).await.unwrap();
    assert_eq!(answer.content[0].as_text().unwrap().text, "hello");
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rotating_refresh_token_is_used_once_and_survives_a_restart() {
    let (gateway, guarded) = (Gateway::start().await, Guarded::start().await);
    gateway.add("team", json!({ "kind": "http", "url": guarded.url })).await;
    gateway.log_in("team").await;

    guarded.state.expire();
    let address = gateway.address("team").await;
    let calls = future::join_all((0..20).map(|_| gateway.http.post(&address).json(&echo("x")).send())).await;
    assert!(calls.into_iter().all(|answer| answer.unwrap().status() == StatusCode::OK));
    assert_eq!(guarded.state.renewals.load(Ordering::SeqCst), 1, "twenty requests share one renewal");

    // The next gateway has to find the renewed token on disk, because the first one is spent.
    let gateway = gateway.restart().await;
    guarded.state.expire();
    let answer = gateway.http.post(gateway.address("team").await).json(&echo("again")).send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(guarded.state.renewals.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewed_token_is_kept_when_the_client_hangs_up() {
    let (gateway, guarded) = (Gateway::start().await, Guarded::start().await);
    gateway.add("team", json!({ "kind": "http", "url": guarded.url })).await;
    gateway.log_in("team").await;

    guarded.state.expire();
    let address = gateway.address("team").await;
    let impatient = gateway.http.post(&address).json(&echo("x")).timeout(std::time::Duration::from_millis(40)).send().await;
    assert!(impatient.unwrap_err().is_timeout());
    let answer = gateway.http.post(&address).json(&echo("x")).send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(guarded.state.renewals.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ended_login_is_reported_without_a_challenge() {
    let (gateway, guarded) = (Gateway::start().await, Guarded::start().await);
    gateway.add("team", json!({ "kind": "http", "url": guarded.url })).await;
    gateway.log_in("team").await;
    guarded.state.end_login();

    let answer = gateway.http.post(gateway.address("team").await).json(&echo("x")).send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::BAD_GATEWAY);
    assert!(!answer.headers().contains_key("www-authenticate"));
    assert!(answer.text().await.unwrap().contains("needs a login"));
    assert_eq!(gateway.server("team").await["needs_login"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_right_key_opens_anything() {
    let gateway = Gateway::start().await;
    let backend = listen(|_| Router::new().route("/", any(async || "open"))).await;
    gateway.add("open", json!({ "kind": "http", "url": format!("http://{backend}/") })).await;
    let address = gateway.address("open").await;
    let get = async |url: String| gateway.http.get(url).send().await.unwrap().status();

    assert_eq!(get(address.clone()).await, StatusCode::OK);
    assert_eq!(get(format!("{}/mcp/wrong/open", gateway.url)).await, StatusCode::NOT_FOUND);
    assert_eq!(get(format!("{address}-2")).await, StatusCode::NOT_FOUND);
    let foreign = gateway.http.post(&address).header("origin", "https://evil.example").send().await.unwrap();
    assert_eq!(foreign.status(), StatusCode::FORBIDDEN);

    assert_eq!(gateway.post("/api/key", json!({})).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(get(address).await, StatusCode::NOT_FOUND, "a replaced key stops working at once");
    assert_eq!(get(gateway.address("open").await).await, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn api_keys_are_added_and_private_headers_stay_here() {
    let gateway = Gateway::start().await;
    let seen = Arc::new(std::sync::Mutex::new(HeaderMap::new()));
    let backend = listen(|_| {
        let seen = Arc::clone(&seen);
        Router::new().route("/", any(async move |headers: HeaderMap| *seen.lock().unwrap() = headers))
    })
    .await;
    let transport = json!({ "kind": "http", "url": format!("http://{backend}/"), "headers": { "X-Api-Key": "k" } });
    gateway.add("keyed", transport).await;
    gateway.checked("keyed").await;

    let request = gateway.http.post(gateway.address("keyed").await).header("cookie", "a=b").header("mcp-method", "ping");
    request.header("x-forwarded-for", "1.2.3.4").send().await.unwrap();
    let seen = seen.lock().unwrap().clone();
    assert_eq!((&seen["x-api-key"], &seen["mcp-method"]), (&"k".parse().unwrap(), &"ping".parse().unwrap()));
    assert!(!seen.contains_key("cookie") && !seen.contains_key("x-forwarded-for"));

    let state = gateway.state().await.to_string();
    assert!(state.contains("X-Api-Key") && !state.contains(r#""k""#), "the dashboard learns names, not values");

    // Saving the form without retyping the key keeps it.
    let edit = json!({ "name": "renamed", "transport": { "kind": "http", "url": format!("http://{backend}/"), "headers": { "X-Api-Key": null } } });
    assert_eq!(gateway.put("/api/servers/keyed", edit).await.status(), StatusCode::NO_CONTENT);
    let kept = gateway.haven.server("renamed").ok().unwrap();
    assert!(format!("{:?}", kept.spec.transport).contains(r#""X-Api-Key": "k""#));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_dashboard_needs_the_password() {
    let gateway = Gateway::start().await;
    let stranger = reqwest::Client::new();
    for path in ["state", "servers/x/log"] {
        let answer = stranger.get(format!("{}/api/{path}", gateway.url)).send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
    let wrong = stranger.post(format!("{}/api/session", gateway.url)).json(&json!({ "password": "guess" })).send().await.unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    let forged =
        stranger.get(format!("{}/api/state", gateway.url)).header("cookie", "haven=99999999999.forged").send().await.unwrap();
    assert_eq!(forged.status(), StatusCode::UNAUTHORIZED);
}
