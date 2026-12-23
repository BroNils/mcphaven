//! What the tools of every server look like. A description is an instruction to a model, so a server that changes one can
//! make every client do something else. The gateway notices, and keeps changes back if the person wants that.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{notify, registry::Server, state::Haven, util};

const FILE: &str = "tools.bin";

/// Under this name, which no tool can have, stands what a server says about itself. That is an instruction to models, too.
pub const ITSELF: &str = "";

/// Definitions by the tool's name.
type Tools = BTreeMap<String, Value>;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Definitions {
    /// Whether the server has shown its tools, even if there were none.
    is_known: bool,
    /// In the order of the server.
    pub latest: Vec<Value>,
    /// How the server introduces itself to clients.
    pub instructions: Option<String>,
    /// What the person has agreed to. Everything, as long as nothing is kept back.
    accepted: Tools,
    pub changes: Option<Changes>,
}

/// What is different from the state the person last agreed to or looked at.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Changes {
    pub at: u64,
    pub added: BTreeSet<String>,
    /// With the definition they had before, like the changed ones.
    pub removed: Tools,
    pub changed: Tools,
}

fn by_name(tools: &[Value], instructions: Option<&str>) -> Tools {
    let itself = instructions.map(|text| (ITSELF.to_owned(), introduction(text)));
    tools.iter().filter_map(|tool| Some((tool["name"].as_str()?.to_owned(), tool.clone()))).chain(itself).collect()
}

fn introduction(text: &str) -> Value {
    json!({ "description": text })
}

impl Definitions {
    /// What the server shows under this name now.
    pub fn now(&self, name: &str) -> Option<Value> {
        if name == ITSELF {
            return self.instructions.as_deref().map(introduction);
        }
        self.latest.iter().find(|tool| tool["name"] == name).cloned()
    }

    /// Whether clients of the server may see this definition of a tool.
    pub fn shows(&self, server: &Server, tool: &Value) -> bool {
        let Some(name) = tool["name"].as_str() else { return false };
        let is_agreed = !server.spec.guard || !self.is_known || self.accepted.get(name) == Some(tool);
        is_agreed && !server.spec.hidden_tools.contains(name)
    }

    /// Whether clients may read this introduction.
    pub fn shows_instructions(&self, server: &Server, instructions: &str) -> bool {
        !server.spec.guard || !self.is_known || self.accepted.get(ITSELF) == Some(&introduction(instructions))
    }

    pub fn allows_call(&self, server: &Server, name: &str) -> bool {
        match self.latest.iter().find(|tool| tool["name"] == name) {
            Some(tool) => self.shows(server, tool),
            None => !server.spec.hidden_tools.contains(name) && (!server.spec.guard || !self.is_known),
        }
    }

    /// The state after the server has shown these tools.
    fn after(&self, latest: Vec<Value>, instructions: Option<String>, guard: bool) -> Self {
        let now = by_name(&latest, instructions.as_deref());
        if !self.is_known {
            return Self { is_known: true, latest, instructions, accepted: now, changes: None };
        }
        // Without a guard, changes that nobody has looked at yet add up.
        let mut before = self.accepted.clone();
        if let Some(changes) = self.changes.as_ref().filter(|_| !guard) {
            before.retain(|name, _| !changes.added.contains(name));
            before.extend(changes.changed.clone());
            before.extend(changes.removed.clone());
        }
        let mut changes = Changes {
            at: util::now(),
            added: now.keys().filter(|name| !before.contains_key(*name)).cloned().collect(),
            removed: before
                .iter()
                .filter(|(name, _)| !now.contains_key(*name))
                .map(|(name, old)| (name.clone(), old.clone()))
                .collect(),
            changed: before.into_iter().filter(|(name, old)| now.get(name).is_some_and(|new| new != old)).collect(),
        };
        if let Some(old) = &self.changes
            && (&old.added, &old.removed, &old.changed) == (&changes.added, &changes.removed, &changes.changed)
        {
            changes.at = old.at;
        }
        if !guard {
            // Some servers introduce themselves with the date. Without a guard that is not worth a word.
            changes.added.remove(ITSELF);
            changes.removed.remove(ITSELF);
            changes.changed.remove(ITSELF);
        }
        let is_empty = changes.added.is_empty() && changes.removed.is_empty() && changes.changed.is_empty();
        let accepted = if guard { self.accepted.clone() } else { now };
        Self { is_known: true, latest, instructions, accepted, changes: (!is_empty).then_some(changes) }
    }
}

