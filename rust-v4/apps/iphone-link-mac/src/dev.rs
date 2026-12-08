//! The Developer page of the shared window on the Mac: screenshot, screen
//! recording, rotation, simulated location, opening apps, the iPhone's live
//! system log, WebDriverAgent and the agent (MCP) setup, using the shared
//! `devtools`, `recorder`, `wda_agent` and `motion` code. 3D tilt is
//! Windows-only (it needs the DirectComposition video layer).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use iphone_link_apple::{devtools, diag_log, motion, recorder, wda_agent};
use slint::{ComponentHandle, SharedString, Timer, TimerMode, Weak};

use crate::agent_api;
use crate::app::{open_url, pbcopy, MainWindow};
use crate::settings::Settings;

const LOG_LINES_SHOWN: usize = 400;

thread_local! {
    static PAGE_VISIBLE: Cell<bool> = const { Cell::new(false) };
    static LOG_SEQ: Cell<u64> = const { Cell::new(0) };
    static LOG_FILTER: RefCell<String> = const { RefCell::new(String::new()) };
    static LOG_LINES: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
}

/// `~/Pictures/iPhone Link` or `~/Movies/iPhone Link`.
fn media_dir(folder: &str) -> PathBuf {
    let sub = match folder {
        "Videos" | "Movies" => "Movies",
        _ => "Pictures",
    };
    std::env::var_os("HOME")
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

/// The `claude mcp add` line: local, or over Tailscale with the token.
fn mcp_setup_command(token: &str) -> String {
    if agent_api::remote_on() {
        if let Some(ip) = agent_api::tailscale_ipv4() {
            return format!(
                "claude mcp add --transport http iphone http://{ip}:8765/mcp --header \"Authorization: Bearer {token}\""
            );
        }
    }
    "claude mcp add --transport http iphone http://127.0.0.1:8765/mcp".to_string()
}

fn set_status(ui: &Weak<MainWindow>, text: String, is_err: bool) {
    let _ = ui.upgrade_in_event_loop(move |u| {
        u.set_dev_status(SharedString::from(text));
        u.set_dev_status_error(is_err);
    });
}

/// Runs `job` on a worker thread and shows its result as the page's status.
fn run_bg(ui: &MainWindow, busy: &str, job: impl FnOnce() -> Result<String, String> + Send + 'static) {
    ui.set_dev_status(SharedString::from(busy));
    ui.set_dev_status_error(false);
    let weak = ui.as_weak();
    std::thread::spawn(move || match job() {
        Ok(msg) => set_status(&weak, msg, false),
        Err(e) => set_status(&weak, e, true),
    });
}

fn take_screenshot() -> Result<String, String> {
    let png = devtools::screenshot_png().map_err(|e| format!("Screenshot failed: {e}"))?;
    let path = media_file("Pictures", "png");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Screenshot folder: {e}"))?;
    }
    std::fs::write(&path, &png).map_err(|e| format!("Save screenshot: {e}"))?;
    Ok(format!("Saved {}", path.display()))
}

fn toggle_recording(ui: &MainWindow) {
    if recorder::is_recording() {
        ui.set_dev_recording(false);
        ui.set_dev_rec_label(SharedString::from("Record"));
        run_bg(ui, "Saving recording...", || {
            let s = recorder::stop()?;
            Ok(format!("Saved {} ({}, {} frames)", s.path.display(), fmt_clock(s.duration_ms), s.frames))
        });
        return;
    }
    let path = media_file("Videos", "mp4");
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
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
    let st = recorder::status();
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
    let (lines, latest) = devtools::logs_since(since, filter.as_deref(), LOG_LINES_SHOWN);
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
        let wda = wda_agent::status_json();
        let running = wda.get("running").and_then(|v| v.as_bool()).unwrap_or(false);
        let session = devtools::is_available();
        let remote = if agent_api::remote_on() {
            match agent_api::tailscale_ipv4() {
                Some(ip) => format!("\nTailscale: http://{ip}:8765/mcp (token in Copy setup)"),
                None => "\nTailscale: on, but Tailscale is not running on this Mac".to_string(),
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
                    .unwrap_or_else(|| "not running (USB; agents get screenshots only without it on the Mac)".to_string())
            }
        );
        let _ = weak.upgrade_in_event_loop(move |u| u.set_dev_agent_text(SharedString::from(text)));
    });
}

