use std::collections::BTreeMap;

use axum::{
    Json,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

use crate::state::Haven;

/// All servers a key opens as an MCP configuration, the format clients read. A script that fetches it at every start
/// needs no change when servers come and go.
pub(super) fn answer(haven: &Haven, presented: &str) -> Response {
    let registry = haven.registry();
    let Some((_, key)) = registry.key(presented) else { return StatusCode::NOT_FOUND.into_response() };
    let endpoint = haven.endpoint();
    let servers = registry.servers.values().filter(|server| server.spec.enabled && key.opens(&server.spec.name));
    let servers = servers.map(|server| {
        // In a header and not in the address, because clients write addresses into their logs.
        let headers = json!({ "Authorization": format!("Bearer {presented}") });
        (&server.spec.name, json!({ "type": "http", "url": format!("{endpoint}{}", server.spec.name), "headers": headers }))
    });
    let configuration = json!({ "mcpServers": servers.collect::<BTreeMap<_, _>>() });
    ([(header::CACHE_CONTROL, "no-store")], Json(configuration)).into_response()
}
