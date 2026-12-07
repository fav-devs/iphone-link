//! Agent harness: lets an AI agent see and drive the mirrored iPhone.
//!
//! - `POST /mcp`: a Model Context Protocol server (Streamable HTTP, JSON
//!   responses). Add it to Claude Code with
//!   `claude mcp add --transport http iphone http://127.0.0.1:8765/mcp`.
//! - `GET /api/dev/status`, `GET /api/dev/screenshot`, `POST /api/dev/tool/<name>`:
//!   the same tools as plain HTTP, for scripts.
//!
//! Loopback only (the server rejects other addresses for these paths), and
//! requests from web pages are refused (`Origin` / `Host` checks), so a site
//! open in a browser cannot drive the phone.
//!
//! Coordinates are pixels of the latest full screenshot this harness returned
//! (its size is in every screenshot result). Taps and swipes are sent as touch
//! input through the mirroring session's HID channel (iOS 27+).

use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};

use crate::server_v4::{HttpRequest, HttpResponse};

const PROTOCOL_VERSION: &str = "2025-06-18";
const DEFAULT_MAX_SIZE: u32 = 1024;

/// Geometry of the latest full screenshot, which tap coordinates refer to.
#[derive(Clone, Copy, Debug)]
struct ScreenGeom {
    width: u32,
    height: u32,
    /// Device rotation for mapping into the portrait touch space.
    rotation: u32,
}

#[derive(Clone, Debug)]
struct Element {
    id: usize,
    /// Accessibility type ("Button", "Cell", ...); empty for OCR text.
    kind: String,
    text: String,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
}

// ---------------------------------------------------------------------------
// Remote agents over Tailscale (off by default)
// ---------------------------------------------------------------------------

static REMOTE_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static REMOTE_TOKEN: Mutex<String> = Mutex::new(String::new());

/// Lets agents on other Tailscale machines use `/mcp` and `/api/dev/*` with
/// `Authorization: Bearer <token>`. Loopback access is unchanged.
pub fn set_remote(on: bool, token: &str) {
    if let Ok(mut t) = REMOTE_TOKEN.lock() {
        *t = token.to_string();
    }
    REMOTE_ON.store(on && token.len() >= 16, std::sync::atomic::Ordering::SeqCst);
}

pub fn remote_on() -> bool {
    REMOTE_ON.load(std::sync::atomic::Ordering::SeqCst)
}

/// A new random token (32 hex characters).
pub fn new_remote_token() -> String {
    let mut buf = [0u8; 16];
    fill_random(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(windows)]
fn fill_random(buf: &mut [u8]) {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(alg: *mut std::ffi::c_void, buf: *mut u8, len: u32, flags: u32) -> i32;
    }
    // BCRYPT_USE_SYSTEM_PREFERRED_RNG = 2
    let st = unsafe { BCryptGenRandom(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, 2) };
    assert!(st >= 0, "BCryptGenRandom failed");
}

#[cfg(not(windows))]
fn fill_random(buf: &mut [u8]) {
    use std::hash::{BuildHasher, Hasher};
    for chunk in buf.chunks_mut(8) {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        let v = h.finish().to_le_bytes();
        chunk.copy_from_slice(&v[..chunk.len()]);
    }
}

/// This PC's Tailscale IPv4 address, if Tailscale is up.
pub fn tailscale_ipv4() -> Option<std::net::Ipv4Addr> {
    // No packet is sent: connecting a UDP socket only picks the route, and
    // Tailscale routes its own resolver address through its interface.
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("100.100.100.100:53").ok()?;
    match sock.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(v4) if is_tailscale_ip(std::net::IpAddr::V4(v4)) => Some(v4),
        _ => None,
    }
}

/// Tailscale addresses: 100.64.0.0/10 and fd7a:115c:a1e0::/48.
pub fn is_tailscale_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 100 && (64..128).contains(&o[1])
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_tailscale_ip(std::net::IpAddr::V4(v4));
            }
            let s = v6.segments();
            s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
        }
    }
}

fn bearer_ok(req: &HttpRequest) -> bool {
    if !remote_on() {
        return false;
    }
    let Some(auth) = req
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
        .map(|(_, v)| v.trim().to_string())
    else {
        return false;
    };
    let Some(given) = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer ")) else {
        return false;
    };
    let Ok(token) = REMOTE_TOKEN.lock() else { return false };
    let (a, b) = (given.trim().as_bytes(), token.as_bytes());
    // Constant-time compare.
    a.len() == b.len() && !b.is_empty() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Whether a request from a non-loopback `peer` may reach the agent API: only
/// from a Tailscale address, only `/mcp` and `/api/dev/*`, and only with the token.
pub fn remote_request_allowed(peer: std::net::IpAddr, req: &HttpRequest) -> bool {
    let path = req.path.split('?').next().unwrap_or("");
    (path == "/mcp" || path.starts_with("/api/dev/")) && is_tailscale_ip(peer) && bearer_ok(req)
}

static GEOM: Mutex<Option<ScreenGeom>> = Mutex::new(None);
static ELEMENTS: Mutex<Vec<Element>> = Mutex::new(Vec::new());

// ---------------------------------------------------------------------------
// HTTP entry points
// ---------------------------------------------------------------------------

/// Handles `/mcp` and `/api/dev/*`. Returns `None` for other paths.
pub fn handle(req: &HttpRequest, clean_path: &str) -> Option<HttpResponse> {
    if clean_path != "/mcp" && !clean_path.starts_with("/api/dev/") {
        return None;
    }
    if let Some(resp) = reject_browser_request(req) {
        return Some(resp);
    }
    if clean_path == "/mcp" {
        return Some(handle_mcp(req));
    }
    Some(handle_rest(req, clean_path))
}

