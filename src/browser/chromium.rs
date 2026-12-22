use std::{path::Path, process::Stdio};

use anyhow::Context;
use serde_json::Value;
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
    sync::mpsc,
};

/// Chromium talks over file descriptors 3 and 4, so nothing else in the container can take control of it, as it could
/// through a port. The shell puts our pipes there.
const START: &str = r#"exec "$@" 3<&0 4>&1 </dev/null >/dev/null 2>&1"#;

/// A running Chromium and the two ends of its `DevTools` connection.
pub struct Chromium {
    pub commands: mpsc::UnboundedSender<String>,
    pub messages: mpsc::UnboundedReceiver<Value>,
    _process: Child,
    _profile: TempDir,
}

impl Chromium {
    pub fn start(program: &Path) -> anyhow::Result<Self> {
        let profile = tempfile::tempdir().context("no place for the profile")?;
        let mut process = Command::new("sh")
            .args(["-c", START, "sh"])
            .arg(program)
            .args([
                "--headless=new",
                "--remote-debugging-pipe",
                "--no-startup-window",
                "--no-first-run",
                "--disable-dev-shm-usage",
                "--disable-gpu",
                "--disable-extensions",
                "--disable-background-networking",
                "--disable-component-update",
                "--disable-sync",
                "--mute-audio",
                // Its own sandbox needs rights that containers do not give. The container is the sandbox.
                "--no-sandbox",
            ])
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("HOME", profile.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("cannot start Chromium")?;
        let mut stdin = process.stdin.take().context("no stdin")?;
        let stdout = process.stdout.take().context("no stdout")?;

        let (commands, mut outgoing) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(command) = outgoing.recv().await {
                if stdin.write_all(command.as_bytes()).await.is_err() || stdin.write_all(b"\0").await.is_err() {
                    return;
                }
            }
        });
        let (incoming, messages) = mpsc::unbounded_channel();
        tokio::spawn(read(stdout, incoming));
        Ok(Self { commands, messages, _process: process, _profile: profile })
    }
}

async fn read(stdout: ChildStdout, messages: mpsc::UnboundedSender<Value>) {
    let mut stdout = BufReader::new(stdout);
    let mut message = Vec::new();
    while let Ok(1..) = stdout.read_until(0, &mut message).await {
        if let Ok(message) = serde_json::from_slice(message.strip_suffix(b"\0").unwrap_or(&message))
            && messages.send(message).is_err()
        {
            return;
        }
        message.clear();
    }
}
