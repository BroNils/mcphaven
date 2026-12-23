//! Reads what people find in the documentation of an MCP server: an address, a command, or a configuration file.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::registry::{LoginOptions, Transport, new_home, slug};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Draft {
    pub name: String,
    #[serde(flatten)]
    pub transport: Transport,
}

const EXPECTED: &str =
    "Paste the address of a server, a command that starts with npx or uvx, or the JSON from its documentation.";

pub fn read(text: &str) -> Result<Vec<Draft>, String> {
    let text = text.trim();
    let drafts = if text.starts_with('{') || text.starts_with('"') {
        read_json(text)?
    } else if let Ok(url) = text.parse::<Url>().map_err(drop).and_then(|url| if url.has_host() { Ok(url) } else { Err(()) }) {
        vec![from_url(url)?]
    } else {
        vec![read_command(text)?]
    };
    if drafts.is_empty() { Err(EXPECTED.into()) } else { Ok(drafts) }
}

fn from_url(url: Url) -> Result<Draft, String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err("The address has to start with https://.".into());
    }
    let transport = Transport::Http { headers: BTreeMap::new(), client: None, login: LoginOptions::default(), url };
    Ok(Draft { name: suggest_name(&transport), transport })
}

fn read_json(text: &str) -> Result<Vec<Draft>, String> {
    // Documentation often shows only the inside of the file: `"name": { ... }`.
    let parsed = serde_json::from_str(text)
        .or_else(|error| serde_json::from_str(&format!("{{{}}}", text.trim_end_matches(','))).map_err(|_| error));
    let Value::Object(mut root) = parsed.map_err(|error| format!("This JSON is incomplete or has a mistake: {error}."))? else {
        return Err(EXPECTED.into());
    };
    for wrapper in ["mcp", "mcpServers", "servers", "context_servers"] {
        if let Some(Value::Object(inner)) = root.remove(wrapper) {
            root = inner;
        }
    }
    if let Some(transport) = read_entry(&root) {
        return Ok(vec![Draft { name: suggest_name(&transport), transport }]);
    }
    let entries =
        root.iter().filter_map(|(name, entry)| Some(Draft { name: slug(name), transport: read_entry(entry.as_object()?)? }));
    Ok(entries.collect())
}

fn read_entry(entry: &Map<String, Value>) -> Option<Transport> {
    let texts = |field: &str| -> BTreeMap<String, String> {
        let values = entry.get(field).and_then(Value::as_object).into_iter().flatten();
        values.map(|(name, value)| (name.clone(), value.as_str().map_or_else(|| value.to_string(), str::to_owned))).collect()
    };
    if let Some(url) = ["url", "serverUrl", "httpUrl"].iter().find_map(|field| entry.get(*field)?.as_str()?.parse().ok()) {
        return Some(Transport::Http { url, headers: texts("headers"), client: None, login: LoginOptions::default() });
    }
    // Some clients write the command and its arguments as one list.
    let mut words: Vec<String> = match entry.get("command")? {
        Value::String(command) => vec![command.clone()],
        Value::Array(words) => words.iter().filter_map(|word| word.as_str().map(str::to_owned)).collect(),
        _ => return None,
    };
    let args = entry.get("args").and_then(Value::as_array).into_iter().flatten();
    words.extend(args.filter_map(|word| word.as_str().map(str::to_owned)));
    let env = if entry.contains_key("env") { texts("env") } else { texts("environment") };
    local(words, env)
}

/// `npx -y package`, with variables in front if needed, or a whole `claude mcp add ...` line.
fn read_command(text: &str) -> Result<Draft, String> {
    let joined = text.replace("\\\n", " ");
    let words = shlex::split(&joined).ok_or("A quotation mark is missing in this command.")?;
    let words: Vec<String> = words.into_iter().skip_while(|word| word == "$").collect();
    if let [client, mcp, add, rest @ ..] = words.as_slice()
        && (client.as_str(), mcp.as_str(), add.as_str()) == ("claude", "mcp", "add")
    {
        return read_claude_command(rest);
    }
    let is_variable = |word: &&String| {
        word.split_once('=')
            .is_some_and(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    };
    let variables = words.iter().take_while(is_variable).count();
    let env = words[..variables]
        .iter()
        .filter_map(|word| word.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let words = words[variables..].to_vec();
    let known =
        words.first().is_some_and(|word| ["npx", "uvx", "node", "python", "python3", "bunx", "uv"].contains(&word.as_str()));
    let transport = if known { local(words, env) } else { None };
    let transport = transport.ok_or(EXPECTED)?;
    Ok(Draft { name: suggest_name(&transport), transport })
}

fn read_claude_command(words: &[String]) -> Result<Draft, String> {
    let (mut headers, mut env, mut plain) = (BTreeMap::new(), BTreeMap::new(), Vec::new());
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--" => {
                plain.extend(words.by_ref().cloned());
            }
            "-H" | "--header" => {
                let (name, value) =
                    words.next().and_then(|header| header.split_once(':')).ok_or("A header needs the form “Name: value”.")?;
                headers.insert(name.trim().to_owned(), value.trim().to_owned());
            }
            "-e" | "--env" => {
                let (name, value) =
                    words.next().and_then(|variable| variable.split_once('=')).ok_or("A variable needs the form NAME=value.")?;
                env.insert(name.to_owned(), value.to_owned());
            }
            "-t" | "--transport" | "-s" | "--scope" => {
                words.next();
            }
            // Options belong to `claude` only until the server's name and command begin.
            option if option.starts_with('-') && plain.len() < 2 => {}
            _ => plain.push(word.clone()),
        }
    }
    let [name, target, ..] = plain.as_slice() else { return Err(EXPECTED.into()) };
    let transport = match target.parse::<Url>() {
        Ok(url) if url.has_host() => Transport::Http { url, headers, client: None, login: LoginOptions::default() },
        _ => local(plain[1..].to_vec(), env).ok_or(EXPECTED)?,
    };
    Ok(Draft { name: slug(name), transport })
}

