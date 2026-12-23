//! Listens in on an answer while it passes, to know how a tool call ended. The bytes themselves are not touched.

use std::{
    io,
    sync::Arc,
    time::{Duration, Instant},
};

use bytes::Bytes;
use futures_util::{Stream, StreamExt, stream};
use serde::Deserialize;

use super::events;
use crate::{
    activity::{Outcome, Request},
    registry::Server,
    state::Haven,
};

/// An error is short. Longer messages are results, and pass unread.
const LONGEST_READ: usize = 256 * 1024;

/// Writes down how a request ended, also when nobody waited for the end.
pub struct Witness {
    pub haven: Arc<Haven>,
    pub server: Arc<Server>,
    pub request: Request,
    pub started: Instant,
    pub is_stream: bool,
    seen: Vec<u8>,
    is_too_long: bool,
    verdict: Option<(Outcome, Option<String>, Duration)>,
}

impl Witness {
    pub fn new(haven: &Arc<Haven>, server: &Arc<Server>, request: Request, started: Instant, is_stream: bool) -> Self {
        let (haven, server) = (Arc::clone(haven), Arc::clone(server));
        Self { haven, server, request, started, is_stream, seen: Vec::new(), is_too_long: false, verdict: None }
    }

    /// Passes the answer on. `held` lives as long as that takes.
    pub fn watch(
        self,
        answer: impl Stream<Item = reqwest::Result<Bytes>> + Send + 'static,
        held: impl Send + 'static,
    ) -> impl Stream<Item = io::Result<Bytes>> + Send {
        stream::unfold((Box::pin(answer), self, held, false), async |(mut answer, mut witness, held, is_over)| {
            if is_over {
                return None;
            }
            match answer.next().await {
                Some(Ok(chunk)) => {
                    witness.see(&chunk);
                    Some((Ok(chunk), (answer, witness, held, false)))
                }
                Some(Err(error)) => {
                    let reason = format!("the server broke off its answer: {error}");
                    witness.conclude(Outcome::Failed, Some(reason));
                    Some((Err(io::Error::other(error)), (answer, witness, held, true)))
                }
                None => {
                    witness.end();
                    None
                }
            }
        })
    }

    fn see(&mut self, chunk: &[u8]) {
        if self.verdict.is_some() {
            return;
        }
        if self.seen.len() + chunk.len() > LONGEST_READ {
            self.is_too_long = true;
            self.seen.clear();
        }
        // After a part that was too long, reading goes on with the next event that begins.
        self.seen.extend_from_slice(&chunk[..chunk.len().min(LONGEST_READ)]);
        if self.is_stream {
            while let Some(end) = events::end(&self.seen) {
                let rest = self.seen.split_off(end);
                let event = std::mem::replace(&mut self.seen, rest);
                self.read(&events::data(&event));
            }
        }
    }

    fn end(&mut self) {
        if !self.is_stream && !self.is_too_long {
            let body = std::mem::take(&mut self.seen);
            self.read(&body);
        }
        // Whatever it was, the client got all of it.
        self.conclude(Outcome::Done, None);
    }

    fn read(&mut self, message: &[u8]) {
        #[derive(Deserialize)]
        struct Message {
            error: Option<Problem>,
            result: Option<Answer>,
        }
        #[derive(Deserialize)]
        struct Problem {
            #[serde(default)]
            message: String,
        }
        #[derive(Deserialize)]
        struct Answer {
            #[serde(default, rename = "isError")]
            is_error: bool,
            #[serde(default)]
            content: Vec<Content>,
        }
        #[derive(Deserialize)]
        struct Content {
            #[serde(default)]
            text: String,
        }
        let Ok(message) = serde_json::from_slice::<Message>(message) else { return };
        match message {
            Message { error: Some(problem), .. } => self.conclude(Outcome::Failed, Some(problem.message)),
            Message { result: Some(answer), .. } if answer.is_error => {
                let text = answer.content.into_iter().map(|content| content.text).find(|text| !text.is_empty());
                self.conclude(Outcome::Failed, text.or_else(|| Some("the tool reported an error".into())));
            }
            Message { result: Some(_), .. } => self.conclude(Outcome::Done, None),
            _ => {}
        }
    }

    fn conclude(&mut self, outcome: Outcome, reason: Option<String>) {
        if self.verdict.is_none() {
            self.verdict = Some((outcome, reason, self.started.elapsed()));
        }
    }
}

impl Drop for Witness {
    fn drop(&mut self) {
        let left = || (Outcome::Left, None, self.started.elapsed());
        let (outcome, reason, elapsed) = self.verdict.take().unwrap_or_else(left);
        if outcome == Outcome::Failed {
            self.server.live.stats.failed();
        }
        self.haven.activity.record(self.request.clone(), elapsed, outcome, reason);
    }
}
