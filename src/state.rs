use std::{
    collections::BTreeMap,
    mem,
    sync::{
        Arc, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::Context;
use arc_swap::{ArcSwap, Guard};
use reqwest::redirect;
use tokio::{
    sync::{Mutex, MutexGuard, watch},
    task,
};
use url::Url;

use crate::{
    activity::Activity,
    admin::{Passkeys, Sessions},
    browser::BrowserClient,
    config::ServeConfig,
    definitions,
    error::ApiError,
    gateway,
    oauth::{Credentials, PendingLogins},
    outside::{self, OnlyOutside},
    registry::{Registry, Server, Store, Vault},
    runner::{self, RunnerClient},
};

/// Everything the gateway shares between requests.
pub struct Haven {
    pub config: ServeConfig,
    pub http: reqwest::Client,
    /// For addresses that others have chosen. Reaches nothing in the owner's own network.
    pub outside: reqwest::Client,
    pub passkeys: Passkeys,
    pub runner: Option<RunnerClient>,
    pub browser: Option<BrowserClient>,
    pub sessions: Sessions,
    pub logins: PendingLogins,
    registry: ArcSwap<Registry>,
    store: Arc<Mutex<Store>>,
    pub vault: Arc<Vault>,
    pub activity: Activity,
    /// Clients of the address that stands for all servers.
    pub clients: gateway::Clients,
    /// Rings when any server's tools have changed.
    tools_news: watch::Sender<()>,
    /// Held while the tool definitions are written.
    definitions_turn: std::sync::Mutex<()>,
    runner_online: AtomicBool,
    /// What the runner last said about the local servers.
    local_status: ArcSwap<BTreeMap<String, runner::Status>>,
}

impl Haven {
    pub fn open(config: ServeConfig) -> anyhow::Result<Arc<Self>> {
        let vault = Arc::new(Vault::open(&config.data_dir, &config.secret)?);
        let (store, registry) = Store::open(Arc::clone(&vault))?;
        let client = || {
            reqwest::Client::builder()
                .user_agent(concat!("mcphaven/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(std::time::Duration::from_secs(10))
                .tcp_nodelay(true)
                .http2_adaptive_window(true)
        };
        let http = client().redirect(redirect::Policy::custom(follow)).build()?;
        let stay_outside = redirect::Policy::custom(|attempt| {
            if outside::is_inside_literal(attempt.url()) {
                attempt.error("it redirects to an internal address")
            } else {
                follow(attempt)
            }
        });
        let outside = client().redirect(stay_outside).dns_resolver(OnlyOutside).build()?;
        let runner = config.runner_url.clone().zip(config.runner_token.clone());
        let browser = config.browser_url.clone().zip(config.browser_token.clone());
        let haven = Arc::new(Self {
            activity: Activity::load(&vault),
            vault,
            clients: gateway::Clients::default(),
            tools_news: watch::Sender::default(),
            definitions_turn: std::sync::Mutex::default(),
            runner: runner.map(|(url, token)| RunnerClient::new(url, &token, http.clone())).transpose()?,
            browser: browser.map(|(url, token)| BrowserClient::new(url, token, http.clone())),
            sessions: Sessions::new(&config),
            passkeys: Passkeys::new(&config.public_url),
            outside,
            logins: PendingLogins::default(),
            registry: ArcSwap::from_pointee(registry),
            store: Arc::new(Mutex::new(store)),
            runner_online: AtomicBool::new(false),
            local_status: ArcSwap::default(),
            http,
            config,
        });
        definitions::load(&haven);
        Ok(haven)
    }

    pub fn registry(&self) -> Guard<Arc<Registry>> {
        self.registry.load()
    }

    /// Like `registry`, for holding on to it across an `await`.
    pub fn registry_owned(&self) -> Arc<Registry> {
        self.registry.load_full()
    }

    /// Address of every server, up to its name.
    pub fn endpoint(&self) -> Url {
        self.config.public_url.join("mcp/").expect("a fixed path joins any address")
    }

    pub fn client_for(&self, is_public: bool) -> &reqwest::Client {
        if is_public { &self.outside } else { &self.http }
    }

    /// Where the dashboard shows a server.
    pub fn page_of(&self, server: &str) -> Url {
        self.config.public_url.join(&format!("#/server/{server}")).expect("a name is a valid fragment")
    }

    /// Tells the clients of all servers that their list of tools is out of date.
    pub fn tools_changed(&self) {
        self.tools_news.send_replace(());
    }

    pub fn tools_news(&self) -> watch::Receiver<()> {
        self.tools_news.subscribe()
    }

    pub fn definitions_turn(&self) -> std::sync::MutexGuard<'_, ()> {
        self.definitions_turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The whole state for safekeeping, encrypted like the file on disk.
    pub async fn backup(&self) -> anyhow::Result<Vec<u8>> {
        self.store.lock().await.seal(&self.registry.load_full())
    }

    /// How local servers are doing, by name. When the runner is slow to answer, what it said last counts: the person may be
    /// in the middle of a login.
    pub async fn local_status(&self) -> Arc<BTreeMap<String, runner::Status>> {
        if let Some(runner) = self.runner.as_ref().filter(|_| self.runner_online())
            && let Ok(status) = runner.status().await
        {
            self.local_status.store(Arc::new(status));
        }
        self.local_status.load_full()
    }

    pub fn runner_online(&self) -> bool {
        self.runner_online.load(Ordering::Relaxed)
    }

    /// Returns what it was before.
    pub fn set_runner_online(&self, online: bool) -> bool {
        self.runner_online.swap(online, Ordering::Relaxed)
    }

    pub fn server(&self, name: &str) -> Result<Arc<Server>, ApiError> {
        self.registry.load().servers.get(name).cloned().ok_or_else(|| ApiError::UnknownServer(name.to_owned()))
    }

    /// Changes the configuration. The new state is on disk before anyone can see it.
    pub async fn update<T>(self: &Arc<Self>, change: impl FnOnce(&mut Registry) -> Result<T, ApiError>) -> Result<T, ApiError> {
        let store = Arc::clone(&self.store).lock_owned().await;
        let mut next = Registry::clone(&self.registry.load());
        let outcome = change(&mut next)?;
        let haven = Arc::clone(self);
        // Everything that must not be separated happens in there, because the request behind this call can be cancelled
        // at any `await`, and the blocking task cannot.
        let saved = task::spawn_blocking(move || {
            store.save(&next)?;
            haven.registry.store(Arc::new(next));
            anyhow::Ok(())
        });
        saved.await.map_err(anyhow::Error::from)?.context("cannot save the state")?;
        Ok(outcome)
    }

    /// Stores new tokens. They take effect even when the disk fails, because the old ones may already be spent.
    ///
    /// The caller holds the server's `renewal` lock, so that a renewal that is under way cannot undo this.
    pub async fn save_credentials(
        self: &Arc<Self>,
        server: &Server,
        credentials: Option<Arc<Credentials>>,
        _turn: &MutexGuard<'_, ()>,
    ) -> anyhow::Result<()> {
        let store = Arc::clone(&self.store).lock_owned().await;
        server.live.set_needs_login(false);
        server.live.login_reported.store(0, Ordering::Relaxed);
        server.live.credentials.store(credentials);
        let registry = self.registry.load_full();
        task::spawn_blocking(move || store.save(&registry)).await?.context("cannot save the state")
    }

    /// Waits until everything is saved, and lets nothing new begin. A renewal that is cut off loses its login, because
    /// the login server has already replaced the refresh token.
    pub async fn settle(&self) {
        for server in self.registry_owned().servers.values() {
            mem::forget(server.live.renewal.lock().await);
        }
        mem::forget(self.store.lock().await);
    }
}

/// Redirects stay with the server that sends them: following one elsewhere would hand over the request together with its
/// API key. Only documents that are public anyway may live on another host.
fn follow(attempt: redirect::Attempt<'_>) -> redirect::Action {
    let Some(from) = attempt.previous().last() else { return attempt.stop() };
    if from.origin() != attempt.url().origin() && !from.path().starts_with("/.well-known/") {
        let elsewhere = format!("it redirects to {}. Use that address if you trust it", attempt.url());
        return attempt.error(elsewhere);
    }
    if attempt.previous().len() > 5 { attempt.error("it redirects in circles") } else { attempt.follow() }
}
