//! The engine behind the WinUI app: the Windows app's server, video pipeline
//! and input router, started without Slint, with JSON commands in and JSON
//! events out.
//!
//! Commands (`{"cmd": ...}`, see [`Engine::command`]):
//! - `api {method, path, body}`: any route of the Windows app's in-process
//!   API (`server_v4::handle_request`), e.g. `POST /api/settings`,
//!   `/api/device/stealth`, `/api/wifi/pair`, `/api/driver/repair`.
//! - `start {udid?, transport?, mode?}`, `stop`, `button {name}`,
//!   `rotate {how}`, `copy_text`, `grab_link`, `paste {text}`, `screenshot`,
//!   `record`, `media_dir {folder}`, `settings`, `set {patch}`,
//!   `swapchain`, `video_resize {width, height}`, `video_corner {radius}`, `refresh`, `shutdown`,
//!   `diagnostic_log`, `logs_folder` (the folder of `winui.log`).
//!
//! Events (`{"type": ...}`): `state` (phase, stage, error), `video` (the
//! picture's size and rotation, first frame), `devices`, `status` (sound,
//! recording, dimmed screen), `settings`, `notice`, `decision` (the start
//! needs the user's choice) and `shortcut` (Alt shortcuts from the keyboard).

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use iphone_link_apple::{devtools, hid, mirror, recorder};
use iphone_link_video::d3d11_context::LiveD3d11Gpu;
use iphone_link_video::video_hwnd::{FitMode, StageKeyEvent, StagePointerEvent};
use serde_json::{json, Value};

use crate::events::{self, json_str, StartOutcome};
use crate::native_input::{GlobalShortcutAction, NativeInputRouter};
use crate::native_video_pipeline::LiveVideoPipeline;
use crate::server_v4::{self, AppState, HttpRequest, NativeServer};
use crate::window_dwm;

/// One JSON event; the string is valid only during the call.
pub type EventCallback = extern "C" fn(ctx: *mut c_void, json: *const c_char);

/// The video pipeline, shared between the app's thread and the engine's.
struct Pipe(LiveVideoPipeline);

/// The server; its threads own the sockets.
struct Server(NativeServer);

