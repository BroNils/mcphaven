mod support;

use std::{os::unix::fs::PermissionsExt, time::Duration};

use axum::http::StatusCode;
use futures_util::future;
use rmcp::{ServiceExt, model::CallToolRequestParams, transport::StreamableHttpClientTransport};
use serde_json::{Value, json};
use support::Gateway;
use tokio::time;

/// A program that all clients share, which lets the tests talk to it without a session.
fn program() -> Value {
    let mut program = private_program();
    program["shared"] = json!(true);
    program
}

fn private_program() -> Value {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/stdio_server.py");
    json!({ "kind": "local", "command": "python3", "args": [script], "env": { "ANSWER": "42" } })
}

/// Calls a tool and returns the raw event stream.
async fn call(gateway: &Gateway, id: Value, tool: &str, extra: Value) -> String {
    let mut params = extra;
    params["name"] = json!(tool);
    let message = json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params });
    let answer = gateway.http.post(gateway.address("local").await).json(&message).send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    answer.text().await.unwrap()
}

fn events(stream: &str) -> Vec<Value> {
    stream.lines().filter_map(|line| line.strip_prefix("data: ")).map(|data| serde_json::from_str(data).unwrap()).collect()
}

fn text(stream: &str) -> String {
    events(stream).pop().unwrap()["result"]["content"][0]["text"].as_str().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_official_client_can_use_a_local_server() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    let server = gateway.checked("local").await;
    assert_eq!((&server["probe"]["outcome"], &server["probe"]["title"]), (&json!("ready"), &json!("stdio_server")));

    let client = ().serve(StreamableHttpClientTransport::from_uri(gateway.address("local").await)).await.unwrap();
    assert_eq!(client.list_all_tools().await.unwrap().len(), 10);
    let arguments = json!({ "text": "hi" }).as_object().cloned().unwrap();
    let answer = client.call_tool(CallToolRequestParams::new("echo").with_arguments(arguments)).await.unwrap();
    assert_eq!(answer.content[0].as_text().unwrap().text, "hi");
    client.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn clients_share_one_process_without_mixing_up_answers() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    let calls =
        (0..50).map(|number| {
            let gateway = &gateway;
            // Every client counts from 1, so equal ids are the normal case.
            async move {
                (number, text(&call(gateway, json!(1), "echo", json!({ "arguments": { "text": number.to_string() } })).await))
            }
        });
    for (number, answer) in future::join_all(calls).await {
        assert_eq!(answer, number.to_string());
    }
    let (first, second) =
        future::join(call(&gateway, json!("a"), "pid", json!({})), call(&gateway, json!(2), "pid", json!({}))).await;
    assert_eq!(text(&first), text(&second));
    assert!(text(&first).ends_with(" 1"), "the handshake happens once per process");
}

#[tokio::test(flavor = "multi_thread")]
async fn progress_reports_carry_the_clients_own_token() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    let stream = call(&gateway, json!("mine"), "slow", json!({ "_meta": { "progressToken": "tok" } })).await;
    let events = events(&stream);
    assert_eq!(events[0]["params"]["progressToken"], "tok");
    assert_eq!((&events[1]["id"], events.len()), (&json!("mine"), 2));
}

#[tokio::test(flavor = "multi_thread")]
async fn programs_see_their_variables_and_none_of_ours() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    let environment: Value = serde_json::from_str(&text(&call(&gateway, json!(1), "env", json!({})).await)).unwrap();
    assert_eq!(environment["ANSWER"], "42");
    assert!(environment.get("CARGO_MANIFEST_DIR").is_none(), "the runner's own environment is withheld");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_quits_is_started_again() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    let failed = events(&call(&gateway, json!(1), "quit", json!({})).await);
    assert_eq!((&failed[0]["id"], &failed[0]["error"]["code"]), (&json!(1), &json!(-32603)), "nobody waits in vain");
    assert_eq!(text(&call(&gateway, json!(2), "echo", json!({ "arguments": { "text": "back" } })).await), "back");
}

#[tokio::test(flavor = "multi_thread")]
async fn unused_and_removed_programs_are_stopped() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    let answer = text(&call(&gateway, json!(1), "pid", json!({})).await);
    let process = format!("/proc/{}", answer.split(' ').next().unwrap());
    assert!(std::path::Path::new(&process).exists());

    assert_eq!(gateway.put("/api/servers/local", json!({ "enabled": false })).await.status(), StatusCode::NO_CONTENT);
    for _ in 0..100 {
        if !std::path::Path::new(&process).exists() {
            return;
        }
        time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the program is still running");
}

