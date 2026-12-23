//! Versions of the packages behind local servers. `npx` and `uvx` take whatever is newest when they start, so a hijacked
//! release would run at once. The gateway writes the version into the command and leaves the change to the person.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, bail};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{registry::Transport, state::Haven, util};

const LARGEST_ANSWER: usize = 32 * 1024 * 1024;
const DAY: u64 = 24 * 60 * 60;

/// A newer version of a server's package.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Update {
    /// What the command names now. Missing when it takes the newest version at every start.
    pub current: Option<String>,
    pub version: String,
    /// Unix time.
    pub published: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Npm,
    PyPi,
}

/// The package in a command such as `npx -y some-mcp@1.2.3`.
#[derive(Debug, PartialEq)]
struct Package<'a> {
    source: Source,
    /// Which of the arguments names it, and what stands before the name there.
    argument: usize,
    prefix: &'a str,
    name: &'a str,
    version: Option<&'a str>,
}

impl<'a> Package<'a> {
    fn of(command: &str, args: &'a [String]) -> Option<Self> {
        let (source, option, short) = match command.rsplit('/').next()? {
            "npx" => (Source::Npm, "--package", "-p"),
            "uvx" => (Source::PyPi, "--from", "--from"),
            _ => return None,
        };
        let mut words = args.iter().enumerate();
        while let Some((index, word)) = words.next() {
            if word == option || word == short {
                let (argument, name) = words.next()?;
                return Self::named(source, argument, "", name);
            }
            if let Some(name) = word.strip_prefix(option).and_then(|rest| rest.strip_prefix('=')) {
                return Self::named(source, index, &word[..=option.len()], name);
            }
            match word.as_str() {
                // The only options that are common and take no value.
                "-y" | "--yes" | "-q" | "--quiet" | "--no-cache" => {}
                word if word.starts_with('-') => return None,
                word => return Self::named(source, index, "", word),
            }
        }
        None
    }

    fn named(source: Source, argument: usize, prefix: &'a str, text: &'a str) -> Option<Self> {
        let is_name = |name: &str| {
            let allowed = |c: char| c.is_ascii_alphanumeric() || "-_.[]".contains(c) || source == Source::Npm && "@/".contains(c);
            !name.is_empty() && name.chars().all(allowed) && !name.contains("..")
        };
        // The first `@` belongs to the scope in `@scope/name`.
        let at = text.get(1..).and_then(|rest| rest.find('@')).map(|at| at + 1);
        let (name, version) = match (source, text.split_once("==")) {
            (Source::PyPi, Some((name, version))) => (name, Some(version)),
            _ => at.map_or((text, None), |at| (&text[..at], Some(&text[at + 1..]))),
        };
        // Anything else is a range, a file or an address, which the person chose on purpose.
        let is_version = |version: &str| {
            version.starts_with(|c: char| c.is_ascii_digit()) && !version.contains([' ', '<', '>', '|', '*', ','])
        };
        let version = version.filter(|version| *version != "latest");
        let is_path = source == Source::Npm && name.contains('/') && !name.starts_with('@');
        (is_name(name) && !is_path && version.is_none_or(is_version)).then_some(Self { source, argument, prefix, name, version })
    }

    fn with(&self, version: &str) -> String {
        let sign = if self.source == Source::Npm { "@" } else { "==" };
        format!("{}{}{sign}{version}", self.prefix, self.name)
    }
}

/// The transport with another version of its package.
pub fn at_version(transport: &Transport, version: &str) -> Option<Transport> {
    let Transport::Local { command, args, .. } = transport else { return None };
    let package = Package::of(command, args)?;
    let (argument, word) = (package.argument, package.with(version));
    let mut transport = transport.clone();
    if let Transport::Local { args, .. } = &mut transport {
        args[argument] = word;
    }
    Some(transport)
}

/// The version the command names, and the newest one that has been out for a while.
pub async fn look(haven: &Haven, transport: &Transport) -> anyhow::Result<Option<Update>> {
    let Transport::Local { command, args, .. } = transport else { return Ok(None) };
    let Some(package) = Package::of(command, args) else { return Ok(None) };
    let before = util::now().saturating_sub(haven.config.package_age * DAY);
    let (version, published) = newest(haven, &package, before).await?;
    Ok(Some(Update { current: package.version.map(str::to_owned), version, published }))
}

impl Update {
    pub fn is_news(&self) -> bool {
        match (&self.current, Version::parse(&self.version)) {
            (None, _) => true,
            // The person may have chosen a version that is newer than what counts as settled.
            (Some(current), Ok(new)) => Version::parse(current).map_or(*current != self.version, |current| current < new),
            (Some(current), Err(_)) => *current != self.version,
        }
    }
}

async fn newest(haven: &Haven, package: &Package<'_>, before: u64) -> anyhow::Result<(String, u64)> {
    let name = package.name.split('[').next().unwrap_or_default();
    let address = match package.source {
        Source::Npm => haven.config.npm_url.join(&name.replace('/', "%2f"))?,
        Source::PyPi => haven.config.pypi_url.join(&format!("pypi/{name}/json"))?,
    };
    let answer = haven.outside.get(address).timeout(Duration::from_secs(20)).send().await.context("cannot reach the registry")?;
    let answer = util::read_at_most(answer.error_for_status().map_err(reqwest::Error::without_url)?, LARGEST_ANSWER).await?;
    let found = match package.source {
        Source::Npm => newest_npm(&serde_json::from_slice(&answer)?, before),
        Source::PyPi => newest_pypi(&serde_json::from_slice(&answer)?, before),
    };
    let Some(found) = found else { bail!("no version of {name} is old enough") };
    Ok(found)
}

