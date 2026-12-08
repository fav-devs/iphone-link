//! A small HTTP/1.1 server for the agent API, with the same `HttpRequest` /
//! `HttpResponse` types as the Windows app's `server_v4.rs`, so the shared
//! `agent_api.rs` builds here unchanged. One request per connection.
//! Pure std, tested on any host.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

/// Requests larger than this are refused.
const MAX_REQUEST: usize = 4 * 1024 * 1024;

pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: HashMap<String, String>,
    pub body_bytes: Vec<u8>,
}

impl HttpRequest {
    /// Parses a whole request (head and body). Header names are lowercased.
    pub fn parse(raw: &[u8]) -> Option<Self> {
        let head_end = raw.windows(4).position(|w| w == b"\r\n\r\n");
        let head = String::from_utf8_lossy(&raw[..head_end.unwrap_or(raw.len())]).into_owned();
        let mut lines = head.split("\r\n");
        let mut first = lines.next()?.split_whitespace();
        let method = first.next()?.to_string();
        let target = first.next()?;
        let target = target.split('#').next().unwrap_or(target);
        let (path, query) = match target.split_once('?') {
            Some((p, q)) => (p.to_string(), q.to_string()),
            None => (target.to_string(), String::new()),
        };
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        let body_bytes = head_end.map(|i| raw[i + 4..].to_vec()).unwrap_or_default();
        Some(HttpRequest {
            method,
            path,
            query,
            headers,
            body_bytes,
        })
    }
}

pub struct HttpResponse {
    pub status_code: u16,
    pub status_text: &'static str,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn ok_json(json: &str) -> Self {
        Self {
            status_code: 200,
            status_text: "OK",
            content_type: "application/json; charset=utf-8",
            body: json.as_bytes().to_vec(),
        }
    }

    pub fn ok_bytes(bytes: Vec<u8>, content_type: &'static str) -> Self {
        Self {
            status_code: 200,
            status_text: "OK",
            content_type,
            body: bytes,
        }
    }

    pub fn error(status_code: u16, status_text: &'static str, msg: &str) -> Self {
        Self {
            status_code,
            status_text,
            content_type: "application/json; charset=utf-8",
            body: serde_json::json!({ "ok": false, "error": msg }).to_string().into_bytes(),
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            self.status_code,
            self.status_text,
            self.content_type,
            self.body.len()
        )
        .into_bytes();
        out.extend_from_slice(&self.body);
        out
    }
}

/// Length of the head (through the blank line) and the declared body length,
/// once the whole head has arrived.
fn head_and_body_len(buf: &[u8]) -> Option<(usize, usize)> {
    let end = buf.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let head = String::from_utf8_lossy(&buf[..end]);
    let len = head
        .split("\r\n")
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    Some((end, len))
}

/// Reads one request from `stream`.
pub fn read_request(stream: &mut TcpStream) -> Result<HttpRequest, String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .map_err(|e| e.to_string())?;
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 16 * 1024];
    loop {
        if let Some((head, body)) = head_and_body_len(&buf) {
            if head + body > MAX_REQUEST {
                return Err("request too large".into());
            }
            if buf.len() >= head + body {
                buf.truncate(head + body);
                break;
            }
        } else if buf.len() > 64 * 1024 {
            return Err("request head too large".into());
        }
        let n = stream.read(&mut chunk).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("connection closed".into());
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    HttpRequest::parse(&buf).ok_or_else(|| "bad request".to_string())
}

pub fn write_response(stream: &mut TcpStream, resp: &HttpResponse) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let _ = stream.write_all(&resp.to_bytes());
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_head_query_and_body() {
        let raw = b"POST /api/dev/tool/tap?x=1 HTTP/1.1\r\nHost: 127.0.0.1:8765\r\nContent-Length: 9\r\nAuthorization: Bearer abc\r\n\r\n{\"x\": 10}";
        let r = HttpRequest::parse(raw).unwrap();
        assert_eq!(r.method, "POST");
        assert_eq!(r.path, "/api/dev/tool/tap");
        assert_eq!(r.query, "x=1");
        assert_eq!(r.headers.get("authorization").map(String::as_str), Some("Bearer abc"));
        assert_eq!(r.body_bytes, b"{\"x\": 10}");
        assert_eq!(head_and_body_len(raw), Some((raw.len() - 9, 9)));
    }

    #[test]
    fn reads_a_request_sent_in_pieces_and_answers() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let client = std::thread::spawn(move || {
            let mut c = TcpStream::connect(addr).unwrap();
            c.write_all(b"POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 4\r\n").unwrap();
            c.flush().unwrap();
            c.write_all(b"\r\nping").unwrap();
            let mut out = String::new();
            c.read_to_string(&mut out).unwrap();
            out
        });
        let (mut s, _) = listener.accept().unwrap();
        let req = read_request(&mut s).unwrap();
        assert_eq!((req.method.as_str(), req.path.as_str()), ("POST", "/mcp"));
        assert_eq!(req.body_bytes, b"ping");
        write_response(&mut s, &HttpResponse::ok_json("{\"ok\":true}"));
        drop(s);
        let out = client.join().unwrap();
        assert!(out.starts_with("HTTP/1.1 200 OK") && out.ends_with("{\"ok\":true}"));
    }

    #[test]
    fn incomplete_head_waits_and_response_has_length() {
        assert_eq!(head_and_body_len(b"GET / HTTP/1.1\r\nHost: x\r\n"), None);
        let bytes = HttpResponse::ok_json("{}").to_bytes();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(text.contains("Content-Length: 2\r\n"));
        assert!(text.ends_with("\r\n\r\n{}"));
    }
}
