mod support;

use std::time::Duration;

use axum::http::StatusCode;
use futures_util::future;
use rmcp::{ServiceExt, model::CallToolRequestParams, transport::StreamableHttpClientTransport};
use serde_json::{Value, json};
use support::Gateway;
use tokio::time;

fn program() -> Value {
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
    assert_eq!(client.list_all_tools().await.unwrap().len(), 5);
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
    assert_eq!(events(&call(&gateway, json!(1), "quit", json!({})).await), Vec::<Value>::new());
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
    gateway.add("local", json!({ "kind": "local", "command": "no-such-program" })).await;
    let server = gateway.checked("local").await;
    assert_eq!(server["probe"]["outcome"], "failed");
    let log: Vec<String> =
        gateway.http.get(format!("{}/api/servers/local/log", gateway.url)).send().await.unwrap().json().await.unwrap();
    assert!(log.concat().contains("no program named “no-such-program”"), "{log:?}");
}
