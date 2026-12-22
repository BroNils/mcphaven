//! Tells the person when a server stops working, wherever they read messages.

use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use anyhow::{Context, bail};
use serde_json::json;
use url::Url;

use crate::{registry::Server, state::Haven};

/// One failed check can be a hiccup. The second one comes minutes later.
const WORTH_A_MESSAGE: u32 = 2;

/// Marks a server as in need of a login, and says so if it had been working until now.
pub fn login_ended(haven: &Arc<Haven>, server: &Server) {
    let had_worked =
        server.live.credentials.load().is_some() || server.live.probe.load().as_ref().is_some_and(|probe| !probe.has_failed());
    if !server.live.set_needs_login(true) && had_worked {
        let address = haven.config.public_url.join(&format!("#/server/{}", server.spec.name));
        let address = address.map(String::from).unwrap_or_default();
        send_later(haven, format!("“{}” needs a new login: {address}", server.spec.name));
    }
}

/// Counts failed checks in a row, and reports when it is time to worry and when the worry is over.
pub fn checked(haven: &Arc<Haven>, server: &Server, problem: Option<&str>) {
    let failed = &server.live.failed_checks;
    match problem {
        // Logins have a message of their own.
        Some(_) if server.live.needs_login() => {}
        Some(problem) => {
            if failed.fetch_add(1, Ordering::Relaxed) + 1 == WORTH_A_MESSAGE {
                send_later(haven, format!("“{}” is not working: {problem}", server.spec.name));
            }
        }
        None => {
            if failed.swap(0, Ordering::Relaxed) >= WORTH_A_MESSAGE {
                send_later(haven, format!("“{}” works again.", server.spec.name));
            }
        }
    }
}

fn send_later(haven: &Arc<Haven>, message: String) {
    let Some(target) = haven.registry().notify.clone() else { return };
    let haven = Arc::clone(haven);
    tokio::spawn(async move {
        if let Err(error) = send(&haven, &target, &message).await {
            tracing::warn!("cannot send a message: {error:#}");
        }
    });
}

/// Posts a message in the form the service behind the address expects.
pub async fn send(haven: &Haven, target: &Url, message: &str) -> anyhow::Result<()> {
    let host = target.host_str().unwrap_or_default();
    let request = haven.http.post(target.clone()).timeout(Duration::from_secs(10));
    let request = match host {
        "discord.com" | "discordapp.com" => request.json(&json!({ "content": message })),
        "hooks.slack.com" | "api.telegram.org" => request.json(&json!({ "text": message })),
        _ if host.starts_with("ntfy.") => request.header("Title", "mcphaven").body(message.to_owned()),
        _ => request.json(&json!({ "source": "mcphaven", "text": message })),
    };
    // The address is a secret of its own, and errors quote it.
    let answer = request.send().await.map_err(reqwest::Error::without_url).with_context(|| format!("cannot reach {host}"))?;
    if !answer.status().is_success() {
        bail!("{host} answered {}", answer.status());
    }
    Ok(())
}
