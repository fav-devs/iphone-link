//! The Developer page of the settings drawer: simulator-style tools for the
//! mirrored iPhone (screenshot, screen recording, rotation, simulated location,
//! opening apps, the live system log, agent setup) and connect-by-IP for Wi-Fi.
//!
//! Slow work runs on a worker thread; results come back through
//! `slint::invoke_from_event_loop`. One UI timer refreshes the recording
//! label and appends new log lines while the page is open.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::time::Duration;

use slint::{ComponentHandle, SharedString, Timer, TimerMode, Weak};

use crate::native_ui::MainWindow;

const MCP_SETUP: &str = "claude mcp add --transport http iphone http://127.0.0.1:8765/mcp";
const LOG_LINES_SHOWN: usize = 400;

thread_local! {
    static PAGE_VISIBLE: Cell<bool> = const { Cell::new(false) };
    static LOG_SEQ: Cell<u64> = const { Cell::new(0) };
    static LOG_FILTER: RefCell<String> = const { RefCell::new(String::new()) };
    static LOG_LINES: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
    static TILT_MODE: RefCell<String> = RefCell::new("off".to_string());
    static TILT: Cell<crate::tilt::TiltSmoother> = Cell::new(crate::tilt::TiltSmoother::default());
    static TILT_APPLIED: Cell<(f32, f32)> = const { Cell::new((0.0, 0.0)) };
    static MOTION_BASE: Cell<Option<(f64, f64)>> = const { Cell::new(None) };
    static WAS_RUNNING: Cell<bool> = const { Cell::new(false) };
}

// --- Remembered Developer choices -------------------------------------------

fn prefs_path() -> Option<std::path::PathBuf> {
    iphone_link_apple::app_paths::unified_localappdata_dir().map(|d| d.join("dev_prefs.json"))
}

/// The `claude mcp add` line: local, or over Tailscale with the token when that is on.
fn mcp_setup_command() -> String {
    if crate::agent_api::remote_on() {
        if let Some(ip) = crate::agent_api::tailscale_ipv4() {
            let token = load_prefs()
                .get("remote_mcp_token")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            return format!(
                "claude mcp add --transport http iphone http://{ip}:8765/mcp --header \"Authorization: Bearer {token}\""
            );
        }
    }
    MCP_SETUP.to_string()
}

/// Turns Tailscale access to the MCP server on or off, making a token the first time.
fn apply_remote_mcp(on: bool) {
    let prefs = load_prefs();
    let mut token = prefs
        .get("remote_mcp_token")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    if on && token.len() < 16 {
        token = crate::agent_api::new_remote_token();
        save_pref("remote_mcp_token", serde_json::json!(token));
    }
    crate::agent_api::set_remote(on, &token);
}

pub(crate) fn load_prefs() -> serde_json::Value {
    prefs_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

pub(crate) fn save_pref(key: &str, value: serde_json::Value) {
    let Some(path) = prefs_path() else { return };
    let mut v = load_prefs();
    if let Some(o) = v.as_object_mut() {
        o.insert(key.to_string(), value);
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, v.to_string());
}

/// With iPhone tilt on: if the Link Motion app is not reachable, open it on the
/// iPhone, wait for it to connect, then go back Home so it keeps running in the
/// background (its "Keep running in background" setting).
fn ensure_motion_app(ui: Weak<MainWindow>) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2500));
        if iphone_link_apple::motion::status().connected {
            return;
        }
        match crate::agent_api::open_app("Link Motion", false) {
            Err(e) => {
                set_status(&ui, format!("Link Motion app not opened: {e}"), true);
                return;
            }
            Ok(_) => set_status(&ui, "Opened Link Motion on the iPhone...".into(), false),
        }
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            if iphone_link_apple::motion::status().connected {
                std::thread::sleep(Duration::from_millis(600));
                let _ = ui.upgrade_in_event_loop(|u| u.invoke_nav_home());
                set_status(&ui, "Link Motion connected; it keeps running in the background.".into(), false);
                return;
            }
        }
        set_status(&ui, "Link Motion opened but did not connect. Is it set to Start?".into(), true);
    });
}

