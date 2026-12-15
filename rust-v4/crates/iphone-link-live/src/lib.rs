//! Live output: the mirrored iPhone's video, passed through as it arrives (no re-encode),
//! to browsers on this computer over a WebSocket, so a web page (a slide deck, a stream
//! overlay) can show the phone inside its own layout.
//!
//! - Off by default. When on, it listens on `127.0.0.1` only (port 8766 by default).
//! - `GET /live?key=…` upgrades to a WebSocket. The first message is a JSON `config`
//!   (WebCodecs codec string, the `avcC`/`hvcC` record as base64, the size). Then each
//!   access unit is one binary message: `[flags u8][timestamp µs u64 BE][length-prefixed NAL units]`,
//!   flags bit 0 = keyframe, bit 1 = catch-up (sent from the buffer on joining: decode, don't show).
//!   A `state` message says whether the phone is mirroring.
//! - `GET /status?key=…` answers JSON.
//! - `GET /?key=…` is a page that shows the phone full window (WebCodecs), for a browser tab
//!   or an OBS browser source (`&bg=transparent` leaves it clear around the phone).
//! - Every request needs the key, a random value made once and kept in the app's data folder.
//!   It is never logged. Browsers ask before a public page reaches this computer (Chrome's
//!   Local Network Access); the preflight is answered.
//!
//! A viewer that joins mid-stream starts on a keyframe: the last keyframe and the frames since
//! it are kept and sent first, so the phone is never asked for a new one.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;

pub mod codec;
mod sha1;

/// The port the link uses unless another is asked for.
pub const DEFAULT_PORT: u16 = 8766;

/// Frames waiting for one slow viewer before it is skipped to the next keyframe.
const CLIENT_QUEUE: usize = 240;
/// The most kept for joiners since the last keyframe; past this, joiners wait for the next one.
const MAX_BUFFER_BYTES: usize = 48 * 1024 * 1024;
const MAX_BUFFER_FRAMES: usize = 1800;
/// Without frames for this long and with no mirroring session, the phone counts as stopped.
const IDLE_AFTER: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
}

#[derive(Clone)]
struct Config {
    codec: Codec,
    record: Vec<u8>,
    width: u32,
    height: u32,
    /// Black borders in the coded picture to leave out: left, top, right, bottom.
    crop: [u32; 4],
}

enum Message {
    Text(String),
    Binary(Vec<u8>),
}

struct Client {
    sender: SyncSender<Arc<Message>>,
    /// Skipped frames after a full queue: waits for the next keyframe.
    lagging: bool,
}

struct Frame {
    message: Arc<Message>,
    catch_up: Arc<Message>,
}

#[derive(Default)]
struct Stream {
    config: Option<Config>,
    config_message: Option<Arc<Message>>,
    /// The last keyframe and the frames since it.
    since_keyframe: VecDeque<Frame>,
    buffer_bytes: usize,
    /// The buffer overflowed: new viewers wait for the next keyframe.
    buffer_broken: bool,
    clients: Vec<Client>,
    active: bool,
    frames: u64,
}

struct Server {
    port: u16,
    key: String,
    stop: Arc<AtomicBool>,
}

static STREAM: OnceLock<Mutex<Stream>> = OnceLock::new();
static SERVER: Mutex<Option<Server>> = Mutex::new(None);
static ENABLED: AtomicBool = AtomicBool::new(false);
static LAST_FRAME_MS: AtomicU64 = AtomicU64::new(0);
/// Says whether the app has a mirroring session starting or running.
static SESSION_PROBE: OnceLock<fn() -> bool> = OnceLock::new();
/// Asks the phone for a keyframe, where the mirroring path can.
static KEYFRAME_REQUEST: OnceLock<fn()> = OnceLock::new();

fn stream() -> &'static Mutex<Stream> {
    STREAM.get_or_init(|| Mutex::new(Stream::default()))
}

fn lock_stream() -> std::sync::MutexGuard<'static, Stream> {
    stream().lock().unwrap_or_else(|e| e.into_inner())
}

fn now_ms() -> u64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// Lets the live output know when the app is mirroring, so a still screen (no new frames)
/// isn't taken for a stopped phone.
pub fn set_session_probe(probe: fn() -> bool) {
    let _ = SESSION_PROBE.set(probe);
}

