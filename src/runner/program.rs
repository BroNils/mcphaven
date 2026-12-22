use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{bail, ensure};
use tokio::sync::{Mutex as AsyncMutex, Notify};
use url::Url;

use super::{Definition, Runner, login, process::Process};
use crate::util;

const LINES_KEPT: usize = 200;
const LONGEST_LINE: usize = 2000;

/// A local server that is started when somebody needs it.
pub struct Program {
    pub definition: Definition,
    pub log: Log,
    process: AsyncMutex<Option<Arc<Process>>>,
    /// Ends a start that is under way, which holds the lock above for as long as it takes.
    interrupt: Notify,
    retired: AtomicBool,
    /// Where the program reports the page it wants to open. Unguessable, because other programs must not answer for it.
    pub open_token: String,
    login: Mutex<Option<Url>>,
    /// The program that used the same folder and user until now. It has to be gone before this one starts.
    predecessor: Mutex<Option<Arc<Self>>>,
}

impl Program {
    pub fn new(definition: Definition, predecessor: Option<Arc<Self>>) -> Self {
        Self {
            definition,
            log: Log::default(),
            process: AsyncMutex::default(),
            interrupt: Notify::new(),
            retired: AtomicBool::new(false),
            open_token: util::random_token::<24>(),
            login: Mutex::default(),
            predecessor: Mutex::new(predecessor),
        }
    }

    /// The running process. Starts one if there is none, and lets everyone who asks meanwhile wait for the same one.
    pub async fn process(self: &Arc<Self>, runner: &Arc<Runner>) -> anyhow::Result<Arc<Process>> {
        let (program, runner) = (Arc::clone(self), Arc::clone(runner));
        // A task of its own: the first start downloads a package, and has to go on when the client loses patience.
        tokio::spawn(async move {
            // Listens from here on, so that an interruption is not missed while waiting for the lock.
            let interrupted = program.interrupt.notified();
            let mut slot = program.process.lock().await;
            if let Some(process) = slot.as_ref().filter(|process| process.is_running()) {
                return Ok(Arc::clone(process));
            }
            ensure!(!program.retired.load(Ordering::SeqCst), "this server was changed or removed");
            program.set_login(None);
            tokio::pin!(interrupted);
            let start = async {
                let predecessor = program.predecessor.lock().unwrap_or_else(PoisonError::into_inner).clone();
                if let Some(predecessor) = predecessor {
                    tokio::select! {
                        () = predecessor.retire() => {}
                        () = &mut interrupted => bail!("stopped while starting"),
                    }
                    // Forgotten only now: if this start is interrupted, the next one has to wait as well.
                    program.predecessor.lock().unwrap_or_else(PoisonError::into_inner).take();
                }
                let home = runner.homes.open(&program.definition.home)?;
                let port = runner.config.listen.port();
                let open = format!("http://127.0.0.1:{port}/open/{}", program.open_token);
                Process::start(&program.definition, &home, &open, &program, interrupted).await
            };
            let started = start.await;
            let process = Arc::new(started.inspect_err(|error| program.log.push(&format!("mcphaven: {error:#}")))?);
            *slot = Some(Arc::clone(&process));
            Ok(process)
        })
        .await?
    }

    /// The page on which the program wants the person to log in.
    pub fn login(&self) -> Option<Url> {
        self.login.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn set_login(&self, page: Option<Url>) {
        *self.login.lock().unwrap_or_else(PoisonError::into_inner) = page;
    }

    /// A line the program wrote to stderr.
    pub fn wrote(&self, line: &str) {
        self.log.push(line);
        if let Some(page) = login::page_in(line) {
            self.set_login(Some(page));
        }
    }

    /// Stops the program. The next request starts it again.
    pub async fn stop(&self) {
        self.interrupt.notify_waiters();
        self.set_login(None);
        let mut slot = self.process.lock().await;
        if let Some(process) = slot.as_ref() {
            process.stop().await;
        }
        slot.take();
    }

    /// Stops the program for good, also for requests that still hold on to it.
    pub async fn retire(&self) {
        self.retired.store(true, Ordering::SeqCst);
        self.stop().await;
    }

    /// Whether it has been retired and nothing of it is running.
    pub fn has_left(&self) -> bool {
        self.retired.load(Ordering::SeqCst) && self.process.try_lock().is_ok_and(|slot| slot.is_none())
    }

    pub async fn stop_if_idle(&self, limit: Duration) -> bool {
        // A locked slot means that the program is just being started.
        let Ok(mut slot) = self.process.try_lock() else { return false };
        let Some(process) = slot.take_if(|process| process.idle_for() >= limit) else { return false };
        process.stop().await;
        true
    }
}

/// The latest lines a program wrote to stderr.
#[derive(Default)]
pub struct Log(Mutex<VecDeque<String>>);

impl Log {
    pub fn push(&self, line: &str) {
        let mut lines = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if lines.len() == LINES_KEPT {
            lines.pop_front();
        }
        lines.push_back(line.chars().take(LONGEST_LINE).collect());
    }

    pub fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect()
    }
}
