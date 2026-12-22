use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use tokio::sync::Mutex as AsyncMutex;

use super::{Definition, process::Process};

const LINES_KEPT: usize = 200;
const LONGEST_LINE: usize = 2000;

/// A local server that is started when somebody needs it.
pub struct Program {
    pub definition: Definition,
    pub log: Arc<Log>,
    process: AsyncMutex<Option<Arc<Process>>>,
}

impl Program {
    pub fn new(definition: Definition) -> Self {
        Self { definition, log: Arc::default(), process: AsyncMutex::default() }
    }

    /// The running process. Starts one if there is none, and lets everyone who asks meanwhile wait for the same one.
    pub async fn process(&self) -> anyhow::Result<Arc<Process>> {
        let mut slot = self.process.lock().await;
        if let Some(process) = slot.as_ref().filter(|process| process.is_running()) {
            return Ok(Arc::clone(process));
        }
        let process = Arc::new(Process::start(&self.definition, Arc::clone(&self.log)).await.inspect_err(|error| {
            self.log.push(&format!("mcphaven: {error:#}"));
        })?);
        *slot = Some(Arc::clone(&process));
        Ok(process)
    }

    pub async fn stop(&self) {
        if let Some(process) = self.process.lock().await.take() {
            process.stop().await;
        }
    }

    pub async fn stop_if_idle(&self, limit: Duration) -> bool {
        let mut slot = self.process.lock().await;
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
