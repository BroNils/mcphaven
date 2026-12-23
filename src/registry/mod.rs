//! The list of servers: what the person configured, plus what the gateway learned about each one while running.

mod model;
mod server;
mod store;
mod vault;

pub use model::{Key, LoginOptions, OAuthClient, ServerSpec, Transport, new_home, slug};
pub use server::{Live, Server};
pub use store::Store;
pub use vault::Vault;

use std::{collections::BTreeMap, sync::Arc};

use url::Url;
use webauthn_rs::prelude::Passkey;

use crate::util;
use model::{SavedServer, Snapshot};

/// Raised when an older gateway could not understand the file any more.
const VERSION: u32 = 1;

/// An immutable view of the configuration. Requests read it without locks; changes build a new one and swap it in.
#[derive(Clone, Default)]
pub struct Registry {
    /// By the name the person gave them.
    pub keys: BTreeMap<String, Key>,
    pub servers: BTreeMap<String, Arc<Server>>,
    /// Where to send a message when a server stops working.
    pub notify: Option<Url>,
    /// Of the owner, by the name of the device.
    pub passkeys: BTreeMap<String, Passkey>,
    /// Whether the password is no longer good enough.
    pub only_passkeys: bool,
    /// Sign-ins from before this time do not count any more.
    pub sessions_since: u64,
}

impl Registry {
    fn empty() -> Self {
        Self { keys: [("default".to_owned(), Key::new(None))].into(), servers: BTreeMap::new(), ..Self::default() }
    }

    /// The key a client presented, with its name. Looks at every key, so that the time it takes says nothing.
    pub fn key(&self, presented: &str) -> Option<(&str, &Key)> {
        self.keys.iter().fold(
            None,
            |found, (name, key)| {
                if util::same_secret(presented, &key.secret) { Some((name.as_str(), key)) } else { found }
            },
        )
    }

    /// Adds a server, or replaces the one with the same name.
    pub fn put(&mut self, spec: ServerSpec) {
        let live = self.servers.get(&spec.name).map(|old| old.live_for(&spec)).unwrap_or_default();
        self.servers.insert(spec.name.clone(), Arc::new(Server { spec, live }));
    }

    pub fn rename(&mut self, old: &str, new: &str) {
        let Some(server) = self.servers.remove(old) else { return };
        self.servers.insert(new.to_owned(), server);
        for servers in self.keys.values_mut().filter_map(|key| key.servers.as_mut()) {
            if servers.remove(old) {
                servers.insert(new.to_owned());
            }
        }
    }

    pub fn remove(&mut self, name: &str) -> Option<Arc<Server>> {
        // Otherwise a later server with the same name would be open to these keys at once.
        for servers in self.keys.values_mut().filter_map(|key| key.servers.as_mut()) {
            servers.remove(name);
        }
        self.servers.remove(name)
    }

    /// Takes over the logins of servers that are the same in both. Refresh tokens change with every use, so those in a
    /// backup are likely spent.
    pub fn keep_logins_of(&mut self, current: &Self) {
        let alone = |registry: &Self, spec: &ServerSpec| {
            registry.servers.values().filter(|other| other.has_same_target(spec)).count() == 1
        };
        let mut kept = Vec::new();
        for (name, server) in &self.servers {
            let namesake = current.servers.get(name).filter(|other| other.has_same_target(&server.spec));
            // One address can stand for several accounts. A server that was renamed is recognized only if it cannot be
            // mistaken for another one.
            let renamed = || {
                let mut others = current.servers.values().filter(|other| other.has_same_target(&server.spec));
                others.next().filter(|_| alone(self, &server.spec) && alone(current, &server.spec))
            };
            let Some(same) = namesake.or_else(renamed) else { continue };
            if same.live.credentials.load().is_some() {
                kept.push(Arc::new(Server { spec: server.spec.clone(), live: Arc::clone(&same.live) }));
            } else {
                // What the person has agreed to does not depend on a login.
                server.live.definitions.store(same.live.definitions.load_full());
            }
        }
        self.servers.extend(kept.into_iter().map(|server| (server.spec.name.clone(), server)));
    }

    /// Leaves it to the present who may sign in. Otherwise a backup would bring back passkeys and sessions that were ended
    /// since then. A new gateway takes the passkeys over, but goes on accepting the password, because they may belong to
    /// another address.
    pub fn keep_owner_of(&mut self, current: &Self) {
        self.sessions_since = current.sessions_since;
        self.only_passkeys = current.only_passkeys;
        if !current.passkeys.is_empty() {
            self.passkeys.clone_from(&current.passkeys);
        }
    }

    fn snapshot(&self) -> Snapshot {
        let servers = self.servers.values().map(|server| SavedServer {
            spec: server.spec.clone(),
            credentials: server.live.credentials.load().as_deref().cloned(),
        });
        Snapshot {
            version: VERSION,
            keys: self.keys.clone(),
            key: None,
            notify: self.notify.clone(),
            passkeys: self.passkeys.clone(),
            only_passkeys: self.only_passkeys,
            sessions_since: self.sessions_since,
            servers: servers.collect(),
        }
    }
}

impl From<Snapshot> for Registry {
    fn from(snapshot: Snapshot) -> Self {
        let servers = snapshot.servers.into_iter().map(|saved| {
            let server = Server { spec: saved.spec, live: Arc::default() };
            server.live.credentials.store(saved.credentials.map(Arc::new));
            (server.spec.name.clone(), Arc::new(server))
        });
        let servers = servers.collect();
        let mut keys = snapshot.keys;
        if let Some(secret) = snapshot.key {
            keys.insert("default".into(), Key { secret, ..Key::new(None) });
        }
        let Snapshot { notify, passkeys, only_passkeys, sessions_since, .. } = snapshot;
        Self { keys, servers, notify, passkeys, only_passkeys, sessions_since }
    }
}
