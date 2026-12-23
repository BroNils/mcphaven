use std::{collections::BTreeMap, time::Duration};

use anyhow::{Context, bail};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::gateway::Target;

const PATIENCE: Duration = Duration::from_secs(25);

/// How to start a local server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Definition {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Name of the folder it keeps its files in.
    pub home: String,
    /// Whether all clients use one process.
    #[serde(default)]
    pub shared: bool,
}

/// How a program is doing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Status {
    /// The page on which it wants the person to log in.
    pub login: Option<String>,
    pub processes: usize,
}

/// A request to a page that a program offers on `localhost`, typically the end of a login.
#[derive(Debug, Serialize, Deserialize)]
pub struct LocalRequest {
    #[serde(default = "get")]
    pub method: String,
    pub url: Url,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Base64.
    #[serde(default)]
    pub body: String,
}

fn get() -> String {
    "GET".into()
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LocalAnswer {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    /// Base64.
    pub body: String,
}

pub type Programs = BTreeMap<String, Definition>;

/// The gateway's side of the connection to the runner.
pub struct RunnerClient {
    url: Url,
    headers: HeaderMap,
    http: Client,
}

impl RunnerClient {
    pub fn new(url: Url, token: &str, http: Client) -> anyhow::Result<Self> {
        let mut authorization = HeaderValue::try_from(format!("Bearer {token}")).context("unusable runner token")?;
        authorization.set_sensitive(true);
        Ok(Self { url, headers: [(header::AUTHORIZATION, authorization)].into_iter().collect(), http })
    }

    pub fn target(&self, name: &str) -> anyhow::Result<Target> {
        Ok(Target { url: self.url.join(&format!("mcp/{name}"))?, headers: self.headers.clone() })
    }

    pub async fn replace(&self, programs: &Programs) -> anyhow::Result<()> {
        let request = self.http.put(self.url.join("programs")?).timeout(PATIENCE).json(programs);
        self.send(request).await.map(drop)
    }

    pub async fn log(&self, name: &str) -> anyhow::Result<Vec<String>> {
        let request = self.http.get(self.url.join(&format!("programs/{name}/log"))?).timeout(PATIENCE);
        Ok(self.send(request).await?.json().await?)
    }

    pub async fn restart(&self, name: &str) -> anyhow::Result<()> {
        let request = self.http.post(self.url.join(&format!("programs/{name}/restart"))?).timeout(PATIENCE);
        self.send(request).await.map(drop)
    }

    /// How all programs are doing, by name.
    pub async fn status(&self) -> anyhow::Result<BTreeMap<String, Status>> {
        let request = self.http.get(self.url.join("status")?).timeout(Duration::from_secs(2));
        Ok(self.send(request).await?.json().await?)
    }

    pub async fn forget_login(&self, name: &str) -> anyhow::Result<()> {
        let request = self.http.delete(self.url.join(&format!("programs/{name}/login"))?).timeout(PATIENCE);
        self.send(request).await.map(drop)
    }

    /// Lets the runner make a request, because `localhost` means its container there.
    pub async fn local(&self, name: &str, request: &LocalRequest) -> anyhow::Result<LocalAnswer> {
        let request = self.http.post(self.url.join(&format!("programs/{name}/local"))?).timeout(PATIENCE).json(request);
        Ok(self.send(request).await?.json().await?)
    }

    pub async fn remove_home(&self, home: &str) -> anyhow::Result<()> {
        let request = self.http.delete(self.url.join(&format!("homes/{home}"))?).timeout(PATIENCE);
        self.send(request).await.map(drop)
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> anyhow::Result<reqwest::Response> {
        let answer = request.headers(self.headers.clone()).send().await.context("cannot reach the runner")?;
        if answer.status() == StatusCode::BAD_GATEWAY {
            bail!("{}", answer.text().await?);
        }
        Ok(answer.error_for_status()?)
    }
}
