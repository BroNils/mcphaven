//! The dashboard's API.

mod input;
mod servers;
mod session;

pub use servers::{check_all, keep_runner_in_step};
pub use session::Sessions;

use std::sync::Arc;

use axum::{
    Router, middleware,
    routing::{get, post, put},
};

use crate::state::Haven;

pub fn router(haven: &Arc<Haven>) -> Router<Arc<Haven>> {
    Router::new()
        .route("/state", get(servers::state))
        .route("/key", post(servers::replace_key))
        .route("/read", post(servers::read))
        .route("/servers", post(servers::add))
        .route("/servers/{name}", put(servers::edit).delete(servers::remove))
        .route("/servers/{name}/check", post(servers::check))
        .route("/servers/{name}/login", post(servers::login).delete(servers::logout))
        .route("/servers/{name}/log", get(servers::log))
        .route("/servers/{name}/restart", post(servers::restart))
        .route_layer(middleware::from_fn_with_state(Arc::clone(haven), session::required))
        .route("/session", post(session::open).delete(session::close))
}