/// How to ask the phone for a keyframe, for a viewer that joins with nothing to start from.
pub fn set_keyframe_request(request: fn()) {
    let _ = KEYFRAME_REQUEST.set(request);
}

/// Whether the server is on. Checked on every frame, so frames cost nothing while it's off.
pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// The key for `dir`, made on first use and kept in `dir/live-output-key`.
pub fn key_in(dir: &Path) -> Result<String, String> {
    let path = dir.join("live-output-key");
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let existing = existing.trim();
        if existing.len() >= 32 && existing.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Ok(existing.to_string());
        }
    }
    let key = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    std::fs::write(&path, &key).map_err(|e| format!("Could not save the live output key: {e}"))?;
    Ok(key)
}

/// The address a page uses to watch.
pub fn link_for(port: u16, key: &str) -> String {
    format!("ws://127.0.0.1:{port}/live?key={key}")
}

/// The page that shows the phone, for a browser: `http://127.0.0.1:port/?key=…`.
pub fn page_link_for(port: u16, key: &str) -> String {
    format!("http://127.0.0.1:{port}/?key={key}")
}

/// The page link while the live output is on.
pub fn current_page_link() -> Option<String> {
    SERVER
        .lock()
        .ok()
        .and_then(|s| s.as_ref().map(|s| page_link_for(s.port, &s.key)))
}

/// Turns the live output on (listening on 127.0.0.1:`port`), with the key kept in `key_dir`.
/// Returns the link for the page.
pub fn start(port: u16, key_dir: &Path) -> Result<String, String> {
    let mut server = SERVER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(running) = server.as_ref() {
        return Ok(link_for(running.port, &running.key));
    }
    let key = key_in(key_dir)?;
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| {
        format!("Port {port} is in use or blocked ({e}). Close what uses it, or pick another port.")
    })?;
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        let key = key.clone();
        thread::Builder::new()
            .name("live-output".into())
            .spawn(move || accept_loop(listener, key, stop))
            .map_err(|e| e.to_string())?;
    }
    {
        let stop = stop.clone();
        thread::Builder::new()
            .name("live-output-state".into())
            .spawn(move || watch_state(stop))
            .map_err(|e| e.to_string())?;
    }
    ENABLED.store(true, Ordering::SeqCst);
    let link = link_for(port, &key);
    *server = Some(Server { port, key, stop });
    Ok(link)
}

/// Turns the live output off and closes every viewer.
pub fn stop() {
    let running = SERVER.lock().unwrap_or_else(|e| e.into_inner()).take();
    ENABLED.store(false, Ordering::SeqCst);
    if let Some(running) = running {
        running.stop.store(true, Ordering::SeqCst);
        // Wakes the blocking accept so its thread ends.
        let _ = TcpStream::connect(("127.0.0.1", running.port));
    }
    let mut s = lock_stream();
    s.clients.clear();
    s.since_keyframe.clear();
    s.buffer_bytes = 0;
}

/// The link while it's on.
pub fn current_link() -> Option<String> {
    SERVER
        .lock()
        .ok()
        .and_then(|s| s.as_ref().map(|s| link_for(s.port, &s.key)))
}

/// Viewers connected now.
pub fn viewers() -> usize {
    lock_stream().clients.len()
}

/// The stream's codec record (`avcC` or `hvcC`) and the picture's size, when it changes.
pub fn set_config(codec: Codec, record: &[u8], width: u32, height: u32) {
    set_config_cropped(codec, record, width, height, [0; 4]);
}

/// The same, for a picture with black borders: `crop` is left, top, right, bottom in pixels.
pub fn set_config_cropped(codec: Codec, record: &[u8], width: u32, height: u32, crop: [u32; 4]) {
    if record.is_empty() {
        return;
    }
    let mut s = lock_stream();
    let same = s.config.as_ref().is_some_and(|c| {
        c.codec == codec
            && c.record == record
            && c.width == width
            && c.height == height
            && c.crop == crop
    });
    if same {
        return;
    }
    s.config = Some(Config {
        codec,
        record: record.to_vec(),
        width,
        height,
        crop,
    });
    // A new configuration needs a new keyframe: what's kept was made with the old one.
    s.since_keyframe.clear();
    s.buffer_bytes = 0;
    s.buffer_broken = false;
    let message = Arc::new(Message::Text(config_json(s.config.as_ref().unwrap())));
    s.config_message = Some(message.clone());
    send_to_all(&mut s, &message, false);
}

