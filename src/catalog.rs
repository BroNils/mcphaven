//! Searches the official MCP registry, so that people can pick a server instead of looking for its address.

use std::{cmp::Reverse, collections::BTreeMap, time::Duration};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{
    admin::Draft,
    registry::{LoginOptions, Transport, new_home, slug},
    state::Haven,
    util,
};

const LARGEST_ANSWER: usize = 4 * 1024 * 1024;
/// The registry sorts by name and knows no better or worse, so more is read than shown.
const PAGE: &str = "100";
const MOST_PAGES: usize = 3;
const RESULTS: usize = 20;

/// A server from the registry, ready to be added.
#[derive(Serialize)]
pub struct Entry {
    title: String,
    description: String,
    /// The registry checks that a publisher owns this name, which starts with their domain or GitHub account.
    publisher: String,
    website: Option<String>,
    draft: Draft,
    /// What the person has to fill in.
    fields: Vec<Field>,
}

#[derive(Serialize)]
struct Field {
    name: String,
    description: Option<String>,
    required: bool,
}

#[derive(Deserialize)]
struct Answer {
    servers: Vec<Listed>,
    #[serde(default)]
    metadata: Metadata,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct Listed {
    server: Described,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Described {
    name: String,
    title: Option<String>,
    #[serde(default)]
    description: String,
    website_url: Option<String>,
    #[serde(default)]
    remotes: Vec<Remote>,
    #[serde(default)]
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Remote {
    #[serde(rename = "type")]
    kind: String,
    url: String,
    #[serde(default)]
    headers: Vec<Input>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Package {
    registry_type: String,
    identifier: String,
    #[serde(default)]
    version: Option<String>,
    transport: PackageTransport,
    #[serde(default)]
    environment_variables: Vec<Input>,
    #[serde(default, rename = "packageArguments")]
    arguments: Vec<Input>,
}

#[derive(Deserialize)]
struct PackageTransport {
    #[serde(rename = "type")]
    kind: String,
}

/// A header, a variable or an argument.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    /// `named` or `positional` for arguments.
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    name: String,
    description: Option<String>,
    #[serde(default)]
    is_required: bool,
    value: Option<String>,
    default: Option<String>,
    value_hint: Option<String>,
}

pub async fn search(haven: &Haven, words: &str) -> anyhow::Result<Vec<Entry>> {
    let has_runner = haven.runner.is_some();
    let mut found = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MOST_PAGES {
        let mut address = haven.config.catalog_url.join("v0.1/servers")?;
        address.query_pairs_mut().append_pair("search", words).append_pair("version", "latest").append_pair("limit", PAGE);
        if let Some(cursor) = &cursor {
            address.query_pairs_mut().append_pair("cursor", cursor);
        }
        let answer = haven.http.get(address).timeout(Duration::from_secs(10)).send().await.context("cannot reach the catalog")?;
        let answer = util::read_at_most(answer.error_for_status()?, LARGEST_ANSWER).await?;
        let answer: Answer = serde_json::from_slice(&answer).context("the catalog sent something unexpected")?;
        found.extend(answer.servers.into_iter().filter_map(|listed| entry(listed.server, has_runner)));
        cursor = answer.metadata.next_cursor.filter(|cursor| !cursor.is_empty());
        if cursor.is_none() {
            break;
        }
    }
    found.sort_by_key(|entry| Reverse(relevance(entry, words)));
    found.truncate(RESULTS);
    Ok(found)
}

/// Whoever looks for a service most likely wants the server its maker publishes.
fn relevance(entry: &Entry, words: &str) -> u8 {
    let words = slug(words);
    let namespace = entry.publisher.split('/').next().unwrap_or_default();
    // `com.notion` belongs to notion.com, and `io.github.notion` to the account of that name.
    let owner = namespace.strip_prefix("io.github.").or_else(|| namespace.split('.').nth(1)).unwrap_or_default();
    let title = slug(&entry.title);
    match () {
        () if slug(owner) == words => 3,
        () if title == words => 2,
        () if title.contains(&words) => 1,
        () => 0,
    }
}

fn entry(server: Described, has_runner: bool) -> Option<Entry> {
    let short = server.name.rsplit('/').next().unwrap_or(&server.name).to_owned();
    let title = server.title.unwrap_or_else(|| short.clone());
    let (transport, fields) = remote(server.remotes).or_else(|| if has_runner { package(server.packages) } else { None })?;
    let name = if slug(&title).is_empty() { slug(&short) } else { slug(&title) };
    let website = server.website_url.filter(|url| url.parse::<Url>().is_ok_and(|url| matches!(url.scheme(), "https" | "http")));
    Some(Entry {
        title,
        description: server.description,
        publisher: server.name,
        website,
        draft: Draft { name, transport },
        fields,
    })
}

fn remote(remotes: Vec<Remote>) -> Option<(Transport, Vec<Field>)> {
    // Braces are places for values that differ from person to person, such as the name of a company.
    let usable = |remote: &Remote| remote.kind == "streamable-http" && !remote.url.contains('{');
    let remote = remotes.into_iter().find(usable)?;
    let (headers, fields) = inputs(remote.headers);
    Some((Transport::Http { url: remote.url.parse().ok()?, headers, client: None, login: LoginOptions::default() }, fields))
}

fn package(packages: Vec<Package>) -> Option<(Transport, Vec<Field>)> {
    let usable =
        |package: &Package| package.transport.kind == "stdio" && matches!(package.registry_type.as_str(), "npm" | "pypi");
    let package = packages.into_iter().find(usable)?;
    let version = package.version.filter(|version| !version.is_empty());
    let (command, mut args) = if package.registry_type == "npm" {
        let version = version.map(|version| format!("@{version}")).unwrap_or_default();
        ("npx", vec!["-y".to_owned(), format!("{}{version}", package.identifier)])
    } else {
        let version = version.map(|version| format!("=={version}")).unwrap_or_default();
        ("uvx", vec![format!("{}{version}", package.identifier)])
    };
    for argument in package.arguments {
        let Some(value) = argument.value.or(argument.default).or_else(|| {
            let hint = argument.value_hint.unwrap_or_else(|| argument.name.clone());
            argument.is_required.then(|| format!("<{hint}>"))
        }) else {
            continue;
        };
        args.extend((argument.kind.as_deref() == Some("named")).then_some(argument.name));
        args.push(value);
    }
    let (env, fields) = inputs(package.environment_variables);
    Some((Transport::Local { command: command.into(), args, env, home: new_home(), shared: false }, fields))
}

/// The values to start with, and what the person should know about each. Optional ones without a value are only described.
fn inputs(inputs: Vec<Input>) -> (BTreeMap<String, String>, Vec<Field>) {
    let mut values = BTreeMap::new();
    let mut fields = Vec::new();
    for input in inputs.into_iter().filter(|input| !input.name.is_empty()) {
        // `Bearer {token}` shows the form of the value, and is not one.
        let value = input.value.or(input.default).filter(|value| !value.contains('{'));
        if value.is_some() || input.is_required {
            values.insert(input.name.clone(), value.unwrap_or_default());
        }
        fields.push(Field { name: input.name, description: input.description, required: input.is_required });
    }
    (values, fields)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read(server: serde_json::Value) -> Option<Entry> {
        entry(serde_json::from_value(server).unwrap(), true)
    }

    #[test]
    fn servers_on_the_internet_are_preferred_and_keys_are_asked_for() {
        let entry = read(json!({
            "name": "com.example/thing", "title": "The Thing", "description": "Does things", "websiteUrl": "javascript:alert(1)",
            "remotes": [
                { "type": "sse", "url": "https://old.example.com" },
                { "type": "streamable-http", "url": "https://{tenant}.example.com/mcp" },
                { "type": "streamable-http", "url": "https://example.com/mcp",
                  "headers": [{ "name": "Authorization", "isRequired": true, "value": "Bearer {key}", "description": "Your key" }] },
            ],
            "packages": [{ "registryType": "npm", "identifier": "thing", "transport": { "type": "stdio" } }],
        }))
        .unwrap();
        let headers = [("Authorization".to_owned(), String::new())].into();
        let transport = Transport::Http {
            url: "https://example.com/mcp".parse().unwrap(),
            headers,
            client: None,
            login: LoginOptions::default(),
        };
        assert_eq!(entry.draft, Draft { name: "the-thing".into(), transport });
        assert_eq!((entry.fields[0].required, entry.website), (true, None));
    }

    #[test]
    fn the_maker_of_a_service_comes_first() {
        let named = |name: &str, title: &str| {
            let remotes = json!([{ "type": "streamable-http", "url": "https://a.example" }]);
            read(json!({ "name": name, "title": title, "description": "", "remotes": remotes })).unwrap()
        };
        let score = |name, title| relevance(&named(name, title), "Notion");
        assert_eq!([score("com.notion/mcp", "x"), score("io.github.notion/y", "x")], [3, 3]);
        assert_eq!(
            [score("ai.other/a", "Notion"), score("ai.other/b", "Better Notion"), score("ai.other/notion", "x")],
            [2, 1, 0]
        );
    }

    #[test]
    fn packages_become_commands() {
        let entry = read(json!({
            "name": "io.github.someone/files", "description": "",
            "packages": [
                { "registryType": "oci", "identifier": "x", "transport": { "type": "stdio" } },
                { "registryType": "pypi", "identifier": "files-mcp", "version": "1.2", "transport": { "type": "stdio" },
                  "packageArguments": [{ "type": "named", "name": "--root", "isRequired": true, "valueHint": "folder" },
                                       { "type": "named", "name": "--extra" }],
                  "environmentVariables": [{ "name": "MODE", "default": "fast" }, { "name": "DEBUG" }] },
            ],
        }))
        .unwrap();
        let Transport::Local { command, args, env, .. } = entry.draft.transport else { panic!("not a command") };
        assert_eq!((command.as_str(), args), ("uvx", ["files-mcp==1.2", "--root", "<folder>"].map(str::to_owned).to_vec()));
        assert_eq!((env.len(), &env["MODE"], entry.fields.len()), (1, &"fast".to_owned(), 2));
        assert!(read(json!({ "name": "a/b", "description": "", "remotes": [{ "type": "sse", "url": "https://x" }] })).is_none());
    }
}