/// Runs when mirroring starts: auto-dim and the motion app.
fn on_mirroring_started(u: &MainWindow) {
    if u.get_auto_dim() && !u.get_stealth_active() {
        let weak = u.as_weak();
        Timer::single_shot(Duration::from_millis(1500), move || {
            if let Some(u) = weak.upgrade() {
                if u.get_phase() == "running" && !u.get_stealth_active() {
                    u.invoke_toggle_stealth();
                }
            }
        });
    }
    if u.get_tilt_mode() == "motion" {
        ensure_motion_app(u.as_weak());
    }
    // Start WebDriverAgent once per session if it is installed, so agents get
    // the accessibility tree without a manual Start WDA. Errors (not
    // installed, no live session) are only logged.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(3));
        match iphone_link_apple::wda_agent::start(None) {
            Ok(b) => iphone_link_apple::diag_log::record("wda", &format!("auto-started {b}")),
            Err(e) => iphone_link_apple::diag_log::record("wda", &format!("auto-start skipped: {e}")),
        }
    });
}

thread_local! {
    static UI: RefCell<Option<slint::Weak<MainWindow>>> = const { RefCell::new(None) };
    static LAST_RECT: Cell<Option<[f32; 4]>> = const { Cell::new(None) };
}

/// The rect that tilts, in client pixels (x, y, width, height): the mirrored
/// video while mirroring, else the standby phone mockup. `None` when neither shows.
fn tilt_rect() -> Option<([f32; 4], bool)> {
    let u = UI.with(|w| w.borrow().as_ref().and_then(|w| w.upgrade()))?;
    let scale = u.window().scale_factor();
    // Phone window: the window is the phone, so all of it turns, over the desktop.
    if crate::native_ui::phone_window_active() && !u.get_is_fullscreen() && !u.get_drawer_open() {
        let ((w, h), _) = crate::dcomp_presenter::active_cursor_in_window()?;
        return Some(([0.0, 0.0, w as f32, h as f32], false));
    }
    let rect = if u.get_video_layer_active() && u.get_video_hole_w() > 24.0 {
        // Take the phone frame around the video along, plus a little margin.
        let m = 6.0 + if u.get_phone_frame() { crate::native_ui::PHONE_BEZEL_LOGICAL } else { 0.0 };
        [
            u.get_video_hole_x() - m,
            u.get_video_hole_y() - m,
            u.get_video_hole_w() + 2.0 * m,
            u.get_video_hole_h() + 2.0 * m,
        ]
    } else if u.get_mockup_w() > 24.0 && u.get_eff_standby_op() > 0.5 {
        // Wide enough to take the mockup's drop shadow along, without reaching
        // the title bar above or the dock below.
        let mx = 44.0;
        let my = (u.get_mockup_gap() - 4.0).clamp(0.0, 44.0);
        [
            u.get_mockup_x() - mx,
            u.get_mockup_y() - my,
            u.get_mockup_w() + 2.0 * mx,
            u.get_mockup_h() + 2.0 * my,
        ]
    } else {
        return None;
    };
    Some((rect.map(|v| (v * scale).round()), true))
}

/// Target tilt for this frame, in degrees (yaw, pitch).
fn tilt_target(mode: &str, rect: Option<[f32; 4]>) -> (f32, f32) {
    match mode {
        "mouse" => {
            let Some(((w, h), (x, y))) = crate::dcomp_presenter::active_cursor_in_window() else {
                return (0.0, 0.0);
            };
            if w == 0 || h == 0 || x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                return (0.0, 0.0);
            }
            // Relative to the phone's centre, over half the window.
            let (cx, cy) = rect
                .map(|[rx, ry, rw, rh]| (rx + rw / 2.0, ry + rh / 2.0))
                .unwrap_or((w as f32 / 2.0, h as f32 / 2.0));
            let dx = (x as f32 - cx) / (w as f32 / 2.0);
            let dy = (y as f32 - cy) / (h as f32 / 2.0);
            // The side under the cursor comes towards the viewer.
            (-dx.clamp(-1.0, 1.0) * 12.0, dy.clamp(-1.0, 1.0) * 12.0)
        }
        "motion" => {
            let Some(att) = iphone_link_apple::motion::latest(Duration::from_millis(600))
                .and_then(|m| m.attitude)
            else {
                return TILT.with(|t| t.get().value());
            };
            let base = MOTION_BASE.with(|b| {
                let v = b.get().unwrap_or((att[0], att[1]));
                b.set(Some(v));
                v
            });
            crate::tilt::attitude_to_tilt(att[0], att[1], base)
        }
        _ => (0.0, 0.0),
    }
}

