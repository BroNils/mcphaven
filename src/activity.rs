//! What clients did, for the question “why did this not work?”. Arguments and results are not kept: they are the clients'
//! business, and can be secret.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::{state::Haven, util};

const FILE: &str = "activity.bin";
const KEPT: usize = 2000;
const LONGEST_REASON: usize = 500;
/// Clients can send anything as the name of a tool.
const LONGEST_NAME: usize = 200;

#[derive(Default)]
pub struct Activity {
    /// Newest first.
    entries: Mutex<VecDeque<Entry>>,
    is_unsaved: AtomicBool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub at: u64,
    /// Name of the key the client used.
    pub key: String,
    pub server: String,
    /// The tool, or the method for anything else.
    pub what: String,
    pub after_ms: u64,
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reason: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Done,
    Failed,
    /// The client did not wait for the answer.
    Left,
}

/// Everything about a request that is known before it is answered.
#[derive(Clone)]
pub struct Request {
    pub key: String,
    pub server: String,
    pub what: String,
}

impl Activity {
    pub fn load(haven_vault: &crate::registry::Vault) -> Self {
        let entries = haven_vault.load(FILE).unwrap_or_else(|error| {
            tracing::warn!("cannot read the activity: {error:#}");
            None
        });
        Self { entries: Mutex::new(entries.unwrap_or_default()), is_unsaved: AtomicBool::new(false) }
    }

    fn entries(&self) -> MutexGuard<'_, VecDeque<Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn record(&self, request: Request, elapsed: Duration, outcome: Outcome, reason: Option<String>) {
        let Request { key, server, what } = request;
        let after_ms = elapsed.as_millis().try_into().unwrap_or(u64::MAX);
        let what = what.chars().take(LONGEST_NAME).collect();
        let reason = reason.map(|reason| reason.chars().take(LONGEST_REASON).collect());
        let mut entries = self.entries();
        entries.truncate(KEPT - 1);
        entries.push_front(Entry { at: util::now(), key, server, what, after_ms, outcome, reason });
        self.is_unsaved.store(true, Ordering::Relaxed);
    }

    pub fn latest(&self, count: usize, wanted: impl Fn(&Entry) -> bool) -> Vec<Entry> {
        self.entries().iter().filter(|entry| wanted(entry)).take(count).cloned().collect()
    }

    pub fn forget(&self) {
        self.entries().clear();
        self.is_unsaved.store(true, Ordering::Relaxed);
    }
}

/// Saves what is new. Called now and then and at the end, because a busy gateway should not write for every request.
pub async fn save(haven: &Arc<Haven>) {
    if !haven.activity.is_unsaved.swap(false, Ordering::Relaxed) {
        return;
    }
    let haven = Arc::clone(haven);
    let saved = tokio::task::spawn_blocking(move || {
        let entries = haven.activity.entries().clone();
        haven.vault.save(FILE, &entries)
    });
    if let Ok(Err(error)) = saved.await {
        tracing::warn!("cannot save the activity: {error:#}");
    }
}
