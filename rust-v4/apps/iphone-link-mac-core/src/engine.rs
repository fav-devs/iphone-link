//! The engine behind the SwiftUI app: the same supervisor, video, sound,
//! input and Developer code as the Slint Mac app (`apps/iphone-link-mac/src/app.rs`),
//! with the window left to Swift.
//!
//! Swift gets two kinds of callback:
//! - events: one JSON object each, with a `type` of `state` (the supervisor's
//!   snapshot), `settings`, `status` (sound, recording, motion; every second),
//!   `notice` (a result to show), `agent_info`, `video_error` or `video_stopped`;
//! - frames: a decoded, IOSurface-backed BGRA `CVPixelBuffer` (+1 retained)
//!   with the visible crop and the rotation to show it with. Swift puts it on
//!   a layer and turns the layer, so no pixel is copied on the CPU.
//!
//! and calls [`Engine::command`] with JSON (`{"cmd": "start"}`, ...) for
//! everything else. Callbacks run on the engine's threads.

use std::ffi::{c_char, c_void, CString};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use iphone_link_apple::mirror::{self, BoundedNativeVideoQueue, NativeVideoEvent, NativeVideoSink};
use iphone_link_apple::{airplay, amfi, devtools, diag_log, hid, live_output, motion, physical_stream, recorder, wda_agent};
use iphone_link_video::autorotate::{ProbeGrid120x260, GRID_HEIGHT, GRID_WIDTH};
use serde_json::{json, Value};

use crate::devcore;
use crate::geometry::{fit_rect, rotated_size, sample_bgra_grid, shown_norm_to_hid, view_to_norm, view_to_norm_clamped, visible_crop};
use crate::keys::{self, KeyAction};
use crate::plan::Transport;
use crate::rotation::Rotation;
use crate::scroll::ScrollGesture;
use crate::session::{Controller, Phase, Snapshot};
use crate::settings::{self, Settings};
use crate::vt_decoder::{DecodeError, VtHevcDecoder};
use crate::{agent_api, agent_server, keymap, ocr, shortcut, ui_model};

/// Where a frame's picture is and how to turn it (`IplFrameInfo` in C).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct IplFrameInfo {
    /// The visible part of the buffer, in buffer pixels.
    pub crop_x: u32,
    pub crop_y: u32,
    pub crop_w: u32,
    pub crop_h: u32,
    pub buffer_w: u32,
    pub buffer_h: u32,
    /// Show the crop turned this many degrees clockwise (0, 90, 180, 270).
    pub rotation: u32,
}

pub type EventCallback = extern "C" fn(ctx: *mut c_void, json: *const c_char);
pub type FrameCallback = extern "C" fn(ctx: *mut c_void, pixel_buffer: *mut c_void, info: *const IplFrameInfo);

struct Callbacks {
    /// Swift's context pointer, kept as an integer so it can cross threads.
    ctx: usize,
    event: EventCallback,
    frame: FrameCallback,
}

#[derive(Default)]
struct LogView {
    on: bool,
}

pub struct Engine {
    cb: Callbacks,
    settings: Mutex<Settings>,
    settings_file: PathBuf,
    controller: Controller,
    rotation: Arc<Rotation>,
    /// The picture as shown (after rotation): width, height, rotation.
    shown: Mutex<(f32, f32, u32)>,
    streaming: AtomicBool,
    touch: Mutex<Option<(f32, f32)>>,
    scroll: Mutex<ScrollGesture>,
    clock: Instant,
    logs: Mutex<LogView>,
    last_state: Mutex<Value>,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn engine() -> Option<&'static Engine> {
    ENGINE.get()
}

fn phase_str(p: Phase) -> &'static str {
    match p {
        Phase::Stopped => "stopped",
        Phase::Waiting => "waiting",
        Phase::Connecting => "connecting",
        Phase::Streaming => "streaming",
        Phase::Error => "error",
    }
}

fn str_arg<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn bool_arg(v: &Value, key: &str) -> Option<bool> {
    v.get(key).and_then(Value::as_bool)
}