/// Refuses requests a web page could make: a foreign `Origin`, or a `Host`
/// that isn't this PC (DNS rebinding).
fn reject_browser_request(req: &HttpRequest) -> Option<HttpResponse> {
    let header = |name: &str| {
        req.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim().to_ascii_lowercase())
    };
    let local = |v: &str| {
        let host = v
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .split('/')
            .next()
            .unwrap_or("");
        let name = host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host);
        matches!(name, "127.0.0.1" | "localhost" | "[::1]")
    };
    if let Some(origin) = header("origin") {
        if origin != "null" && !local(&origin) {
            return Some(error_response(403, "Forbidden", "requests from web pages are not allowed"));
        }
    }
    if let Some(host) = header("host") {
        // A remote agent names this PC by its Tailscale address or name; the
        // token (which a web page cannot send without a CORS preflight that
        // this server never approves) stands in for the Host check.
        if !local(&host) && !bearer_ok(req) {
            return Some(error_response(403, "Forbidden", "unexpected Host header"));
        }
    }
    None
}

fn error_response(status_code: u16, status_text: &'static str, msg: &str) -> HttpResponse {
    HttpResponse {
        status_code,
        status_text,
        content_type: "application/json; charset=utf-8",
        body: json!({ "ok": false, "error": msg }).to_string().into_bytes(),
    }
}

fn json_response(v: &Value) -> HttpResponse {
    HttpResponse::ok_json(&v.to_string())
}

fn query_param(query: &str, key: &str) -> Option<String> {
    query.trim_start_matches('?').split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| v.to_string())
    })
}

fn handle_rest(req: &HttpRequest, path: &str) -> HttpResponse {
    if path == "/api/dev/status" {
        let (log_on, log_err) = iphone_link_apple::devtools::log_capture_state();
        return json_response(&json!({
            "ok": true,
            "session": iphone_link_apple::devtools::is_available(),
            "touchInput": iphone_link_apple::physical_stream::is_physical_hid_active(),
            "logCapture": log_on,
            "logError": log_err,
            "webDriverAgent": iphone_link_apple::wda_agent::status_json(),
            "mcp": "http://127.0.0.1:8765/mcp",
            "remoteMcp": remote_on().then(|| tailscale_ipv4().map(|ip| format!("http://{ip}:8765/mcp"))).flatten(),
            "tools": tool_names(),
        }));
    }
    if path == "/api/dev/screenshot" {
        let query = if req.query.is_empty() {
            req.path.split_once('?').map(|(_, q)| q).unwrap_or("")
        } else {
            req.query.as_str()
        };
        let max = query_param(query, "max")
            .and_then(|v| v.parse().ok())
            .unwrap_or(DEFAULT_MAX_SIZE);
        return match capture(max, None) {
            Ok(shot) => HttpResponse::ok_bytes(shot.png, "image/png"),
            Err(e) => error_response(503, "Service Unavailable", &e),
        };
    }
    if let Some(name) = path.strip_prefix("/api/dev/tool/") {
        if !req.method.eq_ignore_ascii_case("POST") {
            return error_response(405, "Method Not Allowed", "use POST with JSON arguments");
        }
        let args: Value = serde_json::from_slice(&req.body_bytes).unwrap_or_else(|_| json!({}));
        let out = call_tool(name, &args);
        let mut texts = Vec::new();
        let mut images = Vec::new();
        for part in &out.parts {
            match part {
                Part::Text(t) => texts.push(t.clone()),
                Part::Png(b) => images.push(base64_encode(b)),
            }
        }
        return json_response(&json!({
            "ok": !out.is_error,
            "text": texts.join("\n"),
            "imagesPngBase64": images,
        }));
    }
    error_response(404, "Not Found", "unknown /api/dev path")
}

// ---------------------------------------------------------------------------
// MCP (JSON-RPC 2.0 over Streamable HTTP, JSON response mode)
// ---------------------------------------------------------------------------

fn handle_mcp(req: &HttpRequest) -> HttpResponse {
    if req.method.eq_ignore_ascii_case("GET") {
        // No server-initiated stream.
        return HttpResponse {
            status_code: 405,
            status_text: "Method Not Allowed",
            content_type: "text/plain",
            body: Vec::new(),
        };
    }
    if req.method.eq_ignore_ascii_case("DELETE") {
        return HttpResponse {
            status_code: 200,
            status_text: "OK",
            content_type: "text/plain",
            body: Vec::new(),
        };
    }
    let msg: Value = match serde_json::from_slice(&req.body_bytes) {
        Ok(v) => v,
        Err(e) => {
            return json_response(&json!({
                "jsonrpc": "2.0", "id": null,
                "error": { "code": -32700, "message": format!("parse error: {e}") }
            }))
        }
    };
    if let Value::Array(batch) = &msg {
        let replies: Vec<Value> = batch.iter().filter_map(mcp_message).collect();
        if replies.is_empty() {
            return accepted();
        }
        return json_response(&Value::Array(replies));
    }
    match mcp_message(&msg) {
        Some(reply) => json_response(&reply),
        None => accepted(),
    }
}

fn accepted() -> HttpResponse {
    HttpResponse {
        status_code: 202,
        status_text: "Accepted",
        content_type: "text/plain",
        body: Vec::new(),
    }
}

/// Handles one JSON-RPC message; `None` for notifications.
fn mcp_message(msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let id = id?; // notifications (no id) get no reply
    let params = msg.get("params").cloned().unwrap_or(json!({}));
    let result = match method {
        "initialize" => {
            let version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL_VERSION)
                .to_string();
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "iphone-link", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            if !tool_names().contains(&name) {
                Err((-32602, format!("unknown tool `{name}`")))
            } else {
                let out = call_tool(name, &args);
                let content: Vec<Value> = out
                    .parts
                    .iter()
                    .map(|p| match p {
                        Part::Text(t) => json!({ "type": "text", "text": t }),
                        Part::Png(b) => json!({
                            "type": "image", "data": base64_encode(b), "mimeType": "image/png"
                        }),
                    })
                    .collect();
                Ok(json!({ "content": content, "isError": out.is_error }))
            }
        }
        "resources/list" => Ok(json!({ "resources": [] })),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        _ => Err((-32601, format!("method `{method}` not found"))),
    };
    Some(match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message }
        }),
    })
}

