use std::{collections::BTreeMap, time::Duration};

use anyhow::Context;
use axum::http::{HeaderMap, HeaderValue, header};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::gateway::Target;

/// How to start a local server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Definition {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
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
        let request = self.http.put(self.url.join("programs")?).json(programs);
        self.send(request).await.map(drop)
    }

    pub async fn log(&self, name: &str) -> anyhow::Result<Vec<String>> {
        let request = self.http.get(self.url.join(&format!("programs/{name}/log"))?);
        Ok(self.send(request).await?.json().await?)
    }

    pub async fn restart(&self, name: &str) -> anyhow::Result<()> {
        let request = self.http.post(self.url.join(&format!("programs/{name}/restart"))?);
        self.send(request).await.map(drop)
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> anyhow::Result<reqwest::Response> {
        let request = request.headers(self.headers.clone()).timeout(Duration::from_secs(20));
        Ok(request.send().await.context("cannot reach the runner")?.error_for_status()?)
    }
}
