use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::oauth::Credentials;

/// One MCP server as the person configured it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServerSpec {
    /// Last segment of the server's address, so it is limited to `a-z`, `0-9` and `-`.
    pub name: String,
    pub enabled: bool,
    #[serde(flatten)]
    pub transport: Transport,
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
    },
    /// A program the runner starts and talks to over stdio.
    Local {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OAuthClient {
    pub id: String,
    #[serde(default)]
    pub secret: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Snapshot {
    pub key: String,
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