impl Engine {
    /// Starts everything once. Later calls only send the current settings
    /// and state again (a new window, for example).
    pub fn start(ctx: *mut c_void, event: EventCallback, frame: FrameCallback) {
        if let Some(e) = ENGINE.get() {
            e.emit_settings();
            let st = lock(&e.last_state).clone();
            if !st.is_null() {
                e.emit(st);
            }
            return;
        }
        diag_log::set_echo_to_stderr(true);
        let data_dir = iphone_link_apple::app_paths::resolve_app_data_dir();
        eprintln!("iphone-link-mac-core: app data in {}", data_dir.display());
        let settings_file = settings::settings_path(&data_dir);
        let st = Settings::load_from(&settings_file);

        // Sound comes to the Mac unless turned off; Wi-Fi pairing is set up
        // over USB the first time a phone is mirrored on the cable.
        airplay::set_coredevice_audio_to_pc(st.audio_enabled);
        airplay::apply_live_audio_config(
            Some(u32::from(st.volume)),
            Some(st.audio_buffer.as_str()),
            Some(st.lip_sync),
            Some(st.audio_muted),
        );
        physical_stream::set_auto_wifi_setup_over_usb(true);

        let controller = Controller::new(Transport::parse(&st.transport), &st.selected_udid, &st.wifi_address);
        let rotation = Rotation::new(st.auto_rotate);
        let created = Engine {
            cb: Callbacks {
                ctx: ctx as usize,
                event,
                frame,
            },
            settings: Mutex::new(st),
            settings_file,
            controller,
            rotation,
            shown: Mutex::new((0.0, 0.0, 0)),
            streaming: AtomicBool::new(false),
            touch: Mutex::new(None),
            scroll: Mutex::new(ScrollGesture::default()),
            clock: Instant::now(),
            logs: Mutex::new(LogView::default()),
            last_state: Mutex::new(Value::Null),
        };
        if ENGINE.set(created).is_err() {
            return;
        }
        let Some(e) = ENGINE.get() else { return };
        diag_log::record("mac_native", &format!("engine started v{}", env!("CARGO_PKG_VERSION")));

        // Developer tools and the agent server.
        {
            let (remote, motion_on, server) = {
                let s = lock(&e.settings);
                (s.agent_remote, s.tilt_mode == "motion", s.agent_server)
            };
            e.apply_remote(remote);
            motion::set_enabled(motion_on);
            agent_server::set_extra_handler(shortcut_request);
            crate::ocr_engine::set_provider(ocr::recognize);
            if server {
                agent_server::start();
            }
            if lock(&e.settings).shortcut_bridge {
                e.listen_lan();
            }
            if lock(&e.settings).live_output {
                if let Err(err) = live_output::start() {
                    diag_log::record("live_output", &format!("could not start: {err}"));
                }
            }
        }

        // Video.
        let queue = BoundedNativeVideoQueue::default();
        let sink: Arc<dyn NativeVideoSink> = Arc::new(queue.clone());
        mirror::register_native_video_sink(Some(sink));
        let _ = std::thread::Builder::new()
            .name("iphone-link-native-video".into())
            .spawn(move || video_loop(queue));

        // Supervisor.
        e.controller.spawn(|snap| {
            if let Some(e) = engine() {
                e.on_snapshot(snap);
            }
        });

        // Scroll release (every 16 ms) and status (every second).
        let _ = std::thread::Builder::new()
            .name("iphone-link-native-tick".into())
            .spawn(|| {
                let mut last_status = Instant::now() - Duration::from_secs(2);
                loop {
                    std::thread::sleep(Duration::from_millis(16));
                    let Some(e) = engine() else { continue };
                    let lift = lock(&e.scroll).on_tick(e.now_ms());
                    if let Some(f) = lift {
                        e.finger(false, f.nx, f.ny);
                    }
                    if last_status.elapsed() >= Duration::from_secs(1) {
                        last_status = Instant::now();
                        e.emit_status();
                    }
                }
            });

        e.emit_settings();
    }

    fn now_ms(&self) -> u64 {
        self.clock.elapsed().as_millis() as u64
    }

    // ----- events -----

    fn emit(&self, v: Value) {
        let Ok(text) = CString::new(v.to_string()) else { return };
        (self.cb.event)(self.cb.ctx as *mut c_void, text.as_ptr());
    }

    fn notice(&self, text: impl Into<String>, error: bool) {
        self.emit(json!({"type": "notice", "text": text.into(), "error": error, "busy": false}));
    }

    /// Runs `job` on its own thread, with a "busy" notice first and its
    /// result as a notice after.
    fn background(&self, busy: &str, job: impl FnOnce() -> Result<String, String> + Send + 'static) {
        self.emit(json!({"type": "notice", "text": busy, "error": false, "busy": true}));
        std::thread::spawn(move || {
            let res = job();
            if let Some(e) = engine() {
                match res {
                    Ok(t) => e.notice(t, false),
                    Err(t) => e.notice(t, true),
                }
            }
        });
    }

    fn settings_json(&self) -> Value {
        let s = lock(&self.settings).clone();
        let mut v = serde_json::to_value(&s).unwrap_or(Value::Null);
        if let Some(o) = v.as_object_mut() {
            o.insert("type".into(), json!("settings"));
            o.insert("version".into(), json!(env!("CARGO_PKG_VERSION")));
            o.insert("mcp_setup".into(), json!(devcore::mcp_setup_command(&s.agent_token)));
            // The token itself stays out of the event; "Copy setup" gets it.
            o.remove("agent_token");
        }
        v
    }

    fn emit_settings(&self) {
        self.emit(self.settings_json());
    }

    fn save_settings(&self) {
        let s = lock(&self.settings).clone();
        if let Err(e) = s.save_to(&self.settings_file) {
            eprintln!("iphone-link-mac-core: could not save settings: {e}");
        }
    }

    fn change_settings(&self, f: impl FnOnce(&mut Settings)) {
        f(&mut lock(&self.settings));
        self.save_settings();
        self.emit_settings();
    }

    fn on_snapshot(&self, snap: &Snapshot) {
        let streaming = snap.phase == Phase::Streaming;
        let was = self.streaming.swap(streaming, Ordering::AcqRel);
        if streaming && !was {
            self.on_mirroring_started();
        }
        if !streaming {
            // A finger left down would stay down on the phone.
            if lock(&self.touch).take().is_some() {
                diag_log::record("mac_native", "touch dropped: session not streaming");
            }
        }
        let selected = lock(&self.settings).selected_udid.clone();
        let lp = ui_model::launchpad(&snap.devices, &selected, &snap.active_udid);
        let devices: Vec<Value> = lp
            .cards
            .iter()
            .zip(&snap.devices)
            .map(|(c, r)| {
                json!({
                    "udid": c.udid,
                    "title": c.name,
                    "line": c.line,
                    "badge": c.badge,
                    "online": c.online,
                    "selected": c.selected,
                    "name": r.name,
                    "model": r.model,
                    "ios": r.ios,
                    "usb": r.usb,
                    "wifi_paired": r.wifi_paired,
                    "wifi_online": r.wifi_online,
                    "ip": r.ip.clone().unwrap_or_default(),
                })
            })
            .collect();
        let v = json!({
            "type": "state",
            "phase": phase_str(snap.phase),
            "title": snap.title,
            "detail": snap.detail,
            "stage": snap.stage,
            "progress": snap.stage_progress,
            "transport": snap.transport.map(Transport::as_str).unwrap_or("usb"),
            "active_udid": snap.active_udid,
            "wifi_address": snap.wifi_address,
            "wifi_note": snap.wifi_note,
            "selected_udid": lp.selected_udid,
            "model_name": lp.model_name,
            "hero_title": lp.hero_title,
            "pill_title": lp.pill_title,
            "pill_detail": lp.pill_detail,
            "status_pill": lp.status_pill,
            "ready": lp.ready,
            "wifi_text": lp.wifi_text,
            "devices": devices,
        });
        *lock(&self.last_state) = v.clone();
        self.emit(v);
    }

