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
    #[arg(long, env = "MCPHAVEN_PASSWORD", hide_env_values = true, value_parser = long_enough::<12>)]
    pub password: String,
    /// Address of `mcphaven runner`. Without it only HTTP servers can be added.
    #[arg(long, env = "MCPHAVEN_RUNNER_URL", requires = "runner_token")]
    pub runner_url: Option<Url>,
    #[arg(long, env = "MCPHAVEN_RUNNER_TOKEN", hide_env_values = true)]
    pub runner_token: Option<String>,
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
