use std::{collections::VecDeque, path::Path, time::Duration};

use anyhow::ensure;
use base64::{Engine, engine::general_purpose::STANDARD};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    sync::{broadcast, mpsc, watch},
    time::{self, Instant},
};
use url::Url;

use super::chromium::Chromium;

/// Nobody has to remember to close it.
const LONGEST: Duration = Duration::from_mins(30);
const LONGEST_UNSEEN: Duration = Duration::from_secs(60);
/// Between two pictures. Smooth enough for a form, and little work for a small server.
const PAUSE: Duration = Duration::from_millis(80);

/// What a person does with the browser.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Input {
    Mouse {
        action: MouseAction,
        x: f64,
        y: f64,
        #[serde(default)]
        clicks: u8,
    },
    Wheel {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    },
    Key {
        down: bool,
        key: String,
        code: String,
        number: u32,
        #[serde(default)]
        modifiers: u8,
    },
    /// Typed or pasted.
    Text {
        text: String,
    },
    Size {
        width: u32,
        height: u32,
    },
    Back,
    Reload,
    /// What `localhost` said to the request with this ID.
    Answer {
        id: String,
        status: u16,
        headers: Vec<(String, String)>,
        body: String,
    },
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum MouseAction {
    Down,
    Up,
    Move,
}

#[derive(Clone, Default, PartialEq, Serialize)]
struct State {
    url: String,
    title: String,
}

/// A browser in use. Dropping it ends Chromium.
pub struct Session {
    inputs: mpsc::UnboundedSender<Vec<Input>>,
    pictures: watch::Receiver<Bytes>,
    state: watch::Receiver<State>,
    requests: broadcast::Sender<Bytes>,
    /// Counts the views, so that a forgotten browser is noticed.
    seen: watch::Sender<()>,
}

/// One person's look at the browser.
pub struct View {
    pictures: watch::Receiver<Bytes>,
    state: watch::Receiver<State>,
    requests: broadcast::Receiver<Bytes>,
    _seen: watch::Receiver<()>,
}

impl View {
    pub async fn next(&mut self) -> Option<(u8, Bytes)> {
        tokio::select! {
            changed = self.pictures.changed() => { changed.ok()?; Some((b'p', self.pictures.borrow_and_update().clone())) }
            changed = self.state.changed() => {
                changed.ok()?;
                Some((b's', serde_json::to_vec(&*self.state.borrow_and_update()).ok()?.into()))
            }
            request = self.requests.recv() => Some((b'r', request.ok()?)),
        }
    }
}

impl Session {
    pub async fn start(program: &Path, page: &Url, size: (u32, u32)) -> anyhow::Result<Self> {
        let mut chromium = Chromium::start(program)?;
        let (inputs, received) = mpsc::unbounded_channel();
        let (pictures, seen_pictures) = watch::channel(Bytes::new());
        let (state, seen_state) = watch::channel(State::default());
        let (requests, _) = broadcast::channel(64);
        let (seen, _) = watch::channel(());
        let mut driver = Driver {
            commands: chromium.commands.clone(),
            next_id: 0,
            pages: Vec::new(),
            size: clamp(size),
            pressed: false,
            pictures,
            state,
            requests: requests.clone(),
        };
        // New windows wait until they have been set up, so that none of their requests is missed.
        driver.send(
            None,
            "Target.setAutoAttach",
            &json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true }),
        );
        driver.send(None, "Target.setDiscoverTargets", &json!({ "discover": true }));
        driver.send(None, "Browser.setDownloadBehavior", &json!({ "behavior": "deny" }));
        driver.send(
            None,
            "Target.createTarget",
            &json!({ "url": "about:blank", "width": driver.size.0, "height": driver.size.1 }),
        );
        let begun = time::timeout(Duration::from_secs(20), async {
            while driver.pages.is_empty() {
                match chromium.messages.recv().await {
                    Some(message) => driver.hear(&message),
                    None => return false,
                }
            }
            true
        });
        ensure!(begun.await.unwrap_or(false), "Chromium quit or did not open a page");
        // Only now, because the page itself may be one on `localhost`.
        driver.page("Page.navigate", &json!({ "url": page }));
        tokio::spawn(driver.run(chromium, received, seen.clone()));
        Ok(Self { inputs, pictures: seen_pictures, state: seen_state, requests, seen })
    }

    /// Returns false when the browser is gone.
    pub fn send(&self, inputs: Vec<Input>) -> bool {
        self.inputs.send(inputs).is_ok()
    }

    pub fn view(&self) -> View {
        let (mut pictures, mut state) = (self.pictures.clone(), self.state.clone());
        // What is there already is news to someone who just came.
        if !pictures.borrow().is_empty() {
            pictures.mark_changed();
        }
        state.mark_changed();
        View { pictures, state, requests: self.requests.subscribe(), _seen: self.seen.subscribe() }
    }
}