    fn emit_status(&self) {
        let snap = airplay::get_airplay_audio_snapshot();
        let (to_mac, muted, motion_on) = {
            let s = lock(&self.settings);
            (s.audio_enabled, s.audio_muted, s.tilt_mode == "motion")
        };
        let streaming = self.streaming.load(Ordering::Acquire);
        let state = ui_model::audio_state(to_mac, muted, streaming, snap.active);
        let rec = recorder::status();
        let rec_label = if !rec.active {
            String::new()
        } else if rec.waiting {
            "Waiting for a key frame".to_string()
        } else {
            devcore::fmt_clock(rec.elapsed_ms)
        };
        self.emit(json!({
            "type": "status",
            "audio": {
                "state": state,
                "active": snap.active,
                "sample_rate": snap.sample_rate,
                "packets": snap.decoded_packets,
            },
            "recording": {
                "active": rec.active,
                "label": rec_label,
                "error": rec.error.clone().unwrap_or_default(),
            },
            "motion": if motion_on { devcore::motion_summary() } else { String::new() },
            "logs_on": lock(&self.logs).on,
            "stealth": hid::is_stealth_dim_active(),
        }));
    }

    // ----- input -----

    fn finger(&self, down: bool, nx: f32, ny: f32) {
        let rot = lock(&self.shown).2;
        let (x, y) = shown_norm_to_hid(nx, ny, rot);
        hid::dispatch_physical_touch(down, x, y);
    }

    /// A mouse event on the video view. `kind`: 0 down, 1 drag, 2 up.
    /// `x`, `y` in the view's points from its top-left; `w`, `h` its size.
    pub fn pointer(&self, kind: i32, x: f32, y: f32, w: f32, h: f32) {
        if !self.streaming.load(Ordering::Acquire) {
            return;
        }
        let (fw, fh, _) = *lock(&self.shown);
        let mut touch = lock(&self.touch);
        match (kind, *touch) {
            (0, _) => {
                let lift = lock(&self.scroll).cancel();
                if let Some(f) = lift {
                    self.finger(false, f.nx, f.ny);
                }
                if let Some(p) = view_to_norm(x, y, w, h, fw, fh) {
                    *touch = Some(p);
                    self.finger(true, p.0, p.1);
                }
            }
            (1, Some(_)) => {
                if let Some(p) = view_to_norm_clamped(x, y, w, h, fw, fh) {
                    *touch = Some(p);
                    self.finger(true, p.0, p.1);
                }
            }
            (2, Some(last)) => {
                *touch = None;
                let p = view_to_norm_clamped(x, y, w, h, fw, fh).unwrap_or(last);
                self.finger(false, p.0, p.1);
            }
            _ => {}
        }
    }

    /// A scroll wheel or trackpad scroll on the video view, deltas in points
    /// (AppKit's `scrollingDeltaX/Y`, which follow the natural-scrolling setting).
    pub fn scroll(&self, x: f32, y: f32, dx: f32, dy: f32, w: f32, h: f32) {
        if !self.streaming.load(Ordering::Acquire) || lock(&self.touch).is_some() {
            return;
        }
        let (fw, fh, _) = *lock(&self.shown);
        let Some(r) = fit_rect(w, h, fw, fh) else { return };
        let at = view_to_norm_clamped(x, y, w, h, fw, fh).unwrap_or((0.5, 0.5));
        let speed = lock(&self.settings).scroll_speed;
        let fingers = lock(&self.scroll).on_scroll(at, dx, dy, r.w, r.h, speed, self.now_ms());
        for f in fingers {
            self.finger(f.down, f.nx, f.ny);
        }
    }

    /// A key on the video view. Returns 1 if it was used, 0 to leave it to
    /// the Mac, 2 for Quit and 3 for Close Window.
    pub fn key(&self, chars: &str, mod_bits: u32) -> i32 {
        let text = keymap::appkit_to_slint(chars);
        match keys::map_key(&text, keymap::mods(mod_bits)) {
            KeyAction::Send(steps) => {
                if !self.streaming.load(Ordering::Acquire) {
                    return 0;
                }
                crate::input::send_key_steps(&steps);
                1
            }
            KeyAction::Ignore => 1,
            KeyAction::MacQuit => 2,
            KeyAction::MacCloseWindow => 3,
            KeyAction::Pass => 0,
        }
    }

