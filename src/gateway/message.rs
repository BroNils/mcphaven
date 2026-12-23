use std::borrow::Cow;

use serde::Deserialize;

/// The few parts of a client's message that the gateway wants to know. The rest is skipped over, not read.
#[derive(Default, Deserialize)]
pub struct Message<'a> {
    #[serde(borrow, default)]
    pub method: Cow<'a, str>,
    #[serde(borrow, default)]
    params: Option<Params<'a>>,
}

#[derive(Deserialize)]
struct Params<'a> {
    #[serde(borrow)]
    name: Option<Cow<'a, str>>,
    #[serde(borrow)]
    uri: Option<Cow<'a, str>>,
}

impl<'a> Message<'a> {
    pub fn read(body: &'a [u8]) -> Self {
        serde_json::from_slice(body).unwrap_or_default()
    }

    /// Whether a person would call this “doing something”, unlike the small talk of the protocol.
    pub fn is_action(&self) -> bool {
        matches!(&*self.method, "tools/call" | "prompts/get" | "resources/read")
    }

    /// For the activity: the tool, or whatever comes closest.
    pub fn what(&self) -> String {
        let name = self.params.as_ref().and_then(|params| params.name.as_deref().or(params.uri.as_deref()));
        match name {
            Some(name) if &*self.method == "tools/call" => name.to_owned(),
            Some(name) => format!("{}: {name}", self.method),
            None if self.method.is_empty() => "connection".to_owned(),
            None => self.method.to_string(),
        }
    }
}