fn motion_summary() -> String {
    let st = motion::status();
    if !st.enabled {
        return String::new();
    }
    if !st.connected {
        return st.last_error.unwrap_or_else(|| "Looking for the Motion app on the iPhone...".into());
    }
    let mut parts = vec![format!("Motion app connected ({})", st.via)];
    if let Some(m) = motion::latest(Duration::from_secs(2)) {
        if let Some(a) = m.attitude {
            parts.push(format!("roll {:.0}\u{b0} pitch {:.0}\u{b0}", a[0].to_degrees(), a[1].to_degrees()));
        }
        if let Some(h) = m.heading_deg {
            parts.push(format!("heading {h:.0}\u{b0}"));
        }
    }
    parts.join(" \u{b7} ")
}

/// Turns Tailscale access on or off, making a token the first time.
fn apply_remote(settings: &RefCell<Settings>, save: &dyn Fn(), on: bool) {
    let token = {
        let mut st = settings.borrow_mut();
        st.agent_remote = on;
        if on && st.agent_token.len() < 16 {
            st.agent_token = agent_api::new_remote_token();
        }
        st.agent_token.clone()
    };
    save();
    agent_api::set_remote(on, &token);
}

/// Wires the Developer page. Returns its timer (keep it alive).
pub fn wire(ui: &MainWindow, settings: Rc<RefCell<Settings>>, save: Rc<dyn Fn()>) -> Timer {
    {
        let on = settings.borrow().agent_remote;
        apply_remote(&settings, &*save, on);
        ui.set_dev_remote_mcp(on);
        // 3D tilt is not on the Mac; the motion sensors are.
        let mode = if settings.borrow().tilt_mode == "motion" { "motion" } else { "off" };
        motion::set_enabled(mode == "motion");
        ui.set_tilt_mode(SharedString::from(mode));
    }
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
    ui.on_dev_open_folder(|folder| {
        let dir = media_dir(folder.as_str());
        let _ = std::fs::create_dir_all(&dir);
        open_url(&dir.to_string_lossy());
    });
    ui.on_dev_rotate({
        let weak = ui.as_weak();
        move |dir| {
            let Some(u) = weak.upgrade() else { return };
            let dir = dir.to_string();
            run_bg(&u, "Rotating...", move || {
                let (o, locked) = devtools::rotate(&dir)?;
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
                u.set_dev_status(SharedString::from(
                    "Type a latitude and longitude in degrees, e.g. 51.5072 and -0.1276.",
                ));
                u.set_dev_status_error(true);
                return;
            };
            if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                u.set_dev_status(SharedString::from("Latitude must be -90..90 and longitude -180..180."));
                u.set_dev_status_error(true);
                return;
            }
            run_bg(&u, "Setting location...", move || {
                devtools::set_location(lat, lon)?;
                Ok(format!("The iPhone now reports {lat:.5}, {lon:.5}."))
            });
        }
    });
    ui.on_dev_clear_location({
        let weak = ui.as_weak();
        move || {
            if let Some(u) = weak.upgrade() {
                run_bg(&u, "Restoring location...", || {
                    devtools::clear_location()?;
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
                let (bundle, _) = agent_api::open_app(&q, false)?;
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
                if let Err(e) = devtools::start_log_capture() {
                    set_status(&weak2, format!("Log: {e}"), true);
                    let _ = weak2.upgrade_in_event_loop(|u| u.set_dev_logs_on(false));
                }
            });
        }
    });
    ui.on_dev_clear_logs({
        let weak = ui.as_weak();
        move || {
            if let Some(u) = weak.upgrade() {
                devtools::clear_logs();
                reset_log_view(&u);
            }
        }
    });
    ui.on_dev_copy_logs({
        let weak = ui.as_weak();
        move || {
            let Some(u) = weak.upgrade() else { return };
            let text = LOG_LINES.with(|l| l.borrow().iter().cloned().collect::<Vec<_>>().join("\n"));
            let ok = !text.is_empty() && pbcopy(&text);
            u.set_dev_status(SharedString::from(if ok { "Log lines copied." } else { "Nothing to copy yet." }));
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
                let res = wda_agent::start(None).map(|b| format!("WebDriverAgent running ({b})."));
                let _ = weak2.upgrade_in_event_loop(|u| refresh_agent_text(&u));
                res
            });
        }
    });
    ui.on_dev_set_remote_mcp({
        let weak = ui.as_weak();
        let settings = settings.clone();
        let save = save.clone();
        move |on| {
            let Some(u) = weak.upgrade() else { return };
            apply_remote(&settings, &*save, on);
            u.set_dev_remote_mcp(on);
            diag_log::record("agent", if on { "Tailscale access on" } else { "Tailscale access off" });
            let msg = if !on {
                "Tailscale access is off.".to_string()
            } else if let Some(ip) = agent_api::tailscale_ipv4() {
                format!("Agents on your tailnet can use http://{ip}:8765/mcp with the token. Copy setup to get it.")
            } else {
                "Tailscale access is on, but Tailscale isn't running on this Mac.".to_string()
            };
            u.set_dev_status(SharedString::from(msg));
            u.set_dev_status_error(false);
            refresh_agent_text(&u);
        }
    });
    ui.on_dev_new_remote_token({
        let weak = ui.as_weak();
        let settings = settings.clone();
        let save = save.clone();
        move || {
            let Some(u) = weak.upgrade() else { return };
            let token = agent_api::new_remote_token();
            settings.borrow_mut().agent_token = token.clone();
            save();
            agent_api::set_remote(u.get_dev_remote_mcp(), &token);
            u.set_dev_status(SharedString::from(
                "New token made. Agents using the old one are locked out; Copy setup again.",
            ));
            u.set_dev_status_error(false);
        }
    });
    ui.on_dev_copy_mcp({
        let weak = ui.as_weak();
        let settings = settings.clone();
        move || {
            let Some(u) = weak.upgrade() else { return };
            let setup = mcp_setup_command(&settings.borrow().agent_token);
            let ok = pbcopy(&setup);
            u.set_dev_status(SharedString::from(if ok {
                if agent_api::remote_on() {
                    "Copied the Tailscale setup (it contains the access token: keep it private).".to_string()
                } else {
                    format!("Copied: {setup}")
                }
            } else {
                "Could not use the clipboard.".to_string()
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
        let settings = settings.clone();
        let save = save.clone();
        move |mode| {
            let Some(u) = weak.upgrade() else { return };
            if mode.as_str() == "mouse" {
                u.set_dev_status(SharedString::from("3D tilt is only in the Windows app."));
                u.set_dev_status_error(true);
                return;
            }
            let mode = if mode.as_str() == "motion" { "motion" } else { "off" };
            motion::set_enabled(mode == "motion");
            settings.borrow_mut().tilt_mode = mode.into();
            save();
            u.set_tilt_mode(SharedString::from(mode));
            u.set_motion_text(SharedString::from(motion_summary()));
        }
    });
    ui.on_set_auto_dim({
        let weak = ui.as_weak();
        move |_| {
            // Auto-dim uses stealth mode, which the Mac does not have.
            if let Some(u) = weak.upgrade() {
                u.set_auto_dim(false);
            }
        }
    });

    // Recording label, log tail and motion text while the app runs.
    let timer = Timer::default();
    let weak = ui.as_weak();
    timer.start(TimerMode::Repeated, Duration::from_millis(500), move || {
        if let Some(u) = weak.upgrade() {
            if u.get_dev_recording() || recorder::is_recording() {
                if !u.get_dev_recording() {
                    u.set_dev_recording(true);
                }
                refresh_recording_label(&u);
            }
            poll_logs(&u);
            if u.get_tilt_mode() == "motion" {
                u.set_motion_text(SharedString::from(motion_summary()));
            }
        }
    });
    timer
}