    /// Like [`Engine::pointer`], with the point already on the picture as
    /// shown: 0..1 from its top-left (the app works it out when it zooms,
    /// crops or tilts the picture). A press outside 0..1 is ignored.
    pub fn pointer_norm(&self, kind: i32, nx: f32, ny: f32) {
        if !self.streaming.load(Ordering::Acquire) {
            return;
        }
        let inside = (0.0..=1.0).contains(&nx) && (0.0..=1.0).contains(&ny);
        let p = (nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0));
        let mut touch = lock(&self.touch);
        match (kind, *touch) {
            (0, _) => {
                let lift = lock(&self.scroll).cancel();
                if let Some(f) = lift {
                    self.finger(false, f.nx, f.ny);
                }
                if inside {
                    *touch = Some(p);
                    self.finger(true, p.0, p.1);
                }
            }
            (1, Some(_)) => {
                *touch = Some(p);
                self.finger(true, p.0, p.1);
            }
            (2, Some(_)) => {
                *touch = None;
                self.finger(false, p.0, p.1);
            }
            _ => {}
        }
    }

    /// Like [`Engine::scroll`], with the point on the picture as shown (0..1)
    /// and the picture's size on screen in points.
    pub fn scroll_norm(&self, nx: f32, ny: f32, dx: f32, dy: f32, shown_w: f32, shown_h: f32) {
        if !self.streaming.load(Ordering::Acquire) || lock(&self.touch).is_some() {
            return;
        }
        let at = (nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0));
        let speed = lock(&self.settings).scroll_speed;
        let fingers = lock(&self.scroll).on_scroll(at, dx, dy, shown_w, shown_h, speed, self.now_ms());
        for f in fingers {
            self.finger(f.down, f.nx, f.ny);
        }
    }

    // ----- Developer helpers -----

    /// Turns Tailscale access on or off, making a token the first time.
    fn apply_remote(&self, on: bool) {
        let token = {
            let mut s = lock(&self.settings);
            s.agent_remote = on;
            if on && s.agent_token.len() < 16 {
                s.agent_token = agent_api::new_remote_token();
            }
            s.agent_token.clone()
        };
        self.save_settings();
        agent_api::set_remote(on, &token);
    }

    /// Auto-dim and the Link Motion app, when a session's first frame arrives
    /// (as the Windows app does).
    fn on_mirroring_started(&self) {
        let (auto_dim, motion_on) = {
            let s = lock(&self.settings);
            (s.auto_dim, s.tilt_mode == "motion")
        };
        if auto_dim {
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(1500));
                let Some(e) = engine() else { return };
                if e.streaming.load(Ordering::Acquire) && !hid::is_stealth_dim_active() {
                    let r = hid::set_iphone_physical_brightness("min", 16, false);
                    diag_log::record("stealth", &format!("auto-dim ok={}", r.ok));
                    e.emit_status();
                }
            });
        }
        if motion_on {
            std::thread::spawn(ensure_motion_app);
        }
        // Start WebDriverAgent once per session if it is installed, so agents
        // get the accessibility tree and can open apps without being asked.
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(3));
            let Some(e) = engine() else { return };
            if !e.streaming.load(Ordering::Acquire) {
                return;
            }
            match wda_agent::start(None) {
                Ok(b) => diag_log::record("wda", &format!("auto-started {b}")),
                Err(err) => diag_log::record("wda", &format!("auto-start skipped: {err}")),
            }
            e.emit_agent_info();
        });
    }

    /// Also listens on this Mac's LAN address, for the Shortcuts bridge.
    fn listen_lan(&self) {
        match lan_ipv4() {
            Some(ip) => {
                if let Err(e) = agent_server::listen(std::net::IpAddr::V4(ip)) {
                    self.notice(format!("Shortcuts bridge: {e}"), true);
                }
            }
            None => self.notice("Shortcuts bridge: this Mac has no LAN address right now.", true),
        }
    }

    fn shortcut_info(&self) -> Value {
        let ip = lan_ipv4().map(|ip| ip.to_string()).unwrap_or_else(|| "<this Mac's IP>".into());
        let url = format!("http://{ip}:{}/c?u=", agent_server::PORT);
        json!({
            "url": url,
            "enabled": lock(&self.settings).shortcut_bridge,
            "siri_prompt": format!(
                "Apple Shortcuts setup: Receive What's On Screen / Clipboard -> URL Encode -> Get Contents of {url}<encoded>"
            ),
            "icloud": "https://www.icloud.com/shortcuts/bbb096d97e174c1386f15e31aedef8ff",
        })
    }

    fn diagnostics(&self) -> Value {
        let st = lock(&self.last_state).clone();
        let devices = st.get("devices").and_then(Value::as_array).cloned().unwrap_or_default();
        let any = |k: &str| devices.iter().any(|d| d.get(k).and_then(Value::as_bool).unwrap_or(false));
        let usbmuxd = std::path::Path::new("/var/run/usbmuxd").exists();
        let streaming = self.streaming.load(Ordering::Acquire);
        let row = |label: &str, ok: bool, yes: &str, no: &str| json!({"label": label, "ok": ok, "status": if ok { yes } else { no }});
        json!([
            row("usbmuxd", usbmuxd, "Running", "Not found"),
            row("iPhone on USB", any("usb"), "Connected", "Not connected"),
            row("Wi-Fi pairing", any("wifi_paired"), "Set up", "Not set up"),
            row("iPhone on Wi-Fi", any("wifi_online"), "Found", "Not found"),
            row("Screen stream", streaming, "Running", "Stopped"),
        ])
    }

    // ----- commands -----

    /// Runs one command. Returns `{"ok": true, ...}` or `{"ok": false, "error": "..."}`.
    pub fn command(&self, req: &Value) -> Value {
        let cmd = str_arg(req, "cmd");
        let res: Result<Value, String> = match cmd {
            "start" => {
                self.controller.start();
                Ok(Value::Null)
            }
            "stop" => {
                self.controller.stop();
                Ok(Value::Null)
            }
            "restart" => {
                self.controller.restart();
                Ok(Value::Null)
            }
            "rescan" => {
                self.controller.rescan();
                Ok(Value::Null)
            }
            "pair_wifi" => {
                self.controller.pair_wifi_now();
                Ok(Value::Null)
            }
            "set_transport" => {
                let t = Transport::parse(str_arg(req, "value"));
                self.change_settings(|s| s.transport = t.as_str().into());
                self.controller.set_transport(t);
                Ok(Value::Null)
            }
            "select_device" => {
                let udid = str_arg(req, "udid").to_string();
                self.change_settings(|s| s.selected_udid = udid.clone());
                self.controller.select_device(&udid);
                Ok(Value::Null)
            }
            "connect_address" => {
                let addr = str_arg(req, "value").trim().to_string();
                self.controller.connect_address(&addr).map(|()| {
                    self.change_settings(|s| {
                        s.wifi_address = addr.clone();
                        s.transport = "wifi".into();
                    });
                    json!({"message": if addr.is_empty() {
                        "Looking for the iPhone on this network.".to_string()
                    } else {
                        format!("Connecting to {addr}...")
                    }})
                })
            }
            "set" => self.set(str_arg(req, "key"), req.get("value").cloned().unwrap_or(Value::Null)),
            "button" => {
                crate::input::press(str_arg(req, "name"), &self.rotation);
                Ok(Value::Null)
            }
            "rotate" => {
                let deg = if str_arg(req, "how") == "cycle" {
                    self.rotation.cycle_by_hand()
                } else {
                    self.rotation.toggle_by_hand()
                };
                mirror::request_live_pli();
                Ok(json!({"rotation": deg}))
            }
            "type_text" => {
                let text = str_arg(req, "text").to_string();
                let sent = match keys::text_steps(&text) {
                    KeyAction::Send(steps) => crate::input::send_key_steps(&steps),
                    _ => false,
                };
                diag_log::record("clipboard", &format!("mac: typed {} chars sent={sent}", text.chars().count()));
                if sent {
                    Ok(Value::Null)
                } else {
                    Err("Nothing to type.".into())
                }
            }
            "screenshot" => {
                self.background("Taking a screenshot...", devcore::take_screenshot);
                Ok(Value::Null)
            }
            "record" => {
                if recorder::is_recording() {
                    self.background("Saving the recording...", || {
                        let s = recorder::stop()?;
                        Ok(format!(
                            "Saved {} ({}, {} frames)",
                            s.path.display(),
                            devcore::fmt_clock(s.duration_ms),
                            s.frames
                        ))
                    });
                    Ok(json!({"recording": false}))
                } else {
                    let path = devcore::media_file("Videos", "mp4");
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
                let dir = devcore::media_dir(str_arg(req, "folder"));
                let _ = std::fs::create_dir_all(&dir);
                Ok(json!({"path": dir.to_string_lossy()}))
            }
            "device_rotate" => {
                let dir = str_arg(req, "direction").to_string();
                self.background("Rotating...", move || {
                    let (o, locked) = devtools::rotate(&dir)?;
                    Ok(if locked {
                        format!("Orientation {o}. Rotation lock is on, so apps may stay upright.")
                    } else {
                        format!("Orientation {o}.")
                    })
                });
                Ok(Value::Null)
            }
            "set_location" => {
                let lat = req.get("lat").and_then(Value::as_f64);
                let lon = req.get("lon").and_then(Value::as_f64);
                match (lat, lon) {
                    (Some(lat), Some(lon)) if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) => {
                        self.background("Setting the location...", move || {
                            devtools::set_location(lat, lon)?;
                            Ok(format!("The iPhone now reports {lat:.5}, {lon:.5}."))
                        });
                        Ok(Value::Null)
                    }
                    _ => Err("Latitude must be -90..90 and longitude -180..180.".into()),
                }
            }
            "clear_location" => {
                self.background("Restoring the location...", || {
                    devtools::clear_location()?;
                    Ok("Location simulation stopped.".into())
                });
                Ok(Value::Null)
            }
            "open_app" => {
                let q = str_arg(req, "query").to_string();
                self.background("Opening...", move || {
                    let (bundle, _) = agent_api::open_app(&q, false)?;
                    Ok(format!("Opened {bundle}."))
                });
                Ok(Value::Null)
            }
            "start_wda" => {
                self.background("Starting WebDriverAgent (up to a minute)...", || {
                    let res = wda_agent::start(None).map(|b| format!("WebDriverAgent running ({b})."));
                    if let Some(e) = engine() {
                        e.emit_agent_info();
                    }
                    res
                });
                Ok(Value::Null)
            }
            "agent_info" => {
                self.emit_agent_info();
                Ok(Value::Null)
            }
            "new_token" => {
                let token = agent_api::new_remote_token();
                let on = {
                    let mut s = lock(&self.settings);
                    s.agent_token = token.clone();
                    s.agent_remote
                };
                self.save_settings();
                agent_api::set_remote(on, &token);
                self.emit_settings();
                Ok(json!({"message": "New token made. Agents using the old one are locked out; copy the setup again."}))
            }
            "live_output_link" => live_output::link().map(|link| json!({"link": link})),
            "mcp_setup" => {
                let token = lock(&self.settings).agent_token.clone();
                Ok(json!({"command": devcore::mcp_setup_command(&token), "remote": agent_api::remote_on()}))
            }
            "logs" => {
                let on = bool_arg(req, "on").unwrap_or(false);
                lock(&self.logs).on = on;
                if on {
                    std::thread::spawn(|| {
                        if let Err(e) = devtools::start_log_capture() {
                            if let Some(en) = engine() {
                                lock(&en.logs).on = false;
                                en.notice(format!("Log: {e}"), true);
                            }
                        }
                    });
                }
                Ok(Value::Null)
            }
            "logs_poll" => {
                let since = req.get("since").and_then(Value::as_u64).unwrap_or(0);
                let filter = str_arg(req, "filter").trim().to_string();
                let max = req.get("max").and_then(Value::as_u64).unwrap_or(400) as usize;
                let (lines, latest) = devtools::logs_since(since, (!filter.is_empty()).then_some(filter.as_str()), max);
                let (capturing, error) = devtools::log_capture_state();
                Ok(json!({
                    "lines": lines.into_iter().map(|(_, l)| l).collect::<Vec<_>>(),
                    "latest": latest.max(since),
                    "capturing": capturing,
                    "error": error.unwrap_or_default(),
                }))
            }
            "logs_clear" => {
                devtools::clear_logs();
                Ok(Value::Null)
            }
            "probe_audio" => {
                self.background("Asking the iPhone (startaudiooutput)...", || {
                    physical_stream::probe_coredevice_feature("com.apple.coredevice.feature.startaudiooutput")
                });
                Ok(Value::Null)
            }
            "stealth" => {
                let on = bool_arg(req, "on").unwrap_or(!hid::is_stealth_dim_active());
                self.background(if on { "Dimming the iPhone..." } else { "Restoring the brightness..." }, move || {
                    let r = if on {
                        hid::set_iphone_physical_brightness("min", 16, true)
                    } else {
                        hid::set_iphone_physical_brightness("restore", 4, true)
                    };
                    if let Some(e) = engine() {
                        e.emit_status();
                    }
                    if !r.ok {
                        return Err("The iPhone did not take the brightness keys. Start mirroring first.".into());
                    }
                    Ok(if on {
                        "The iPhone's screen is dark. Mirroring goes on.".into()
                    } else {
                        "The iPhone's brightness is back.".into()
                    })
                });
                Ok(json!({"stealth": on}))
            }
            "wake_unlock" => {
                let pin: String = str_arg(req, "pin").chars().filter(char::is_ascii_digit).take(16).collect();
                self.background("Waking the iPhone...", move || {
                    let r = hid::wake_and_unlock_iphone(&pin);
                    diag_log::record("wake", &format!("ok={} woken={} unlocked={} hasPin={}", r.ok, r.woken, r.unlocked, !pin.is_empty()));
                    if !r.ok || !r.dispatched {
                        return Err("Could not reach the iPhone's buttons. Start mirroring first.".into());
                    }
                    Ok(if r.unlocked {
                        "Unlocked.".to_string()
                    } else if pin.is_empty() {
                        "Woke the iPhone. Save your passcode in Settings to unlock it too.".to_string()
                    } else {
                        "Woke the iPhone and typed the passcode.".to_string()
                    })
                });
                Ok(Value::Null)
            }
            "onscreen_keyboard" => {
                let sent = hid::dispatch_physical_button_name("eject", "press").unwrap_or(false);
                if sent {
                    Ok(Value::Null)
                } else {
                    Err("Start mirroring first.".into())
                }
            }
            "unlock_developer_mode" => {
                let udid = lock(&self.last_state)
                    .get("selected_udid")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                self.background("Unlocking Developer Mode over USB...", move || {
                    let res = amfi::unlock_developer_mode_menu((!udid.is_empty()).then_some(udid.as_str()), true)?;
                    if res.ok {
                        Ok(res.message_en)
                    } else {
                        Err(if res.message_en.is_empty() { res.error.unwrap_or_default() } else { res.message_en })
                    }
                });
                Ok(Value::Null)
            }
            "wipe_privacy" => {
                devtools::clear_logs();
                if hid::is_stealth_dim_active() {
                    let _ = hid::set_iphone_physical_brightness("restore", 4, true);
                }
                diag_log::record("privacy", "wiped");
                Ok(Value::Null)
            }
            "paste_clipboard" => {
                let text = str_arg(req, "text").to_string();
                self.background("Pasting on the iPhone...", move || {
                    devtools::clipboard_set_text(&text)
                        .map_err(|e| format!("Could not set the iPhone's clipboard ({e}). Paste to iPhone types it instead."))?;
                    std::thread::sleep(Duration::from_millis(120));
                    let sent = match keys::map_key("v", keymap::mods(keymap::MOD_COMMAND)) {
                        KeyAction::Send(steps) => crate::input::send_key_steps(&steps),
                        _ => false,
                    };
                    if sent {
                        Ok(format!("Pasted {} characters.", text.chars().count()))
                    } else {
                        Err("Put the text on the iPhone's clipboard, but could not press Command-V.".into())
                    }
                });
                Ok(Value::Null)
            }
            "shortcut_info" => Ok(self.shortcut_info()),
            "diagnostics" => Ok(json!({"checks": self.diagnostics()})),
            "diag_log" => Ok(json!({"text": diag_log::snapshot().join("\n")})),
            "settings" => {
                self.emit_settings();
                Ok(Value::Null)
            }
            "shutdown" => {
                mirror::register_native_video_sink(None);
                let _ = mirror::global_stop_screen();
                Ok(Value::Null)
            }
            other => Err(format!("unknown command {other:?}")),
        };
        match res {
            Ok(Value::Null) => json!({"ok": true}),
            Ok(Value::Object(mut o)) => {
                o.insert("ok".into(), json!(true));
                Value::Object(o)
            }
            Ok(v) => json!({"ok": true, "value": v}),
            Err(e) => json!({"ok": false, "error": e}),
        }
    }

    fn emit_agent_info(&self) {
        std::thread::spawn(|| {
            let text = devcore::agent_text();
            if let Some(e) = engine() {
                e.emit(json!({"type": "agent_info", "text": text}));
            }
        });
    }

    fn set(&self, key: &str, value: Value) -> Result<Value, String> {
        let as_bool = || value.as_bool().ok_or_else(|| format!("{key} needs true or false"));
        let as_u64 = || value.as_u64().ok_or_else(|| format!("{key} needs a number"));
        match key {
            "audio_enabled" => {
                let on = as_bool()?;
                if lock(&self.settings).audio_enabled == on {
                    return Ok(Value::Null);
                }
                self.change_settings(|s| s.audio_enabled = on);
                diag_log::record("audio", if on { "mac: sound to this Mac on" } else { "mac: sound to this Mac off" });
                airplay::set_coredevice_audio_to_pc(on);
                // The phone is asked for its sound when a session starts.
                self.controller.restart();
            }
            "audio_muted" => {
                let on = as_bool()?;
                self.change_settings(|s| s.audio_muted = on);
                airplay::set_airplay_audio_muted(on);
            }
            "volume" => {
                let v = as_u64()?.min(100) as u8;
                self.change_settings(|s| s.volume = v);
                airplay::apply_live_audio_config(Some(u32::from(v)), None, None, None);
            }
            "audio_buffer" => {
                let preset = match value.as_str().unwrap_or("") {
                    "low" => "low",
                    "high" => "high",
                    _ => "normal",
                };
                self.change_settings(|s| s.audio_buffer = preset.into());
                airplay::apply_live_audio_config(None, Some(preset), None, None);
            }
            "lip_sync" => {
                let on = as_bool()?;
                self.change_settings(|s| s.lip_sync = on);
                airplay::apply_live_audio_config(None, None, Some(on), None);
            }
            "auto_rotate" => {
                let on = as_bool()?;
                self.change_settings(|s| s.auto_rotate = on);
                self.rotation.set_auto(on);
                mirror::request_live_pli();
            }
            "scroll_speed" => {
                let v = as_u64()?.clamp(30, 200) as u32;
                self.change_settings(|s| s.scroll_speed = v);
            }
            "live_output" => {
                let on = as_bool()?;
                if on {
                    let link = live_output::start()?;
                    mirror::request_live_pli();
                    self.change_settings(|s| s.live_output = true);
                    return Ok(json!({"link": link}));
                }
                live_output::stop();
                self.change_settings(|s| s.live_output = false);
            }
            "agent_server" => {
                let on = as_bool()?;
                self.change_settings(|s| s.agent_server = on);
                if on {
                    agent_server::start();
                } else {
                    return Ok(json!({"message": "The MCP server stops when you quit the app."}));
                }
            }
            "agent_remote" => {
                let on = as_bool()?;
                self.apply_remote(on);
                self.emit_settings();
                diag_log::record("agent", if on { "Tailscale access on" } else { "Tailscale access off" });
                let msg = if !on {
                    "Tailscale access is off.".to_string()
                } else if let Some(ip) = agent_api::tailscale_ipv4() {
                    format!("Agents on your tailnet can use http://{ip}:8765/mcp with the token. Copy the setup to get it.")
                } else {
                    "Tailscale access is on, but Tailscale isn't running on this Mac.".to_string()
                };
                return Ok(json!({"message": msg}));
            }
            "auto_dim" => {
                let on = as_bool()?;
                self.change_settings(|s| s.auto_dim = on);
            }
            "shortcut_bridge" => {
                let on = as_bool()?;
                self.change_settings(|s| s.shortcut_bridge = on);
                if on {
                    self.listen_lan();
                } else {
                    return Ok(json!({"message": "The Shortcuts bridge refuses links now."}));
                }
            }
            "tilt_mode" => {
                let mode = match value.as_str() {
                    Some("motion") => "motion",
                    Some("mouse") => "mouse",
                    _ => "off",
                };
                motion::set_enabled(mode == "motion");
                self.change_settings(|s| s.tilt_mode = mode.into());
            }
            other => return Err(format!("unknown setting {other:?}")),
        }
        Ok(Value::Null)
    }
}

