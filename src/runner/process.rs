use std::{
    collections::HashMap,
    env, io,
    process::Stdio,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, bail};
use rustix::process::{Pid, Signal, kill_process_group};
use serde_json::{Map, Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{mpsc, watch},
    time,
};

use super::{Definition, program::Log};
use crate::util;

const PROTOCOL: &str = "2025-11-25";
/// The first start downloads the program's package.
const PATIENCE: Duration = Duration::from_secs(85);
const TIME_TO_QUIT: Duration = Duration::from_secs(3);

/// A running program. Requests of all clients go to it under ids of our own, so equal ids cannot collide.
pub struct Process {
    /// What it answered to `initialize`. `None` for programs that speak only the newer, handshake-free protocol.
    pub greeting: Option<Value>,
    link: Arc<Link>,
    quit: watch::Sender<bool>,
    ended: watch::Receiver<bool>,
}

struct Link {
    input: mpsc::UnboundedSender<String>,
    waiting: Mutex<HashMap<u64, Waiting>>,
    next_id: AtomicU64,
    last_used: AtomicU64,
}

/// A request that has no answer yet, and what the client called it.
struct Waiting {
    id: Value,
    progress_token: Option<Value>,
    answers: mpsc::UnboundedSender<Value>,
}

impl Process {
    pub async fn start(definition: &Definition, log: Arc<Log>) -> anyhow::Result<Self> {
        let mut child = command(definition).spawn().map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => anyhow::anyhow!("the runner has no program named “{}”", definition.command),
            _ => anyhow::anyhow!("cannot start “{}”: {error}", definition.command),
        })?;
        let stdin = child.stdin.take().context("no stdin")?;
        let stdout = child.stdout.take().context("no stdout")?;
        let mut stderr = BufReader::new(child.stderr.take().context("no stderr")?).lines();
        tokio::spawn({
            let log = Arc::clone(&log);
            async move {
                while let Ok(Some(line)) = stderr.next_line().await {
                    log.push(&line);
                }
            }
        });

        let (input, lines) = mpsc::unbounded_channel();
        let link = Arc::new(Link {
            input,
            waiting: Mutex::default(),
            next_id: AtomicU64::new(1),
            last_used: AtomicU64::new(util::now()),
        });
        let (quit, quit_requested) = watch::channel(false);
        let (has_ended, ended) = watch::channel(false);
        tokio::spawn(write(stdin, lines));
        tokio::spawn(read(stdout, Arc::clone(&link)));
        tokio::spawn(supervise(child, quit_requested, has_ended, Arc::clone(&link)));

        let mut process = Self { greeting: None, link, quit, ended };
        match time::timeout(PATIENCE, process.greet()).await {
            Ok(Ok(greeting)) => process.greeting = greeting,
            Ok(Err(error)) => {
                process.stop().await;
                let last = log.lines().pop().map(|line| format!(" Its last words: {line}")).unwrap_or_default();
                return Err(error.context(format!("“{}” did not start.{last}", definition.command)));
            }
            Err(_) => {
                process.stop().await;
                bail!("“{}” said nothing for {} seconds", definition.command, PATIENCE.as_secs());
            }
        }
        Ok(process)
    }

    async fn greet(&self) -> anyhow::Result<Option<Value>> {
        let client = json!({ "name": "mcphaven", "version": env!("CARGO_PKG_VERSION") });
        // No capabilities: requests from the program could not be answered, because they do not say which client
        // they are meant for.
        let params = json!({ "protocolVersion": PROTOCOL, "capabilities": {}, "clientInfo": client });
        let Value::Object(hello) = json!({ "method": "initialize", "params": params }) else { unreachable!() };
        let mut answer = Self::call_link(&self.link, hello).answer().await.context("it quit right away")?;
        if answer["result"].is_object() {
            self.notify(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
            return Ok(Some(answer["result"].take()));
        }
        Ok(None)
    }

    pub fn call(process: &Arc<Self>, message: Map<String, Value>) -> Call {
        Self::call_link(&process.link, message)
    }

    fn call_link(link: &Arc<Link>, mut message: Map<String, Value>) -> Call {
        let number = link.next_id.fetch_add(1, Ordering::Relaxed);
        link.last_used.store(util::now(), Ordering::Relaxed);
        let id = message.insert("id".into(), number.into()).unwrap_or(Value::Null);
        message.insert("jsonrpc".into(), "2.0".into());
        // Progress reports name the token instead of the request, so it has to be unique as well.
        let token = message.get_mut("params").and_then(|params| params.get_mut("_meta")?.get_mut("progressToken"));
        let progress_token = token.map(|token| std::mem::replace(token, number.into()));
        let (sender, answers) = mpsc::unbounded_channel();
        link.waiting().insert(number, Waiting { id, progress_token, answers: sender });
        link.send(&Value::Object(message));
        Call { link: Arc::clone(link), number, answers }
    }

    pub fn notify(&self, message: &Value) {
        self.link.send(message);
    }

    pub fn is_running(&self) -> bool {
        !*self.ended.borrow()
    }

    /// How long nobody has needed this process.
    pub fn idle_for(&self) -> Duration {
        if !self.link.waiting().is_empty() {
            return Duration::ZERO;
        }
        Duration::from_secs(util::now().saturating_sub(self.link.last_used.load(Ordering::Relaxed)))
    }

    /// Ends the program and everything it started.
    pub async fn stop(&self) {
        self.quit.send_replace(true);
        // An error means the supervisor is gone, which it is only after the program ended.
        let _ = self.ended.clone().wait_for(|ended| *ended).await;
    }
}

