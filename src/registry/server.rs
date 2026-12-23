use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};

use arc_swap::{ArcSwap, ArcSwapOption};
use tokio::sync::Mutex;

use super::{ServerSpec, Transport};
use crate::{definitions::Definitions, gateway::Stats, oauth::Credentials, packages::Update, probe::Probe};

pub struct Server {
    pub spec: ServerSpec,
    pub live: Arc<Live>,
}

/// Everything about a server that changes while it runs. It outlives edits to the configuration.
#[derive(Default)]
pub struct Live {
    pub credentials: ArcSwapOption<Credentials>,
    /// Held while tokens are being renewed: a refresh token may work only once.
    pub renewal: Mutex<()>,
    pub stats: Stats,
    /// How many checks in a row have failed.
    pub failed_checks: AtomicU32,
    pub probe: ArcSwapOption<Probe>,
    pub definitions: ArcSwap<Definitions>,
    /// What the package registry offers, for a local server.
    pub update: ArcSwapOption<Update>,
    needs_login: AtomicBool,
    /// When the person was last told that the login ended. Zero after a new login.
    pub login_reported: AtomicU64,
}

impl Live {
    pub fn needs_login(&self) -> bool {
        self.needs_login.load(Ordering::Relaxed)
    }

    /// Returns what it was before.
    pub fn set_needs_login(&self, value: bool) -> bool {
        self.needs_login.swap(value, Ordering::Relaxed)
    }
}

impl Server {
    /// The state an edited server starts with. Pointing it somewhere else must not send the old login there.
    pub(super) fn live_for(&self, spec: &ServerSpec) -> Arc<Live> {
        if self.has_same_target(spec) { Arc::clone(&self.live) } else { Arc::default() }
    }

    pub(super) fn has_same_target(&self, spec: &ServerSpec) -> bool {
        match (&self.spec.transport, &spec.transport) {
            (Transport::Http { url: old, .. }, Transport::Http { url: new, .. }) => old == new,
            // The same server also in another version. What it changes then is worth knowing.
            (Transport::Local { home: old, .. }, Transport::Local { home: new, .. }) => old == new,
            _ => false,
        }
    }
}