/// Takes HEVC access units from the mirror runtime, decodes them and hands
/// the buffers to Swift. Auto-rotate samples the picture twice a second.
fn video_loop(queue: BoundedNativeVideoQueue) {
    let mut decoder = VtHevcDecoder::new();
    let mut coded = (0usize, 0usize);
    let mut last_keyframe_request: Option<Instant> = None;
    let mut last_error_log: Option<Instant> = None;
    let mut last_probe: Option<Instant> = None;
    let mut grid = ProbeGrid120x260::new();
    let mut frames: u64 = 0;
    let mut stat_start = Instant::now();
    let (mut stat_in, mut stat_out, mut stat_dec) = (0u32, 0u32, Duration::ZERO);
    loop {
        if stat_start.elapsed() >= Duration::from_secs(5) && stat_in > 0 {
            let secs = stat_start.elapsed().as_secs_f32();
            diag_log::record(
                "video",
                &format!(
                    "{:.1} fps in, {:.1} fps decoded, avg decode {:.1} ms",
                    stat_in as f32 / secs,
                    stat_out as f32 / secs,
                    stat_dec.as_secs_f32() * 1000.0 / stat_in as f32
                ),
            );
            let (qlen, _, dropped, catchups, pushed) = queue.stats();
            let (kbps, avg_b, max_b, _, overflows, gaps) =
                mirror::snapshot_hevc_bitrate_telemetry(mirror::now_epoch_ms());
            diag_log::record(
                "video",
                &format!(
                    "link: {kbps} kbps, avg frame {avg_b} B, max {max_b} B; queue len {qlen}, dropped {dropped}, idr catch-ups {catchups}, pushed {pushed}, overflows {overflows}, RTP gaps {gaps}"
                ),
            );
            stat_start = Instant::now();
            (stat_in, stat_out, stat_dec) = (0, 0, Duration::ZERO);
        }
        let Some(event) = queue.recv_timeout(Duration::from_millis(500)) else {
            continue;
        };
        let Some(e) = engine() else { continue };
        match event {
            NativeVideoEvent::HevcConfig { width, height, .. } => {
                coded = (width as usize, height as usize);
                diag_log::record("video", &format!("hevc config {width}x{height}"));
            }
            NativeVideoEvent::HevcFrame { annex_b, trim, .. } => match {
                let t0 = Instant::now();
                let r = decoder.decode(&annex_b);
                stat_dec += t0.elapsed();
                stat_in += 1;
                r
            } {
                Ok(Some(frame)) => {
                    frames += 1;
                    stat_out += 1;
                    let (bw, bh) = frame.size();
                    if frames == 1 {
                        diag_log::record("video", &format!("first decoded frame {bw}x{bh}"));
                    }
                    if e.rotation.auto() && last_probe.is_none_or(|t| t.elapsed() >= Duration::from_millis(500)) {
                        last_probe = Some(Instant::now());
                        let ok = frame.with_bgra(|src, stride, w, h| {
                            sample_bgra_grid(src, stride, w, h, GRID_WIDTH, GRID_HEIGHT, |x, y, r, g, b| {
                                grid.set_pixel(x, y, r, g, b)
                            })
                        });
                        if ok {
                            e.rotation.sample(&grid, bw as u32, bh as u32);
                        }
                    }
                    let crop = visible_crop(bw, bh, coded.0, coded.1, trim);
                    let rot = e.rotation.current();
                    let (sw, sh) = rotated_size(crop.w, crop.h, rot);
                    *lock(&e.shown) = (sw as f32, sh as f32, rot);
                    let info = IplFrameInfo {
                        crop_x: crop.x as u32,
                        crop_y: crop.y as u32,
                        crop_w: crop.w as u32,
                        crop_h: crop.h as u32,
                        buffer_w: bw as u32,
                        buffer_h: bh as u32,
                        rotation: rot,
                    };
                    let buffer = frame.into_raw_retained();
                    (e.cb.frame)(e.cb.ctx as *mut c_void, buffer, &info);
                }
                Ok(None) => {}
                Err(err) => {
                    let now = Instant::now();
                    if last_keyframe_request.is_none_or(|t| now - t > Duration::from_secs(1)) {
                        last_keyframe_request = Some(now);
                        mirror::request_live_pli();
                    }
                    if !matches!(err, DecodeError::NeedKeyframe)
                        && last_error_log.is_none_or(|t| now - t > Duration::from_secs(5))
                    {
                        last_error_log = Some(now);
                        eprintln!("iphone-link-mac-core: video decode: {err}");
                        diag_log::record("video", &format!("decode error: {err}"));
                        e.emit(json!({"type": "video_error", "text": err.to_string()}));
                    }
                }
            },
            NativeVideoEvent::Stopped => {
                decoder.reset();
                e.rotation.reset();
                frames = 0;
                e.emit(json!({"type": "video_stopped"}));
            }
            // H.264 events come from AirPlay, which this app does not start.
            NativeVideoEvent::H264Avcc { .. } | NativeVideoEvent::H264Frame { .. } => {}
        }
    }
}

