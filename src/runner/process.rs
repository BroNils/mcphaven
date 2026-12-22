use std::{
    collections::HashMap,
    env, io,
    pin::Pin,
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
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{futures::Notified, mpsc, watch},
    task::JoinHandle,
    time,
};

use super::{Definition, home::Home, login, program::Program};
use crate::util;

const PROTOCOL: &str = "2025-11-25";
/// The first start downloads the program's package, on whatever connection there is.
const PATIENCE: Duration = Duration::from_mins(5);
const TIME_TO_QUIT: Duration = Duration::from_secs(3);
/// Tools may return files as base64. A program that never ends its line must not fill the memory.
const LONGEST_LINE: u64 = 64 * 1024 * 1024;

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
    /// `None` once the program has ended, so that a request that comes too late is not left waiting.
    waiting: Mutex<Option<HashMap<u64, Waiting>>>,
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
    /// Starts a program and greets it. When it is interrupted, it still waits for the program to be gone: whoever comes
    /// next may use the same folder and user.
    pub async fn start(
        definition: &Definition,
        home: &Home,
        open: &str,
        program: &Arc<Program>,
        interrupted: Pin<&mut Notified<'_>>,
    ) -> anyhow::Result<Self> {
        let mut child = command(definition, home, open).spawn().map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => anyhow::anyhow!("the runner has no program named “{}”", definition.command),
            _ => anyhow::anyhow!("cannot start “{}”: {error}", definition.command),
        })?;
        let stdin = child.stdin.take().context("no stdin")?;
        let stdout = child.stdout.take().context("no stdout")?;
        let stderr = child.stderr.take().context("no stderr")?;
        tokio::spawn({
            let program = Arc::clone(program);
            async move { each_line(stderr, |line| program.wrote(&String::from_utf8_lossy(line))).await }
        });

        let (input, lines) = mpsc::unbounded_channel();
        let link = Arc::new(Link {
            input,
            waiting: Mutex::new(Some(HashMap::new())),
            next_id: AtomicU64::new(1),
            last_used: AtomicU64::new(util::now()),
        });
        let (quit, quit_requested) = watch::channel(false);
        let (has_ended, ended) = watch::channel(false);
        tokio::spawn(write(stdin, lines));
        let reader = tokio::spawn(read(stdout, Arc::clone(&link)));
        let owner = (home.clone(), Arc::clone(program));
        tokio::spawn(supervise(child, reader, quit_requested, has_ended, Arc::clone(&link), owner));

        let mut process = Self { greeting: None, link, quit, ended };
        let greeting = tokio::select! {
            greeting = time::timeout(PATIENCE, process.greet()) => greeting,
            () = interrupted => {
                process.stop().await;
                bail!("stopped while starting");
            }
        };
        match greeting {
            Ok(Ok(greeting)) => process.greeting = greeting,
            Ok(Err(error)) => {
                process.stop().await;
                let last = program.log.lines().pop().map(|line| format!(" Its last words: {line}")).unwrap_or_default();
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
        if let Some(waiting) = link.waiting().as_mut() {
            waiting.insert(number, Waiting { id, progress_token, answers: sender });
            link.send(&Value::Object(message));
        }
        Call { link: Arc::clone(link), number, answers }
    }

    pub fn notify(&self, message: &Value) {
        self.link.send(message);
    }

    /// Passes on that a client gave up on a request. It knows the request by its own id, which another client may be using
    /// as well. Then nobody is cancelled, which costs the program some work and nobody an answer.
    pub fn cancel(&self, mut message: Map<String, Value>) {
        let Some(id) = message.get_mut("params").and_then(|params| params.get_mut("requestId")) else { return };
        {
            let mut waiting = self.link.waiting();
            let Some(waiting) = waiting.as_mut() else { return };
            let mut meant = waiting.iter().filter(|(_, waiting)| waiting.id == *id).map(|(number, _)| *number);
            let (Some(number), None) = (meant.next(), meant.next()) else { return };
            drop(meant);
            waiting.remove(&number);
            *id = number.into();
        }
        self.notify(&Value::Object(message));
    }

    pub fn is_running(&self) -> bool {
        !*self.ended.borrow()
    }

    /// How long nobody has needed this process.
    pub fn idle_for(&self) -> Duration {
        if self.link.waiting().as_ref().is_some_and(|waiting| !waiting.is_empty()) {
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
    fn waiting(&self) -> MutexGuard<'_, Option<HashMap<u64, Waiting>>> {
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
                && let Some(waiting) = self.waiting().as_ref().and_then(|waiting| waiting.get(&number))
            {
                message["params"]["progressToken"] = waiting.progress_token.clone().unwrap_or_default();
                let _ = waiting.answers.send(message);
            }
            return;
        }
        let number = message.get("id").and_then(Value::as_u64);
        if let Some(waiting) = number.and_then(|number| self.waiting().as_mut()?.remove(&number)) {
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
        let abandoned = self.link.waiting().as_mut().and_then(|waiting| waiting.remove(&self.number));
        if abandoned.is_some() {
            let params = json!({ "requestId": self.number, "reason": "the client went away" });
            self.link.send(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": params }));
        }
    }
}

fn command(definition: &Definition, home: &Home, open: &str) -> Command {
    let mut command = Command::new(&definition.command);
    // Not the runner's token. In the container, a user of its own keeps the program from looking it up elsewhere.
    let passed_on = env::vars_os().filter(|(name, _)| {
        let name = name.to_string_lossy();
        ["PATH", "LANG"].contains(&&*name) || name.starts_with("npm_config_") || name.starts_with("UV_")
    });
    command
        .args(&definition.args)
        .env_clear()
        .envs(passed_on)
        .env("HOME", &home.path)
        .env("TMPDIR", home.path.join("tmp"))
        .env(login::VARIABLE, open)
        // For programs that bring an `xdg-open` of their own, which looks here.
        .env("BROWSER", "xdg-open")
        .current_dir(&home.path)
        .envs(&definition.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // npx and uvx start the real server as a child. A group of their own lets us end all of them.
        .process_group(0)
        .kill_on_drop(true);
    if let Some(user) = home.user {
        command.uid(user).gid(user);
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
    each_line(stdout, |line| {
        // Some programs print banners to stdout before they start speaking MCP.
        if let Ok(message @ Value::Object(_)) = serde_json::from_slice(line) {
            link.deliver(message);
        }
    })
    .await;
}

/// Reads bytes and not text, because programs also print things that are not UTF-8.
async fn each_line(output: impl AsyncRead + Unpin, mut handle: impl FnMut(&[u8])) {
    let mut output = BufReader::new(output);
    let mut line = Vec::new();
    while let Ok(1..) = (&mut output).take(LONGEST_LINE).read_until(b'\n', &mut line).await {
        if line.len() as u64 == LONGEST_LINE {
            return;
        }
        handle(line.trim_ascii_end());
        line.clear();
    }
}

/// Waits for the program to end, or ends it: on request, or when it closes its output and can no longer answer.
async fn supervise(
    mut child: Child,
    mut reader: JoinHandle<()>,
    mut quit: watch::Receiver<bool>,
    ended: watch::Sender<bool>,
    link: Arc<Link>,
    (home, program): (Home, Arc<Program>),
) {
    let group = child.id().and_then(|id| Pid::from_raw(id.try_into().ok()?));
    let signal = |signal| group.map(|group| kill_process_group(group, signal));
    let has_ended = tokio::select! {
        _ = child.wait() => true,
        _ = &mut reader => false,
        () = async { drop(quit.wait_for(|quit| *quit).await) } => false,
    };
    if !has_ended {
        signal(Signal::TERM);
        let _ = time::timeout(TIME_TO_QUIT, child.wait()).await;
    }
    // Whatever is left of the group ignored the polite request, or was left behind by its parent.
    signal(Signal::KILL);
    let _ = child.wait().await;
    home.end_everything().await;
    // Nobody waits for the answer any more.
    program.set_login(None);
    // The last answers may still be in the pipe.
    if !reader.is_finished() {
        let _ = time::timeout(Duration::from_secs(1), reader).await;
    }
    ended.send_replace(true);
    link.waiting().take();
}
