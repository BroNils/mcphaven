use std::time::Duration;

use anyhow::{Context, bail};
use axum::http::{HeaderMap, StatusCode, header};
use reqwest::Client;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use url::Url;

use super::token::LARGEST_ANSWER;
use crate::{outside, state::Haven, util};

/// Everything needed to start a login for one MCP server.
#[derive(Debug)]
pub struct Endpoints {
    pub resource: String,
    pub scope: Option<String>,
    pub login: LoginServer,
    /// Whether all this is on the internet, and has to stay there.
    pub is_public: bool,
}

#[derive(Debug, Deserialize)]
pub struct LoginServer {
    pub issuer: String,
    pub authorization_endpoint: Url,
    pub token_endpoint: Url,
    pub registration_endpoint: Option<Url>,
    #[serde(default)]
    pub client_id_metadata_document_supported: bool,
    #[serde(default)]
    scopes_supported: Vec<String>,
}

#[derive(Deserialize)]
struct ProtectedResource {
    resource: Option<String>,
    #[serde(default)]
    authorization_servers: Vec<Url>,
    #[serde(default)]
    scopes_supported: Vec<String>,
}

/// Finds out where a server wants people to log in: RFC 9728 first, then the server's own origin, as servers written
/// before that RFC expect.
pub async fn discover(haven: &Haven, server: &Url) -> anyhow::Result<Endpoints> {
    let challenge = challenge(&haven.http, server).await?;
    // The server chooses the addresses from here on.
    let is_public = !outside::is_own(server).await;
    let http = (if is_public { &haven.outside } else { &haven.http }, is_public);
    let advertised =
        challenge.as_deref().and_then(|value| parameter(value, "resource_metadata")).and_then(|url| url.parse().ok());
    let places = advertised.into_iter().chain(well_known(server, "oauth-protected-resource"));
    let resource = first::<ProtectedResource>(http, places).await;
    // Otherwise a server could name another service here, and be sent the login of that one.
    if let Some(named) = resource.as_ref().and_then(|resource| resource.resource.as_deref())
        && !named.parse().is_ok_and(|named| covers(&named, server))
    {
        bail!("the server wants a login for a different address ({named})");
    }

    let issuer = resource.as_ref().and_then(|resource| resource.authorization_servers.first().cloned());
    let issuer = issuer.unwrap_or_else(|| origin(server));
    let mut places = well_known(&issuer, "oauth-authorization-server");
    places.extend(well_known(&issuer, "openid-configuration"));
    places.push(append(&issuer, "/.well-known/openid-configuration"));
    let login = first::<LoginServer>(http, places)
        .await
        .with_context(|| format!("{} does not say how to log in", issuer.host_str().unwrap_or("the server")))?;
    if login.issuer.trim_end_matches('/') != issuer.as_str().trim_end_matches('/') {
        bail!("{issuer} describes the login of someone else ({})", login.issuer);
    }
    let named = [Some(&login.token_endpoint), login.registration_endpoint.as_ref()];
    if is_public && named.into_iter().flatten().any(outside::is_inside_literal) {
        bail!("{issuer} names an address that is not on the internet");
    }
    // The browser is sent there, so it has to be a web page and not, say, a script.
    if !matches!(login.authorization_endpoint.scheme(), "https" | "http") {
        bail!("the login page has an unusable address ({})", login.authorization_endpoint);
    }

    let requested = challenge.as_deref().and_then(|value| parameter(value, "scope"));
    let supported = resource.as_ref().map(|resource| resource.scopes_supported.join(" ")).filter(|scopes| !scopes.is_empty());
    let scope = requested.or(supported).map(|scope| with_offline_access(scope, &login));
    Ok(Endpoints {
        scope,
        resource: resource.and_then(|resource| resource.resource).unwrap_or_else(|| server.to_string()),
        login,
        is_public,
    })
}

/// Some login servers give out refresh tokens only if they are asked for this scope. Without one, the login ends after an
/// hour or so.
fn with_offline_access(scope: String, login: &LoginServer) -> String {
    const OFFLINE: &str = "offline_access";
    let is_offered = login.scopes_supported.iter().any(|supported| supported == OFFLINE);
    if is_offered && !scope.split(' ').any(|part| part == OFFLINE) { format!("{scope} {OFFLINE}") } else { scope }
}

