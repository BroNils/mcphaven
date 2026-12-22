//! The list of servers: what the person configured, plus what the gateway learned about each one while running.

mod model;
mod server;
mod store;

pub use model::{OAuthClient, ServerSpec, Transport, slug};
pub use server::{Live, Server};
pub use store::Store;

use std::{collections::BTreeMap, sync::Arc};

use model::{SavedServer, Snapshot};

/// An immutable view of the configuration. Requests read it without locks; changes build a new one and swap it in.
#[derive(Clone)]
pub struct Registry {
    /// The secret path segment every MCP client has to know.
    pub key: String,
    pub servers: BTreeMap<String, Arc<Server>>,
}

impl Registry {
    fn empty() -> Self {
        Self { key: crate::util::random_token::<24>(), servers: BTreeMap::new() }
    }

    /// Adds a server, or replaces the one with the same name.
    pub fn put(&mut self, spec: ServerSpec) {
        let live = self.servers.get(&spec.name).map(|old| old.live_for(&spec)).unwrap_or_default();
        self.servers.insert(spec.name.clone(), Arc::new(Server { spec, live }));
    }

    fn snapshot(&self) -> Snapshot {
        let servers = self.servers.values().map(|server| SavedServer {
            spec: server.spec.clone(),
            credentials: server.live.credentials.load().as_deref().cloned(),
        });
        Snapshot { key: self.key.clone(), servers: servers.collect() }
    }
}

impl From<Snapshot> for Registry {
    fn from(snapshot: Snapshot) -> Self {
        let servers = snapshot.servers.into_iter().map(|saved| {
            let server = Server { spec: saved.spec, live: Arc::default() };
            server.live.credentials.store(saved.credentials.map(Arc::new));
            (server.spec.name.clone(), Arc::new(server))
        });
        Self { key: snapshot.key, servers: servers.collect() }
    }
}