fn tilt_frame() {
    let mode = TILT_MODE.with(|m| m.borrow().clone());
    if mode == "off" && TILT_APPLIED.with(Cell::get) == (0.0, 0.0) {
        return;
    }
    let staged = tilt_rect();
    let rect = staged.map(|(r, _)| r);
    let fill = staged.map(|(_, f)| f).unwrap_or(true);
    let target = if rect.is_some() { tilt_target(&mode, rect) } else { (0.0, 0.0) };
    let (yaw, pitch) = TILT.with(|t| {
        let mut sm = t.get();
        let v = sm.update(target.0, target.1, 0.22);
        t.set(sm);
        v
    });
    let (yaw, pitch) = if yaw.abs() < 0.05 && pitch.abs() < 0.05 { (0.0, 0.0) } else { (yaw, pitch) };
    let last = TILT_APPLIED.with(Cell::get);
    let rect_moved = LAST_RECT.with(|r| r.replace(rect)) != rect;
    if !rect_moved && (yaw - last.0).abs() < 0.03 && (pitch - last.1).abs() < 0.03 {
        return;
    }
    let res = crate::dcomp_presenter::set_active_tilt(Some((yaw, pitch)), rect, fill);
    TILT_APPLIED.with(|a| a.set(if res.is_ok() { (yaw, pitch) } else { (0.0, 0.0) }));
    if let Err(e) = res {
        iphone_link_apple::diag_log::record("tilt", &format!("disabled: {e}"));
        TILT_MODE.with(|m| *m.borrow_mut() = "off".to_string());
        crate::native_ui::set_phone_frame_wanted(false);
    }
}

fn motion_summary() -> String {
    let st = iphone_link_apple::motion::status();
    if !st.enabled {
        return String::new();
    }
    if !st.connected {
        return st.last_error.unwrap_or_else(|| "Looking for the Motion app on the iPhone...".into());
    }
    let mut parts = vec![format!("Motion app connected ({})", st.via)];
    if let Some(m) = iphone_link_apple::motion::latest(Duration::from_secs(2)) {
        if let Some(a) = m.attitude {
            parts.push(format!(
                "roll {:.0}\u{b0} pitch {:.0}\u{b0}",
                a[0].to_degrees(),
                a[1].to_degrees()
            ));
        }
        if let Some(h) = m.heading_deg {
            parts.push(format!("heading {h:.0}\u{b0}"));
        }
        if let Some(p) = m.pressure_kpa {
            parts.push(format!("{:.1} hPa", p * 10.0));
        }
        if let Some(alt) = m.relative_altitude_m {
            parts.push(format!("{alt:+.1} m"));
        }
    }
    parts.join(" \u{b7} ")
}

fn set_status(ui: &Weak<MainWindow>, text: String, is_err: bool) {
    let ui = ui.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(u) = ui.upgrade() {
            u.set_dev_status(SharedString::from(text));
            u.set_dev_status_error(is_err);
        }
    });
}

/// Runs `job` on a worker thread and shows its result as the page status line.
fn run_bg(ui: &MainWindow, busy: &str, job: impl FnOnce() -> Result<String, String> + Send + 'static) {
    ui.set_dev_status(SharedString::from(busy));
    ui.set_dev_status_error(false);
    let weak = ui.as_weak();
    std::thread::spawn(move || match job() {
        Ok(msg) => set_status(&weak, msg, false),
        Err(e) => set_status(&weak, e, true),
    });
}

