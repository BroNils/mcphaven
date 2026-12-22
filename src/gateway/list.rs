use std::{collections::BTreeMap, sync::Arc};

use axum::{
    Json,
    extract::{Path, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

use crate::{state::Haven, util};

/// All servers as an MCP configuration, the format clients read. A script that fetches it at every start needs no change
/// when servers come and go.
pub async fn list(State(haven): State<Arc<Haven>>, Path(key): Path<String>) -> Response {
    let registry = haven.registry();
    if !util::same_secret(&key, &registry.key) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let endpoint = haven.endpoint();
    let servers = registry.servers.values().filter(|server| server.spec.enabled);
    let servers = servers.map(|server| {
        let name = &server.spec.name;
        (name, json!({ "type": "http", "url": format!("{endpoint}{name}") }))
    });
    let configuration = json!({ "mcpServers": servers.collect::<BTreeMap<_, _>>() });
    ([(header::CACHE_CONTROL, "no-store")], Json(configuration)).into_response()
}
