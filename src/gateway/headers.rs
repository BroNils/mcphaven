use axum::http::{HeaderMap, HeaderName, HeaderValue, header};

/// The key a client sent along, if it did.
pub fn presented_key(headers: &HeaderMap) -> Option<&str> {
    let (scheme, key) = headers.get(header::AUTHORIZATION)?.to_str().ok()?.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| key.trim())
}

/// Request headers that are part of MCP or of plain content negotiation. Anything else, such as cookies and
/// addresses added by proxies, stays here.
pub fn from_client(headers: &HeaderMap) -> HeaderMap {
    headers.iter().filter(|(name, _)| belongs_to_mcp(name)).map(|(name, value)| (name.clone(), value.clone())).collect()
}

fn belongs_to_mcp(name: &HeaderName) -> bool {
    [header::ACCEPT, header::ACCEPT_ENCODING, header::CONTENT_TYPE].contains(name)
        || name.as_str().starts_with("mcp-")
        || name.as_str() == "last-event-id"
}

/// Response headers the client may see: again only what MCP uses. Everything else is either about a connection that ends
/// here, or an instruction to a browser, which would take it as coming from the dashboard.
pub fn from_server(headers: &HeaderMap) -> HeaderMap {
    const PASSED_ON: [HeaderName; 6] = [
        header::ALLOW,
        header::CACHE_CONTROL,
        header::CONTENT_ENCODING,
        header::CONTENT_LENGTH,
        header::CONTENT_TYPE,
        header::RETRY_AFTER,
    ];
    let passed_on = |name: &HeaderName| PASSED_ON.contains(name) || name.as_str().starts_with("mcp-");
    let mut headers: HeaderMap =
        headers.iter().filter(|(name, _)| passed_on(name)).map(|(name, value)| (name.clone(), value.clone())).collect();
    // The same goes for the body: if someone opens the address in a browser, a page from the server must not run there.
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox; default-src 'none'"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(headers: &HeaderMap) -> Vec<&str> {
        let mut names: Vec<_> = headers.keys().map(HeaderName::as_str).collect();
        names.sort_unstable();
        names
    }

    fn headers(names: &[&'static str]) -> HeaderMap {
        names.iter().map(|name| (HeaderName::from_static(name), "x".parse().unwrap())).collect()
    }

    #[test]
    fn only_mcp_headers_reach_the_server() {
        let sent = headers(&["accept", "authorization", "cookie", "mcp-method", "mcp-param-region", "x-forwarded-for"]);
        assert_eq!(names(&from_client(&sent)), ["accept", "mcp-method", "mcp-param-region"]);
    }

    #[test]
    fn neither_login_challenges_nor_browser_instructions_reach_the_client() {
        let sent = headers(&["content-type", "mcp-session-id", "set-cookie", "www-authenticate", "clear-site-data", "refresh"]);
        let expected = ["content-security-policy", "content-type", "mcp-session-id", "x-content-type-options"];
        assert_eq!(names(&from_server(&sent)), expected);
    }
}
