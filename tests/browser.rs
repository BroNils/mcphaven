//! These need a real Chromium: set `MCPHAVEN_CHROMIUM` to its path. Without it they do nothing.

mod support;

use std::{env, time::Duration};

use axum::{Router, extract::RawQuery, http::StatusCode, response::Html, routing::get};
use futures_util::{StreamExt, future};
use serde_json::{Value, json};
use support::{Gateway, listen};
use tokio::time;

/// What the browser has shown so far.
struct Screen {
    answer: reqwest::Response,
    buffer: Vec<u8>,
    parts: Vec<(u8, Vec<u8>)>,
}

impl Screen {
    async fn of(gateway: &Gateway) -> Self {
        let answer = gateway.http.get(format!("{}/api/browser/screen", gateway.url)).send().await.unwrap();
        Self { answer, buffer: Vec::new(), parts: Vec::new() }
    }

    /// Waits for a part of this kind that satisfies the condition. It may have come before: pictures and news have no
    /// fixed order.
    async fn wait_for(&mut self, kind: u8, wanted: impl Fn(&[u8]) -> bool) -> Vec<u8> {
        let read = async {
            loop {
                if let Some((_, part)) = self.parts.iter().find(|(other, part)| *other == kind && wanted(part)) {
                    return part.clone();
                }
                self.buffer.extend_from_slice(&self.answer.chunk().await.unwrap().expect("the browser is still there"));
                while self.buffer.len() >= 5 {
                    let length = u32::from_be_bytes(self.buffer[1..5].try_into().unwrap()) as usize;
                    if self.buffer.len() < 5 + length {
                        break;
                    }
                    let rest = self.buffer.split_off(5 + length);
                    let part = std::mem::replace(&mut self.buffer, rest);
                    self.parts.push((part[0], part[5..].to_vec()));
                }
            }
        };
        if let Ok(part) = time::timeout(Duration::from_secs(20), read).await {
            return part;
        }
        let text = |part: &[u8]| String::from_utf8_lossy(&part[..part.len().min(200)]).into_owned();
        let seen: Vec<_> = self.parts.iter().map(|(kind, part)| (char::from(*kind), text(part))).collect();
        panic!("waited in vain for a part of kind {}, and saw {seen:#?}", char::from(kind))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_logs_in_to_a_local_server_in_the_built_in_browser() {
    if env::var_os("MCPHAVEN_CHROMIUM").is_none() {
        return;
    }
    let gateway = Gateway::start().await;
    // The login opens in a window of its own, as many do, and takes what was typed back to localhost.
    let start = async |RawQuery(query): RawQuery| {
        let query = query.unwrap();
        Html(format!(
            "<title>Start</title><body style='margin:0'><button style='width:300px;height:200px' \
             onclick=\"open('/form?{query}', '_blank', 'width=400,height=400')\">Log in</button>"
        ))
    };
    let form = async |RawQuery(query): RawQuery| {
        let query = query.unwrap();
        let back = url::form_urlencoded::parse(query.as_bytes()).find(|(name, _)| name == "redirect_uri").unwrap().1.into_owned();
        Html(format!(
            "<form action='{back}'><input name='user' autofocus></form><script>setTimeout(() => document.title = 'Form', 500)</script>"
        ))
    };
    let login = listen(|_| Router::new().route("/start", get(start)).route("/form", get(form))).await;
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/stdio_server.py");
    gateway.add("local", json!({ "kind": "local", "command": "python3", "args": [script], "shared": true })).await;
    gateway.checked("local").await;
    assert_eq!(gateway.state().await["has_browser"], true);

    // Requests to `localhost` belong to the program, so the login needs a name of its own.
    let page = format!("http://login.localhost:{}/start", login.port());
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "login", "arguments": { "page": page } } });
    let call =
        async { gateway.http.post(gateway.address("local").await).json(&message).send().await.unwrap().text().await.unwrap() };
    let person = async {
        let page = loop {
            time::sleep(Duration::from_millis(50)).await;
            if let Some(page) = gateway.server("local").await["login_page"].as_str() {
                break page.to_owned();
            }
        };
        let open = gateway.post("/api/browser", json!({ "url": page, "width": 500, "height": 400 })).await;
        assert_eq!(open.status(), StatusCode::NO_CONTENT, "{}", open.text().await.unwrap());
        let mut screen = Screen::of(&gateway).await;
        let state = |title: &'static str| move |part: &[u8]| serde_json::from_slice::<Value>(part).unwrap()["title"] == title;
        screen.wait_for(b's', state("Start")).await;
        screen.wait_for(b'p', |part| part.starts_with(&[0xff, 0xd8])).await;

        let click = |action: &str| json!({ "kind": "mouse", "action": action, "x": 100, "y": 100, "clicks": 1 });
        gateway.post("/api/browser/input", json!([click("down"), click("up")])).await;
        screen.wait_for(b's', state("Form")).await;
        time::sleep(Duration::from_millis(300)).await;
        let enter = |down: bool| json!({ "kind": "key", "down": down, "key": "Enter", "code": "Enter", "number": 13 });
        gateway.post("/api/browser/input", json!([{ "kind": "text", "text": "raka @1" }, enter(true), enter(false)])).await;

        // The dashboard carries the request to localhost over to the program, and the answer back.
        let request = screen.wait_for(b'r', |part| String::from_utf8_lossy(part).contains("/callback")).await;
        let request: Value = serde_json::from_slice(&request).unwrap();
        let answer =
            gateway.post("/api/servers/local/local", json!({ "method": request["method"], "url": request["url"] })).await;
        let answer: Value = answer.json().await.unwrap();
        let headers: Vec<_> = answer["headers"].as_object().unwrap().iter().collect();
        let answer = json!({ "kind": "answer", "id": request["id"], "status": 200, "headers": headers, "body": answer["body"] });
        let taken = gateway.post("/api/browser/input", json!([answer])).await;
        assert_eq!(taken.status(), StatusCode::NO_CONTENT, "{} {answer}", taken.text().await.unwrap());
        screen.wait_for(b's', state("Done")).await;
        gateway.http.delete(format!("{}/api/browser", gateway.url)).send().await.unwrap();
        assert!(time::timeout(Duration::from_secs(5), screen.answer.bytes_stream().for_each(async |_| {})).await.is_ok());
    };
    let (stream, ()) = future::join(call, person).await;
    assert!(stream.contains("/callback?user=raka+%401"), "{stream}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_on_localhost_is_fetched_from_the_local_server() {
    if env::var_os("MCPHAVEN_CHROMIUM").is_none() {
        return;
    }
    let gateway = Gateway::start().await;
    gateway.post("/api/browser", json!({ "url": "http://localhost:1/setup", "width": 500, "height": 400 })).await;
    let mut screen = Screen::of(&gateway).await;
    screen.wait_for(b'r', |part| String::from_utf8_lossy(part).contains("/setup")).await;
}