/// Opens the Link Motion app on the iPhone if it has not connected, waits for
/// it, then goes back Home so it keeps running in the background.
fn ensure_motion_app() {
    std::thread::sleep(Duration::from_millis(2500));
    if motion::status().connected {
        return;
    }
    let Some(e) = engine() else { return };
    if let Err(err) = agent_api::open_app("Link Motion", false) {
        e.notice(format!("Link Motion app not opened: {err}"), true);
        return;
    }
    e.notice("Opened Link Motion on the iPhone...", false);
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(250));
        if motion::status().connected {
            std::thread::sleep(Duration::from_millis(600));
            crate::input::press("home", &e.rotation);
            e.notice("Link Motion connected; it keeps running in the background.", false);
            return;
        }
    }
    e.notice("Link Motion opened but did not connect. Is it set to Start?", true);
}

/// The Mac's address on the local network (not loopback or Tailscale).
fn lan_ipv4() -> Option<std::net::Ipv4Addr> {
    // Connecting a UDP socket sends nothing; it only picks the route.
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.0.2.1:9").ok()?;
    match sock.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() && !agent_api::is_tailscale_ip(std::net::IpAddr::V4(ip)) => Some(ip),
        _ => None,
    }
}

/// The Shortcuts bridge's requests (`/c?u=...`), from any address.
fn shortcut_request(req: &crate::server_v4::HttpRequest, peer: std::net::IpAddr) -> Option<crate::server_v4::HttpResponse> {
    use crate::server_v4::HttpResponse;
    if !shortcut::is_bridge_path(&req.method, &req.path) {
        return None;
    }
    let e = engine()?;
    if !lock(&e.settings).shortcut_bridge {
        return Some(HttpResponse::error(403, "Forbidden", "The Shortcuts bridge is off in iPhone Link's settings."));
    }
    let query = if req.query.is_empty() {
        req.path.split_once('?').map(|(_, q)| q.to_string()).unwrap_or_default()
    } else {
        req.query.clone()
    };
    let Some(url) = shortcut::link_from_request(&query, &req.body_bytes) else {
        return Some(HttpResponse::error(400, "Bad Request", "Invalid or missing URL"));
    };
    diag_log::record("shortcut", &format!("link received from {}", if peer.is_loopback() { "this Mac" } else { "the network" }));
    e.emit(json!({"type": "shortcut_url", "url": url}));
    let json_wanted = req.method == "POST"
        || req.headers.get("accept").is_some_and(|a| a.to_ascii_lowercase().contains("application/json"));
    Some(if json_wanted {
        HttpResponse::ok_json(&json!({"ok": true, "url": url, "copied_to_clipboard": true}).to_string())
    } else {
        HttpResponse::ok_bytes(
            b"<!doctype html><html><head><meta charset='utf-8'><title>iPhone Link</title></head><body style='font-family:-apple-system,sans-serif;text-align:center;padding:24px'>&#10003; Link copied to the Mac</body></html>".to_vec(),
            "text/html; charset=utf-8",
        )
    })
}