/// Whether a login for `resource` is meant for `server`: the same origin, and the same path or one above it.
fn covers(resource: &Url, server: &Url) -> bool {
    let above = resource.path().trim_end_matches('/');
    let below = server.path().strip_prefix(above);
    resource.origin() == server.origin() && below.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The `WWW-Authenticate` header of an unauthenticated request.
async fn challenge(http: &Client, server: &Url) -> anyhow::Result<Option<String>> {
    let answer = http
        .post(server.clone())
        .timeout(Duration::from_secs(20))
        .header(header::ACCEPT, "application/json, text/event-stream")
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
        .send()
        .await
        .context("cannot reach the server")?;
    Ok(if answer.status() == StatusCode::UNAUTHORIZED { bearer_challenge(answer.headers()) } else { None })
}

fn bearer_challenge(headers: &HeaderMap) -> Option<String> {
    let values = headers.get_all(header::WWW_AUTHENTICATE).iter().filter_map(|value| value.to_str().ok());
    values.map(str::to_owned).find(|value| value.to_ascii_lowercase().contains("bearer"))
}

/// Reads `name="value"` or `name=value` from a challenge.
fn parameter(challenge: &str, name: &str) -> Option<String> {
    let start = challenge.match_indices(name).map(|(index, _)| index).find(|&index| {
        let starts_word = challenge[..index].chars().next_back().is_none_or(|before| before == ' ' || before == ',');
        starts_word && challenge[index + name.len()..].starts_with('=')
    })?;
    let value = &challenge[start + name.len() + 1..];
    let value = match value.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next(),
        None => value.split([',', ' ']).next(),
    };
    value.filter(|value| !value.is_empty()).map(str::to_owned)
}

/// Both places a document can live for an address with a path: `/.well-known/<name>/<path>` and `/.well-known/<name>`.
fn well_known(base: &Url, name: &str) -> Vec<Url> {
    let root = format!("/.well-known/{name}");
    let path = base.path().trim_end_matches('/');
    let mut places = vec![at(base, &format!("{root}{path}"))];
    if !path.is_empty() {
        places.push(at(base, &root));
    }
    places
}

fn append(base: &Url, suffix: &str) -> Url {
    at(base, &format!("{}{suffix}", base.path().trim_end_matches('/')))
}

fn origin(url: &Url) -> Url {
    at(url, "/")
}

fn at(base: &Url, path: &str) -> Url {
    let mut url = base.clone();
    url.set_path(path);
    url.set_query(None);
    url.set_fragment(None);
    url
}

/// The first place that answers with the expected document.
async fn first<T: DeserializeOwned>((http, is_public): (&Client, bool), places: impl IntoIterator<Item = Url>) -> Option<T> {
    for place in places {
        if is_public && outside::is_inside_literal(&place) {
            continue;
        }
        let request = http.get(place).timeout(Duration::from_secs(15)).header(header::ACCEPT, "application/json");
        if let Ok(answer) = request.send().await
            && answer.status().is_success()
            && let Ok(document) = util::read_at_most(answer, LARGEST_ANSWER).await
            && let Ok(document) = serde_json::from_slice(&document)
        {
            return Some(document);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_parameters_are_read_with_and_without_quotes() {
        let challenge = r#"Bearer error="invalid_token", resource_metadata="https://a.example/x", scope=mcp"#;
        assert_eq!(parameter(challenge, "resource_metadata").as_deref(), Some("https://a.example/x"));
        assert_eq!(parameter(challenge, "scope").as_deref(), Some("mcp"));
        assert_eq!(parameter(challenge, "realm"), None);
        assert_eq!(parameter(r#"Bearer x_scope="no""#, "scope"), None);
    }

    #[test]
    fn a_login_has_to_be_for_the_server_itself() {
        let server = "https://a.example/team/mcp".parse().unwrap();
        for resource in
            ["https://a.example/team/mcp", "https://a.example/team/mcp/", "https://a.example/team", "https://a.example"]
        {
            assert!(covers(&resource.parse().unwrap(), &server), "{resource}");
        }
        for resource in ["https://b.example/team/mcp", "http://a.example/team/mcp", "https://a.example/te", "https://a.example/x"]
        {
            assert!(!covers(&resource.parse().unwrap(), &server), "{resource}");
        }
    }

    #[test]
    fn documents_are_looked_for_with_and_without_the_path() {
        let places = well_known(&"https://a.example/team/mcp?x=1".parse().unwrap(), "oauth-protected-resource");
        let places: Vec<_> = places.iter().map(Url::as_str).collect();
        let expected = [
            "https://a.example/.well-known/oauth-protected-resource/team/mcp",
            "https://a.example/.well-known/oauth-protected-resource",
        ];
        assert_eq!(places, expected);
        assert_eq!(well_known(&"https://a.example/".parse().unwrap(), "x").len(), 1);
    }
}
