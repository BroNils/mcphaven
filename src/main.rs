use std::path::Path;

use clap::Parser;
use mcphaven::config::{Cli, Command};
use tracing_subscriber::EnvFilter;

// musl's allocator is slow under contention, and the release image is a static musl build.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "mcphaven=info".into()))
        .compact()
        .init();
    let mut words: Vec<_> = std::env::args_os().collect();
    // The runner's image has this program a second time, under the name with which others open a browser.
    if words.first().is_some_and(|name| Path::new(name).file_name().is_some_and(|name| name == "xdg-open")) {
        words.insert(1, "open".into());
    }
    match Cli::parse_from(words).command {
        Command::Serve(config) => mcphaven::serve::run(config).await,
        Command::Runner(config) => mcphaven::runner::run(config).await,
        Command::Browser(config) => mcphaven::browser::run(config).await,
        Command::Open { page } => mcphaven::runner::open(&page).await,
        Command::Healthcheck { url } => {
            reqwest::get(url).await?.error_for_status()?;
            Ok(())
        }
    }
}