fn media_file(folder: &str, ext: &str) -> std::path::PathBuf {
    iphone_link_apple::recorder::user_media_dir(folder)
        .join(iphone_link_apple::recorder::timestamped_name("iPhone", ext))
}

fn fmt_clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

fn take_screenshot() -> Result<String, String> {
    let png = iphone_link_apple::devtools::screenshot_png()
        .map_err(|e| format!("Screenshot failed: {e}"))?;
    let path = media_file("Pictures", "png");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Screenshot folder: {e}"))?;
    }
    std::fs::write(&path, &png).map_err(|e| format!("Save screenshot: {e}"))?;
    Ok(format!("Saved {}", path.display()))
}

fn toggle_recording(ui: &MainWindow) {
    use iphone_link_apple::recorder;
    if recorder::is_recording() {
        ui.set_dev_recording(false);
        ui.set_dev_rec_label(SharedString::from("Record"));
        run_bg(ui, "Saving recording...", || {
            let s = recorder::stop()?;
            Ok(format!(
                "Saved {} ({}, {} frames)",
                s.path.display(),
                fmt_clock(s.duration_ms),
                s.frames
            ))
        });
        return;
    }
    let path = media_file("Videos", "mp4");
    match recorder::start(&path) {
        Ok(()) => {
            ui.set_dev_recording(true);
            ui.set_dev_rec_label(SharedString::from("Stop 0:00"));
            ui.set_dev_status(SharedString::from("Recording starts at the next full frame..."));
            ui.set_dev_status_error(false);
            iphone_link_apple::mirror::request_live_pli();
        }
        Err(e) => {
            ui.set_dev_status(SharedString::from(e));
            ui.set_dev_status_error(true);
        }
    }
}

fn refresh_recording_label(ui: &MainWindow) {
    let st = iphone_link_apple::recorder::status();
    if !st.active {
        if ui.get_dev_recording() {
            ui.set_dev_recording(false);
            ui.set_dev_rec_label(SharedString::from("Record"));
        }
        return;
    }
    let label = if let Some(e) = st.error.as_deref() {
        ui.set_dev_status(SharedString::from(e));
        ui.set_dev_status_error(true);
        "Stop (error)".to_string()
    } else if st.waiting {
        "Stop (waiting)".to_string()
    } else {
        format!("Stop {}", fmt_clock(st.elapsed_ms))
    };
    ui.set_dev_rec_label(SharedString::from(label));
}

fn render_logs(ui: &MainWindow) {
    let text = LOG_LINES.with(|l| l.borrow().iter().cloned().collect::<Vec<_>>().join("\n"));
    ui.set_dev_logs(SharedString::from(text));
}

fn poll_logs(ui: &MainWindow) {
    if !ui.get_dev_logs_on() || !PAGE_VISIBLE.with(Cell::get) {
        return;
    }
    let since = LOG_SEQ.with(Cell::get);
    let filter = LOG_FILTER.with(|f| f.borrow().clone());
    let filter = (!filter.trim().is_empty()).then_some(filter);
    let (lines, latest) =
        iphone_link_apple::devtools::logs_since(since, filter.as_deref(), LOG_LINES_SHOWN);
    LOG_SEQ.with(|s| s.set(latest.max(since)));
    if lines.is_empty() {
        return;
    }
    LOG_LINES.with(|l| {
        let mut l = l.borrow_mut();
        for (_, line) in lines {
            l.push_back(line);
        }
        while l.len() > LOG_LINES_SHOWN {
            l.pop_front();
        }
    });
    render_logs(ui);
}

fn reset_log_view(ui: &MainWindow) {
    LOG_SEQ.with(|s| s.set(0));
    LOG_LINES.with(|l| l.borrow_mut().clear());
    render_logs(ui);
}