const INSTRUCTIONS: &str = "Controls a real iPhone mirrored by iPhone Link (USB or Wi-Fi, iOS 27+ for touch input). \
Start with `describe_screen` to get a screenshot plus numbered text elements with boxes, then act with `tap` \
(by element id, visible text, or x/y pixels of the latest full screenshot), `swipe`, `type_text` and `press_button`. \
Take a new screenshot after each action to check the result. `open_app` launches apps by name or bundle id. \
`get_logs` reads the iPhone's system log. Over USB, `start_wda` (once per session) switches describe_screen \
from OCR to the real accessibility tree, which also lists icons and buttons without text. \
`get_sensors` reads the iPhone's gyroscope, barometer and compass when the Link Motion app is open.";

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

enum Part {
    Text(String),
    Png(Vec<u8>),
}

struct ToolOutput {
    parts: Vec<Part>,
    is_error: bool,
}

impl ToolOutput {
    fn text(t: impl Into<String>) -> Self {
        Self { parts: vec![Part::Text(t.into())], is_error: false }
    }
    fn error(t: impl Into<String>) -> Self {
        Self { parts: vec![Part::Text(t.into())], is_error: true }
    }
}

fn sensors_text() -> String {
    use iphone_link_apple::motion;
    let st = motion::status();
    if !st.enabled {
        // Connect on first use so an agent needs no button press.
        motion::set_enabled(true);
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
    let st = motion::status();
    let Some(m) = motion::latest(std::time::Duration::from_secs(2)) else {
        return format!(
            "No sensor data. {}",
            st.last_error
                .unwrap_or_else(|| "Open the iPhone Link Motion app on the iPhone.".into())
        );
    };
    let deg = |v: [f64; 3]| v.map(|r| (r.to_degrees() * 10.0).round() / 10.0);
    json!({
        "via": st.via,
        "attitudeDeg": m.attitude.map(|a| json!({"roll": deg(a)[0], "pitch": deg(a)[1], "yaw": deg(a)[2]})),
        "gravity": m.gravity,
        "rotationRateRadS": m.rotation_rate,
        "userAccelerationG": m.user_accel,
        "pressureHpa": m.pressure_kpa.map(|p| (p * 100.0).round() / 10.0),
        "relativeAltitudeM": m.relative_altitude_m,
        "headingDeg": m.heading_deg,
        "battery": m.battery,
    })
    .to_string()
}

fn tool_names() -> Vec<&'static str> {
    vec![
        "screenshot", "describe_screen", "find_text", "tap", "long_press", "swipe", "type_text",
        "press_button", "open_app", "list_apps", "list_processes", "kill_process", "get_logs",
        "rotate", "set_location", "clear_location", "get_clipboard", "set_clipboard", "wait",
        "start_wda",
        "get_sensors",
    ]
}