#[derive(Deserialize)]
struct NpmPackage {
    #[serde(rename = "dist-tags")]
    tags: std::collections::BTreeMap<String, String>,
    time: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    versions: std::collections::BTreeMap<String, Value>,
}

fn newest_npm(package: &NpmPackage, before: u64) -> Option<(String, u64)> {
    let latest = Version::parse(package.tags.get("latest")?).ok()?;
    let versions = package.versions.iter().filter(|(_, about)| about["deprecated"].is_null()).filter_map(|(version, _)| {
        let published = util::timestamp(package.time.get(version)?)?;
        let version = Version::parse(version).ok()?;
        // Not above what its makers call the latest, which may still be a test.
        (published <= before && version.pre.is_empty() && version <= latest).then_some((version, published))
    });
    versions.max().map(|(version, published)| (version.to_string(), published))
}

fn newest_pypi(package: &Value, before: u64) -> Option<(String, u64)> {
    let versions = package["releases"].as_object()?.iter().filter_map(|(version, files)| {
        // Letters mark versions for testing: `1.0rc1`, `1.0.dev2`.
        let is_final = version.chars().all(|c| c.is_ascii_digit() || c == '.') || version.contains(".post");
        let files = files.as_array()?;
        let published = files
            .iter()
            .filter(|file| file["yanked"] != true)
            .filter_map(|file| util::timestamp(file["upload_time_iso_8601"].as_str()?))
            .max()?;
        (is_final && published <= before).then_some((published, version.clone()))
    });
    versions.max().map(|(published, version)| (version, published))
}

/// Asks once a day whether there is something newer.
pub async fn look_for_updates(haven: &Arc<Haven>) {
    let servers: Vec<_> = haven.registry().servers.values().filter(|server| server.spec.enabled).cloned().collect();
    for server in servers {
        match look(haven, &server.spec.transport).await {
            Ok(update) => server.live.update.store(update.map(Arc::new)),
            Err(error) => tracing::info!(server = server.spec.name, "cannot look for a newer version: {error:#}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read(line: &str) -> Option<(String, Option<String>, String)> {
        let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
        let package = Package::of(&words[0], &words[1..])?;
        Some((package.name.into(), package.version.map(Into::into), package.with("9.9")))
    }

    #[test]
    fn packages_are_found_in_commands() {
        let found = |name: &str, version: Option<&str>, word: &str| Some((name.into(), version.map(Into::into), word.into()));
        assert_eq!(read("npx -y some-mcp"), found("some-mcp", None, "some-mcp@9.9"));
        assert_eq!(read("npx -y @a/b@1.2.3 --flag x"), found("@a/b", Some("1.2.3"), "@a/b@9.9"));
        assert_eq!(read("npx --yes @a/b@latest"), found("@a/b", None, "@a/b@9.9"));
        assert_eq!(read("npx -y --package=c@1.0.0 run"), found("c", Some("1.0.0"), "--package=c@9.9"));
        assert_eq!(read("npx -p c run"), found("c", None, "c@9.9"));
        assert_eq!(read("uvx tool==1.0 --x"), found("tool", Some("1.0"), "tool==9.9"));
        assert_eq!(read("uvx tool[cli]@1.0"), found("tool[cli]", Some("1.0"), "tool[cli]==9.9"));
        assert_eq!(read("uvx --from pkg tool"), found("pkg", None, "pkg==9.9"));
        for other in
            ["npx -y a@^1", "npx -y github:a/b", "npx -y a/b", "npx --odd a", "node a.js", "uvx git+https://x", "npx -y ../a"]
        {
            assert_eq!(read(other), None, "{other}");
        }
    }

    #[test]
    fn versions_have_to_settle_first() {
        let package = serde_json::from_value(json!({
            "dist-tags": { "latest": "1.3.0", "next": "2.0.0" },
            "versions": { "1.1.0": {}, "1.2.0": {}, "1.2.1": { "deprecated": "broken" }, "1.3.0": {}, "1.4.0-beta": {}, "2.0.0": {} },
            "time": { "1.1.0": "1970-01-02T00:00:00.000Z", "1.2.0": "1970-01-03T00:00:00.000Z", "1.2.1": "1970-01-03T00:00:00.000Z",
                      "1.3.0": "1970-01-09T00:00:00.000Z", "1.4.0-beta": "1970-01-03T00:00:00.000Z", "2.0.0": "1970-01-03T00:00:00.000Z" },
        }));
        let package = package.unwrap();
        assert_eq!(newest_npm(&package, 5 * DAY), Some(("1.2.0".into(), 2 * DAY)));
        assert_eq!(newest_npm(&package, 9 * DAY), Some(("1.3.0".into(), 8 * DAY)));
        assert_eq!(newest_npm(&package, 0), None);

        let file = |day: u32, yanked: bool| json!([{ "upload_time_iso_8601": format!("1970-01-0{day}T00:00:00.123456Z"), "yanked": yanked }]);
        let package = json!({ "releases": { "0.9": file(2, false), "0.10": file(3, false), "0.11": file(4, true), "1.0rc1": file(4, false), "1.0": file(8, false), "0": [] } });
        assert_eq!(newest_pypi(&package, 5 * DAY), Some(("0.10".into(), 2 * DAY)));
    }

    #[test]
    fn only_newer_versions_are_news() {
        let update = |current: Option<&str>| Update { current: current.map(Into::into), version: "1.10.0".into(), published: 0 };
        assert!(update(None).is_news() && update(Some("1.9.0")).is_news());
        assert!(!update(Some("1.10.0")).is_news() && !update(Some("2.0.0")).is_news());
    }
}