fn clamp((width, height): (u32, u32)) -> (u32, u32) {
    (width.clamp(300, 1400), height.clamp(300, 1000))
}

struct Page {
    session: String,
    target: String,
}

struct Driver {
    commands: mpsc::UnboundedSender<String>,
    next_id: u64,
    /// Open windows. The newest is the one to see: logins like to open small ones.
    pages: Vec<Page>,
    size: (u32, u32),
    pressed: bool,
    pictures: watch::Sender<Bytes>,
    state: watch::Sender<State>,
    requests: broadcast::Sender<Bytes>,
}

impl Driver {
    async fn run(mut self, mut chromium: Chromium, mut inputs: mpsc::UnboundedReceiver<Vec<Input>>, seen: watch::Sender<()>) {
        let end = Instant::now() + LONGEST;
        let mut last_seen = Instant::now();
        let mut turns = time::interval(Duration::from_secs(1));
        let mut acknowledgements = VecDeque::new();
        loop {
            let pause = async {
                match acknowledgements.front() {
                    Some((due, _, _)) => time::sleep_until(*due).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                message = chromium.messages.recv() => {
                    let Some(message) = message else { return };
                    if message["method"] == "Page.screencastFrame" {
                        // Chromium draws the next picture only after this one is acknowledged.
                        acknowledgements.push_back((Instant::now() + PAUSE, message["sessionId"].clone(), message["params"]["sessionId"].clone()));
                    }
                    self.hear(&message);
                    if self.pages.is_empty() {
                        return;
                    }
                }
                received = inputs.recv() => {
                    let Some(received) = received else { return };
                    for input in received {
                        self.act(input);
                    }
                }
                () = pause => {
                    if let Some((_, session, number)) = acknowledgements.pop_front() {
                        self.send(session.as_str(), "Page.screencastFrameAck", &json!({ "sessionId": number }));
                    }
                }
                _ = turns.tick() => {
                    // Titles come late, and pages change them without loading anything.
                    self.look();
                    if seen.receiver_count() > 0 {
                        last_seen = Instant::now();
                    }
                    if Instant::now() > end || last_seen.elapsed() > LONGEST_UNSEEN {
                        return;
                    }
                }
            }
        }
    }

    fn send<'a>(&mut self, session: impl Into<Option<&'a str>>, method: &str, params: &Value) {
        self.next_id += 1;
        let mut command = json!({ "id": self.next_id, "method": method, "params": params });
        if let Some(session) = session.into() {
            command["sessionId"] = session.into();
        }
        // Fails only when Chromium is gone, which ends the session anyway.
        let _ = self.commands.send(command.to_string());
    }

    /// Sends a command to the window that is being shown.
    fn page(&mut self, method: &str, params: &Value) {
        if let Some(session) = self.pages.last().map(|page| page.session.clone()) {
            self.send(session.as_str(), method, params);
        }
    }

    fn hear(&mut self, message: &Value) {
        let params = &message["params"];
        let session = message["sessionId"].as_str();
        let is_shown = session.is_some() && session == self.pages.last().map(|page| page.session.as_str());
        match message["method"].as_str().unwrap_or_default() {
            "Target.attachedToTarget" => {
                let Some(new) = params["sessionId"].as_str() else { return };
                if params["targetInfo"]["type"] == "page" {
                    let target = params["targetInfo"]["targetId"].as_str().unwrap_or_default().to_owned();
                    self.page("Page.stopScreencast", &json!({}));
                    self.pages.push(Page { session: new.to_owned(), target });
                    self.set_up();
                }
                self.send(new, "Runtime.runIfWaitingForDebugger", &json!({}));
            }
            "Target.detachedFromTarget" => {
                let was_shown = params["sessionId"].as_str() == self.pages.last().map(|page| page.session.as_str());
                self.pages.retain(|page| params["sessionId"] != page.session.as_str());
                if was_shown {
                    self.show();
                }
            }
            "Target.targetInfoChanged" => self.describe(&params["targetInfo"]),
            "Page.domContentEventFired" | "Page.loadEventFired" if is_shown => self.look(),
            "Page.screencastFrame" if is_shown => {
                if let Some(picture) = params["data"].as_str().and_then(|data| STANDARD.decode(data).ok()) {
                    self.pictures.send_replace(picture.into());
                }
            }
            "Page.javascriptDialogOpening" => self.send(session, "Page.handleJavaScriptDialog", &json!({ "accept": true })),
            "Fetch.requestPaused" => {
                let request = &params["request"];
                let relayed = json!({
                    "id": params["requestId"], "method": request["method"], "url": request["url"],
                    "headers": request["headers"], "body": request["postData"],
                });
                let relayed = Bytes::from(relayed.to_string());
                // Without anyone to answer it, the request would hang.
                if self.requests.send(relayed).is_err() {
                    self.send(
                        session,
                        "Fetch.failRequest",
                        &json!({ "requestId": params["requestId"], "errorReason": "ConnectionRefused" }),
                    );
                }
            }
            // The answer to `look`.
            _ => self.describe(&message["result"]["targetInfo"]),
        }
    }