fn tool_definitions() -> Value {
    let point = json!({
        "x": { "type": "number", "description": "X in pixels of the latest full screenshot" },
        "y": { "type": "number", "description": "Y in pixels of the latest full screenshot" }
    });
    json!([
        {
            "name": "screenshot",
            "description": "Screenshot of the iPhone. Optionally zoom into a region (in full-screenshot pixels) to see small details; tap coordinates always use the full screenshot.",
            "inputSchema": { "type": "object", "properties": {
                "max_size": { "type": "integer", "description": "Longest side in pixels (default 1024, max 2048)" },
                "region": { "type": "object", "description": "Zoom region in full-screenshot pixels",
                    "properties": { "x": {"type":"number"}, "y": {"type":"number"}, "width": {"type":"number"}, "height": {"type":"number"} },
                    "required": ["x","y","width","height"] }
            } }
        },
        {
            "name": "describe_screen",
            "description": "Screenshot plus numbered on-screen elements with boxes and centers in screenshot pixels. Uses the accessibility tree (buttons, cells, icons, text fields with their labels) when WebDriverAgent is running, else OCR text. Use the numbers with `tap`.",
            "inputSchema": { "type": "object", "properties": {
                "include_image": { "type": "boolean", "description": "Include the screenshot (default true)" },
                "source": { "type": "string", "enum": ["auto", "accessibility", "ocr"], "description": "Element source (default auto)" },
                "max_size": { "type": "integer" }
            } }
        },
        {
            "name": "find_text",
            "description": "Find on-screen text (case-insensitive) and return matching elements with their centers.",
            "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] }
        },
        {
            "name": "tap",
            "description": "Tap a point, a numbered element from describe_screen, or the first element whose text matches.",
            "inputSchema": { "type": "object", "properties": {
                "x": point["x"], "y": point["y"],
                "element_id": { "type": "integer" },
                "text": { "type": "string", "description": "Visible text to tap (OCR)" }
            } }
        },
        {
            "name": "long_press",
            "description": "Touch and hold a point.",
            "inputSchema": { "type": "object", "properties": {
                "x": point["x"], "y": point["y"],
                "duration_ms": { "type": "integer", "description": "Default 800" }
            }, "required": ["x","y"] }
        },
        {
            "name": "swipe",
            "description": "Swipe from (x1,y1) to (x2,y2), or by direction (up, down, left, right: the finger's movement). Use `up` to scroll content down.",
            "inputSchema": { "type": "object", "properties": {
                "x1": {"type":"number"}, "y1": {"type":"number"}, "x2": {"type":"number"}, "y2": {"type":"number"},
                "direction": { "type": "string", "enum": ["up","down","left","right"] },
                "duration_ms": { "type": "integer", "description": "Default 300" }
            } }
        },
        {
            "name": "type_text",
            "description": "Type text with the keyboard into the focused field. `submit` presses Return afterwards.",
            "inputSchema": { "type": "object", "properties": {
                "text": { "type": "string" }, "submit": { "type": "boolean" }
            }, "required": ["text"] }
        },
        {
            "name": "press_button",
            "description": "Press a hardware button or system gesture.",
            "inputSchema": { "type": "object", "properties": {
                "button": { "type": "string", "enum": ["home","lock","volume_up","volume_down","mute","app_switcher","siri","control_center","notifications"] }
            }, "required": ["button"] }
        },
        {
            "name": "open_app",
            "description": "Launch an app by bundle id (com.apple.mobilesafari) or by its name (Safari).",
            "inputSchema": { "type": "object", "properties": {
                "app": { "type": "string" },
                "relaunch": { "type": "boolean", "description": "Kill and restart if running" }
            }, "required": ["app"] }
        },
        {
            "name": "list_apps",
            "description": "Installed apps with bundle ids.",
            "inputSchema": { "type": "object", "properties": {
                "include_system": { "type": "boolean", "description": "Include Apple's built-in apps (default true)" }
            } }
        },
        {
            "name": "list_processes",
            "description": "Running processes (pid and executable path).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "kill_process",
            "description": "End a process by pid.",
            "inputSchema": { "type": "object", "properties": { "pid": { "type": "integer" } }, "required": ["pid"] }
        },
        {
            "name": "get_logs",
            "description": "Lines from the iPhone's system log (capture starts on the first call). Pass `since` from the previous result to get only new lines.",
            "inputSchema": { "type": "object", "properties": {
                "since": { "type": "integer" },
                "filter": { "type": "string", "description": "Only lines containing this text" },
                "max_lines": { "type": "integer", "description": "Default 200" }
            } }
        },
        {
            "name": "rotate",
            "description": "Rotate the iPhone 90 degrees.",
            "inputSchema": { "type": "object", "properties": {
                "direction": { "type": "string", "enum": ["left","right"] }
            }, "required": ["direction"] }
        },
        {
            "name": "set_location",
            "description": "Simulate the GPS location until cleared or mirroring stops.",
            "inputSchema": { "type": "object", "properties": {
                "latitude": {"type":"number"}, "longitude": {"type":"number"}
            }, "required": ["latitude","longitude"] }
        },
        {
            "name": "clear_location",
            "description": "Stop simulating the location.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "get_clipboard",
            "description": "Text on the iPhone's clipboard.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "set_clipboard",
            "description": "Put text on the iPhone's clipboard.",
            "inputSchema": { "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] }
        },
        {
            "name": "wait",
            "description": "Wait before the next action (e.g. for an animation or page load).",
            "inputSchema": { "type": "object", "properties": { "ms": { "type": "integer", "description": "Up to 10000" } }, "required": ["ms"] }
        },
        {
            "name": "get_sensors",
            "description": "Read the iPhone's motion sensors through the Link Motion companion app: attitude (roll, pitch, yaw in degrees), gravity, rotation rate, air pressure (barometer), relative altitude and compass heading. The app must be open on the iPhone.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "start_wda",
            "description": "Start WebDriverAgent on the iPhone (USB, or over Wi-Fi while mirroring) so describe_screen returns the real accessibility tree: every button, icon, cell and field with its label, even without visible text. Needs WebDriverAgentRunner installed and Settings > Developer > Enable UI Automation on. Takes up to a minute the first time.",
            "inputSchema": { "type": "object", "properties": {
                "runner_bundle_id": { "type": "string", "description": "Bundle id of the .xctrunner app (default: auto-detect)" }
            } }
        }
    ])
}

fn arg_f64(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(Value::as_f64)
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn call_tool(name: &str, args: &Value) -> ToolOutput {
    let res = match name {
        "screenshot" => tool_screenshot(args),
        "describe_screen" => tool_describe(args),
        "find_text" => tool_find_text(args),
        "tap" => tool_tap(args),
        "long_press" => tool_long_press(args),
        "swipe" => tool_swipe(args),
        "type_text" => tool_type(args),
        "press_button" => tool_button(args),
        "open_app" => tool_open_app(args),
        "list_apps" => tool_list_apps(args),
        "list_processes" => tool_list_processes(),
        "kill_process" => args
            .get("pid")
            .and_then(Value::as_u64)
            .ok_or_else(|| "pid is required".to_string())
            .and_then(|pid| iphone_link_apple::devtools::kill_process(pid as u32))
            .map(|_| ToolOutput::text("Process ended.")),
        "get_logs" => tool_logs(args),
        "rotate" => iphone_link_apple::devtools::rotate(arg_str(args, "direction").unwrap_or(""))
            .map(|(o, locked)| {
                ToolOutput::text(format!(
                    "Orientation: {o}{}",
                    if locked { " (rotation lock is on)" } else { "" }
                ))
            }),
        "set_location" => match (arg_f64(args, "latitude"), arg_f64(args, "longitude")) {
            (Some(lat), Some(lon)) => iphone_link_apple::devtools::set_location(lat, lon)
                .map(|_| ToolOutput::text(format!("Location set to {lat}, {lon}."))),
            _ => Err("latitude and longitude are required".into()),
        },
        "clear_location" => iphone_link_apple::devtools::clear_location()
            .map(|_| ToolOutput::text("Location simulation stopped.")),
        "get_clipboard" => iphone_link_apple::devtools::clipboard_get_text()
            .map(|t| ToolOutput::text(t.unwrap_or_else(|| "(no text on the clipboard)".into()))),
        "set_clipboard" => iphone_link_apple::devtools::clipboard_set_text(arg_str(args, "text").unwrap_or(""))
            .map(|_| ToolOutput::text("Clipboard set.")),
        "wait" => {
            let ms = args.get("ms").and_then(Value::as_u64).unwrap_or(500).min(10_000);
            std::thread::sleep(Duration::from_millis(ms));
            Ok(ToolOutput::text(format!("Waited {ms} ms.")))
        }
        "get_sensors" => Ok(ToolOutput::text(sensors_text())),
        "start_wda" => iphone_link_apple::wda_agent::start(arg_str(args, "runner_bundle_id")).map(|b| {
            ToolOutput::text(format!(
                "WebDriverAgent is running ({b}). describe_screen now lists accessibility elements."
            ))
        }),
        other => Err(format!("unknown tool `{other}`")),
    };
    res.unwrap_or_else(ToolOutput::error)
}

// --- Screen capture -------------------------------------------------------

struct Shot {
    png: Vec<u8>,
    /// Full-screenshot size (the tap coordinate space).
    width: u32,
    height: u32,
    /// Full-resolution RGBA and size, for OCR.
    full_rgba: Vec<u8>,
    full_w: usize,
    full_h: usize,
    /// Full-screenshot pixels per device pixel.
    scale: f64,
}

/// Takes a screenshot, scales it so its longest side is at most `max_size`
/// (this becomes the tap coordinate space), or returns a zoomed `region`.
fn capture(max_size: u32, region: Option<(f64, f64, f64, f64)>) -> Result<Shot, String> {
    let max_size = max_size.clamp(256, 2048);
    let png = iphone_link_apple::devtools::screenshot_png()?;
    let (rgba, w, h) = crate::ocr_engine::decode_image_bytes_to_rgba(&png)
        .ok_or_else(|| "could not decode the screenshot".to_string())?;
    let scale = (max_size as f64 / w.max(h) as f64).min(1.0);
    let sw = ((w as f64 * scale).round() as u32).max(1);
    let sh = ((h as f64 * scale).round() as u32).max(1);
    let rotation = if w > h {
        match iphone_link_apple::mirror::active_orientation_fast() {
            r @ (90 | 270) => r,
            _ => 90,
        }
    } else {
        0
    };
    if region.is_none() {
        if let Ok(mut g) = GEOM.lock() {
            *g = Some(ScreenGeom { width: sw, height: sh, rotation });
        }
    }
    let out_png = match region {
        None => encode_png(&resize_rgba(&rgba, w, h, sw as usize, sh as usize), sw, sh)?,
        Some((rx, ry, rw, rh)) => {
            // Region is in full-screenshot pixels: map to device pixels.
            let x0 = ((rx / scale).max(0.0) as usize).min(w - 1);
            let y0 = ((ry / scale).max(0.0) as usize).min(h - 1);
            let cw = ((rw / scale).max(1.0) as usize).min(w - x0);
            let ch = ((rh / scale).max(1.0) as usize).min(h - y0);
            let mut crop = Vec::with_capacity(cw * ch * 4);
            for row in y0..y0 + ch {
                let start = (row * w + x0) * 4;
                crop.extend_from_slice(&rgba[start..start + cw * 4]);
            }
            let zs = (max_size as f64 / cw.max(ch) as f64).min(4.0);
            let zw = ((cw as f64 * zs).round() as usize).max(1);
            let zh = ((ch as f64 * zs).round() as usize).max(1);
            encode_png(&resize_rgba(&crop, cw, ch, zw, zh), zw as u32, zh as u32)?
        }
    };
    Ok(Shot {
        png: out_png,
        width: sw,
        height: sh,
        full_rgba: rgba,
        full_w: w,
        full_h: h,
        scale,
    })
}

/// Area-average (downscale) or nearest-neighbour (upscale) RGBA resize.
fn resize_rgba(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let mut out = vec![0u8; dw * dh * 4];
    let fx = sw as f64 / dw as f64;
    let fy = sh as f64 / dh as f64;
    for y in 0..dh {
        let y0 = (y as f64 * fy) as usize;
        let y1 = (((y + 1) as f64 * fy).ceil() as usize).clamp(y0 + 1, sh);
        for x in 0..dw {
            let x0 = (x as f64 * fx) as usize;
            let x1 = (((x + 1) as f64 * fx).ceil() as usize).clamp(x0 + 1, sw);
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = (yy * sw + xx) * 4;
                    for c in 0..4 {
                        acc[c] += src[i + c] as u32;
                    }
                    n += 1;
                }
            }
            let o = (y * dw + x) * 4;
            for c in 0..4 {
                out[o + c] = (acc[c] / n.max(1)) as u8;
            }
        }
    }
    out
}