impl Link {
    fn waiting(&self) -> MutexGuard<'_, HashMap<u64, Waiting>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, message: &Value) {
        // Fails only when the program has ended, and then every waiting request is told so.
        let _ = self.input.send(format!("{message}\n"));
    }

    /// Hands a message from the program to the client it belongs to.
    fn deliver(&self, mut message: Value) {
        self.last_used.store(util::now(), Ordering::Relaxed);
        if message.get("method").is_some() {
            if let Some(id) = message.get("id") {
                self.send(&refusal(id, &message));
            } else if let Some(number) = message.pointer("/params/progressToken").and_then(Value::as_u64)
                && let Some(waiting) = self.waiting().get(&number)
            {
                message["params"]["progressToken"] = waiting.progress_token.clone().unwrap_or_default();
                let _ = waiting.answers.send(message);
            }
            return;
        }
        let number = message.get("id").and_then(Value::as_u64);
        if let Some(waiting) = number.and_then(|number| self.waiting().remove(&number)) {
            message["id"] = waiting.id;
            let _ = waiting.answers.send(message);
        }
    }
}

fn refusal(id: &Value, message: &Value) -> Value {
    if message["method"] == "ping" {
        return json!({ "jsonrpc": "2.0", "id": id, "result": {} });
    }
    let error = json!({ "code": -32601, "message": "mcphaven does not pass requests on to clients" });
    json!({ "jsonrpc": "2.0", "id": id, "error": error })
}

/// A request on its way. Dropping it before the answer arrived tells the program to stop working on it.
pub struct Call {
    link: Arc<Link>,
    number: u64,
    answers: mpsc::UnboundedReceiver<Value>,
}

impl Call {
    /// The next progress report or the answer. `None` when the program has ended.
    pub async fn next(&mut self) -> Option<Value> {
        self.answers.recv().await
    }

    pub async fn answer(&mut self) -> Option<Value> {
        loop {
            let message = self.next().await?;
            if message.get("method").is_none() {
                return Some(message);
            }
        }
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        if self.link.waiting().remove(&self.number).is_some() {
            let params = json!({ "requestId": self.number, "reason": "the client went away" });
            self.link.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": params }));
        }
    }
}

fn command(definition: &Definition) -> Command {
    let mut command = Command::new(&definition.command);
    // The program must not see the runner's own environment, which contains its token.
    let passed_on = env::vars_os().filter(|(name, _)| {
        let name = name.to_string_lossy();
        ["PATH", "HOME", "LANG", "TMPDIR"].contains(&&*name) || name.starts_with("npm_config_") || name.starts_with("UV_")
    });
    command
        .args(&definition.args)
        .env_clear()
        .envs(passed_on)
        .envs(&definition.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // npx and uvx start the real server as a child. A group of their own lets us end all of them.
        .process_group(0)
        .kill_on_drop(true);
    if let Some(home) = env::var_os("HOME") {
        command.current_dir(home);
    }
    command
}

async fn write(mut stdin: ChildStdin, mut lines: mpsc::UnboundedReceiver<String>) {
    while let Some(line) = lines.recv().await {
        if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
            return;
        }
    }
}

async fn read(stdout: ChildStdout, link: Arc<Link>) {
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        // Some programs print banners to stdout before they start speaking MCP.
        if let Ok(message @ Value::Object(_)) = serde_json::from_str(&line) {
            link.deliver(message);
        }
    }
}

/// Waits for the program to end, or ends it on request.
async fn supervise(mut child: Child, mut quit: watch::Receiver<bool>, ended: watch::Sender<bool>, link: Arc<Link>) {
    let group = child.id().and_then(|id| Pid::from_raw(id.try_into().ok()?));
    let signal = |signal| group.map(|group| kill_process_group(group, signal));
    tokio::select! {
        _ = child.wait() => {}
        () = async { drop(quit.wait_for(|quit| *quit).await) } => {
            signal(Signal::TERM);
            let _ = time::timeout(TIME_TO_QUIT, child.wait()).await;
        }
    }
    // Whatever is left of the group ignored the polite request, or was left behind by its parent.
    signal(Signal::KILL);
    let _ = child.wait().await;
    ended.send_replace(true);
    link.waiting().clear();
}
