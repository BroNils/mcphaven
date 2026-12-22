use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::Context;
use arc_swap::{ArcSwap, Guard};
use tokio::{sync::Mutex, task};

use crate::{
    admin::Sessions,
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
    pub sessions: Sessions,
    pub logins: PendingLogins,
    registry: ArcSwap<Registry>,
    store: Mutex<Arc<Store>>,
    runner_online: AtomicBool,
}

impl Haven {
    pub fn open(config: ServeConfig) -> anyhow::Result<Arc<Self>> {
        let (store, registry) = Store::open(&config.data_dir, &config.secret)?;
        let http = reqwest::Client::builder()
            .user_agent(concat!("mcphaven/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(std::time::Duration::from_secs(10))
            .tcp_nodelay(true)
            .http2_adaptive_window(true)
            .build()?;
        let runner = config.runner_url.clone().zip(config.runner_token.clone());
        Ok(Arc::new(Self {
            runner: runner.map(|(url, token)| RunnerClient::new(url, &token, http.clone())).transpose()?,
            sessions: Sessions::new(&config),
            logins: PendingLogins::default(),
            registry: ArcSwap::from_pointee(registry),
            store: Mutex::new(Arc::new(store)),
            runner_online: AtomicBool::new(false),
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

    pub fn runner_online(&self) -> bool {
        self.runner_online.load(Ordering::Relaxed)
    }

    pub fn set_runner_online(&self, online: bool) {
        self.runner_online.store(online, Ordering::Relaxed);
    }

    pub fn server(&self, name: &str) -> Result<Arc<Server>, ApiError> {
        self.registry.load().servers.get(name).cloned().ok_or_else(|| ApiError::UnknownServer(name.to_owned()))
    }

    /// Changes the configuration. The new state is on disk before anyone can see it.
    pub async fn update<T>(&self, change: impl FnOnce(&mut Registry) -> Result<T, ApiError>) -> Result<T, ApiError> {
        let store = self.store.lock().await;
        let mut next = Registry::clone(&self.registry.load());
        let outcome = change(&mut next)?;
        let next = Arc::new(next);
        save(&store, &next).await?;
        self.registry.store(next);
        Ok(outcome)
    }

    /// Stores new tokens. They take effect even when the disk fails, because the old ones may already be spent.
    pub async fn save_credentials(&self, server: &Server, credentials: Option<Arc<Credentials>>) -> anyhow::Result<()> {
        let store = self.store.lock().await;
        server.live.set_needs_login(false);
        server.live.credentials.store(credentials);
        save(&store, &self.registry.load_full()).await
    }
}

async fn save(store: &Arc<Store>, registry: &Arc<Registry>) -> anyhow::Result<()> {
    let (store, registry) = (Arc::clone(store), Arc::clone(registry));
    task::spawn_blocking(move || store.save(&registry)).await?.context("cannot save the state")
}