fn encode_png(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| format!("png: {e}"))?;
        writer.write_image_data(rgba).map_err(|e| format!("png: {e}"))?;
    }
    Ok(out)
}

fn shot_caption(shot: &Shot) -> String {
    format!(
        "Screenshot {}x{} px. Tap coordinates use these pixels (origin top-left).",
        shot.width, shot.height
    )
}

fn tool_screenshot(args: &Value) -> Result<ToolOutput, String> {
    let max = args.get("max_size").and_then(Value::as_u64).unwrap_or(DEFAULT_MAX_SIZE as u64) as u32;
    let region = args.get("region").and_then(|r| {
        Some((arg_f64(r, "x")?, arg_f64(r, "y")?, arg_f64(r, "width")?, arg_f64(r, "height")?))
    });
    let shot = capture(max, region)?;
    let caption = match region {
        Some((x, y, w, h)) => format!(
            "Zoomed region x={x} y={y} w={w} h={h} of the {}x{} screenshot. Tap coordinates still use the full screenshot.",
            shot.width, shot.height
        ),
        None => shot_caption(&shot),
    };
    Ok(ToolOutput {
        parts: vec![Part::Png(shot.png), Part::Text(caption)],
        is_error: false,
    })
}

/// OCR on the full-resolution screenshot; boxes in full-screenshot pixels.
fn ocr_elements(shot: &Shot) -> Vec<Element> {
    let lines = crate::ocr_engine::recognize_rgba_with_winrt_ocr(&shot.full_rgba, shot.full_w, shot.full_h);
    let s = shot.scale;
    lines
        .into_iter()
        .filter(|l| !l.text.trim().is_empty())
        .enumerate()
        .map(|(i, l)| Element {
            id: i + 1,
            kind: String::new(),
            text: l.text,
            x1: (l.min_x * s).round(),
            y1: (l.min_y * s).round(),
            x2: (l.max_x.max(l.min_x) * s).round(),
            y2: (l.max_y * s).round(),
        })
        .collect()
}