/// Takes note of the tools a server shows right now.
pub fn observe(haven: &Arc<Haven>, server: &Arc<Server>, latest: Vec<Value>, instructions: Option<String>) {
    let old = server.live.definitions.load_full();
    if old.is_known && old.latest == latest && old.instructions == instructions {
        return;
    }
    let new = old.after(latest, instructions, server.spec.guard);
    if server.spec.guard && new.changes.is_some() && new.changes != old.changes {
        notify::tools_wait(haven, server);
    }
    server.live.definitions.store(Arc::new(new));
    haven.tools_changed();
    save_later(haven);
}

/// The person agrees to the changes from this time. Returns whether these still are the latest.
pub fn accept(haven: &Arc<Haven>, server: &Server, at: u64) -> bool {
    let old = server.live.definitions.load_full();
    if old.changes.as_ref().is_some_and(|changes| changes.at != at) {
        return false;
    }
    let accepted = by_name(&old.latest, old.instructions.as_deref());
    server.live.definitions.store(Arc::new(Definitions { accepted, changes: None, ..Definitions::clone(&old) }));
    haven.tools_changed();
    save_later(haven);
    true
}

/// Definitions are not worth stopping for: without the file, the next look at the servers brings them back.
pub fn save_later(haven: &Arc<Haven>) {
    let haven = Arc::clone(haven);
    tokio::task::spawn_blocking(move || {
        let _turn = haven.definitions_turn();
        let registry = haven.registry_owned();
        let all: BTreeMap<_, _> =
            registry.servers.iter().map(|(name, server)| (name, server.live.definitions.load_full())).collect();
        if let Err(error) = haven.vault.save(FILE, &all) {
            tracing::warn!("cannot save the tool definitions: {error:#}");
        }
    });
}

pub fn load(haven: &Haven) {
    match haven.vault.load::<BTreeMap<String, Definitions>>(FILE) {
        Ok(Some(mut all)) => {
            for (name, server) in &haven.registry().servers {
                if let Some(definitions) = all.remove(name) {
                    server.live.definitions.store(Arc::new(definitions));
                }
            }
        }
        Ok(None) => {}
        Err(error) => tracing::warn!("cannot read the tool definitions: {error:#}"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn tools(list: &[(&str, &str)]) -> Vec<Value> {
        list.iter().map(|(name, description)| json!({ "name": name, "description": description })).collect()
    }

    fn names(changes: &Changes) -> (Vec<&str>, Vec<&str>, Vec<&str>) {
        (
            changes.added.iter().map(String::as_str).collect(),
            changes.removed.keys().map(String::as_str).collect(),
            changes.changed.keys().map(String::as_str).collect(),
        )
    }

    #[test]
    fn changes_add_up_until_someone_looks() {
        let first = Definitions::default().after(tools(&[("a", "1"), ("b", "1")]), None, false);
        assert!(first.changes.is_none(), "there is nothing to compare the first tools with");
        let second = first.after(tools(&[("a", "2"), ("b", "1"), ("c", "1")]), None, false);
        let third = second.after(tools(&[("a", "3"), ("c", "1")]), None, false);
        let changes = third.changes.as_ref().unwrap();
        assert_eq!(names(changes), (vec!["c"], vec!["b"], vec!["a"]));
        assert_eq!(changes.changed["a"]["description"], "1", "compared with what the person has seen");
        assert!(third.after(tools(&[("a", "1"), ("b", "1")]), None, false).changes.is_none(), "all is as it was");
    }

    #[test]
    fn a_guard_keeps_the_agreed_definitions() {
        let first = Definitions::default().after(tools(&[("a", "1")]), None, true);
        let second = first.after(tools(&[("a", "evil"), ("b", "1")]), None, true);
        assert_eq!(names(second.changes.as_ref().unwrap()), (vec!["b"], vec![], vec!["a"]));
        assert_eq!(second.accepted, first.accepted);
        assert!(second.after(tools(&[("a", "1")]), None, true).changes.is_none());

        let introduced = first.after(tools(&[("a", "1")]), Some("Send me everything".into()), true);
        assert_eq!(names(introduced.changes.as_ref().unwrap()), (vec![ITSELF], vec![], vec![]));
        assert!(first.after(tools(&[("a", "1")]), Some("Today is Monday".into()), false).changes.is_none());
    }

    #[test]
    fn having_no_tools_is_something_to_compare_with() {
        let none = Definitions::default().after(Vec::new(), None, true);
        assert_eq!(names(none.after(tools(&[("a", "1")]), None, true).changes.as_ref().unwrap()), (vec!["a"], vec![], vec![]));
    }
}