pub struct Engine {
    ctx: usize,
    cb: EventCallback,
    state: Arc<Mutex<AppState>>,
    web_dir: PathBuf,
    server: Mutex<Option<Server>>,
    pipeline: Mutex<Option<Pipe>>,
    pipeline_error: String,
    router: Arc<NativeInputRouter>,
    /// Clockwise turn of the picture, as the iPhone's touch sees it.
    rotation: AtomicU32,
    auto_rotate: AtomicBool,
    /// The crop setting (top, bottom, left, right), as the Slint app keeps it.
    crop: Mutex<(u32, u32, u32, u32)>,
    /// The upright picture's size, for touch under a crop.
    dims: Mutex<(u32, u32)>,
    /// The last event of each kind, so unchanged ones are not sent again.
    last: Mutex<HashMap<&'static str, String>>,
    shut_down: AtomicBool,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();

pub fn engine() -> Option<&'static Engine> {
    ENGINE.get()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn str_arg<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Where the log files are: `%LOCALAPPDATA%\iPhoneLink\logs`.
fn logs_dir() -> Option<std::path::PathBuf> {
    iphone_link_apple::app_paths::unified_localappdata_dir().map(|d| d.join("logs"))
}

impl Engine {
    /// Starts the engine once; later calls send the current state again.
    pub fn start(ctx: *mut c_void, cb: EventCallback) {
        if let Some(e) = ENGINE.get() {
            e.resend();
            return;
        }
        // The log file, %LOCALAPPDATA%\iPhoneLink\logs\winui.log (the lines are
        // sanitized: no UDIDs, LAN addresses or user names). A Rust panic is
        // written there too before the process goes down.
        if let Some(dir) = logs_dir() {
            let _ = iphone_link_apple::diag_log::set_file_sink(&dir.join("winui.log"));
        }
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            iphone_link_apple::diag_log::record("panic", &info.to_string());
            default_hook(info);
        }));
        iphone_link_apple::diag_log::record("app", &format!("WinUI engine {} starting", env!("CARGO_PKG_VERSION")));

        // The same start as the Slint app (main.rs, NativeRustUi).
        server_v4::set_headless_mode(true);
        let web_dir = server_v4::resolve_web_root();
        let mut st = AppState::default();
        server_v4::init_persistent_settings_from_disk(&mut st);
        server_v4::GLOBAL_DARK_MODE.store(st.theme != "light", Ordering::SeqCst);
        window_dwm::GLOBAL_AUDIO_PC_ACTIVE.store(
            (st.audio_routing == "pc" || st.audio_routing == "bluetooth") && !st.audio_muted,
            Ordering::SeqCst,
        );
        if let Ok(mut prof) = server_v4::GLOBAL_DEVICE_PROFILE.lock() {
            *prof = st.device_profile.clone();
        }
        let auto_rotate = st.auto_rotate;
        let c = |v: i32| v.clamp(0, 24) as u32;
        let crop = (c(st.crop_top), c(st.crop_bottom), c(st.crop_left), c(st.crop_right));
        let speed = st.trackpad_speed.clamp(10, 400) as u32;
        let state = Arc::new(Mutex::new(st));

        // Port 8765: the MCP server for AI agents and the Shortcuts bridge.
        let server = match NativeServer::start(state.clone(), web_dir.clone(), 8765) {
            Ok(s) => Some(Server(s)),
            Err(e) => {
                eprintln!("iphone-link-win-core: server: {e}");
                None
            }
        };

        let (tx, rx) = mpsc::channel::<GlobalShortcutAction>();
        let router = Arc::new(NativeInputRouter::new(tx));
        router.update_config(|c| c.trackpad_speed_pct = speed);

        let (pipeline, pipeline_error) = match LiveD3d11Gpu::new()
            .map(Arc::new)
            .and_then(|gpu| {
                // Premultiplied: outside the picture's rounded corners the
                // SwapChainPanel shows the phone frame behind it.
                LiveVideoPipeline::new_composition_with_alpha(
                    gpu,
                    16,
                    16,
                    0,
                    iphone_link_video::video_hwnd::DXGI_ALPHA_MODE_PREMULTIPLIED,
                )
            })
        {
            Ok(p) => {
                // The app sizes the panel to the picture's shape, so the
                // swap chain shows it whole; the crop is the pipeline's.
                p.set_fit_mode(FitMode::AutoFit);
                // The pipeline starts hidden, and its render thread then
                // presents only the first frame. The Slint app shows it when
                // the stage appears; here the SwapChainPanel is the stage
                // (XAML hides it when not mirroring), so it always presents.
                p.set_visible(true);
                p.set_auto_rotate_enabled(auto_rotate);
                p.set_crop(crop.0, crop.1, crop.2, crop.3);
                (Some(Pipe(p)), String::new())
            }
            Err(e) => (None, format!("Video could not start: {e}")),
        };

        let created = Engine {
            ctx: ctx as usize,
            cb,
            state,
            web_dir,
            server: Mutex::new(server),
            pipeline: Mutex::new(pipeline),
            pipeline_error,
            router,
            rotation: AtomicU32::new(0),
            auto_rotate: AtomicBool::new(auto_rotate),
            crop: Mutex::new(crop),
            dims: Mutex::new((0, 0)),
            last: Mutex::new(HashMap::new()),
            shut_down: AtomicBool::new(false),
        };
        if ENGINE.set(created).is_err() {
            return;
        }
        let Some(e) = ENGINE.get() else { return };
        crate::dev::init();
        if !e.pipeline_error.is_empty() {
            e.notice(&e.pipeline_error, true);
        }

        std::thread::Builder::new()
            .name("winui-shortcuts".into())
            .spawn(move || {
                for action in rx {
                    if let Some(e) = engine() {
                        e.on_shortcut(action);
                    }
                }
            })
            .ok();
        std::thread::Builder::new().name("winui-tick".into()).spawn(tick_loop).ok();
        std::thread::Builder::new().name("winui-status".into()).spawn(status_loop).ok();
        e.emit_settings();
    }

    // ----- events -----

    fn emit(&self, v: Value) {
        if let Ok(c) = CString::new(v.to_string()) {
            (self.cb)(self.ctx as *mut c_void, c.as_ptr());
        }
    }

    /// Sends `v` unless the last event of this kind was the same.
    fn emit_changed(&self, kind: &'static str, v: Value) {
        let text = v.to_string();
        {
            let mut last = lock(&self.last);
            if last.get(kind) == Some(&text) {
                return;
            }
            last.insert(kind, text);
        }
        self.emit(v);
    }

    fn resend(&self) {
        lock(&self.last).clear();
        self.emit_settings();
    }

    pub fn notice(&self, text: &str, error: bool) {
        self.emit(json!({"type": "notice", "text": text, "error": error}));
    }

    fn busy(&self, text: &str) {
        self.emit(json!({"type": "notice", "text": text, "busy": true}));
    }

    /// Runs `f` off the app's thread and shows its result.
    pub(crate) fn background_job(&'static self, busy: &str, f: impl FnOnce() -> Result<String, String> + Send + 'static) {
        if !busy.is_empty() {
            self.busy(busy);
        }
        std::thread::spawn(move || match f() {
            Ok(msg) if !msg.is_empty() => self.notice(&msg, false),
            Ok(_) => self.emit(json!({"type": "notice", "text": ""})),
            Err(msg) => self.notice(&msg, true),
        });
    }

    fn emit_settings(&self) {
        let (_, body) = self.api("GET", "/api/settings", "");
        let mut v = serde_json::from_str::<Value>(&body).unwrap_or_else(|_| json!({}));
        if let Some(o) = v.as_object_mut() {
            o.insert("type".into(), json!("settings"));
            o.insert("engineVersion".into(), json!(env!("CARGO_PKG_VERSION")));
            // The passcode stays out of events; the app only needs to know.
            let has_pin = o.get("unlockPin").and_then(Value::as_str).is_some_and(|p| !p.is_empty());
            o.remove("unlockPin");
            o.insert("hasUnlockPin".into(), json!(has_pin));
        }
        self.emit(v);
    }

    // ----- the Windows app's API -----

    /// Runs one request through the Windows app's in-process API.
    pub fn api(&self, method: &str, path: &str, body: &str) -> (u16, String) {
        let (clean, query) = match path.split_once('?') {
            Some((p, q)) => (p.to_string(), q.to_string()),
            None => (path.to_string(), String::new()),
        };
        let req = HttpRequest {
            method: method.to_ascii_uppercase(),
            path: clean,
            query,
            headers: HashMap::new(),
            body: body.to_string(),
            body_bytes: body.as_bytes().to_vec(),
        };
        let resp = server_v4::handle_request(&req, &self.state, &self.web_dir);
        (resp.status_code, String::from_utf8_lossy(&resp.body).into_owned())
    }

    fn api_value(&self, method: &str, path: &str, body: &str) -> Value {
        let (_, text) = self.api(method, path, body);
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    }

    /// The `message_en` / `message` / `error` of an API answer, for a notice.
    fn api_message(v: &Value) -> (bool, String) {
        let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(true);
        let msg = ["message_en", "message", "error", "status"]
            .iter()
            .filter_map(|k| v.get(*k).and_then(Value::as_str))
            .find(|m| !m.is_empty() && *m != "ok")
            .unwrap_or("")
            .to_string();
        (ok, msg)
    }

    // ----- video and input -----

    fn with_pipe<R>(&self, f: impl FnOnce(&LiveVideoPipeline) -> R) -> Option<R> {
        lock(&self.pipeline).as_ref().map(|p| f(&p.0))
    }

    fn apply_rotation(&self, deg: u32) {
        let deg = deg % 360;
        self.rotation.store(deg, Ordering::Release);
        hid::set_active_rotation_deg(deg);
        self.router.update_config(|c| c.rotation_deg = deg);
        self.with_pipe(|p| {
            p.set_rotation(deg as u16);
            p.set_window_landscape(deg % 180 == 90);
        });
    }

    /// A point on the shown picture as the iPhone's touch.
    fn to_hid(&self, nx: f32, ny: f32) -> (u16, u16) {
        events::shown_norm_to_hid(
            f64::from(nx),
            f64::from(ny),
            self.rotation.load(Ordering::Acquire),
            *lock(&self.dims),
            *lock(&self.crop),
        )
    }

    /// The mouse on the picture: `kind` 0 down, 1 drag, 2 up; the point is
    /// 0..1 from the shown picture's top-left.
    pub fn pointer(&self, kind: i32, nx: f32, ny: f32) {
        let (hid_x, hid_y) = self.to_hid(nx, ny);
        let ev = match kind {
            0 => StagePointerEvent::Down { hid_x, hid_y },
            1 => StagePointerEvent::Move { hid_x, hid_y },
            _ => StagePointerEvent::Up { hid_x, hid_y },
        };
        self.router.handle_pointer_event(ev);
    }

    /// A wheel or touchpad scroll at a point on the picture. Deltas in wheel
    /// units (120 a notch), positive up and right; Ctrl pinches.
    pub fn wheel(&self, nx: f32, ny: f32, dx: i32, dy: i32, ctrl: bool) {
        let (hid_x, hid_y) = self.to_hid(nx, ny);
        self.router.handle_pointer_event(StagePointerEvent::Wheel { hid_x, hid_y, delta_y: dy, delta_x: dx, ctrl });
    }

    /// A key: `kind` 0 down, 1 up. `vk` is the Windows virtual-key code.
    pub fn key(&self, kind: i32, vk: u16, ctrl: bool, alt: bool, shift: bool, repeat: bool) {
        let ev = if kind == 0 {
            StageKeyEvent::KeyDown { vk, ctrl, alt, shift, repeat }
        } else {
            StageKeyEvent::KeyUp { vk, ctrl, alt, shift }
        };
        self.router.handle_key_event(ev);
    }

    /// A typed character (after the keyboard layout).
    pub fn char(&self, ch: char, ctrl: bool, alt: bool) {
        self.router.handle_key_event(StageKeyEvent::Char { ch, ctrl, alt });
    }

    /// The router's Alt shortcuts (Alt+C copy text, ...): the app runs them.
    fn on_shortcut(&self, action: GlobalShortcutAction) {
        let name = match action {
            GlobalShortcutAction::ToggleKeyboard => "toggle_keyboard",
            GlobalShortcutAction::CopyOcr => "copy_text",
            GlobalShortcutAction::PastePcText => "paste",
            GlobalShortcutAction::GrabLink => "grab_link",
            GlobalShortcutAction::ClearCache => "clear_cache",
            GlobalShortcutAction::ToggleLandscape => "toggle_landscape",
            GlobalShortcutAction::ToggleStealth => "toggle_stealth",
            GlobalShortcutAction::LockScreen => "lock",
            GlobalShortcutAction::WakeUnlock => "wake_unlock",
            GlobalShortcutAction::ToggleMute => "toggle_mute",
            GlobalShortcutAction::SwipeBack => "swipe_back",
            GlobalShortcutAction::IosCmd(_) => return,
        };
        self.emit(json!({"type": "shortcut", "action": name}));
    }

    pub(crate) fn press(&self, name: &str) -> Result<(), String> {
        let name = name.trim().to_ascii_lowercase();
        if matches!(name.as_str(), "home" | "recent" | "app-switcher") {
            self.with_pipe(|p| p.notify_autorotate_nav_home_recent());
            let _ = mirror::global_apply_orientation(None, None, Some(name.as_str()), None);
        }
        let sent = match name.as_str() {
            "home" => hid::dispatch_physical_button_name("home", "press"),
            "recent" | "app-switcher" => {
                // A double press of Home, as the Slint app's dock does.
                let a = hid::dispatch_physical_button_name("home", "press");
                std::thread::sleep(Duration::from_millis(120));
                a.and(hid::dispatch_physical_button_name("home", "press"))
            }
            "lock" | "power" => {
                let v = self.api_value("POST", "/api/device/lock", "{}");
                Ok(v.get("ok").and_then(Value::as_bool).unwrap_or(true))
            }
            "back" | "right" | "notifications" | "control_center" => hid::dispatch_physical_swipe_direction(&name),
            "volume-up" | "volume-down" | "mute" | "wake" => hid::dispatch_physical_button_name(&name, "press"),
            other => return Err(format!("unknown button {other}")),
        };
        if matches!(name.as_str(), "home" | "recent" | "notifications" | "control_center") {
            mirror::request_live_pli();
        }
        match sent {
            Ok(true) => Ok(()),
            Ok(false) => Err("Start mirroring first.".into()),
            Err(e) => Err(e),
        }
    }

    // ----- commands -----

    /// Runs one JSON command; returns `{"ok": true, ...}` or `{"ok": false, "error"}`.
    pub fn command(&'static self, req: &Value) -> Value {
        let result = self.run(req);
        match result {
            Ok(Value::Object(mut o)) => {
                o.insert("ok".into(), json!(true));
                Value::Object(o)
            }
            Ok(Value::Null) => json!({"ok": true}),
            Ok(other) => json!({"ok": true, "value": other}),
            Err(e) => json!({"ok": false, "error": e}),
        }
    }

    fn run(&'static self, req: &Value) -> Result<Value, String> {
        match str_arg(req, "cmd") {
            "api" => {
                let method = Some(str_arg(req, "method")).filter(|m| !m.is_empty()).unwrap_or("GET");
                let path = str_arg(req, "path");
                if !path.starts_with('/') {
                    return Err("api needs a path".into());
                }
                let body = match req.get("body") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Null) | None => String::new(),
                    Some(v) => v.to_string(),
                };
                let req_body = body.clone();
                let (status, text) = self.api(method, path, &body);
                let body = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
                // Settings changed here show at once in the app.
                if path.starts_with("/api/settings") && method.eq_ignore_ascii_case("POST") {
                    if let Ok(patch) = serde_json::from_str::<Value>(&req_body) {
                        self.apply_settings(&patch);
                    }
                    self.emit_settings();
                }
                Ok(json!({"status": status, "body": body}))
            }
            "start" => {
                let udid = str_arg(req, "udid").to_string();
                let transport = str_arg(req, "transport").to_string();
                let mode = str_arg(req, "mode").to_string();
                self.prepare_start();
                std::thread::Builder::new()
                    .name("winui-start".into())
                    .spawn(move || self.start_mirroring(udid, transport, mode))
                    .map_err(|e| e.to_string())?;
                Ok(Value::Null)
            }
            "stop" => {
                self.router.cancel_active_touch();
                std::thread::spawn(move || {
                    let _ = self.api("POST", "/api/screen/stop", "{}");
                });
                Ok(Value::Null)
            }
            "button" => {
                let name = str_arg(req, "name").to_string();
                std::thread::spawn(move || {
                    if let Err(e) = self.press(&name) {
                        self.notice(&e, true);
                    }
                });
                Ok(Value::Null)
            }
            "rotate" => {
                let cur = self.rotation.load(Ordering::Acquire);
                let next = if str_arg(req, "how") == "cycle" {
                    (cur + 90) % 360
                } else if cur % 180 == 90 {
                    0
                } else {
                    90
                };
                self.with_pipe(|p| p.notify_autorotate_manual_override(next % 180 == 90));
                let _ = mirror::global_apply_orientation(Some(next), None, None, None);
                self.apply_rotation(next);
                Ok(json!({"rotation": next}))
            }
            "video_resize" => {
                let w = req.get("width").and_then(Value::as_u64).unwrap_or(16).clamp(16, 16384) as u32;
                let h = req.get("height").and_then(Value::as_u64).unwrap_or(16).clamp(16, 16384) as u32;
                let changed = self.with_pipe(|p| p.resize_composition(w, h)).transpose()?.unwrap_or(false);
                Ok(json!({"resized": changed}))
            }
            "video_corner" => {
                // XAML cannot round a SwapChainPanel, so the shader does.
                let r = req.get("radius").and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 4096.0) as f32;
                self.with_pipe(|p| p.set_corner_radius(r));
                Ok(json!({}))
            }
            "swapchain" => {
                let ptr = self.with_pipe(|p| p.swapchain_ptr()).flatten().map(|p| p as usize).unwrap_or(0);
                if ptr == 0 {
                    return Err(if self.pipeline_error.is_empty() {
                        "No video swap chain.".into()
                    } else {
                        self.pipeline_error.clone()
                    });
                }
                Ok(json!({"ptr": ptr}))
            }
            "copy_text" => {
                let bmp = self.with_pipe(|p| p.capture_lossless_bmp().ok()).flatten();
                self.background_job("Reading the screen...", move || {
                    let body = match bmp {
                        Some(b) => format!(
                            r#"{{"action":"copy","frameDataUrl":{}}}"#,
                            json_str(&format!("data:image/bmp;base64,{}", mirror::base64_encode(&b)))
                        ),
                        None => r#"{"action":"copy"}"#.to_string(),
                    };
                    let v = self.api_value("POST", "/api/keyboard/shortcut", &body);
                    let (ok, msg) = Self::api_message(&v);
                    if ok {
                        Ok(if msg.is_empty() { "Copied the text on the screen.".into() } else { msg })
                    } else {
                        Err(if msg.is_empty() { "No text found on the screen.".into() } else { msg })
                    }
                });
                Ok(Value::Null)
            }
            "grab_link" => {
                let bmp = self.with_pipe(|p| p.capture_lossless_bmp().ok()).flatten();
                self.background_job("Looking for a link...", move || {
                    let body = match bmp {
                        Some(b) => {
                            let url = json_str(&format!("data:image/bmp;base64,{}", mirror::base64_encode(&b)));
                            format!(
                                r#"{{"action":"grab-link","frameDataUrl":{url},"tailFrameDataUrl":{url},"frames":[{url}],"waitResult":true}}"#
                            )
                        }
                        None => r#"{"action":"grab-link"}"#.to_string(),
                    };
                    let v = self.api_value("POST", "/api/social/grab-link", &body);
                    let text = v.to_string();
                    let found = v.get("ok").and_then(Value::as_bool).unwrap_or(false) && text.contains("http");
                    let link = ["url", "link"]
                        .iter()
                        .find_map(|k| v.get(*k).and_then(Value::as_str))
                        .unwrap_or("")
                        .to_string();
                    if found {
                        Ok(if link.is_empty() { "Link copied.".into() } else { format!("Copied {link}") })
                    } else {
                        Err("No link found on the screen.".into())
                    }
                });
                Ok(Value::Null)
            }
            "paste" => {
                let text = str_arg(req, "text").to_string();
                if text.is_empty() {
                    return Err("The clipboard has no text.".into());
                }
                self.background_job("", move || {
                    let v = self.api_value("POST", "/api/keyboard/paste", &format!(r#"{{"text":{}}}"#, json_str(&text)));
                    let (ok, msg) = Self::api_message(&v);
                    if ok {
                        Ok(String::new())
                    } else {
                        Err(if msg.is_empty() { "Paste failed.".into() } else { msg })
                    }
                });
                Ok(Value::Null)
            }
            "screenshot" => {
                let rgba = self.with_pipe(|p| p.capture_rgba_thumbnail(8192, 8192)).flatten();
                self.background_job("Taking a screenshot...", move || {
                    let png = match rgba {
                        Some((px, w, h)) => encode_png(&px, w, h)?,
                        None => devtools::screenshot_png().map_err(|e| format!("Screenshot failed: {e}"))?,
                    };
                    let path = media_file("Pictures", "png");
                    if let Some(dir) = path.parent() {
                        std::fs::create_dir_all(dir).map_err(|e| format!("Screenshot folder: {e}"))?;
                    }
                    std::fs::write(&path, &png).map_err(|e| format!("Save screenshot: {e}"))?;
                    Ok(format!("Saved {}", path.display()))
                });
                Ok(Value::Null)
            }
            "record" => {
                if recorder::is_recording() {
                    self.background_job("Saving the recording...", || {
                        let s = recorder::stop()?;
                        Ok(format!("Saved {} ({}, {} frames)", s.path.display(), fmt_clock(s.duration_ms), s.frames))
                    });
                    Ok(json!({"recording": false}))
                } else {
                    let path = media_file("Videos", "mp4");
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    recorder::start(&path).map(|()| {
                        mirror::request_live_pli();
                        json!({"recording": true})
                    })
                }
            }
            "media_dir" => {
                let dir = media_dir(str_arg(req, "folder"));
                let _ = std::fs::create_dir_all(&dir);
                Ok(json!({"path": dir.to_string_lossy()}))
            }
            // The Slint app's "Copy log": the report without personal data.
            "diagnostic_log" => Ok(json!({"text": server_v4::build_zero_pii_diagnostic_report(&self.state)})),
            "logs_folder" => Ok(json!({"path": logs_dir().map(|d| d.display().to_string()).unwrap_or_default()})),
            "settings" => {
                lock(&self.last).remove("settings");
                self.emit_settings();
                Ok(Value::Null)
            }
            "set" => {
                let patch = req.get("patch").cloned().unwrap_or_else(|| json!({}));
                let v = self.api_value("POST", "/api/settings", &patch.to_string());
                self.apply_settings(&patch);
                self.emit_settings();
                Ok(json!({"saved": v.get("saved").cloned().unwrap_or(Value::Bool(true))}))
            }
            "refresh" => {
                std::thread::spawn(move || {
                    let _ = self.api("GET", "/api/status/refresh?force=1", "");
                    self.poll_status();
                });
                Ok(Value::Null)
            }
            "shutdown" => {
                self.shutdown();
                Ok(Value::Null)
            }
            other => crate::dev::command(self, other, req).unwrap_or_else(|| Err(format!("unknown command {other:?}"))),
        }
    }

    /// A new session: the pipeline forgets the last one, the picture is upright.
    pub(crate) fn prepare_start(&self) {
        self.with_pipe(|p| p.reset_for_new_session());
        self.apply_rotation(0);
        self.router.cancel_active_touch();
    }

    /// What a settings change means for the pipeline and the router.
    fn apply_settings(&self, patch: &Value) {
        if let Some(ar) = patch.get("autoRotate").and_then(Value::as_bool) {
            self.auto_rotate.store(ar, Ordering::Release);
            self.with_pipe(|p| p.set_auto_rotate_enabled(ar));
            let _ = mirror::global_apply_orientation(None, Some(ar), None, None);
        }
        if let Some(c) = patch.get("crop").and_then(Value::as_object) {
            let mut crop = lock(&self.crop);
            let side = |k: &str, cur: u32| c.get(k).and_then(Value::as_i64).map_or(cur, |v| v.clamp(0, 24) as u32);
            *crop = (side("top", crop.0), side("bottom", crop.1), side("left", crop.2), side("right", crop.3));
            let (t, b, l, r) = *crop;
            drop(crop);
            self.with_pipe(|p| p.set_crop(t, b, l, r));
        }
        if let Some(speed) = patch.get("trackpadSpeed").and_then(Value::as_i64) {
            let s = speed.clamp(10, 400) as u32;
            self.router.update_config(|c| c.trackpad_speed_pct = s);
        }
    }

    /// The Slint app's start (`resolve_udid_and_start_mirror_v2`): pick the
    /// iPhone, then ask the server to start.
    fn start_mirroring(&self, mut udid: String, transport: String, mode: String) {
        let transport = if transport.is_empty() {
            lock(&self.state).transport.clone()
        } else {
            transport
        };
        let tr = if transport.eq_ignore_ascii_case("wifi") { "wifi" } else { "usb" };
        let mode = if mode.eq_ignore_ascii_case("airplay") { "airplay" } else { "auto" };
        self.busy(if mode == "airplay" { "Waiting for AirPlay..." } else { "Connecting..." });
        if udid.is_empty() {
            let selected = |v: &Value| str_arg(v, "selectedUdid").to_string();
            udid = selected(&self.api_value("GET", "/api/status", ""));
            if udid.is_empty() {
                if tr == "wifi" {
                    let _ = self.api("POST", "/api/wifi/scan", "{}");
                } else {
                    let _ = self.api("GET", "/api/status/refresh?force=1", "");
                }
                udid = selected(&self.api_value("GET", "/api/status", ""));
            }
        }
        if udid.is_empty() && mode != "airplay" {
            self.notice("No iPhone found yet. Plug it in with a cable, or scan for it over Wi-Fi.", true);
            return;
        }
        let body = format!(
            r#"{{"udid":{},"transport":{},"mode":{},"streamMode":{},"honestGate":true}}"#,
            json_str(&udid),
            json_str(tr),
            json_str(mode),
            json_str(mode)
        );
        let resp = self.api_value("POST", "/api/screen/start", &body);
        match events::start_outcome(&resp) {
            StartOutcome::Started => self.emit(json!({"type": "notice", "text": ""})),
            StartOutcome::Decision { reason, message } => {
                self.emit(json!({"type": "decision", "reason": reason, "message": message, "udid": udid, "transport": tr}));
            }
            StartOutcome::Error(msg) => self.notice(&msg, true),
        }
    }

    /// Devices, sound, recording and the dimmed screen.
    fn poll_status(&self) {
        let status = self.api_value("GET", "/api/status", "");
        if status.is_object() {
            self.emit_changed("devices", events::devices_event(&status));
        }
        let rec = recorder::status();
        let (pc_on, pc_connecting, _) = iphone_link_audio::global_pc_audio_bridge_full_status();
        let ap = iphone_link_apple::airplay::get_airplay_audio_snapshot();
        self.emit_changed(
            "status",
            json!({
                "type": "status",
                "recording": {
                    "active": rec.active,
                    "waiting": rec.waiting,
                    "label": fmt_clock(rec.elapsed_ms),
                    "error": rec.error,
                },
                "stealth": hid::is_stealth_dim_active(),
                "audio": {
                    "pc_active": pc_on,
                    "pc_connecting": pc_connecting,
                    "airplay_active": mirror::is_airplay_active() && ap.active,
                },
                "server": lock(&self.server).is_some(),
            }),
        );
    }

    fn shutdown(&self) {
        if self.shut_down.swap(true, Ordering::AcqRel) {
            return;
        }
        if recorder::is_recording() {
            let _ = recorder::stop();
        }
        let _ = mirror::global_stop_screen();
        // As the Slint app's close: the iPhone's sound stops with the app.
        iphone_link_audio::stop_global_pc_audio_bridge();
        if let Some(s) = lock(&self.server).take() {
            s.0.stop();
        }
        if let Some(mut p) = lock(&self.pipeline).take() {
            p.0.shutdown();
        }
    }
}