/// Accessibility elements from WebDriverAgent, mapped into full-screenshot pixels.
fn accessibility_elements(shot: &Shot) -> Result<Vec<Element>, String> {
    let tree = iphone_link_apple::wda_agent::ui_tree()?;
    if tree.screen_w <= 0.0 || tree.screen_h <= 0.0 {
        return Err("WebDriverAgent returned an empty tree".into());
    }
    let sx = shot.width as f64 / tree.screen_w;
    let sy = shot.height as f64 / tree.screen_h;
    Ok(iphone_link_apple::wda_agent::interesting_elements(&tree)
        .into_iter()
        .enumerate()
        .map(|(i, e)| {
            let label = e.text().trim().to_string();
            let disabled = if e.enabled { "" } else { " (disabled)" };
            Element {
                id: i + 1,
                kind: format!("{}{disabled}", e.kind),
                text: label,
                x1: (e.x.max(0.0) * sx).round(),
                y1: (e.y.max(0.0) * sy).round(),
                x2: ((e.x + e.w).min(tree.screen_w) * sx).round(),
                y2: ((e.y + e.h).min(tree.screen_h) * sy).round(),
            }
        })
        .collect())
}

/// On-screen elements from `source`: "accessibility" (WebDriverAgent), "ocr", or
/// "auto" (accessibility when WebDriverAgent answers, else OCR).
fn screen_elements(shot: &Shot, source: &str) -> Result<(Vec<Element>, &'static str), String> {
    let want_ax = match source {
        "ocr" => false,
        "accessibility" => true,
        _ => iphone_link_apple::wda_agent::answering(),
    };
    if want_ax {
        match accessibility_elements(shot) {
            Ok(els) => return Ok((els, "accessibility")),
            Err(e) if source == "accessibility" => return Err(e),
            Err(_) => {}
        }
    }
    Ok((ocr_elements(shot), "ocr"))
}