fn refresh_agent_text(ui: &MainWindow) {
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let wda = iphone_link_apple::wda_agent::status_json();
        let running = wda.get("running").and_then(|v| v.as_bool()).unwrap_or(false);
        let session = iphone_link_apple::devtools::is_available();
        let remote = if crate::agent_api::remote_on() {
            match crate::agent_api::tailscale_ipv4() {
                Some(ip) => format!("\nTailscale: http://{ip}:8765/mcp (token in Copy setup)"),
                None => "\nTailscale: on, but Tailscale is not running on this PC".to_string(),
            }
        } else {
            String::new()
        };
        let text = format!(
            "MCP server: http://127.0.0.1:8765/mcp{remote}\nMirroring session: {}\nWebDriverAgent: {}",
            if session { "ready for tools" } else { "start mirroring first" },
            if running {
                "running (agents get the accessibility tree)".to_string()
            } else {
                wda.get("last_error")
                    .and_then(|v| v.as_str())
                    .map(|e| format!("not running ({e})"))
                    .unwrap_or_else(|| "not running (optional; USB, or Wi-Fi while mirroring)".to_string())
            }
        );
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(u) = weak.upgrade() {
                u.set_dev_agent_text(SharedString::from(text));
            }
        });
    });
}

/// Starts Wi-Fi mirroring to a typed address (Tailscale, VPN or LAN). Needs a
/// Wi-Fi pairing made once over USB with "Set up Wi-Fi".
fn connect_wifi_ip(ui: &MainWindow, raw: &str) {
    let ip = raw.trim().to_string();
    let set = |u: &MainWindow, t: &str| u.set_wifi_ip_status(SharedString::from(t));
    if ip.parse::<std::net::IpAddr>().is_err() {
        set(ui, "Type the iPhone's IP address, for example 100.101.102.103.");
        return;
    }
    let records = iphone_link_apple::wifi::all_records();
    let (active, _, _, _) = iphone_link_apple::physical_stream::active_session_device_identity();
    let Some(rec) = records
        .iter()
        .find(|r| !active.is_empty() && r.udid.eq_ignore_ascii_case(&active))
        .or_else(|| records.first())
    else {
        set(ui, "Set up Wi-Fi once over USB first (Connect page), then connect by IP.");
        return;
    };
    let udid = rec.udid.clone();
    iphone_link_apple::wifi::update_device_wifi_state(
        &udid,
        Some(true),
        Some(&ip),
        false,
        None,
        None,
        false,
        false,
        None,
    );
    iphone_link_apple::diag_log::record("wifi_manual_ip", "connect requested");
    ui.invoke_set_transport(SharedString::from("wifi"));
    set(ui, &format!("Connecting to {ip}..."));
    std::thread::spawn(move || {
        let _ = iphone_link_apple::mirror::start_real_physical_wifi_lockdown_screen(&udid, &ip);
    });
}

