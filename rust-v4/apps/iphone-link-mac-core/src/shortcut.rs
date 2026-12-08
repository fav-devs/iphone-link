//! The Shortcuts bridge: an iPhone Shortcut ("Get Contents of
//! http://<this Mac>:8765/c?u=<link>") sends a link, and the Mac puts it on
//! its clipboard. Same URLs as the Windows app (`/c?u=`, and POST
//! `/api/shortcut/push` or `/api/clipboard/push` with `{"url": ...}`).
//!
//! Only http(s) links are taken, and only while the bridge is on. The parsing
//! is pure Rust, tested on any host.

/// Paths the bridge answers.
pub fn is_bridge_path(method: &str, path: &str) -> bool {
    let path = path.split(['?', '#']).next().unwrap_or("");
    (path == "/c" && (method == "GET" || method == "POST"))
        || (method == "POST" && (path == "/api/shortcut/push" || path == "/api/clipboard/push"))
}

/// Decodes `%XX` and `+` in a query value.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(v) => {
                        out.push(v);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The value of `key` in a query string (`a=1&u=...`), decoded.
pub fn query_value(query: &str, key: &str) -> Option<String> {
    query.trim_start_matches('?').split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

/// A link that is safe to put on the clipboard: http(s), a host, at most
/// 4096 characters, no spaces or control characters.
pub fn clean_link(raw: &str) -> Option<String> {
    let url = raw.trim();
    if url.is_empty() || url.len() > 4096 {
        return None;
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.starts_with(':') {
        return None;
    }
    Some(url.to_string())
}

/// The link in a bridge request: `?u=` (or `?url=`), else the JSON body's
/// `url` or `u`, else the plain body.
pub fn link_from_request(query: &str, body: &[u8]) -> Option<String> {
    if let Some(u) = query_value(query, "u").or_else(|| query_value(query, "url")) {
        return clean_link(&u);
    }
    let text = String::from_utf8_lossy(body);
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
        let u = v.get("url").or_else(|| v.get("u")).and_then(|x| x.as_str())?;
        return clean_link(u);
    }
    clean_link(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert!(is_bridge_path("GET", "/c"));
        assert!(is_bridge_path("GET", "/c?u=x"));
        assert!(is_bridge_path("POST", "/api/shortcut/push"));
        assert!(!is_bridge_path("GET", "/api/shortcut/push"));
        assert!(!is_bridge_path("GET", "/mcp"));
        assert!(!is_bridge_path("GET", "/cc"));
    }

    #[test]
    fn decoding() {
        assert_eq!(percent_decode("https%3A%2F%2Fa.b%2Fx%3Fy%3D1"), "https://a.b/x?y=1");
        assert_eq!(percent_decode("a+b"), "a b");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
        assert_eq!(query_value("x=1&u=https%3A%2F%2Fa.b", "u").as_deref(), Some("https://a.b"));
    }

    #[test]
    fn links() {
        assert_eq!(clean_link(" https://example.com/a?b=1 ").as_deref(), Some("https://example.com/a?b=1"));
        assert!(clean_link("http://x").is_some());
        assert!(clean_link("javascript:alert(1)").is_none());
        assert!(clean_link("file:///etc/passwd").is_none());
        assert!(clean_link("https://").is_none());
        assert!(clean_link("https://a b").is_none());
        assert!(clean_link(&format!("https://a.b/{}", "x".repeat(5000))).is_none());
    }

    #[test]
    fn request_forms() {
        assert_eq!(
            link_from_request("u=https%3A%2F%2Fa.b%2Fp", b"").as_deref(),
            Some("https://a.b/p")
        );
        assert_eq!(link_from_request("", br#"{"url":"https://a.b"}"#).as_deref(), Some("https://a.b"));
        assert_eq!(link_from_request("", b"https://a.b/q").as_deref(), Some("https://a.b/q"));
        assert!(link_from_request("", b"").is_none());
    }
}