    /// Asks for the address and the title of the page being shown.
    fn look(&mut self) {
        if let Some(target) = self.pages.last().map(|page| page.target.clone()) {
            self.send(None, "Target.getTargetInfo", &json!({ "targetId": target }));
        }
    }

    fn describe(&self, info: &Value) {
        if self.pages.last().is_none_or(|page| info["targetId"] != page.target.as_str()) {
            return;
        }
        let text = |field: &str| info[field].as_str().unwrap_or_default().to_owned();
        let state = State { url: text("url"), title: text("title") };
        self.state.send_if_modified(|old| {
            let changed = *old != state;
            *old = state;
            changed
        });
    }

    fn set_up(&mut self) {
        self.page("Page.enable", &json!({}));
        // `localhost` is the container of the local servers, not this one. The dashboard passes these requests on.
        let places =
            ["http://localhost:*/*", "http://127.0.0.1:*/*", "http://[::1]:*/*"].map(|place| json!({ "urlPattern": place }));
        self.page("Fetch.enable", &json!({ "patterns": places }));
        self.show();
    }

    fn show(&mut self) {
        let (width, height) = self.size;
        self.page("Page.bringToFront", &json!({}));
        let metrics = json!({ "width": width, "height": height, "deviceScaleFactor": 1, "mobile": false });
        self.page("Emulation.setDeviceMetricsOverride", &metrics);
        let picture = json!({ "format": "jpeg", "quality": 70, "maxWidth": width, "maxHeight": height });
        self.page("Page.startScreencast", &picture);
        self.look();
    }

    fn act(&mut self, input: Input) {
        match input {
            Input::Mouse { action, x, y, clicks } => {
                match action {
                    MouseAction::Down => self.pressed = true,
                    MouseAction::Up => self.pressed = false,
                    MouseAction::Move => {}
                }
                let held = self.pressed || action == MouseAction::Up;
                let kind = match action {
                    MouseAction::Down => "mousePressed",
                    MouseAction::Up => "mouseReleased",
                    MouseAction::Move => "mouseMoved",
                };
                let button = if held { "left" } else { "none" };
                let buttons = u8::from(self.pressed);
                let event = json!({ "type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": clicks });
                self.page("Input.dispatchMouseEvent", &event);
            }
            Input::Wheel { x, y, dx, dy } => {
                let event = json!({ "type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy });
                self.page("Input.dispatchMouseEvent", &event);
            }
            Input::Key { down, key, code, number, modifiers } => {
                let kind = if down { "rawKeyDown" } else { "keyUp" };
                let event =
                    json!({ "type": kind, "key": key, "code": code, "windowsVirtualKeyCode": number, "modifiers": modifiers });
                self.page("Input.dispatchKeyEvent", &event);
                // Forms are sent and lines are broken by the character, not by the key.
                if down && key == "Enter" {
                    self.page("Input.dispatchKeyEvent", &json!({ "type": "char", "key": key, "text": "\r" }));
                }
            }
            Input::Text { text } => self.page("Input.insertText", &json!({ "text": text })),
            Input::Size { width, height } => {
                self.size = clamp((width, height));
                self.page("Page.stopScreencast", &json!({}));
                self.show();
            }
            Input::Back => self.page("Runtime.evaluate", &json!({ "expression": "history.back()" })),
            Input::Reload => self.page("Page.reload", &json!({})),
            Input::Answer { id, status, headers, body } => {
                let headers: Vec<_> = headers.into_iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
                let answer = json!({ "requestId": id, "responseCode": status, "responseHeaders": headers, "body": body });
                // The window that asked may be another one than the one being shown.
                for session in self.pages.iter().map(|page| page.session.clone()).collect::<Vec<_>>() {
                    self.send(session.as_str(), "Fetch.fulfillRequest", &answer);
                }
            }
        }
    }
}