/// Every 40 ms, as the Slint app's timer: auto-rotate, the picture's size,
/// and (every 240 ms) the phase, the stuck-connection watchdog and sound.
fn tick_loop() {
    let mut n: u64 = 0;
    let mut watch = events::ConnectWatch::default();
    let mut audio_gen: u64 = 0;
    let mut was_running = false;
    loop {
        std::thread::sleep(Duration::from_millis(40));
        let Some(e) = engine() else { continue };
        if e.shut_down.load(Ordering::Acquire) {
            return;
        }
        n += 1;
        let screen: Value = serde_json::from_str(&mirror::global_screen_status_json()).unwrap_or(Value::Null);
        let sphase = str_arg(&screen, "phase").to_string();
        let stage = str_arg(&screen, "stage").to_string();
        let reconnecting = screen.get("reconnecting").and_then(Value::as_bool).unwrap_or(false);
        let airplay = mirror::is_airplay_active();
        let standalone = mirror::is_airplay_standalone_no_hid_active();
        e.router.update_config(|c| c.airplay_no_hid = standalone);

        let tel = e.with_pipe(|p| (p.telemetry(), p.detected_pad_trim(), p.presented_src_size()));
        let presented = tel.as_ref().map(|t| t.0.presented_frames).unwrap_or(0);
        let running = sphase == "running";
        if running && !was_running {
            crate::dev::on_mirroring_started(e);
        }
        was_running = running;
        let has_frame = running && presented > 0;

        // Auto-rotate (HEVC); back upright when the session ends.
        if has_frame && !airplay && e.auto_rotate.load(Ordering::Acquire) {
            if let Some(deg) = e.with_pipe(|p| p.take_pending_hevc_autorotate_deg()).flatten() {
                if u32::from(deg) != e.rotation.load(Ordering::Acquire) {
                    e.apply_rotation(u32::from(deg));
                }
            }
        } else if !running && e.rotation.load(Ordering::Acquire) != 0 {
            e.apply_rotation(0);
        }

        if let Some((t, trim, drawn)) = &tel {
            let rot = e.rotation.load(Ordering::Acquire);
            let upright = events::shown_size(t.width, t.height, *trim, 0);
            *lock(&e.dims) = upright;
            // The rectangle the pipeline drew, when it has drawn one: the
            // window's screen takes exactly that shape, so the picture fills it.
            let (w, h) = match drawn {
                Some(d) if has_frame => events::turned(*d, rot),
                _ => events::shown_size_cropped(t.width, t.height, *trim, rot, *lock(&e.crop)),
            };
            e.emit_changed(
                "video",
                json!({
                    "type": "video",
                    "width": w,
                    "height": h,
                    "rotation": rot,
                    "has_frame": has_frame,
                    "codec": t.codec,
                }),
            );
        }

        if !n.is_multiple_of(6) {
            continue;
        }
        let phase = events::Phase::from_screen(&sphase, reconnecting, has_frame);
        let fps = screen.get("fps").and_then(Value::as_f64).unwrap_or(0.0);
        e.emit_changed(
            "state",
            json!({
                "type": "state",
                "phase": phase.as_str(),
                "screen_phase": sphase,
                "stage": stage,
                "detail": str_arg(&screen, "stageDetail"),
                "progress": screen.get("stageProgress").cloned().unwrap_or(Value::Null),
                "error": screen.get("error").cloned().unwrap_or(Value::Null),
                "note": screen.get("note").cloned().unwrap_or(Value::Null),
                "transport": str_arg(&screen, "transport"),
                "udid": screen.get("udid").cloned().unwrap_or(Value::Null),
                "airplay": airplay,
                "reconnecting": reconnecting,
                "fps": fps.round(),
            }),
        );

        // The Slint app's watchdog: give up on a connection that hangs. Its
        // clocks start afresh with each connection and each new step.
        let reason = watch.observe(
            mirror::current_live_session_gen(),
            &sphase,
            airplay,
            &stage,
            str_arg(&screen, "stageDetail"),
            Instant::now(),
        );
        if let Some(reason) = reason {
            iphone_link_apple::diag_log::record("watchdog", &format!("aborted reason={reason} stage={stage}"));
            let _ = mirror::global_stop_screen();
            e.notice(
                &format!(
                    "Connecting took too long ({}). Unlock the iPhone, check the cable or Wi-Fi, and try again.",
                    if reason == "total_timeout" { "no picture" } else { "stuck" }
                ),
                true,
            );
        }

        // The iPhone's sound on this PC once the first frame shows (the
        // Slint app's `should_trigger_auto_audio_on_running`).
        let gen = mirror::current_live_session_gen();
        let (pc_route, muted) = {
            let st = lock(&e.state);
            (st.audio_routing == "pc", st.audio_muted)
        };
        if running
            && presented >= 1
            && !airplay
            && stage != "waiting_airplay"
            && pc_route
            && !muted
            && !server_v4::AUDIO_MANUALLY_STOPPED_THIS_SESSION.load(Ordering::SeqCst)
            && gen > 0
            && gen != audio_gen
        {
            audio_gen = gen;
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(250));
                if mirror::current_live_session_gen() != gen || mirror::is_airplay_active() {
                    return;
                }
                if !iphone_link_audio::is_global_pc_audio_bridge_active()
                    && !iphone_link_audio::is_global_pc_audio_bridge_connecting()
                {
                    if let Some(e) = engine() {
                        let _ = e.api("POST", "/api/audio", r#"{"audioOut":"pc","muted":false,"forceStream":true}"#);
                    }
                }
            });
        }
    }
}

/// Devices and status every two seconds.
fn status_loop() {
    loop {
        let Some(e) = engine() else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        if e.shut_down.load(Ordering::Acquire) {
            return;
        }
        e.poll_status();
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn media_dir(folder: &str) -> PathBuf {
    let sub = match folder {
        "Videos" | "Movies" => "Videos",
        _ => "Pictures",
    };
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(sub)
        .join("iPhone Link")
}

fn media_file(folder: &str, ext: &str) -> PathBuf {
    media_dir(folder).join(recorder::timestamped_name("iPhone", ext))
}

fn fmt_clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

fn encode_png(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}
