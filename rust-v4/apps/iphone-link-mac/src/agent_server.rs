//! Serves the shared agent harness (`agent_api.rs`: `/mcp` and `/api/dev/*`)
//! on 127.0.0.1:8765, as the Windows app does. With "Tailscale access" on it
//! also listens on this Mac's Tailscale address, where every request needs
//! the token (`agent_api::remote_request_allowed`).

use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use iphone_link_apple::diag_log;

use crate::agent_api;
use crate::server_v4::{read_request, write_response, HttpResponse};

pub const PORT: u16 = 8765;

/// Addresses with a listener already.
static BOUND: Mutex<Vec<IpAddr>> = Mutex::new(Vec::new());

/// Requests the app answers itself before the agent API (the native app's
/// Shortcuts bridge, `/c?u=...`); `None` passes the request on.
pub type ExtraHandler = fn(&crate::server_v4::HttpRequest, IpAddr) -> Option<HttpResponse>;
static EXTRA: OnceLock<ExtraHandler> = OnceLock::new();

#[allow(dead_code)] // only the native app sets one
pub fn set_extra_handler(h: ExtraHandler) {
    let _ = EXTRA.set(h);
}

fn handle(mut stream: TcpStream, peer: IpAddr) {
    let req = match read_request(&mut stream) {
        Ok(r) => r,
        Err(_) => return,
    };
    if let Some(resp) = EXTRA.get().and_then(|h| h(&req, peer)) {
        write_response(&mut stream, &resp);
        return;
    }
    let resp = if !peer.is_loopback() && !agent_api::remote_request_allowed(peer, &req) {
        HttpResponse::error(403, "Forbidden", "not allowed from this address")
    } else {
        let path = req.path.clone();
        agent_api::handle(&req, &path)
            .unwrap_or_else(|| HttpResponse::error(404, "Not Found", "use /mcp or /api/dev/*"))
    };
    if resp.status_code >= 400 {
        diag_log::record("agent", &format!("{} {} -> {}", req.method, req.path, resp.status_code));
    }
    write_response(&mut stream, &resp);
}

/// Listens on `ip` too (once per address). Peers that are not loopback only
/// get what `agent_api::remote_request_allowed` and the extra handler allow.
pub fn listen(ip: IpAddr) -> Result<(), String> {
    {
        let bound = BOUND.lock().map_err(|e| e.to_string())?;
        if bound.contains(&ip) {
            return Ok(());
        }
    }
    let listener = TcpListener::bind(SocketAddr::new(ip, PORT)).map_err(|e| format!("bind {ip}:{PORT}: {e}"))?;
    if let Ok(mut b) = BOUND.lock() {
        b.push(ip);
    }
    diag_log::record("agent", &format!("MCP server listening on {ip}:{PORT}"));
    std::thread::Builder::new()
        .name(format!("agent-{ip}"))
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let Ok(peer) = stream.peer_addr() else { continue };
                let _ = std::thread::Builder::new()
                    .name("agent-conn".into())
                    .spawn(move || handle(stream, peer.ip()));
            }
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Starts the loopback server, and a watcher that adds the Tailscale address
/// while remote access is on.
pub fn start() {
    if let Err(e) = listen(IpAddr::from([127, 0, 0, 1])) {
        eprintln!("iphone-link-mac: agent server: {e}");
        diag_log::record("agent", &format!("not started: {e}"));
        return;
    }
    let _ = std::thread::Builder::new().name("agent-tailscale".into()).spawn(|| loop {
        if agent_api::remote_on() {
            if let Some(ip) = agent_api::tailscale_ipv4() {
                if let Err(e) = listen(IpAddr::V4(ip)) {
                    diag_log::record("agent", &format!("Tailscale listener: {e}"));
                }
            }
        }
        std::thread::park_timeout(Duration::from_secs(5));
    });
}
