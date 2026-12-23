use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, bail, ensure};
use futures_util::future;
use serde_json::{Map, Value};
use tokio::{
    sync::{Mutex as AsyncMutex, Notify, RwLock},
    time,
};
use url::Url;

use super::{Definition, Runner, login, process::Process, shortcut::Shortcut};
use crate::util;

const LINES_KEPT: usize = 200;
const LONGEST_LINE: usize = 2000;
/// The first start downloads the program's package, on whatever connection there is.
const PATIENCE: Duration = Duration::from_mins(5);

/// A local server. Every client gets a process of its own, unless the person decided that all share one.
pub struct Program {
    pub definition: Definition,
    pub log: Log,
    /// Processes of single clients, by session id.
    sessions: Mutex<HashMap<String, Arc<Process>>>,
    /// Sessions whose client gave up waiting for the first start. The same client gets them when it asks again.
    unclaimed: Mutex<Vec<Session>>,
    /// The process that all clients share.
    shared: AsyncMutex<Option<Arc<Process>>>,
    /// Set once the program has refused the handshake: then it has no sessions, and one process serves everyone.
    handshake_free: AtomicBool,
    /// What the command comes down to, once that is known.
    shortcut: Mutex<Option<Arc<Shortcut>>>,
    /// Read while a process starts, written to wait for all starts.
    starts: RwLock<()>,
    /// Ends the starts that are under way.
    interrupt: Notify,
    retired: AtomicBool,
    /// Running processes. The last one to end takes everything else of the program's user with it.
    pub alive: AsyncMutex<usize>,
    /// Where the program reports the page it wants to open. Unguessable, because other programs must not answer for it.
    pub open_token: String,
    login: Mutex<Option<Url>>,
    /// The program that used the same folder and user until now. It has to be gone before this one starts.
    predecessor: Mutex<Option<Arc<Self>>>,
}