fn local(mut words: Vec<String>, env: BTreeMap<String, String>) -> Option<Transport> {
    // Configurations written for Windows wrap the real command.
    if words.len() > 2 && words[0].eq_ignore_ascii_case("cmd") && words[1].eq_ignore_ascii_case("/c") {
        words.drain(..2);
    }
    if words.is_empty() {
        return None;
    }
    let command = words.remove(0);
    // Without -y, npx asks before it installs anything, and nobody is there to answer.
    if command == "npx" && !words.iter().any(|word| word == "-y" || word == "--yes") {
        words.insert(0, "-y".into());
    }
    Some(Transport::Local { command, args: words, env, home: new_home(), shared: false })
}

fn suggest_name(transport: &Transport) -> String {
    let name = match transport {
        Transport::Http { url, .. } => {
            let host = url.host_str().unwrap_or_default();
            let labels: Vec<_> = host.split('.').filter(|label| !["mcp", "www", "api", "server"].contains(label)).collect();
            labels.first().copied().unwrap_or(host).to_owned()
        }
        Transport::Local { args, command, .. } => {
            let package = args.iter().find(|word| !word.starts_with('-')).unwrap_or(command);
            let package = package.rsplit('/').next().unwrap_or(package);
            package.split(['@', '=']).next().unwrap_or(package).to_owned()
        }
    };
    let name = slug(&name);
    let short =
        name.trim_start_matches("server-").trim_start_matches("mcp-").trim_end_matches("-mcp").trim_end_matches("-server");
    if short.is_empty() { name } else { short.trim_start_matches("server-").trim_end_matches("-mcp").to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http(url: &str, headers: &[(&str, &str)]) -> Transport {
        let headers = headers.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        Transport::Http { url: url.parse().unwrap(), headers, client: None, login: LoginOptions::default() }
    }

    fn program(words: &[&str], env: &[(&str, &str)]) -> Transport {
        let env = env.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        let args = words[1..].iter().map(|word| (*word).to_owned()).collect();
        Transport::Local { command: words[0].into(), args, env, home: String::new(), shared: false }
    }

    /// Folder names are random, so they are left out of the comparison.
    fn read(text: &str) -> Result<Vec<Draft>, String> {
        let mut drafts = super::read(text)?;
        for draft in &mut drafts {
            if let Transport::Local { home, .. } = &mut draft.transport {
                assert!(!std::mem::take(home).is_empty());
            }
        }
        Ok(drafts)
    }

    #[track_caller]
    fn check(text: &str, name: &str, transport: Transport) {
        assert_eq!(read(text), Ok(vec![Draft { name: name.into(), transport }]));
    }

    #[test]
    fn addresses() {
        check(" https://mcp.subframe.com/mcp\n", "subframe", http("https://mcp.subframe.com/mcp", &[]));
        check("https://mcp.grep.app", "grep", http("https://mcp.grep.app", &[]));
        assert!(read("ftp://example.com").unwrap_err().contains("https://"));
    }

    #[test]
    fn commands() {
        check("npx awwwards-mcp", "awwwards", program(&["npx", "-y", "awwwards-mcp"], &[]));
        check(
            "$ TOKEN='a b' uvx mcp-server-fetch==1.0",
            "fetch",
            program(&["uvx", "mcp-server-fetch==1.0"], &[("TOKEN", "a b")]),
        );
        let thinking = ["npx", "-y", "@modelcontextprotocol/server-sequential-thinking@latest"];
        check(&thinking.join(" "), "sequential-thinking", program(&thinking, &[]));
    }

    #[test]
    fn claude_commands() {
        let line = "claude mcp add --transport http linear https://mcp.linear.app/mcp \\\n  --header \"X-Key: 1\"";
        check(line, "linear", http("https://mcp.linear.app/mcp", &[("X-Key", "1")]));
        let line = "claude mcp add air -s user --env KEY=x -- npx -y airtable-mcp-server --flag";
        check(line, "air", program(&["npx", "-y", "airtable-mcp-server", "--flag"], &[("KEY", "x")]));
    }

    #[test]
    fn configuration_files() {
        let whole = r#"{ "mcpServers": {
            "Context7": { "type": "http", "url": "https://mcp.context7.com/mcp", "headers": { "KEY": "x" } },
            "files": { "command": "cmd", "args": ["/c", "npx", "-y", "files-mcp"], "env": { "PORT": 80 } } } }"#;
        let drafts = read(whole).unwrap();
        assert_eq!(
            drafts[0],
            Draft { name: "context7".into(), transport: http("https://mcp.context7.com/mcp", &[("KEY", "x")]) }
        );
        assert_eq!(drafts[1], Draft { name: "files".into(), transport: program(&["npx", "-y", "files-mcp"], &[("PORT", "80")]) });

        check(r#""grep": { "url": "https://mcp.grep.app" },"#, "grep", http("https://mcp.grep.app", &[]));
        check(r#"{ "command": ["uvx", "thing-mcp"] }"#, "thing", program(&["uvx", "thing-mcp"], &[]));
    }

    #[test]
    fn nonsense_gets_a_helpful_answer() {
        for text in ["", "hello there", "{}", "rm -rf /"] {
            assert_eq!(read(text), Err(EXPECTED.into()), "{text}");
        }
        assert!(read(r#"{"mcpServers": {"#).unwrap_err().contains("JSON"));
    }
}
