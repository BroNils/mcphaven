use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{anyhow, ensure};
use tokio::sync::{Mutex as AsyncMutex, Notify};

use super::{Definition, process::Process};

const LINES_KEPT: usize = 200;
const LONGEST_LINE: usize = 2000;

/// A local server that is started when somebody needs it.
pub struct Program {
    pub definition: Definition,
    pub log: Arc<Log>,
    process: AsyncMutex<Option<Arc<Process>>>,
    /// Ends a start that is under way, which holds the lock above for as long as it takes.
    interrupt: Notify,
    retired: AtomicBool,
}

impl Program {
    pub fn new(definition: Definition) -> Self {
        Self {
            definition,
            log: Arc::default(),
            process: AsyncMutex::default(),
            interrupt: Notify::new(),
            retired: AtomicBool::new(false),
        }
    }

    /// The running process. Starts one if there is none, and lets everyone who asks meanwhile wait for the same one.
    pub async fn process(self: &Arc<Self>) -> anyhow::Result<Arc<Process>> {
        let program = Arc::clone(self);
        // A task of its own: the first start downloads a package, and has to go on when the client loses patience.
        tokio::spawn(async move {
            // Listens from here on, so that an interruption is not missed while waiting for the lock.
            let interrupted = program.interrupt.notified();
            let mut slot = program.process.lock().await;
            if let Some(process) = slot.as_ref().filter(|process| process.is_running()) {
                return Ok(Arc::clone(process));
            }
            ensure!(!program.retired.load(Ordering::SeqCst), "this server was changed or removed");
            let started = tokio::select! {
                started = Process::start(&program.definition, Arc::clone(&program.log)) => started,
                () = interrupted => Err(anyhow!("stopped while starting")),
            };
            let process = Arc::new(started.inspect_err(|error| program.log.push(&format!("mcphaven: {error:#}")))?);
            *slot = Some(Arc::clone(&process));
            Ok(process)
        })
        .await?
    }

    /// Stops the program. The next request starts it again.
    pub async fn stop(&self) {
        self.interrupt.notify_waiters();
        if let Some(process) = self.process.lock().await.take() {
            process.stop().await;
        }
    }

    /// Stops the program for good, also for requests that still hold on to it.
    pub async fn retire(&self) {
        self.retired.store(true, Ordering::SeqCst);
        self.stop().await;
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