/// One access unit as length-prefixed NAL units (4-byte big-endian lengths).
pub fn on_sample(codec: Codec, sample: Vec<u8>, is_keyframe: bool, timestamp_us: u64) {
    if !is_enabled() || sample.is_empty() {
        return;
    }
    LAST_FRAME_MS.store(now_ms(), Ordering::Relaxed);
    let mut s = lock_stream();
    if s.config.as_ref().map(|c| c.codec) != Some(codec) {
        return;
    }
    s.frames += 1;
    if !s.active {
        s.active = true;
        let state = Arc::new(Message::Text(state_json(true)));
        send_to_all(&mut s, &state, false);
    }
    let size = sample.len();
    let frame = Frame {
        message: Arc::new(Message::Binary(frame_bytes(
            &sample,
            is_keyframe,
            false,
            timestamp_us,
        ))),
        catch_up: Arc::new(Message::Binary(frame_bytes(
            &sample,
            is_keyframe,
            true,
            timestamp_us,
        ))),
    };
    if is_keyframe {
        s.since_keyframe.clear();
        s.buffer_bytes = 0;
        s.buffer_broken = false;
    }
    if !s.buffer_broken {
        s.buffer_bytes += size;
        if s.buffer_bytes > MAX_BUFFER_BYTES || s.since_keyframe.len() >= MAX_BUFFER_FRAMES {
            s.since_keyframe.clear();
            s.buffer_bytes = 0;
            s.buffer_broken = true;
        }
    }
    let message = frame.message.clone();
    if !s.buffer_broken {
        s.since_keyframe.push_back(frame);
    }
    send_to_all(&mut s, &message, is_keyframe);
}

fn send_to_all(s: &mut Stream, message: &Arc<Message>, is_keyframe: bool) {
    let binary = matches!(**message, Message::Binary(_));
    s.clients.retain_mut(|client| {
        if binary && client.lagging {
            if !is_keyframe {
                return true;
            }
            client.lagging = false;
        }
        match client.sender.try_send(message.clone()) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                client.lagging = binary;
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    });
}

fn frame_bytes(sample: &[u8], is_keyframe: bool, catch_up: bool, timestamp_us: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(sample.len() + 9);
    out.push(u8::from(is_keyframe) | (u8::from(catch_up) << 1));
    out.extend_from_slice(&timestamp_us.to_be_bytes());
    out.extend_from_slice(sample);
    out
}

fn config_json(config: &Config) -> String {
    let codec = match config.codec {
        Codec::H264 => codec::avc_codec_string(&config.record),
        Codec::Hevc => codec::hevc_codec_string(&config.record),
    };
    serde_json::json!({
        "type": "config",
        "codec": codec,
        "description": base64::engine::general_purpose::STANDARD.encode(&config.record),
        "width": config.width,
        "height": config.height,
        "crop": { "left": config.crop[0], "top": config.crop[1], "right": config.crop[2], "bottom": config.crop[3] },
    })
    .to_string()
}

fn state_json(mirroring: bool) -> String {
    serde_json::json!({ "type": "state", "mirroring": mirroring }).to_string()
}

fn status_json() -> String {
    let s = lock_stream();
    let codec = s.config.as_ref().map(|c| match c.codec {
        Codec::H264 => codec::avc_codec_string(&c.record),
        Codec::Hevc => codec::hevc_codec_string(&c.record),
    });
    serde_json::json!({
        "mirroring": s.active,
        "codec": codec,
        "width": s.config.as_ref().map(|c| c.width),
        "height": s.config.as_ref().map(|c| c.height),
        "viewers": s.clients.len(),
        "frames": s.frames,
    })
    .to_string()
}

/// Says "stopped" once frames have stopped and the app has no session, and drops what was kept.
fn watch_state(stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(500));
        let session = SESSION_PROBE.get().is_some_and(|probe| probe());
        let recent = now_ms().saturating_sub(LAST_FRAME_MS.load(Ordering::Relaxed))
            < IDLE_AFTER.as_millis() as u64;
        let mut s = lock_stream();
        if s.active && !session && !recent {
            s.active = false;
            s.since_keyframe.clear();
            s.buffer_bytes = 0;
            let state = Arc::new(Message::Text(state_json(false)));
            send_to_all(&mut s, &state, false);
        }
    }
}

