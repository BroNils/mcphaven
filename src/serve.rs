use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    routing::{any, get},
};
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
};

use crate::{activity, admin, config::ServeConfig, gateway, oauth, state::Haven, web};

/// How long open requests get to finish when the gateway stops. Event streams would otherwise hold it forever.
const LAST_CALL: Duration = Duration::from_secs(5);
/// How long a token renewal may keep the gateway from stopping. Login servers get 20 seconds to answer.
const LAST_RENEWAL: Duration = Duration::from_secs(22);

pub async fn run(config: ServeConfig) -> anyhow::Result<()> {
    let listener = TcpListener::bind(config.listen).await?;
    tracing::info!("listening on {}, reachable at {}", config.listen, config.public_url);
    if config.has_short_password() {
        tracing::warn!("the dashboard password is short; 12 characters or more are much harder to guess");
    }
    let haven = Haven::open(config)?;
    tokio::spawn(oauth::keep_alive(Arc::clone(&haven)));
    tokio::spawn(admin::look_after(Arc::clone(&haven)));
    tokio::spawn(admin::check_all(Arc::clone(&haven)));

    let server = axum::serve(listener, router(Arc::clone(&haven))).with_graceful_shutdown(shutdown_signal());
    tokio::select! {
        ended = server => ended?,
        () = async { shutdown_signal().await; tokio::time::sleep(LAST_CALL).await } => {}
    }
    activity::save(&haven).await;
    if tokio::time::timeout(LAST_RENEWAL, haven.settle()).await.is_err() {
        tracing::error!("stopping although a login is still being renewed");
    }
    Ok(())
}

pub fn router(haven: Arc<Haven>) -> Router {
    Router::new()
        .route("/mcp/{key}/{name}", any(gateway::handle))
        .route("/mcp/{key}", any(gateway::handle_short))
        .route("/mcp/{key}/", any(gateway::handle_short))
        .route("/mcp/", any(gateway::handle_all))
        .route("/mcp", any(gateway::handle_all))
        .route("/oauth/callback", get(oauth::callback))
        .route("/oauth/client.json", get(oauth::client_metadata))
        .route("/healthz", get(async || "ok"))
        .nest("/api", admin::router(&haven))
        .fallback(web::serve)
        .with_state(haven)
}

pub async fn shutdown_signal() {
    let mut terminate = signal(SignalKind::terminate()).expect("signals can be handled");
    let mut interrupt = signal(SignalKind::interrupt()).expect("signals can be handled");
    tokio::select! {
        _ = terminate.recv() => {}
        _ = interrupt.recv() => {}
    }
}
