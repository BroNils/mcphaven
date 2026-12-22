use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use arc_swap::ArcSwapOption;
use tokio::sync::Mutex;

use super::{ServerSpec, Transport};
use crate::{gateway::Stats, oauth::Credentials, probe::Probe};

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
    pub probe: ArcSwapOption<Probe>,
    needs_login: AtomicBool,
}

impl Live {
    pub fn needs_login(&self) -> bool {
        self.needs_login.load(Ordering::Relaxed)
    }

    pub fn set_needs_login(&self, value: bool) {
        self.needs_login.store(value, Ordering::Relaxed);
    }
}

impl Server {
    /// The state an edited server starts with. Pointing it somewhere else must not send the old login there.
    pub(super) fn live_for(&self, spec: &ServerSpec) -> Arc<Live> {
        let same_target = match (&self.spec.transport, &spec.transport) {
            (Transport::Http { url: old, .. }, Transport::Http { url: new, .. }) => old == new,
            (old, new) => old == new,
        };
        if same_target { Arc::clone(&self.live) } else { Arc::default() }
    }
}
