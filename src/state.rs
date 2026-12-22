use std::{
    collections::BTreeMap,
    mem,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::Context;
use arc_swap::{ArcSwap, Guard};
use reqwest::redirect;
use tokio::{
    sync::{Mutex, MutexGuard},
    task,
};
use url::Url;

use crate::{
    admin::Sessions,
    browser::BrowserClient,
    config::ServeConfig,
    error::ApiError,
    oauth::{Credentials, PendingLogins},
    registry::{Registry, Server, Store},
    runner::RunnerClient,
};

/// Everything the gateway shares between requests.
pub struct Haven {
    pub config: ServeConfig,
    pub http: reqwest::Client,
    pub runner: Option<RunnerClient>,
    pub browser: Option<BrowserClient>,
    pub sessions: Sessions,
    pub logins: PendingLogins,
    registry: ArcSwap<Registry>,
    store: Arc<Mutex<Store>>,
    runner_online: AtomicBool,
    /// What the runner last said about local servers that want a login.
    local_logins: ArcSwap<BTreeMap<String, String>>,
}

impl Haven {
    pub fn open(config: ServeConfig) -> anyhow::Result<Arc<Self>> {
        let (store, registry) = Store::open(&config.data_dir, &config.secret)?;
        let http = reqwest::Client::builder()
            .user_agent(concat!("mcphaven/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(10))
            .tcp_nodelay(true)
            .http2_adaptive_window(true)
            .redirect(redirect::Policy::custom(follow))
            .build()?;
        let runner = config.runner_url.clone().zip(config.runner_token.clone());
        let browser = config.browser_url.clone().zip(config.browser_token.clone());
        Ok(Arc::new(Self {
            runner: runner.map(|(url, token)| RunnerClient::new(url, &token, http.clone())).transpose()?,
            browser: browser.map(|(url, token)| BrowserClient::new(url, token, http.clone())),
            sessions: Sessions::new(&config),
            logins: PendingLogins::default(),
            registry: ArcSwap::from_pointee(registry),
            store: Arc::new(Mutex::new(store)),
            runner_online: AtomicBool::new(false),
            local_logins: ArcSwap::default(),
            http,
            config,
        }))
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

    /// The whole state for safekeeping, encrypted like the file on disk.
    pub async fn backup(&self) -> anyhow::Result<Vec<u8>> {
        self.store.lock().await.seal(&self.registry.load_full())
    }

    /// Login pages of local servers by the server's name. When the runner is slow to answer, the last ones count: the
    /// person may be in the middle of such a login.
    pub async fn local_logins(&self) -> Arc<BTreeMap<String, String>> {
        if let Some(runner) = self.runner.as_ref().filter(|_| self.runner_online())
            && let Ok(logins) = runner.logins().await
        {
            self.local_logins.store(Arc::new(logins));
        }
        self.local_logins.load_full()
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