#[tokio::test(flavor = "multi_thread")]
async fn newer_clients_are_told_to_use_the_handshake() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {} });
    let request = gateway.http.post(gateway.address("local").await).header("mcp-protocol-version", "2026-07-28");
    assert_eq!(request.json(&message).send().await.unwrap().status(), StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_does_not_exist_is_explained() {
    let gateway = Gateway::start().await;
    gateway.add("local", json!({ "kind": "local", "command": "no-such-program", "shared": true })).await;
    let server = gateway.checked("local").await;
    assert_eq!(server["probe"]["outcome"], "failed");
    let log: Vec<String> =
        gateway.http.get(format!("{}/api/servers/local/log", gateway.url)).send().await.unwrap().json().await.unwrap();
    assert!(log.concat().contains("no program named “no-such-program”"), "{log:?}");
}

async fn log(gateway: &Gateway) -> Vec<String> {
    gateway.http.get(format!("{}/api/servers/local/log", gateway.url)).send().await.unwrap().json().await.unwrap()
}

/// How many calls the program is working on. Lets it answer them.
async fn release(gateway: &Gateway) -> String {
    text(&call(gateway, json!("release"), "release", json!({})).await)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_can_cancel_its_own_request_and_no_other() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    gateway.checked("local").await;
    let cancel = async |id: Value| {
        let message = json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id } });
        let answer = gateway.http.post(gateway.address("local").await).json(&message).send().await.unwrap();
        assert_eq!(answer.status(), StatusCode::ACCEPTED);
    };
    let hold = |id: Value| call(&gateway, id, "hold", json!({}));
    let soon = || time::sleep(Duration::from_millis(200));

    let (stream, ()) = future::join(hold(json!("mine")), async {
        soon().await;
        cancel(json!("mine")).await;
    })
    .await;
    assert_eq!(events(&stream), Vec::<Value>::new());
    assert_eq!(release(&gateway).await, "0", "the program has stopped working on it");

    // Two clients that both count from 1: it is unknown whose request is meant, and none may lose its answer.
    let (first, second, ()) = future::join3(hold(json!(1)), hold(json!(1)), async {
        soon().await;
        cancel(json!(1)).await;
        assert_eq!(release(&gateway).await, "2");
    })
    .await;
    assert_eq!((text(&first).as_str(), text(&second).as_str()), ("released", "released"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_closes_its_output_is_started_again() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    let failed = events(&call(&gateway, json!(1), "close", json!({})).await);
    assert_eq!((&failed[0]["id"], &failed[0]["error"]["code"]), (&json!(1), &json!(-32603)), "nobody waits in vain");
    assert_eq!(text(&call(&gateway, json!(2), "echo", json!({ "arguments": { "text": "back" } })).await), "back");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_start_goes_on_without_the_client() {
    let gateway = Gateway::start().await;
    let mut program = program();
    program["env"]["DELAY"] = json!("1.5");
    gateway.add("local", program).await;
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let request = gateway.http.post(gateway.address("local").await).json(&ping).timeout(Duration::from_millis(500));
    assert!(request.send().await.unwrap_err().is_timeout());
    assert!(text(&call(&gateway, json!(2), "pid", json!({})).await).ends_with(" 1"));
    assert_eq!(log(&gateway).await.iter().filter(|line| *line == "starting").count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_hangs_while_starting_can_be_removed() {
    let gateway = Gateway::start().await;
    let mut program = program();
    program["env"]["DELAY"] = json!("60");
    gateway.add("local", program).await;
    time::sleep(Duration::from_millis(300)).await;
    let started = time::Instant::now();
    let answer = gateway.http.delete(format!("{}/api/servers/local", gateway.url)).send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(gateway.state().await["runner_online"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn large_arguments_and_older_clients_are_welcome() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    let large = "x".repeat(5 * 1024 * 1024);
    let echoed = text(&call(&gateway, json!(1), "echo", json!({ "arguments": { "text": large } })).await);
    assert_eq!(echoed.len(), large.len());

    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } });
    let answer = gateway.http.post(gateway.address("local").await).json(&hello).send().await.unwrap();
    assert_eq!(answer.json::<Value>().await.unwrap()["result"]["protocolVersion"], "2025-03-26");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_can_log_in_through_the_persons_browser() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    gateway.checked("local").await;
    let person = async {
        let page = loop {
            time::sleep(Duration::from_millis(50)).await;
            if let Some(page) = gateway.server("local").await["login_page"].as_str() {
                break page.parse::<url::Url>().unwrap();
            }
        };
        assert_eq!(page.host_str(), Some("login.example"));
        let back = page.query_pairs().find(|(name, _)| name == "redirect_uri").unwrap().1.into_owned();
        let elsewhere = gateway.post("/api/servers/local/local", json!({ "url": "http://192.0.2.1/" })).await;
        assert_eq!(elsewhere.status(), StatusCode::BAD_GATEWAY, "only pages of programs on localhost");
        let answer = gateway.post("/api/servers/local/local", json!({ "url": format!("{back}?code=42") })).await;
        assert_eq!(answer.json::<Value>().await.unwrap()["status"], 200);
    };
    let arguments = json!({ "arguments": { "page": "https://login.example/start" } });
    let (stream, ()) = future::join(call(&gateway, json!(1), "login", arguments), person).await;
    assert_eq!(text(&stream), "/callback?code=42");
    gateway.http.delete(format!("{}/api/servers/local/local", gateway.url)).send().await.unwrap();
    assert_eq!(gateway.server("local").await["login_page"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn every_program_has_a_folder_that_goes_with_it() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    let environment: Value = serde_json::from_str(&text(&call(&gateway, json!(1), "env", json!({})).await)).unwrap();
    let home = std::path::Path::new(environment["HOME"].as_str().unwrap()).to_owned();
    assert!(home.is_dir());

    gateway.put("/api/servers/local", json!({ "name": "other" })).await;
    gateway.checked("other").await;
    assert!(home.is_dir(), "a new name does not cost the program its files");
    gateway.http.delete(format!("{}/api/servers/other", gateway.url)).send().await.unwrap();
    assert!(!home.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_removed_while_starting_is_gone_before_its_files_are() {
    let gateway = Gateway::start().await;
    // It says hello to nobody, and does not take a polite request to quit either.
    let script = "trap '' TERM; echo $$ >&2; while :; do sleep 0.1; done";
    gateway.add("local", json!({ "kind": "local", "command": "sh", "args": ["-c", script] })).await;
    let process = loop {
        time::sleep(Duration::from_millis(50)).await;
        if let Some(number) = log(&gateway).await.first() {
            break format!("/proc/{number}");
        }
    };
    assert!(std::path::Path::new(&process).exists());
    gateway.http.delete(format!("{}/api/servers/local", gateway.url)).send().await.unwrap();
    assert!(!std::path::Path::new(&process).exists());
}

/// A client with a session of its own, like every client that follows the protocol.
struct Client<'a> {
    gateway: &'a Gateway,
    address: String,
    session: String,
}

impl<'a> Client<'a> {
    async fn hello(gateway: &'a Gateway) -> reqwest::Response {
        let params = json!({ "protocolVersion": "2025-11-25", "capabilities": { "roots": {} }, "clientInfo": { "name": "test", "version": "1" } });
        let hello = json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": params });
        gateway.http.post(gateway.address("local").await).json(&hello).send().await.unwrap()
    }

    async fn connect(gateway: &'a Gateway) -> Self {
        let answer = Self::hello(gateway).await;
        let session = answer.headers()["mcp-session-id"].to_str().unwrap().to_owned();
        assert_eq!(answer.json::<Value>().await.unwrap()["result"]["serverInfo"]["name"], "stdio_server");
        let client = Self { gateway, address: gateway.address("local").await, session };
        client.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await;
        client
    }

    async fn send(&self, message: &Value) -> reqwest::Response {
        self.gateway.http.post(&self.address).header("mcp-session-id", &self.session).json(message).send().await.unwrap()
    }

    async fn call(&self, tool: &str, extra: Value) -> reqwest::Response {
        let mut params = extra;
        params["name"] = json!(tool);
        self.send(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params })).await
    }

    async fn pid(&self) -> String {
        text(&self.call("pid", json!({})).await.text().await.unwrap())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_client_has_a_process_of_its_own() {
    let gateway = Gateway::start().await;
    gateway.add("local", private_program()).await;
    assert_eq!(gateway.checked("local").await["probe"]["outcome"], "ready");
    let (first, second) = future::join(Client::connect(&gateway), Client::connect(&gateway)).await;
    let pid = first.pid().await;
    assert_ne!(pid, second.pid().await);
    assert_eq!(pid, first.pid().await, "and keeps it");
    assert_eq!(gateway.server("local").await["processes"], 2, "the one that was looked at has ended");

    // What one holds back does not concern the other.
    let (held, released) = future::join(first.call("hold", json!({})), async {
        time::sleep(Duration::from_millis(200)).await;
        let others = text(&second.call("release", json!({})).await.text().await.unwrap());
        (others, text(&first.call("release", json!({})).await.text().await.unwrap()))
    })
    .await;
    assert_eq!(released, ("0".to_owned(), "1".to_owned()));
    assert_eq!(text(&held.text().await.unwrap()), "released");

    let bye = gateway.http.delete(&first.address).header("mcp-session-id", &first.session).send().await.unwrap();
    assert_eq!(bye.status(), StatusCode::NO_CONTENT);
    assert!(!std::path::Path::new(&format!("/proc/{}", pid.split(' ').next().unwrap())).exists());
    assert_eq!(first.call("pid", json!({})).await.status(), StatusCode::NOT_FOUND, "which tells the client to begin anew");
    assert_eq!(gateway.server("local").await["failures"], json!([]), "and is no failure");
    second.pid().await;

    let stranger = gateway.http.post(&first.address).json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    assert_eq!(stranger.send().await.unwrap().status(), StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_can_ask_its_client_and_send_it_news() {
    let gateway = Gateway::start().await;
    gateway.add("local", private_program()).await;
    let client = Client::connect(&gateway).await;
    let listen =
        gateway.http.get(&client.address).header("mcp-session-id", &client.session).header("accept", "text/event-stream");
    let mut news = listen.send().await.unwrap();
    assert_eq!(news.status(), StatusCode::OK);
    client.call("announce", json!({})).await.text().await.unwrap();
    let heard = String::from_utf8(news.chunk().await.unwrap().unwrap().to_vec()).unwrap();
    assert_eq!(events(&heard)[0]["method"], "notifications/tools/list_changed");

    let mut answer = client.call("slow", json!({ "_meta": { "progressToken": "tok" } })).await;
    let mut heard = String::new();
    while !heard.contains("roots/list") {
        heard += std::str::from_utf8(&answer.chunk().await.unwrap().unwrap()).unwrap();
    }
    let question = events(&heard).pop().unwrap();
    let roots = json!({ "roots": [{ "uri": "file:///mine" }] });
    let taken = client.send(&json!({ "jsonrpc": "2.0", "id": question["id"], "result": roots })).await;
    assert_eq!(taken.status(), StatusCode::ACCEPTED);
    assert!(text(&answer.text().await.unwrap()).contains("file:///mine"));
}

#[tokio::test(flavor = "multi_thread")]
async fn there_is_a_limit_and_it_is_explained() {
    let gateway = Gateway::start().await;
    gateway.add("local", private_program()).await;
    gateway.checked("local").await;
    let mut clients = Vec::new();
    for _ in 0..4 {
        clients.push(Client::connect(&gateway).await);
    }
    let refused = Client::hello(&gateway).await;
    assert_eq!(refused.status(), StatusCode::BAD_GATEWAY);
    assert!(refused.text().await.unwrap().contains("all 4 places"));
    assert!(gateway.server("local").await["failures"][0]["reason"].to_string().contains("MCPHAVEN_MAX_PROCESSES"));
    let first = clients.swap_remove(0);
    gateway.http.delete(&first.address).header("mcp-session-id", &first.session).send().await.unwrap();
    Client::connect(&gateway).await.pid().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_impatient_client_finds_its_process_when_it_comes_back() {
    let gateway = Gateway::start().await;
    let mut program = private_program();
    program["env"]["DELAY"] = json!("1.5");
    gateway.add("local", program).await;
    gateway.checked("local").await;
    let hello = Client::hello(&gateway);
    assert!(time::timeout(Duration::from_millis(500), hello).await.is_err());
    time::sleep(Duration::from_millis(1500)).await;
    let started = time::Instant::now();
    Client::connect(&gateway).await.pid().await;
    assert!(started.elapsed() < Duration::from_secs(1), "it is the one that was started before");
    assert_eq!(gateway.server("local").await["processes"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn npx_is_asked_once_and_again_when_its_answer_is_outdated() {
    let folder = tempfile::tempdir().unwrap();
    let path = |name: &str| folder.path().join(name);
    let install = |name: &str, script: &str| {
        std::fs::write(path(name), format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(path(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    // Runs an install script with the same shell first, as npm does.
    let npx = |server: &str| {
        let script = r#"echo >> "$FOLDER/starts"; npm_lifecycle_event=install "$npm_config_script_shell" -c true
            npm_lifecycle_event=npx ADDED='two words' "$npm_config_script_shell" -c '"$FOLDER/"#;
        install("npx", &format!("{script}{server}\" \"$ADDED\"'"));
    };
    let starts = || std::fs::read_to_string(path("starts")).unwrap().lines().count();
    let server = concat!("exec python3 '", env!("CARGO_MANIFEST_DIR"), "/tests/support/stdio_server.py'");
    install("server", server);
    npx("server");

    let gateway = Gateway::start().await;
    let command = json!({ "kind": "local", "command": path("npx"), "env": { "FOLDER": folder.path(), "ANSWER": "42" } });
    gateway.add("local", command).await;
    assert_eq!(gateway.checked("local").await["probe"]["outcome"], "ready");
    let client = Client::connect(&gateway).await;
    assert_eq!(starts(), 1, "the second start does without npx");
    let environment = text(&client.call("env", json!({})).await.text().await.unwrap());
    let environment: Value = serde_json::from_str(&environment).unwrap();
    assert_eq!((&environment["ANSWER"], &environment["ADDED"]), (&json!("42"), &json!("two words")));
    assert!(environment.get("npm_config_script_shell").is_none(), "what the server runs through npx is its own business");

    std::fs::remove_file(path("server")).unwrap();
    install("moved", server);
    npx("moved");
    Client::connect(&gateway).await.pid().await;
    assert_eq!(starts(), 2);
    assert_eq!(gateway.post("/api/servers/local/restart", json!({})).await.status(), StatusCode::NO_CONTENT);
    Client::connect(&gateway).await;
    assert_eq!(starts(), 3, "a restart is how one gets the newest version");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_quietest_process_makes_room() {
    let gateway = Gateway::open(tempfile::tempdir().unwrap(), Duration::from_secs(1)).await;
    gateway.add("local", private_program()).await;
    gateway.checked("local").await;
    let first = Client::connect(&gateway).await;
    let pid = first.pid().await;
    time::sleep(Duration::from_millis(2100)).await;
    let mut others = Vec::new();
    for _ in 0..3 {
        others.push(Client::connect(&gateway).await);
    }
    // One that has died by itself, which the runner notices only when it looks.
    let killed = std::process::Command::new("kill").args(["-KILL", pid.split(' ').next().unwrap()]).status().unwrap();
    assert!(killed.success());
    time::sleep(Duration::from_millis(2100)).await;
    for _ in 0..4 {
        let next = time::timeout(Duration::from_secs(20), Client::connect(&gateway)).await.expect("there is room");
        next.pid().await;
    }
    assert_eq!(first.call("pid", json!({})).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn more_shared_servers_than_places_take_turns() {
    let gateway = Gateway::start().await;
    for name in ["a", "b", "c", "d"] {
        gateway.add(name, program()).await;
        assert_eq!(gateway.checked(name).await["probe"]["outcome"], "ready");
    }
    time::sleep(Duration::from_millis(6100)).await;
    gateway.add("local", private_program()).await;
    assert_eq!(gateway.checked("local").await["probe"]["outcome"], "ready");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_greeting_is_the_business_of_one_client() {
    let gateway = Gateway::start().await;
    gateway.add("local", private_program()).await;
    gateway.checked("local").await;
    let (first, second) = (Client::connect(&gateway).await, Client::connect(&gateway).await);
    let hello = json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {} });
    let refused = gateway.http.post(gateway.address("local").await).json(&hello).send().await.unwrap();
    assert!(refused.headers().get("mcp-session-id").is_none());
    assert_eq!(refused.json::<Value>().await.unwrap()["error"]["message"], "which version?");
    assert_ne!(first.pid().await, second.pid().await);
    Client::connect(&gateway).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_address_goes_on_when_a_server_runs_in_another_way() {
    let gateway = Gateway::start().await;
    gateway.add("local", program()).await;
    gateway.checked("local").await;
    let echo = async || {
        let params = json!({ "name": "local__echo", "arguments": { "text": "still here" } });
        let request = gateway.http.post(format!("{}/mcp", gateway.url)).bearer_auth(gateway.key("default").await);
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params });
        text(&request.header("mcp-session-id", "a-client-that-stays").json(&message).send().await.unwrap().text().await.unwrap())
    };
    assert_eq!(echo().await, "still here");
    let mut separate = private_program();
    separate["env"] = json!({ "ANSWER": null });
    separate["shared"] = json!(false);
    gateway.put("/api/servers/local", json!({ "transport": separate })).await;
    assert_eq!(echo().await, "still here");
}
