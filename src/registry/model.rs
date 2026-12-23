use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, atomic::AtomicU64},
};

use serde::{Deserialize, Serialize};
use url::Url;
use webauthn_rs::prelude::Passkey;

use crate::oauth::Credentials;

/// One MCP server as the person configured it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServerSpec {
    /// Last segment of the server's address, so it is limited to `a-z`, `0-9` and `-`.
    pub name: String,
    pub enabled: bool,
    /// Tools the person does not want clients to see.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub hidden_tools: BTreeSet<String>,
    /// Whether new and changed tools stay hidden until the person has agreed to them.
    #[serde(default)]
    pub guard: bool,
    #[serde(flatten)]
    pub transport: Transport,
}

/// What a client shows to get in. Every client can have its own, so that one can be taken back without the others.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Key {
    pub secret: String,
    /// The only servers it opens. All of them, also future ones, when missing.
    #[serde(default)]
    pub servers: Option<BTreeSet<String>>,
    #[serde(skip)]
    pub last_used: Arc<AtomicU64>,
}

impl Key {
    pub fn new(servers: Option<BTreeSet<String>>) -> Self {
        Self { secret: crate::util::random_token::<24>(), servers, last_used: Arc::default() }
    }

    pub fn opens(&self, server: &str) -> bool {
        self.servers.as_ref().is_none_or(|servers| servers.contains(server))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Transport {
    /// A server somewhere on the internet.
    Http {
        url: Url,
        /// Sent with every request, typically an API key.
        #[serde(default)]
        headers: BTreeMap<String, String>,
        /// Needed only when the login server does not let clients register themselves.
        #[serde(default)]
        client: Option<OAuthClient>,
        #[serde(default, skip_serializing_if = "LoginOptions::is_empty")]
        login: LoginOptions,
    },
    /// A program the runner starts and talks to over stdio.
    Local {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
        /// Name of the folder it keeps its files in. Unlike the server's name it never changes.
        #[serde(default = "new_home")]
        home: String,
        /// One process for all clients, which saves memory. Only right for servers that remember nothing.
        #[serde(default)]
        shared: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OAuthClient {
    pub id: String,
    #[serde(default)]
    pub secret: Option<String>,
}

/// For login servers that want something the protocol does not provide for.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LoginOptions {
    /// Instead of what the server asks for.
    #[serde(default)]
    pub scope: Option<String>,
    /// Added to the address of the login page.
    #[serde(default)]
    pub parameters: BTreeMap<String, String>,
}

impl LoginOptions {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

pub fn new_home() -> String {
    // Lowercase hexadecimal: safe in a path, whatever the file system thinks of capitals.
    format!("{:016x}", u64::from_be_bytes(crate::util::random_bytes()))
}

#[derive(Serialize, Deserialize)]
pub(super) struct Snapshot {
    /// Of the format. Files without one are from before 1.0.
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub keys: BTreeMap<String, Key>,
    /// The only key there was in version 0.1. Read, never written.
    #[serde(default, skip_serializing)]
    pub key: Option<String>,
    #[serde(default)]
    pub notify: Option<Url>,
    #[serde(default)]
    pub passkeys: BTreeMap<String, Passkey>,
    #[serde(default)]
    pub only_passkeys: bool,
    #[serde(default)]
    pub sessions_since: u64,
    pub servers: Vec<SavedServer>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct SavedServer {
    #[serde(flatten)]
    pub spec: ServerSpec,
    #[serde(default)]
    pub credentials: Option<Credentials>,
}

/// Turns any text into a server name: `Awwwards MCP` becomes `awwwards-mcp`.
pub fn slug(text: &str) -> String {
    let mut slug = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(48);
    slug.trim_end_matches('-').to_owned()
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn slugs_are_safe_path_segments() {
        assert_eq!(slug("Awwwards MCP"), "awwwards-mcp");
        assert_eq!(slug("  --Subframe / Motion!! "), "subframe-motion");
        assert_eq!(slug("日本"), "");
        assert_eq!(slug(&"a-".repeat(60)).len(), 47);
    }
}
