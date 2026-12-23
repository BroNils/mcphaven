//! Keeps local servers out of the network their machine is in. Other containers, a database without a password, a router
//! or a cloud's metadata service trust whoever reaches them, and a hijacked package would.

use std::process::Stdio;

use anyhow::{Context, ensure};
use tokio::{io::AsyncWriteExt, process::Command};

use super::home::FIRST_USER;

/// By user, so that the runner and the container's name service still reach everything. Answers to the login pages that
/// programs open travel over the loopback device, which stays open. A packet of a connection that the runner has not accepted
/// yet belongs to nobody, so the rule names those it is for and not the exceptions. Refusing shows a program at once that it may not.
fn rules() -> String {
    format!(
        "table inet mcphaven {{
  chain programs {{
    type filter hook output priority 0; policy accept;
    oifname \"lo\" accept
    meta skuid >= {FIRST_USER} goto internet_only
  }}
  chain internet_only {{
    ip daddr {{ 0.0.0.0/8, 10.0.0.0/8, 100.64.0.0/10, 169.254.0.0/16, 172.16.0.0/12, 192.168.0.0/16, 198.18.0.0/15, 224.0.0.0/3 }} goto refuse
    ip6 daddr {{ ::/96, ::ffff:0:0/96, 64:ff9b::/96, 2002::/16, fc00::/7, fe80::/10, ff00::/8 }} goto refuse
  }}
  chain refuse {{
    meta l4proto tcp reject with tcp reset
    reject
  }}
}}
"
    )
}

pub async fn put_up() -> anyhow::Result<()> {
    // Declared first, so that the deletion also works the first time. A restarted container may keep its network.
    let rules = format!("table inet mcphaven\ndelete table inet mcphaven\n{}", rules());
    let mut nft = Command::new("nft").args(["-f", "-"]).stdin(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    nft.stdin.take().context("no way to talk to nft")?.write_all(rules.as_bytes()).await?;
    let done = nft.wait_with_output().await?;
    ensure!(done.status.success(), "nft: {}", String::from_utf8_lossy(&done.stderr).trim());
    Ok(())
}