/// Wires the Developer page and the connect-by-IP field.
pub fn wire(ui: &MainWindow) {
    ui.on_dev_screenshot({
        let weak = ui.as_weak();
        move || {
            if let Some(u) = weak.upgrade() {
                run_bg(&u, "Taking screenshot...", take_screenshot);
            }
        }
    });
    ui.on_dev_toggle_record({
        let weak = ui.as_weak();
        move || {
            if let Some(u) = weak.upgrade() {
                toggle_recording(&u);
            }
        }
    });
    ui.on_dev_open_folder({
        let weak = ui.as_weak();
        move |folder| {
            let dir = iphone_link_apple::recorder::user_media_dir(folder.as_str());
            let res = std::fs::create_dir_all(&dir)
                .map_err(|e| e.to_string())
                .and_then(|_| crate::server_v4::shell_open_target_native(&dir.to_string_lossy()));
            if let (Err(e), Some(u)) = (res, weak.upgrade()) {
                u.set_dev_status(SharedString::from(format!("Open folder: {e}")));
                u.set_dev_status_error(true);
            }
        }
    });
    ui.on_dev_rotate({
        let weak = ui.as_weak();
        move |dir| {
            let Some(u) = weak.upgrade() else { return };
            let dir = dir.to_string();
            run_bg(&u, "Rotating...", move || {
                let (o, locked) = iphone_link_apple::devtools::rotate(&dir)?;
                Ok(if locked {
                    format!("Orientation {o}. Rotation lock is on, so apps may stay upright.")
                } else {
                    format!("Orientation {o}.")
                })
            });
        }
    });
    ui.on_dev_set_location({
        let weak = ui.as_weak();
        move |lat, lon| {
            let Some(u) = weak.upgrade() else { return };
            let (Ok(lat), Ok(lon)) = (lat.trim().parse::<f64>(), lon.trim().parse::<f64>()) else {
                u.set_dev_status(SharedString::from("Type a latitude and longitude in degrees, e.g. 51.5072 and -0.1276."));
                u.set_dev_status_error(true);
                return;
            };
            if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                u.set_dev_status(SharedString::from("Latitude must be -90..90 and longitude -180..180."));
                u.set_dev_status_error(true);
                return;
            }
            run_bg(&u, "Setting location...", move || {
                iphone_link_apple::devtools::set_location(lat, lon)?;
                Ok(format!("The iPhone now reports {lat:.5}, {lon:.5}."))
            });
        }
    });
    ui.on_dev_clear_location({
        let weak = ui.as_weak();
        move || {
            if let Some(u) = weak.upgrade() {
                run_bg(&u, "Restoring location...", || {
                    iphone_link_apple::devtools::clear_location()?;
                    Ok("Location simulation stopped.".into())
                });
            }
        }
    });
    ui.on_dev_open_app({
        let weak = ui.as_weak();
        move |q| {
            let Some(u) = weak.upgrade() else { return };
            let q = q.to_string();
            run_bg(&u, "Opening...", move || {
                let (bundle, _) = crate::agent_api::open_app(&q, false)?;
                Ok(format!("Opened {bundle}."))
            });
        }
    });
    ui.on_dev_toggle_logs({
        let weak = ui.as_weak();
        move || {
            let Some(u) = weak.upgrade() else { return };
            if u.get_dev_logs_on() {
                u.set_dev_logs_on(false);
                return;
            }
            u.set_dev_logs_on(true);
            let weak2 = weak.clone();
            std::thread::spawn(move || {
                if let Err(e) = iphone_link_apple::devtools::start_log_capture() {
                    set_status(&weak2, format!("Log: {e}"), true);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(u) = weak2.upgrade() {
                            u.set_dev_logs_on(false);
                        }
                    });
                }
            });
        }
    });
    ui.on_dev_clear_logs({
        let weak = ui.as_weak();
        move || {
            if let Some(u) = weak.upgrade() {
                iphone_link_apple::devtools::clear_logs();
                reset_log_view(&u);
            }
        }
    });
    ui.on_dev_copy_logs({
        let weak = ui.as_weak();
        move || {
            let Some(u) = weak.upgrade() else { return };
            let text = LOG_LINES.with(|l| l.borrow().iter().cloned().collect::<Vec<_>>().join("\r\n"));
            let ok = !text.is_empty() && crate::ocr_engine::write_win32_clipboard(&text);
            u.set_dev_status(SharedString::from(if ok {
                "Log lines copied."
            } else {
                "Nothing to copy yet."
            }));
            u.set_dev_status_error(!ok);
        }
    });
    ui.on_dev_log_filter_changed({
        let weak = ui.as_weak();
        move |f| {
            LOG_FILTER.with(|x| *x.borrow_mut() = f.to_string());
            if let Some(u) = weak.upgrade() {
                reset_log_view(&u);
                poll_logs(&u);
            }
        }
    });
    ui.on_dev_probe_audio({
        let weak = ui.as_weak();
        move || {
            let Some(u) = weak.upgrade() else { return };
            run_bg(&u, "Asking the iPhone (startaudiooutput)...", || {
                iphone_link_apple::physical_stream::probe_coredevice_feature(
                    "com.apple.coredevice.feature.startaudiooutput",
                )
            });
        }
    });
    ui.on_dev_start_wda({
        let weak = ui.as_weak();
        move || {
            let Some(u) = weak.upgrade() else { return };
            let weak2 = weak.clone();
            run_bg(&u, "Starting WebDriverAgent (up to a minute)...", move || {
                let res = iphone_link_apple::wda_agent::start(None)
                    .map(|b| format!("WebDriverAgent running ({b})."));
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(u) = weak2.upgrade() {
                        refresh_agent_text(&u);
                    }
                });
                res
            });
        }
    });
    {
        let on = load_prefs().get("remote_mcp").and_then(|v| v.as_bool()).unwrap_or(false);
        apply_remote_mcp(on);
        ui.set_dev_remote_mcp(on);
    }
    {
        // Live output: the mirrored video for a web page (a slide deck) on this PC.
        let on = load_prefs().get("live_output").and_then(|v| v.as_bool()).unwrap_or(false);
        let on = on && iphone_link_apple::live_output::start().is_ok();
        ui.set_dev_live_output(on);
    }
    ui.on_dev_set_live_output({
        let weak = ui.as_weak();
        move |on| {
            let Some(u) = weak.upgrade() else { return };
            let result = if on {
                iphone_link_apple::live_output::start().map(|_| {
                    iphone_link_apple::mirror::request_live_pli();
                    "Live output is on. Copy the link into the page that shows the phone.".to_string()
                })
            } else {
                iphone_link_apple::live_output::stop();
                Ok("Live output is off.".to_string())
            };
            match result {
                Ok(msg) => {
                    save_pref("live_output", serde_json::json!(on));
                    u.set_dev_live_output(on);
                    u.set_dev_status(SharedString::from(msg));
                    u.set_dev_status_error(false);
                }
                Err(e) => {
                    u.set_dev_live_output(false);
                    u.set_dev_status(SharedString::from(e));
                    u.set_dev_status_error(true);
                }
            }
        }
    });
    ui.on_dev_copy_live_link({
        let weak = ui.as_weak();
        move || {
            let Some(u) = weak.upgrade() else { return };
            let (msg, failed) = match iphone_link_apple::live_output::link() {
                Ok(link) if crate::ocr_engine::write_win32_clipboard(&link) => (
                    "Copied the live output link. Paste it into the page that shows the phone; it contains its key.".to_string(),
                    false,
                ),
                Ok(_) => ("Could not open the clipboard.".to_string(), true),
                Err(e) => (e, true),
            };
            u.set_dev_status(SharedString::from(msg));
            u.set_dev_status_error(failed);
        }
    });
    ui.on_dev_set_remote_mcp({
        let weak = ui.as_weak();
        move |on| {
            let Some(u) = weak.upgrade() else { return };
            save_pref("remote_mcp", serde_json::json!(on));
            apply_remote_mcp(on);
            u.set_dev_remote_mcp(on);
            let msg = if !on {
                "Tailscale access is off.".to_string()
            } else if let Some(ip) = crate::agent_api::tailscale_ipv4() {
                format!("Agents on your tailnet can use http://{ip}:8765/mcp with the token. Copy setup to get it.")
            } else {
                "Tailscale access is on, but Tailscale isn't running on this PC.".to_string()
            };
            u.set_dev_status(SharedString::from(msg));
            u.set_dev_status_error(false);
            refresh_agent_text(&u);
        }
    });
    ui.on_dev_new_remote_token({
        let weak = ui.as_weak();
        move || {
            let Some(u) = weak.upgrade() else { return };
            let token = crate::agent_api::new_remote_token();
            save_pref("remote_mcp_token", serde_json::json!(token));
            crate::agent_api::set_remote(u.get_dev_remote_mcp(), &token);
            u.set_dev_status(SharedString::from(
                "New token made. Agents using the old one are locked out; Copy setup again.",
            ));
            u.set_dev_status_error(false);
        }
    });
    ui.on_dev_copy_mcp({
        let weak = ui.as_weak();
        move || {
            let Some(u) = weak.upgrade() else { return };
            let setup = mcp_setup_command();
            let ok = crate::ocr_engine::write_win32_clipboard(&setup);
            u.set_dev_status(SharedString::from(if ok {
                if crate::agent_api::remote_on() {
                    "Copied the Tailscale setup (it contains the access token: keep it private).".to_string()
                } else {
                    format!("Copied: {setup}")
                }
            } else {
                "Could not open the clipboard.".to_string()
            }));
            u.set_dev_status_error(!ok);
        }
    });
    ui.on_dev_page_shown({
        let weak = ui.as_weak();
        move |shown| {
            PAGE_VISIBLE.with(|p| p.set(shown));
            if let (true, Some(u)) = (shown, weak.upgrade()) {
                refresh_agent_text(&u);
            }
        }
    });
    ui.on_set_tilt_mode({
        let weak = ui.as_weak();
        move |mode| {
            let mode = mode.to_string();
            iphone_link_apple::motion::set_enabled(mode == "motion");
            MOTION_BASE.with(|b| b.set(None));
            TILT_MODE.with(|m| *m.borrow_mut() = mode.clone());
            // With tilt on, the mirrored video gets an iPhone frame that tilts with it.
            crate::native_ui::set_phone_frame_wanted(mode != "off");
            save_pref("tiltMode", serde_json::Value::from(mode.as_str()));
            if let Some(u) = weak.upgrade() {
                if mode == "motion" && u.get_phase() == "running" {
                    ensure_motion_app(u.as_weak());
                }
                u.set_tilt_mode(SharedString::from(mode.as_str()));
                u.set_motion_text(SharedString::from(motion_summary()));
            }
        }
    });
    ui.on_recenter_tilt(|| MOTION_BASE.with(|b| b.set(None)));
    ui.on_set_auto_dim({
        let weak = ui.as_weak();
        move |on| {
            save_pref("autoDim", serde_json::Value::from(on));
            if let Some(u) = weak.upgrade() {
                u.set_auto_dim(on);
            }
        }
    });
    {
        let prefs = load_prefs();
        ui.set_auto_dim(prefs.get("autoDim").and_then(|v| v.as_bool()).unwrap_or(false));
        if let Some(mode) = prefs.get("tiltMode").and_then(|v| v.as_str()) {
            if matches!(mode, "mouse" | "motion") {
                ui.invoke_set_tilt_mode(SharedString::from(mode));
            }
        }
    }
    ui.on_connect_wifi_ip({
        let weak = ui.as_weak();
        move |ip| {
            if let Some(u) = weak.upgrade() {
                connect_wifi_ip(&u, ip.as_str());
            }
        }
    });

    // Recording label and log tail; the timer lives as long as the app.
    let timer: &'static Timer = Box::leak(Box::new(Timer::default()));
    let weak = ui.as_weak();
    timer.start(TimerMode::Repeated, Duration::from_millis(500), move || {
        if let Some(u) = weak.upgrade() {
            if u.get_dev_recording() || iphone_link_apple::recorder::is_recording() {
                if !u.get_dev_recording() {
                    u.set_dev_recording(true);
                }
                refresh_recording_label(&u);
            }
            poll_logs(&u);
            let running = u.get_phase() == "running";
            if running && !WAS_RUNNING.with(Cell::get) {
                on_mirroring_started(&u);
            }
            WAS_RUNNING.with(|w| w.set(running));
            if u.get_tilt_mode() == "motion" {
                u.set_motion_text(SharedString::from(motion_summary()));
            }
        }
    });

    // 3D tilt runs at display rate only while a tilt mode is on (or easing back to flat).
    UI.with(|w| *w.borrow_mut() = Some(ui.as_weak()));
    let tilt_timer: &'static Timer = Box::leak(Box::new(Timer::default()));
    tilt_timer.start(TimerMode::Repeated, Duration::from_millis(16), tilt_frame);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_format() {
        assert_eq!(fmt_clock(0), "0:00");
        assert_eq!(fmt_clock(12_345), "0:12");
        assert_eq!(fmt_clock(3_725_000), "62:05");
    }
}
