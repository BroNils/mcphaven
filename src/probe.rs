//! Asks a server who it is and which tools it has, the way an MCP client would.

use std::{sync::Arc, time::Duration};

use serde::Serialize;
use serde_json::{Value, json};
use tokio::time;

use crate::{
    definitions, notify,
    registry::Server,
    state::Haven,
    upstream::{Session, UNKNOWN_METHOD},
    util,
};

/// The first start of a local server downloads its package.
const PATIENCE: Duration = Duration::from_secs(90);
const MOST_PAGES: usize = 20;
/// For all answers of one check together. The largest servers describe their tools in a few hundred kilobytes.
const LARGEST_CHECK: usize = 4 * 1024 * 1024;

#[derive(Serialize)]
pub struct Probe {
    pub checked_at: u64,
    #[serde(flatten)]
    pub outcome: Outcome,
}

impl Probe {
    pub fn has_failed(&self) -> bool {
        matches!(self.outcome, Outcome::Failed { .. })
    }
}

#[derive(Serialize)]
#[serde(tag = "outcome", rename_all = "lowercase")]
pub enum Outcome {
    Ready { title: Option<String>, version: Option<String> },
    Failed { reason: String },
}

/// Checks a server and remembers the result.
pub async fn run(haven: &Arc<Haven>, server: &Arc<Server>) {
    let checked = time::timeout(PATIENCE, look(haven, server)).await;
    let checked = checked.unwrap_or_else(|_| Err(anyhow::anyhow!("no answer within {} seconds", PATIENCE.as_secs())));
    let outcome = match checked {
        Ok((about, tools)) => {
            let text = |value: &Value| value.as_str().map(str::to_owned);
            definitions::observe(haven, server, tools, text(&about["instructions"]));
            let info = &about["serverInfo"];
            Outcome::Ready { title: text(&info["title"]).or_else(|| text(&info["name"])), version: text(&info["version"]) }
        }
        Err(error) => Outcome::Failed { reason: format!("{error:#}") },
    };
    let problem = if let Outcome::Failed { reason } = &outcome { Some(reason.as_str()) } else { None };
    notify::checked(haven, server, problem);
    server.live.probe.store(Some(Arc::new(Probe { checked_at: util::now(), outcome })));
}

async fn look(haven: &Arc<Haven>, server: &Arc<Server>) -> anyhow::Result<(Value, Vec<Value>)> {
    let mut budget = LARGEST_CHECK;
    let mut session = Session::open(haven, server, &mut budget).await?;
    let tools = list_tools(haven, server, &session, &mut budget).await;
    session.close(haven, server).await;
    Ok((session.about.take(), tools?))
}

async fn list_tools(
    haven: &Arc<Haven>,
    server: &Arc<Server>,
    session: &Session,
    budget: &mut usize,
) -> anyhow::Result<Vec<Value>> {
    let has_tools = session.about["capabilities"]["tools"].is_object();
    let mut tools = Vec::new();
    let mut cursor = Value::Null;
    for _ in 0..MOST_PAGES {
        let page = if cursor.is_null() { json!({}) } else { json!({ "cursor": cursor }) };
        let mut page = match session.ask(haven, server, "tools/list", page, budget).await? {
            Ok(page) => page,
            // A server without tools may not know the method. Anything else is trouble, and must not look like no tools.
            Err(refusal) if refusal.code == Some(UNKNOWN_METHOD) || !has_tools => break,
            Err(refusal) => anyhow::bail!("it does not list its tools: {}", refusal.reason),
        };
        let Value::Array(more) = page["tools"].take() else { anyhow::bail!("the tool list is malformed") };
        tools.extend(more.into_iter().filter(|tool| tool["name"].is_string()));
        cursor = page["nextCursor"].take();
        if cursor.is_null() {
            break;
        }
    }
    Ok(tools)
}
