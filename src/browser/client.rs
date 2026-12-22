use axum::http::Method;
use bytes::Bytes;
use reqwest::Client;
use url::Url;

/// The gateway's side of the connection to the browser. Bodies pass through as they are.
pub struct BrowserClient {
    url: Url,
    token: String,
    http: Client,
}

impl BrowserClient {
    pub fn new(url: Url, token: String, http: Client) -> Self {
        Self { url, token, http }
    }

    pub async fn send(&self, method: Method, path: &str, body: Bytes) -> anyhow::Result<reqwest::Response> {
        let request = self.http.request(method, self.url.join(path)?).bearer_auth(&self.token);
        Ok(request.header("content-type", "application/json").body(body).send().await?)
    }
}
