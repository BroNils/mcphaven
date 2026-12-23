//! The dashboard's API.

mod care;
mod input;
mod keys;
mod login;
mod passkeys;
mod servers;
mod session;

pub use input::Draft;
pub use passkeys::Passkeys;
pub use servers::{check_all, look_after};
pub use session::Sessions;

use std::sync::Arc;

use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware,
    routing::{any, delete, get, post, put},
};

use crate::{browser::LARGEST_INPUT, state::Haven};

pub fn router(haven: &Arc<Haven>) -> Router<Arc<Haven>> {
    Router::new()
        .route("/state", get(servers::state))
        .route("/keys", post(keys::add))
        .route("/keys/{name}", put(keys::edit).delete(keys::remove))
        .route("/keys/{name}/replace", post(keys::replace))
        .route("/activity", get(servers::activity).delete(servers::forget_activity))
        .route("/notify", put(care::notify_at).delete(care::stop_notifying))
        .route("/backup", get(care::backup))
        .route("/restore", post(care::restore))
        .route("/catalog", get(servers::catalog))
        .route("/read", post(servers::read))
        .route("/servers", post(servers::add))
        .route("/servers/{name}", put(servers::edit).delete(servers::remove))
        .route("/servers/{name}/check", post(servers::check))
        .route("/servers/{name}/login", post(servers::login).delete(servers::logout))
        .route("/export", post(servers::export))
        .route("/updates", post(servers::look_for_updates))
        .route("/passkeys", post(passkeys::add))
        .route("/passkeys/new", post(passkeys::begin))
        .route("/passkeys/only", put(care::only_passkeys))
        .route("/passkeys/{name}", delete(passkeys::remove))
        .route("/sessions", delete(session::close_others))
        .route("/servers/{name}/update", post(servers::update))
        .route("/servers/{name}/tools", post(servers::accept_tools))
        .route("/servers/{name}/log", get(servers::log))
        .route("/servers/{name}/restart", post(servers::restart))
        .route("/servers/{name}/local", post(login::local).delete(login::done).layer(DefaultBodyLimit::max(LARGEST_INPUT)))
        .route("/browser", any(login::browser))
        .route("/browser/{path}", any(login::browser).layer(DefaultBodyLimit::max(LARGEST_INPUT)))
        .route_layer(middleware::from_fn_with_state(Arc::clone(haven), session::required))
        // Open to everyone, so it reads no more than a password.
        .route("/session", get(session::ways).post(session::open).delete(session::close).layer(DefaultBodyLimit::max(4096)))
        .route("/session/passkey/new", post(passkeys::begin_sign_in))
        .route("/session/passkey", post(passkeys::sign_in).layer(DefaultBodyLimit::max(16 * 1024)))
}