/// What a client gets for its `initialize`. Without an id if the program refused.
#[derive(Clone)]
pub struct Session {
    pub id: Option<String>,
    params: Value,
    pub answer: Value,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Program {
    pub fn new(definition: Definition, predecessor: Option<Arc<Self>>) -> Self {
        Self {
            definition,
            log: Log::default(),
            sessions: Mutex::default(),
            unclaimed: Mutex::default(),
            shared: AsyncMutex::default(),
            handshake_free: AtomicBool::new(false),
            shortcut: Mutex::default(),
            starts: RwLock::default(),
            interrupt: Notify::new(),
            retired: AtomicBool::new(false),
            alive: AsyncMutex::default(),
            open_token: util::random_token::<24>(),
            login: Mutex::default(),
            predecessor: Mutex::new(predecessor),
        }
    }

    pub fn is_shared(&self) -> bool {
        self.definition.shared || self.handshake_free.load(Ordering::Relaxed)
    }

    /// The process of one client, if it is still there.
    pub fn session(&self, id: &str) -> Option<Arc<Process>> {
        lock(&self.sessions).get(id).filter(|process| process.is_running()).cloned()
    }

    /// Starts a process for one client and lets the two introduce themselves.
    pub async fn open_session(self: &Arc<Self>, runner: &Arc<Runner>, hello: Map<String, Value>) -> anyhow::Result<Session> {
        let params = hello.get("params").cloned().unwrap_or_default();
        let id = hello.get("id").cloned().unwrap_or_default();
        let known = {
            let mut unclaimed = lock(&self.unclaimed);
            let index = unclaimed.iter().position(|session| session.params == params);
            index.map(|index| unclaimed.swap_remove(index))
        };
        if let Some(mut session) = known.filter(|known| known.id.as_ref().is_some_and(|id| self.session(id).is_some())) {
            session.answer["id"] = id;
            return Ok(session);
        }
        let (program, runner) = (Arc::clone(self), Arc::clone(runner));
        let (claim, claimed) = tokio::sync::oneshot::channel();
        // A task of its own: the first start downloads a package, and has to go on when the client loses patience.
        tokio::spawn(async move {
            let session = program.start_session(&runner, hello, params).await;
            let session = session.inspect_err(|error| program.log.push(&format!("mcphaven: {error:#}")));
            if let Err(Ok(session)) = claim.send(session)
                && session.id.is_some()
            {
                lock(&program.unclaimed).push(session);
            }
        });
        claimed.await.context("the start was cut off")?
    }

    async fn start_session(
        self: &Arc<Self>,
        runner: &Arc<Runner>,
        hello: Map<String, Value>,
        params: Value,
    ) -> anyhow::Result<Session> {
        // Listens from here on, so that an interruption is not missed while waiting for the lock.
        let interrupted = self.interrupt.notified();
        let _start = self.starts.read().await;
        tokio::pin!(interrupted);
        let (process, answer) = loop {
            let process = tokio::select! {
                process = self.start(runner, false) => process?,
                () = &mut interrupted => bail!("stopped while starting"),
            };
            let mut call = Process::call(&process, hello.clone(), false);
            let answer = tokio::select! {
                answer = time::timeout(PATIENCE, call.answer()) => answer,
                () = &mut interrupted => {
                    process.stop().await;
                    bail!("stopped while starting");
                }
            };
            if let Ok(Some(answer)) = answer {
                break (process, answer);
            }
            process.stop().await;
            if !self.leaves_shortcut(&process) {
                return Err(self.silence(answer.is_err()));
            }
        };
        if !answer["result"].is_object() {
            self.handshake_free.store(true, Ordering::Relaxed);
            process.stop().await;
            return Ok(Session { id: None, params, answer });
        }
        let id = util::random_token::<24>();
        lock(&self.sessions).insert(id.clone(), process);
        Ok(Session { id: Some(id), params, answer })
    }

    /// The process that all clients share. Starts it if there is none, and lets everyone who asks meanwhile wait for it.
    pub async fn shared_process(self: &Arc<Self>, runner: &Arc<Runner>) -> anyhow::Result<Arc<Process>> {
        let (program, runner) = (Arc::clone(self), Arc::clone(runner));
        tokio::spawn(async move {
            let interrupted = program.interrupt.notified();
            let _start = program.starts.read().await;
            let mut slot = program.shared.lock().await;
            if let Some(process) = slot.as_ref().filter(|process| process.is_running()) {
                return Ok(Arc::clone(process));
            }
            tokio::pin!(interrupted);
            let start = async {
                loop {
                    let process = tokio::select! {
                        process = program.start(&runner, true) => process?,
                        () = &mut interrupted => bail!("stopped while starting"),
                    };
                    let greeting = tokio::select! {
                        greeting = time::timeout(PATIENCE, process.greet()) => greeting,
                        () = &mut interrupted => {
                            process.stop().await;
                            bail!("stopped while starting");
                        }
                    };
                    if matches!(greeting, Ok(true)) {
                        return Ok(process);
                    }
                    process.stop().await;
                    if !program.leaves_shortcut(&process) {
                        return Err(program.silence(greeting.is_err()));
                    }
                }
            };
            let process = start.await.inspect_err(|error| program.log.push(&format!("mcphaven: {error:#}")))?;
            *slot = Some(Arc::clone(&process));
            Ok(process)
        })
        .await?
    }

    async fn start(self: &Arc<Self>, runner: &Arc<Runner>, shared: bool) -> anyhow::Result<Arc<Process>> {
        ensure!(!self.retired.load(Ordering::SeqCst), "this server was changed or removed");
        let predecessor = lock(&self.predecessor).clone();
        if let Some(predecessor) = predecessor {
            predecessor.retire().await;
            // Forgotten only now: if this start is interrupted, the next one has to wait as well.
            lock(&self.predecessor).take();
        }
        // Held until the process counts, so that two starts do not take the same last place.
        let _turn = runner.make_room().await?;
        let home = runner.homes.open(&self.definition.home)?;
        let open = format!("http://127.0.0.1:{}/open/{}", runner.config.listen.port(), self.open_token);
        Process::spawn(self, &home, &open, shared, Arc::clone(&runner.running)).await.map(Arc::new)
    }

    pub fn shortcut(&self) -> Option<Arc<Shortcut>> {
        lock(&self.shortcut).clone()
    }

    pub fn remember(&self, shortcut: Shortcut) {
        *lock(&self.shortcut) = Some(Arc::new(shortcut));
    }

    pub fn forget_shortcut(&self) {
        lock(&self.shortcut).take();
    }

    /// Goes back to the full command. Returns whether that is worth a try after this process has failed.
    fn leaves_shortcut(&self, failed: &Process) -> bool {
        self.forget_shortcut();
        failed.takes_shortcut
    }

    fn silence(&self, too_long: bool) -> anyhow::Error {
        let command = &self.definition.command;
        if too_long {
            return anyhow::anyhow!("“{command}” said nothing for {} minutes", PATIENCE.as_secs() / 60);
        }
        let last = self.log.lines().pop().map(|line| format!(" Its last words: {line}")).unwrap_or_default();
        anyhow::anyhow!("“{command}” did not start.{last}")
    }

    /// The page on which the program wants the person to log in.
    pub fn login(&self) -> Option<Url> {
        lock(&self.login).clone()
    }

    pub fn set_login(&self, page: Option<Url>) {
        *lock(&self.login) = page;
    }

    /// A line the program wrote to stderr.
    pub fn wrote(&self, line: &str) {
        self.log.push(line);
        if let Some(page) = login::page_in(line) {
            self.set_login(Some(page));
        }
    }

    /// Ends one client's process.
    pub async fn close_session(&self, id: &str) -> bool {
        let Some(process) = self.session(id) else { return false };
        process.stop().await;
        lock(&self.sessions).remove(id);
        true
    }

    /// Stops all processes. The next request starts one again.
    pub async fn stop(&self) {
        self.interrupt.notify_waiters();
        self.set_login(None);
        let _no_starts = self.starts.write().await;
        let mut slot = self.shared.lock().await;
        let processes: Vec<_> = lock(&self.sessions).values().chain(slot.as_ref()).cloned().collect();
        future::join_all(processes.iter().map(|process| process.stop())).await;
        slot.take();
        lock(&self.sessions).clear();
    }

    /// Stops the program for good, also for requests that still hold on to it.
    pub async fn retire(&self) {
        self.retired.store(true, Ordering::SeqCst);
        self.stop().await;
    }

    /// Whether it has been retired and nothing of it is running.
    pub fn has_left(&self) -> bool {
        // Whoever stops it holds the lock until everything has ended.
        let is_quiet = self.starts.try_write().is_ok() && self.shared.try_lock().is_ok_and(|slot| slot.is_none());
        self.retired.load(Ordering::SeqCst) && is_quiet && lock(&self.sessions).is_empty()
    }

    /// Idle processes with the time since they were last used.
    pub fn idle(&self) -> Vec<(String, Duration)> {
        lock(&self.sessions).iter().map(|(id, process)| (id.clone(), process.idle_for())).collect()
    }

    /// Stops processes nobody has used for a while, and forgets those that ended by themselves.
    pub async fn stop_idle(&self, limit: Duration) -> usize {
        lock(&self.sessions).retain(|_, process| process.is_running());
        let idle: Vec<_> = self.idle().into_iter().filter(|(_, idle)| *idle >= limit).collect();
        let mut stopped = 0;
        for (id, _) in idle {
            stopped += usize::from(self.close_session(&id).await);
        }
        // A locked slot means that the process is just being started.
        if let Ok(mut slot) = self.shared.try_lock()
            && let Some(process) = slot.as_ref().filter(|process| process.idle_for() >= limit)
        {
            process.stop().await;
            slot.take();
            stopped += 1;
        }
        stopped
    }
}

/// The latest lines a program wrote to stderr.
#[derive(Default)]
pub struct Log(Mutex<VecDeque<String>>);

impl Log {
    pub fn push(&self, line: &str) {
        let mut lines = lock(&self.0);
        if lines.len() == LINES_KEPT {
            lines.pop_front();
        }
        lines.push_back(line.chars().take(LONGEST_LINE).collect());
    }

    pub fn lines(&self) -> Vec<String> {
        lock(&self.0).iter().cloned().collect()
    }
}
