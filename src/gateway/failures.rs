use std::{
    collections::VecDeque,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use serde::Serialize;

use crate::util;

const KEPT: usize = 20;

/// The latest requests that went wrong, for the person who wonders what happened.
#[derive(Default)]
pub struct Failures(Mutex<VecDeque<Failure>>);

#[derive(Clone, Serialize)]
pub struct Failure {
    at: u64,
    /// Name of the key the client used.
    key: String,
    reason: String,
    after_ms: u64,
}

impl Failures {
    pub fn record(&self, key: &str, reason: String, elapsed: Duration) {
        let after_ms = elapsed.as_millis().try_into().unwrap_or(u64::MAX);
        let mut failures = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        failures.truncate(KEPT - 1);
        failures.push_front(Failure { at: util::now(), key: key.to_owned(), reason, after_ms });
    }

    /// Newest first.
    pub fn latest(&self) -> Vec<Failure> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).iter().cloned().collect()
    }
}
