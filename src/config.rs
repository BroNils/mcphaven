use std::{net::SocketAddr, path::PathBuf, time::Duration};

use clap::{Args, Parser, Subcommand};
use url::Url;

#[derive(Parser)]
#[command(version, about)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant, reason = "there is exactly one")]
pub enum Command {
    /// Run the gateway and its dashboard.
    Serve(ServeConfig),
    /// Run local (stdio) servers for a gateway. Belongs in its own container.
    Runner(RunnerConfig),
    /// Run a browser that is shown in the dashboard, for logins of local servers. Belongs in its own container.
    Browser(BrowserConfig),
    /// Show a page in the dashboard. What local servers get when they call `xdg-open`.
    #[command(hide = true)]
    Open { page: String },
    /// Exit 0 when the URL answers with a success status. For container health checks.
    Healthcheck { url: String },
}

#[derive(Args, Clone)]
pub struct ServeConfig {
    #[arg(long, env = "MCPHAVEN_LISTEN", default_value = "0.0.0.0:8080")]
    pub listen: SocketAddr,
    /// Address people and MCP clients use, for example <https://mcp.example.com>.
    #[arg(long, env = "MCPHAVEN_PUBLIC_URL")]
    pub public_url: Url,
    /// Folder for the encrypted state file.
    #[arg(long, env = "MCPHAVEN_DATA_DIR", default_value = "/data")]
    pub data_dir: PathBuf,
    /// Encrypts the state file. Losing it means logging in to every server again.
    #[arg(long, env = "MCPHAVEN_SECRET", hide_env_values = true, value_parser = long_enough::<32>)]
    pub secret: String,
    #[arg(long, env = "MCPHAVEN_PASSWORD", hide_env_values = true, value_parser = long_enough::<8>)]
    pub password: String,
    /// Address of `mcphaven runner`. Without it only HTTP servers can be added.
    #[arg(long, env = "MCPHAVEN_RUNNER_URL", requires = "runner_token")]
    pub runner_url: Option<Url>,
    #[arg(long, env = "MCPHAVEN_RUNNER_TOKEN", hide_env_values = true)]
    pub runner_token: Option<String>,
    /// Address of `mcphaven browser`. Without it, people log in to local servers with their own browser only.
    #[arg(long, env = "MCPHAVEN_BROWSER_URL", requires = "browser_token")]
    pub browser_url: Option<Url>,
    #[arg(long, env = "MCPHAVEN_BROWSER_TOKEN", hide_env_values = true)]
    pub browser_token: Option<String>,
    /// The MCP registry that the dashboard searches.
    #[arg(long, env = "MCPHAVEN_CATALOG_URL", default_value = "https://registry.modelcontextprotocol.io/")]
    pub catalog_url: Url,
    #[arg(long, env = "MCPHAVEN_NPM_URL", default_value = "https://registry.npmjs.org/")]
    pub npm_url: Url,
    #[arg(long, env = "MCPHAVEN_PYPI_URL", default_value = "https://pypi.org/")]
    pub pypi_url: Url,
    /// Days a version of a package has to be out before it is offered. Hijacked releases are usually found sooner.
    #[arg(long, env = "MCPHAVEN_PACKAGE_AGE", default_value = "3")]
    pub package_age: u64,
    /// Let the password in even if the settings allow passkeys only. For when the passkeys are lost.
    #[arg(long, env = "MCPHAVEN_ALLOW_PASSWORD")]
    pub allow_password: bool,
}

#[derive(Args, Clone)]
pub struct BrowserConfig {
    #[arg(long, env = "MCPHAVEN_LISTEN", default_value = "0.0.0.0:8082")]
    pub listen: SocketAddr,
    #[arg(long, env = "MCPHAVEN_BROWSER_TOKEN", hide_env_values = true, value_parser = long_enough::<32>)]
    pub token: String,
    /// The Chromium to run.
    #[arg(long, env = "MCPHAVEN_CHROMIUM", default_value = "chromium")]
    pub chromium: PathBuf,
}

#[derive(Args, Clone)]
pub struct RunnerConfig {
    #[arg(long, env = "MCPHAVEN_LISTEN", default_value = "0.0.0.0:8081")]
    pub listen: SocketAddr,
    #[arg(long, env = "MCPHAVEN_RUNNER_TOKEN", hide_env_values = true, value_parser = long_enough::<32>)]
    pub token: String,
    /// Stop a local server after this many seconds without a request. The next request starts it again.
    #[arg(long, env = "MCPHAVEN_IDLE_SECONDS", default_value = "1800", value_parser = seconds)]
    pub idle: Duration,
    /// Processes of all local servers together. Every client gets one of its own for each server it uses.
    #[arg(long, env = "MCPHAVEN_MAX_PROCESSES", default_value = "12")]
    pub max_processes: usize,
    /// Whether local servers may reach the network this machine is in. `false` takes the right to change the container's
    /// network, so nothing is done about it unless asked.
    #[arg(long, env = "MCPHAVEN_LOCAL_NETWORK")]
    pub local_network: Option<bool>,
    /// Folder for the files of local servers. Each gets its own, and as root also a user of its own.
    #[arg(long, env = "MCPHAVEN_PROGRAMS_DIR", default_value = "/programs")]
    pub programs_dir: PathBuf,
}

impl ServeConfig {
    /// Allowed, because it is the owner's decision, but worth a word.
    pub fn has_short_password(&self) -> bool {
        self.password.chars().count() < 12
    }
}

fn long_enough<const MIN: usize>(value: &str) -> Result<String, String> {
    if value.len() < MIN {
        return Err(format!("must be at least {MIN} characters"));
    }
    Ok(value.to_owned())
}

fn seconds(value: &str) -> Result<Duration, String> {
    value.parse().map(Duration::from_secs).map_err(|error| format!("{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_passwords_are_noted_and_very_short_ones_refused() {
        let read = |password: &str| {
            let secret = "s".repeat(32);
            let words = ["mcphaven", "serve", "--public-url", "https://a.example", "--secret", &secret, "--password", password];
            match Cli::try_parse_from(words).ok()?.command {
                Command::Serve(config) => Some(config.has_short_password()),
                _ => None,
            }
        };
        assert_eq!([read("1234567"), read("1234567890"), read("123456789012")], [None, Some(true), Some(false)]);
    }
}
