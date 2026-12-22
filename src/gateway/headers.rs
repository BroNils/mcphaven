use axum::http::{HeaderMap, HeaderName, header};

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

/// Response headers the client may see. Hop-by-hop headers describe a connection that ends here, and a login
/// challenge would send the client off to log in although the gateway does that.
pub fn from_server(headers: &HeaderMap) -> HeaderMap {
    const WITHHELD: [HeaderName; 9] = [
        header::CONNECTION,
        header::TRANSFER_ENCODING,
        header::UPGRADE,
        header::TRAILER,
        header::SET_COOKIE,
        header::WWW_AUTHENTICATE,
        header::STRICT_TRANSPORT_SECURITY,
        header::SERVER,
        header::ALT_SVC,
    ];
    headers
        .iter()
        .filter(|(name, _)| !WITHHELD.contains(name) && name.as_str() != "keep-alive")
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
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
    fn login_challenges_do_not_reach_the_client() {
        let sent = headers(&["content-type", "mcp-session-id", "set-cookie", "www-authenticate", "transfer-encoding"]);
        assert_eq!(names(&from_server(&sent)), ["content-type", "mcp-session-id"]);
    }
}
