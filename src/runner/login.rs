//! Logins of local programs. Such a program wants to open a page in the person's browser and then waits on `localhost`
//! for the browser to come back. Here is no browser, so the page is remembered and shown in the dashboard, and the
//! request to `localhost` is made from here.

use std::{env, time::Duration};

use anyhow::{Context, bail, ensure};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, header};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, redirect};
use url::{Host, Url};

use super::client::{LocalAnswer, LocalRequest};
use crate::util;

/// Tells a program where to report the page it wants to open.
pub const VARIABLE: &str = "MCPHAVEN_OPEN";
const LARGEST_PAGE: usize = 8 * 1024 * 1024;
const PASSED_BACK: [HeaderName; 4] = [header::CONTENT_TYPE, header::LOCATION, header::SET_COOKIE, header::CACHE_CONTROL];

/// What the runner's image installs as `xdg-open`, the command with which programs open a browser on Linux.
pub async fn open(page: &str) -> anyhow::Result<()> {
    let target = env::var(VARIABLE).context("not started by mcphaven")?;
    Client::new().post(target).body(page.to_owned()).send().await?.error_for_status()?;
    Ok(())
}

pub fn page(text: &str) -> Option<Url> {
    text.trim().parse::<Url>().ok().filter(|url| matches!(url.scheme(), "https" | "http"))
}

/// Many programs only print the page. This finds it in a line of their output.
pub fn page_in(line: &str) -> Option<Url> {
    const WORDS: [&str; 9] =
        ["auth", "oauth", "oauth2", "authorize", "authenticate", "authentication", "login", "signin", "consent"];
    let start = line.find("https://")?;
    let end = line[start..].find(|c: char| c.is_whitespace() || "\"'<>`\u{1b}".contains(c)).map_or(line.len(), |end| start + end);
    let lower = line.to_lowercase();
    let page = page(line[start..end].trim_end_matches(['.', ',', ')', ']']))?;
    let words: Vec<_> = lower.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect();
    let is_login =
        words.iter().any(|word| WORDS.contains(word)) || words.windows(2).any(|two| matches!(two, ["log" | "sign", "in"]));
    is_login.then_some(page)
}

/// Makes a request to a page that a program offers on `localhost`.
pub async fn request(request: LocalRequest, own_port: u16) -> anyhow::Result<LocalAnswer> {
    let local = match request.url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    };
    ensure!(local && request.url.scheme() == "http", "this is not an address on localhost");
    if request.url.port_or_known_default() == Some(own_port) {
        bail!("nothing for programs is at this address");
    }
    let mut headers = HeaderMap::new();
    for (name, value) in request.headers {
        headers.insert(HeaderName::try_from(name)?, HeaderValue::try_from(value)?);
    }
    let http = Client::builder().redirect(redirect::Policy::none()).timeout(Duration::from_secs(20)).build()?;
    let method = Method::from_bytes(request.method.as_bytes())?;
    let body = STANDARD.decode(request.body)?;
    let answer = http.request(method, request.url).headers(headers).body(body).send().await;
    let answer = answer.map_err(reqwest::Error::without_url).context("the program does not listen there any more")?;
    let status = answer.status().as_u16();
    let kept = answer.headers().iter().filter(|(name, _)| PASSED_BACK.contains(name));
    let headers = kept.filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned()))).collect();
    let body = STANDARD.encode(util::read_at_most(answer, LARGEST_PAGE).await?);
    Ok(LocalAnswer { status, headers, body })
}

#[cfg(test)]
mod tests {
    use super::page_in;

    #[test]
    fn login_pages_are_found_in_what_programs_print() {
        let found = |line| page_in(line).map(String::from);
        assert_eq!(found("Please authorize: \u{1b}[4mhttps://a.example/x?y=1\u{1b}[0m"), Some("https://a.example/x?y=1".into()));
        assert_eq!(found("Open (https://a.example/device), then log in."), Some("https://a.example/device".into()));
        assert_eq!(found("Documentation: https://a.example/docs"), None);
        assert_eq!(found("Warning: https://a.example/issues/1, reported by the author"), None);
        assert_eq!(found("Login required"), None);
    }
}