fn describe_elements(els: &[Element]) -> String {
    if els.is_empty() {
        return "No text found on screen.".into();
    }
    els.iter()
        .map(|e| {
            let kind = if e.kind.is_empty() { String::new() } else { format!("{} ", e.kind) };
            format!(
                "[{}] {kind}\"{}\" center ({:.0}, {:.0}) box [{:.0}, {:.0}, {:.0}, {:.0}]",
                e.id,
                e.text,
                (e.x1 + e.x2) / 2.0,
                (e.y1 + e.y2) / 2.0,
                e.x1,
                e.y1,
                e.x2,
                e.y2
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn tool_describe(args: &Value) -> Result<ToolOutput, String> {
    let max = args.get("max_size").and_then(Value::as_u64).unwrap_or(DEFAULT_MAX_SIZE as u64) as u32;
    let include_image = args.get("include_image").and_then(Value::as_bool).unwrap_or(true);
    let shot = capture(max, None)?;
    let (els, source) = screen_elements(&shot, arg_str(args, "source").unwrap_or("auto"))?;
    let heading = if source == "accessibility" {
        "Elements (accessibility tree from WebDriverAgent):"
    } else {
        "Text elements (OCR; icons without text are not listed, find them in the image. Run start_wda for the full accessibility tree):"
    };
    let text = format!("{}\n{heading}\n{}", shot_caption(&shot), describe_elements(&els));
    if let Ok(mut g) = ELEMENTS.lock() {
        *g = els;
    }
    let mut parts = Vec::new();
    if include_image {
        parts.push(Part::Png(shot.png));
    }
    parts.push(Part::Text(text));
    Ok(ToolOutput { parts, is_error: false })
}

fn find_matches(needle: &str) -> Result<Vec<Element>, String> {
    let shot = capture(DEFAULT_MAX_SIZE, None)?;
    let (els, _) = screen_elements(&shot, "auto")?;
    let n = needle.trim().to_lowercase();
    let mut exact: Vec<Element> = els.iter().filter(|e| e.text.trim().to_lowercase() == n).cloned().collect();
    let partial: Vec<Element> = els
        .iter()
        .filter(|e| e.text.to_lowercase().contains(&n) && e.text.trim().to_lowercase() != n)
        .cloned()
        .collect();
    exact.extend(partial);
    if let Ok(mut g) = ELEMENTS.lock() {
        *g = els;
    }
    Ok(exact)
}

fn tool_find_text(args: &Value) -> Result<ToolOutput, String> {
    let needle = arg_str(args, "text").ok_or("text is required")?;
    let found = find_matches(needle)?;
    if found.is_empty() {
        return Ok(ToolOutput::text(format!("No on-screen text matches \"{needle}\".")));
    }
    Ok(ToolOutput::text(describe_elements(&found)))
}

// --- Touch input -----------------------------------------------------------

fn geom() -> Result<ScreenGeom, String> {
    if let Some(g) = GEOM.lock().ok().and_then(|g| *g) {
        return Ok(g);
    }
    capture(DEFAULT_MAX_SIZE, None)?;
    GEOM.lock()
        .ok()
        .and_then(|g| *g)
        .ok_or_else(|| "no screenshot geometry yet".to_string())
}

/// Screenshot pixels -> HID digitizer coordinates (0..65535, portrait).
fn to_hid(x: f64, y: f64) -> Result<(u16, u16), String> {
    let g = geom()?;
    let nx = (x / g.width as f64).clamp(0.0, 1.0);
    let ny = (y / g.height as f64).clamp(0.0, 1.0);
    Ok(iphone_link_apple::hid::map_normalized_touch_to_ios(nx, ny, g.rotation))
}

fn require_touch() -> Result<(), String> {
    if iphone_link_apple::physical_stream::is_physical_hid_active() {
        Ok(())
    } else {
        Err("Touch input is not available: start USB or Wi-Fi mirroring of an iPhone on iOS 27 or later.".into())
    }
}

fn tool_tap(args: &Value) -> Result<ToolOutput, String> {
    require_touch()?;
    let (x, y, label) = if let Some(id) = args.get("element_id").and_then(Value::as_u64) {
        let els = ELEMENTS.lock().map(|g| g.clone()).unwrap_or_default();
        let e = els
            .iter()
            .find(|e| e.id as u64 == id)
            .ok_or_else(|| format!("no element {id}; call describe_screen first"))?;
        ((e.x1 + e.x2) / 2.0, (e.y1 + e.y2) / 2.0, format!("element {id} \"{}\"", e.text))
    } else if let Some(text) = arg_str(args, "text") {
        let found = find_matches(text)?;
        let e = found
            .first()
            .ok_or_else(|| format!("no on-screen text matches \"{text}\""))?;
        ((e.x1 + e.x2) / 2.0, (e.y1 + e.y2) / 2.0, format!("\"{}\"", e.text))
    } else {
        let x = arg_f64(args, "x").ok_or("give x and y, element_id, or text")?;
        let y = arg_f64(args, "y").ok_or("give x and y, element_id, or text")?;
        (x, y, "point".to_string())
    };
    let (ix, iy) = to_hid(x, y)?;
    if !iphone_link_apple::hid::dispatch_physical_tap(ix, iy) {
        return Err("the tap could not be sent".into());
    }
    Ok(ToolOutput::text(format!("Tapped {label} at ({x:.0}, {y:.0}).")))
}

fn tool_long_press(args: &Value) -> Result<ToolOutput, String> {
    require_touch()?;
    let x = arg_f64(args, "x").ok_or("x is required")?;
    let y = arg_f64(args, "y").ok_or("y is required")?;
    let ms = args.get("duration_ms").and_then(Value::as_u64).unwrap_or(800).clamp(100, 10_000);
    let (ix, iy) = to_hid(x, y)?;
    let steps = [
        iphone_link_apple::hid::TouchStep { contact: true, x: ix, y: iy, sleep_ms: ms },
        iphone_link_apple::hid::TouchStep { contact: false, x: ix, y: iy, sleep_ms: 0 },
    ];
    if !iphone_link_apple::hid::dispatch_physical_touch_steps(&steps) {
        return Err("the touch could not be sent".into());
    }
    Ok(ToolOutput::text(format!("Long-pressed ({x:.0}, {y:.0}) for {ms} ms.")))
}

fn tool_swipe(args: &Value) -> Result<ToolOutput, String> {
    require_touch()?;
    let g = geom()?;
    let (w, h) = (g.width as f64, g.height as f64);
    let (x1, y1, x2, y2) = if let Some(dir) = arg_str(args, "direction") {
        let (cx, cy) = (w / 2.0, h / 2.0);
        match dir {
            "up" => (cx, h * 0.75, cx, h * 0.25),
            "down" => (cx, h * 0.25, cx, h * 0.75),
            "left" => (w * 0.85, cy, w * 0.15, cy),
            "right" => (w * 0.15, cy, w * 0.85, cy),
            other => return Err(format!("unknown direction `{other}`")),
        }
    } else {
        (
            arg_f64(args, "x1").ok_or("give x1, y1, x2, y2 or a direction")?,
            arg_f64(args, "y1").ok_or("give x1, y1, x2, y2 or a direction")?,
            arg_f64(args, "x2").ok_or("give x1, y1, x2, y2 or a direction")?,
            arg_f64(args, "y2").ok_or("give x1, y1, x2, y2 or a direction")?,
        )
    };
    let ms = args.get("duration_ms").and_then(Value::as_u64).unwrap_or(300).clamp(50, 5_000);
    let n = 16u64;
    let mut steps = Vec::with_capacity(n as usize + 2);
    for i in 0..=n {
        let t = i as f64 / n as f64;
        let (ix, iy) = to_hid(x1 + (x2 - x1) * t, y1 + (y2 - y1) * t)?;
        steps.push(iphone_link_apple::hid::TouchStep { contact: true, x: ix, y: iy, sleep_ms: ms / n });
    }
    let (ex, ey) = to_hid(x2, y2)?;
    steps.push(iphone_link_apple::hid::TouchStep { contact: false, x: ex, y: ey, sleep_ms: 0 });
    if !iphone_link_apple::hid::dispatch_physical_touch_steps(&steps) {
        return Err("the swipe could not be sent".into());
    }
    Ok(ToolOutput::text(format!("Swiped ({x1:.0}, {y1:.0}) -> ({x2:.0}, {y2:.0}) in {ms} ms.")))
}

fn tool_type(args: &Value) -> Result<ToolOutput, String> {
    require_touch()?;
    let text = arg_str(args, "text").ok_or("text is required")?;
    let submit = args.get("submit").and_then(Value::as_bool).unwrap_or(false);
    let mut steps = Vec::new();
    let mut skipped = 0usize;
    for ch in text.chars() {
        match iphone_link_apple::hid::generate_key_steps_for_char(ch) {
            Some(s) => steps.extend(s),
            None => skipped += 1,
        }
    }
    if submit {
        if let Some(s) = iphone_link_apple::hid::generate_key_steps_for_char('\n') {
            steps.extend(s);
        }
    }
    if !steps.is_empty() && !iphone_link_apple::hid::dispatch_physical_key_steps(&steps) {
        return Err("the keystrokes could not be sent".into());
    }
    let mut msg = format!("Typed {} characters.", text.chars().count() - skipped);
    if skipped > 0 {
        msg.push_str(&format!(
            " {skipped} characters have no key on a US keyboard and were skipped; use set_clipboard and paste for those."
        ));
    }
    Ok(ToolOutput::text(msg))
}

fn tool_button(args: &Value) -> Result<ToolOutput, String> {
    require_touch()?;
    let b = arg_str(args, "button").ok_or("button is required")?;
    let sent = match b {
        "app_switcher" => iphone_link_apple::hid::dispatch_physical_button_name("recent", "press")?,
        "control_center" => iphone_link_apple::hid::dispatch_physical_swipe_direction("control-center")?,
        "notifications" => iphone_link_apple::hid::dispatch_physical_swipe_direction("notifications")?,
        other => iphone_link_apple::hid::dispatch_physical_button_name(&other.replace('_', "-"), "press")?,
    };
    if !sent {
        return Err(format!("the {b} button could not be sent"));
    }
    Ok(ToolOutput::text(format!("Pressed {b}.")))
}

fn tool_open_app(args: &Value) -> Result<ToolOutput, String> {
    let app = arg_str(args, "app").ok_or("app is required")?.trim();
    let relaunch = args.get("relaunch").and_then(Value::as_bool).unwrap_or(false);
    let (bundle_id, pid) = open_app(app, relaunch)?;
    Ok(ToolOutput::text(format!("Opened {bundle_id} (pid {pid}).")))
}

/// Launches an app by display name (exact, then partial match) or bundle id.
/// Returns the bundle id and pid.
pub fn open_app(app: &str, relaunch: bool) -> Result<(String, u32), String> {
    let app = app.trim();
    if app.is_empty() {
        return Err("Type an app name or bundle id.".into());
    }
    let bundle_id = if app.contains('.') && !app.contains(' ') {
        app.to_string()
    } else {
        let apps = iphone_link_apple::devtools::list_apps(true)?;
        let n = app.to_lowercase();
        apps.iter()
            .find(|a| a.name.to_lowercase() == n)
            .or_else(|| apps.iter().find(|a| a.name.to_lowercase().contains(&n)))
            .map(|a| a.bundle_id.clone())
            .ok_or_else(|| format!("no installed app named \"{app}\" (see list_apps)"))?
    };
    let pid = iphone_link_apple::devtools::launch_app(&bundle_id, relaunch)?;
    Ok((bundle_id, pid))
}

fn tool_list_apps(args: &Value) -> Result<ToolOutput, String> {
    let include_system = args.get("include_system").and_then(Value::as_bool).unwrap_or(true);
    let apps = iphone_link_apple::devtools::list_apps(include_system)?;
    let lines: Vec<String> = apps
        .iter()
        .map(|a| {
            format!(
                "{} - {}{}",
                a.name,
                a.bundle_id,
                a.version.as_deref().map(|v| format!(" ({v})")).unwrap_or_default()
            )
        })
        .collect();
    Ok(ToolOutput::text(format!("{} apps:\n{}", lines.len(), lines.join("\n"))))
}

fn tool_list_processes() -> Result<ToolOutput, String> {
    let procs = iphone_link_apple::devtools::list_processes()?;
    let lines: Vec<String> = procs.iter().map(|p| format!("{} {}", p.pid, p.path)).collect();
    Ok(ToolOutput::text(format!("{} processes:\n{}", lines.len(), lines.join("\n"))))
}

fn tool_logs(args: &Value) -> Result<ToolOutput, String> {
    iphone_link_apple::devtools::start_log_capture()?;
    let since = args.get("since").and_then(Value::as_u64).unwrap_or(0);
    let max = args.get("max_lines").and_then(Value::as_u64).unwrap_or(200).clamp(1, 2000) as usize;
    let filter = arg_str(args, "filter");
    // The first call starts capture; give it a moment to collect lines.
    if since == 0 {
        std::thread::sleep(Duration::from_millis(400));
    }
    let (lines, latest) = iphone_link_apple::devtools::logs_since(since, filter, max);
    let (running, err) = iphone_link_apple::devtools::log_capture_state();
    let mut text = format!(
        "{} lines (next since = {latest}){}\n",
        lines.len(),
        if running { "" } else { "; capture is not running" }
    );
    if let Some(e) = err {
        text.push_str(&format!("Last capture error: {e}\n"));
    }
    for (_, l) in lines {
        text.push_str(&l);
        text.push('\n');
    }
    Ok(ToolOutput::text(text))
}

fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailscale_ranges() {
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        assert!(is_tailscale_ip(ip("100.64.0.1")));
        assert!(is_tailscale_ip(ip("100.127.255.254")));
        assert!(!is_tailscale_ip(ip("100.128.0.1")));
        assert!(!is_tailscale_ip(ip("100.63.0.1")));
        assert!(!is_tailscale_ip(ip("192.168.1.5")));
        assert!(is_tailscale_ip(ip("fd7a:115c:a1e0::1")));
        assert!(!is_tailscale_ip(ip("fd7a:115c:a1e1::1")));
        assert!(is_tailscale_ip(ip("::ffff:100.100.1.2")));
    }

    #[test]
    fn remote_token_shape() {
        let t = new_remote_token();
        assert_eq!(t.len(), 32);
        assert!(t.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(t, new_remote_token());
    }

    #[test]
    fn mcp_initialize_and_tools_list() {
        let init = mcp_message(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}})).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "iphone-link");
        assert!(mcp_message(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let list = mcp_message(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "tap"));
        for t in tools {
            assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
        }
    }

    #[test]
    fn tool_names_match_definitions() {
        let defs: Vec<String> = tool_definitions()
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(defs, tool_names());
    }

    #[test]
    fn unknown_tool_is_a_protocol_error() {
        let r = mcp_message(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"nope"}})).unwrap();
        assert_eq!(r["error"]["code"], -32602);
    }

    #[test]
    fn base64_matches_reference() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn resize_averages_pixels() {
        let src = [0u8, 0, 0, 255, 255, 255, 255, 255];
        let out = resize_rgba(&src, 2, 1, 1, 1);
        assert_eq!(out, vec![127, 127, 127, 255]);
    }
}