fn accept_loop(listener: TcpListener, key: String, stop: Arc<AtomicBool>) {
    for connection in listener.incoming() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let Ok(connection) = connection else { continue };
        let key = key.clone();
        let _ = thread::Builder::new()
            .name("live-output-client".into())
            .spawn(move || handle(connection, &key));
    }
}

struct Request {
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn query_value(&self, name: &str) -> Option<&str> {
        self.query.split('&').find_map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (k == name).then_some(v)
        })
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    while !buffer.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 || buffer.len() > 16 * 1024 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&buffer);
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_string();
    let target = first.next()?.to_string();
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let headers = lines
        .take_while(|l| !l.is_empty())
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    Some(Request {
        method,
        path: path.to_string(),
        query: query.to_string(),
        headers,
    })
}

/// Compares in constant time, so the key can't be guessed a character at a time.
fn same_key(given: &str, key: &str) -> bool {
    let (a, b) = (given.as_bytes(), key.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn cors_headers(request: &Request) -> String {
    let origin = request.header("Origin").unwrap_or("*");
    format!(
        "Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\nAccess-Control-Allow-Methods: GET, OPTIONS\r\nAccess-Control-Allow-Headers: *\r\nAccess-Control-Allow-Private-Network: true\r\nAccess-Control-Allow-Local-Network: true\r\n"
    )
}

fn respond(stream: &mut TcpStream, request: &Request, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\n{}Content-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        cors_headers(request),
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
}

fn handle(mut stream: TcpStream, key: &str) {
    let Some(request) = read_request(&mut stream) else {
        return;
    };
    if request.method == "OPTIONS" {
        let response = format!(
            "HTTP/1.1 204 No Content\r\n{}Content-Length: 0\r\nConnection: close\r\n\r\n",
            cors_headers(&request)
        );
        let _ = stream.write_all(response.as_bytes());
        return;
    }
    let authorised = request
        .query_value("key")
        .is_some_and(|given| same_key(given, key));
    if !authorised {
        respond(
            &mut stream,
            &request,
            "403 Forbidden",
            r#"{"error":"This link's key is wrong. Copy the link from iPhone Link again."}"#,
        );
        return;
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/status") => respond(&mut stream, &request, "200 OK", &status_json()),
        ("GET", "/") | ("GET", "/view") => {
            let page = include_str!("viewer.html");
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
                page.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
        ("GET", "/live") => {
            let upgrade = request
                .header("Upgrade")
                .is_some_and(|u| u.eq_ignore_ascii_case("websocket"));
            let Some(socket_key) = request.header("Sec-WebSocket-Key").filter(|_| upgrade) else {
                respond(
                    &mut stream,
                    &request,
                    "426 Upgrade Required",
                    r#"{"error":"Open this with a WebSocket."}"#,
                );
                return;
            };
            serve_viewer(stream, socket_key);
        }
        _ => respond(
            &mut stream,
            &request,
            "404 Not Found",
            r#"{"error":"Not found."}"#,
        ),
    }
}

fn accept_value(socket_key: &str) -> String {
    let digest =
        sha1::digest(format!("{socket_key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest)
}

fn serve_viewer(mut stream: TcpStream, socket_key: &str) {
    let handshake = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        accept_value(socket_key)
    );
    if stream.write_all(handshake.as_bytes()).is_err() {
        return;
    }
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(None);
    let receiver = {
        // What a new viewer needs first: the configuration, the state, and the frames since
        // the last keyframe, all queued under the lock before it joins the live frames, so
        // nothing is missed between them. The queue is sized to hold all of it.
        let mut s = lock_stream();
        let mut first: Vec<Arc<Message>> = Vec::new();
        if let Some(config) = s.config_message.clone() {
            first.push(config);
        }
        first.push(Arc::new(Message::Text(state_json(s.active))));
        let catch_up = !s.buffer_broken && s.config_message.is_some();
        let mut lagging = !catch_up;
        if catch_up {
            let count = s.since_keyframe.len();
            for (index, frame) in s.since_keyframe.iter().enumerate() {
                // The newest kept frame is shown; the ones before it are only decoded.
                first.push(if index + 1 == count {
                    frame.message.clone()
                } else {
                    frame.catch_up.clone()
                });
            }
            lagging = count == 0;
        }
        let (sender, receiver) = sync_channel::<Arc<Message>>(CLIENT_QUEUE + first.len());
        for message in first {
            let _ = sender.try_send(message);
        }
        s.clients.push(Client { sender, lagging });
        if lagging {
            if let Some(request) = KEYFRAME_REQUEST.get() {
                request();
            }
        }
        receiver
    };
    let Ok(reader) = stream.try_clone() else {
        return;
    };
    let closed = Arc::new(AtomicBool::new(false));
    {
        let closed = closed.clone();
        let _ = thread::Builder::new()
            .name("live-output-read".into())
            .spawn(move || read_until_closed(reader, closed));
    }
    write_loop(stream, receiver, closed);
}

/// Reads what the viewer sends (only close and ping matter) until it goes.
fn read_until_closed(mut stream: TcpStream, closed: Arc<AtomicBool>) {
    let mut buffer = [0u8; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                // A close frame (opcode 8) ends it; anything else from a viewer is ignored.
                if n >= 1 && buffer[0] & 0x0f == 8 {
                    break;
                }
            }
        }
    }
    closed.store(true, Ordering::SeqCst);
    let _ = stream.shutdown(Shutdown::Both);
}

fn write_loop(mut stream: TcpStream, receiver: Receiver<Arc<Message>>, closed: Arc<AtomicBool>) {
    loop {
        if closed.load(Ordering::Relaxed) {
            break;
        }
        match receiver.recv_timeout(Duration::from_secs(10)) {
            Ok(message) => {
                if write_message(&mut stream, &message).is_err() {
                    break;
                }
            }
            // Keeps idle connections alive through anything that drops quiet sockets.
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if write_frame(&mut stream, 0x9, &[]).is_err() {
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn write_message(stream: &mut TcpStream, message: &Message) -> std::io::Result<()> {
    match message {
        Message::Text(text) => write_frame(stream, 0x1, text.as_bytes()),
        Message::Binary(bytes) => write_frame(stream, 0x2, bytes),
    }
}

fn write_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut head = Vec::with_capacity(10);
    head.push(0x80 | opcode);
    match payload.len() {
        n if n < 126 => head.push(n as u8),
        n if n <= u16::MAX as usize => {
            head.push(126);
            head.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            head.push(127);
            head.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    stream.write_all(&head)?;
    stream.write_all(payload)
}

/// Where the key is kept when the app doesn't say: next to the app's other data.
pub fn default_key_dir() -> PathBuf {
    std::env::temp_dir().join("iphone-link")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn websocket_accept_matches_the_rfc_example() {
        assert_eq!(
            accept_value("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn frames_carry_flags_and_time() {
        let bytes = frame_bytes(&[0, 0, 0, 1, 0x65], true, true, 0x0102);
        assert_eq!(bytes[0], 0b11);
        assert_eq!(&bytes[1..9], &[0, 0, 0, 0, 0, 0, 1, 2]);
        assert_eq!(&bytes[9..], &[0, 0, 0, 1, 0x65]);
    }

    #[test]
    fn keys_compare_whole() {
        assert!(same_key("abc", "abc"));
        assert!(!same_key("abd", "abc"));
        assert!(!same_key("ab", "abc"));
    }

    fn get(port: u16, target: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(stream, "GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").unwrap();
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply);
        reply
    }

    #[test]
    fn the_page_shows_with_the_key_only() {
        let dir = std::env::temp_dir().join(format!("live-page-test-{}", std::process::id()));
        let port = 48766;
        let link = start(port, &dir).unwrap();
        let key = link.split("key=").nth(1).unwrap().to_string();
        assert_eq!(current_page_link().unwrap(), page_link_for(port, &key));

        let page = get(port, &format!("/?key={key}"));
        assert!(page.starts_with("HTTP/1.1 200 OK"), "{page}");
        assert!(page.contains("Content-Type: text/html"));
        assert!(page.contains("VideoDecoder"));
        assert!(get(port, "/?key=wrong").starts_with("HTTP/1.1 403"));

        stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_key_is_made_once() {
        let dir = std::env::temp_dir().join(format!("live-key-test-{}", std::process::id()));
        let first = key_in(&dir).unwrap();
        let second = key_in(&dir).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.len(), 64);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
