//! The Developer page's tools without Slint (the Slint app's `dev_panel.rs`):
//! connect by IP, device rotation, location, open an app, logs,
//! WebDriverAgent, MCP over Tailscale, iPhone tilt and auto-dim, plus what
//! runs when mirroring starts.

use std::sync::Mutex;
use std::time::Duration;

use iphone_link_apple::{devtools, motion, wda_agent};
use serde_json::{json, Value};

use crate::agent_api;
use crate::engine::{str_arg, Engine};

const MCP_SETUP: &str = "claude mcp add --transport http iphone http://127.0.0.1:8765/mcp";

/// The base attitude for "motion" tilt (roll, pitch), set on the first sample.
static MOTION_BASE: Mutex<Option<(f64, f64)>> = Mutex::new(None);

// --- Remembered Developer choices (the same file as the Slint app) ---------

fn prefs_path() -> Option<std::path::PathBuf> {
    iphone_link_apple::app_paths::unified_localappdata_dir().map(|d| d.join("dev_prefs.json"))
}

pub fn load_prefs() -> Value {
    prefs_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({}))
}

fn save_pref(key: &str, value: Value) {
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

fn pref_bool(key: &str) -> bool {
    load_prefs().get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn tilt_mode() -> String {
    let m = load_prefs().get("tiltMode").and_then(Value::as_str).unwrap_or("off").to_string();
    if matches!(m.as_str(), "mouse" | "motion") {
        m
    } else {
        "off".into()
    }
}

fn mcp_setup_command() -> String {
    if agent_api::remote_on() {
        if let Some(ip) = agent_api::tailscale_ipv4() {
            let token = load_prefs().get("remote_mcp_token").and_then(Value::as_str).unwrap_or_default().to_string();
            return format!(
                "claude mcp add --transport http iphone http://{ip}:8765/mcp --header \"Authorization: Bearer {token}\""
            );
        }
    }
    MCP_SETUP.to_string()
}

fn apply_remote_mcp(on: bool) {
    let mut token = load_prefs().get("remote_mcp_token").and_then(Value::as_str).unwrap_or_default().to_string();
    if on && token.len() < 16 {
        token = agent_api::new_remote_token();
        save_pref("remote_mcp_token", json!(token));
    }
    agent_api::set_remote(on, &token);
}

/// At engine start: Tailscale access as last chosen, the motion app if tilt
/// follows the iPhone.
pub fn init() {
    apply_remote_mcp(pref_bool("remote_mcp"));
    // Live output as last chosen (the same pref as the Slint app).
    if pref_bool("live_output") && iphone_link_apple::live_output::start().is_err() {
        save_pref("live_output", json!(false));
    }
    motion::set_enabled(tilt_mode() == "motion");
}

/// The Developer page's state.
fn prefs_json() -> Value {
    json!({
        "tiltMode": tilt_mode(),
        "autoDim": pref_bool("autoDim"),
        "remoteMcp": pref_bool("remote_mcp"),
        "liveOutput": iphone_link_apple::live_output::is_enabled(),
    })
}

fn agent_text() -> String {
    let wda = wda_agent::status_json();
    let running = wda.get("running").and_then(Value::as_bool).unwrap_or(false);
    let remote = if agent_api::remote_on() {
        match agent_api::tailscale_ipv4() {
            Some(ip) => format!("\nTailscale: http://{ip}:8765/mcp (token in Copy setup)"),
            None => "\nTailscale: on, but Tailscale is not running on this PC".to_string(),
        }
    } else {
        String::new()
    };
    format!(
        "MCP server: http://127.0.0.1:8765/mcp{remote}\nMirroring session: {}\nWebDriverAgent: {}",
        if devtools::is_available() { "ready for tools" } else { "start mirroring first" },
        if running {
            "running (agents get the accessibility tree)".to_string()
        } else {
            wda.get("last_error")
                .and_then(Value::as_str)
                .map(|e| format!("not running ({e})"))
                .unwrap_or_else(|| "not running (optional; USB, or Wi-Fi while mirroring)".to_string())
        }
    )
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

/// Opens Link Motion on the iPhone if it is not connected, then goes Home so
/// it keeps running in the background.
fn ensure_motion_app(e: &'static Engine) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(2500));
        if motion::status().connected {
            return;
        }
        if let Err(err) = agent_api::open_app("Link Motion", false) {
            e.notice(&format!("Link Motion app not opened: {err}"), true);
            return;
        }
        e.notice("Opened Link Motion on the iPhone...", false);
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            if motion::status().connected {
                std::thread::sleep(Duration::from_millis(600));
                let _ = e.press("home");
                e.notice("Link Motion connected; it keeps running in the background.", false);
                return;
            }
        }
        e.notice("Link Motion opened but did not connect. Is it set to Start?", true);
    });
}

/// When mirroring starts: auto-dim, the motion app, and WebDriverAgent.
pub fn on_mirroring_started(e: &'static Engine) {
    if pref_bool("autoDim") && !iphone_link_apple::hid::is_stealth_dim_active() {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            if iphone_link_apple::mirror::current_screen_phase() == "running"
                && !iphone_link_apple::hid::is_stealth_dim_active()
            {
                let _ = e.api("POST", "/api/device/stealth", "{}");
            }
        });
    }
    if tilt_mode() == "motion" {
        ensure_motion_app(e);
    }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(3));
        match wda_agent::start(None) {
            Ok(b) => iphone_link_apple::diag_log::record("wda", &format!("auto-started {b}")),
            Err(err) => iphone_link_apple::diag_log::record("wda", &format!("auto-start skipped: {err}")),
        }
    });
}

/// Starts Wi-Fi mirroring to a typed address (Tailscale, VPN or LAN). Needs
/// a Wi-Fi pairing made once over USB.
fn connect_ip(e: &'static Engine, raw: &str) -> Result<Value, String> {
    let ip = raw.trim().to_string();
    if ip.parse::<std::net::IpAddr>().is_err() {
        return Err("Type the iPhone's IP address, for example 100.101.102.103.".into());
    }
    let records = iphone_link_apple::wifi::all_records();
    let (active, _, _, _) = iphone_link_apple::physical_stream::active_session_device_identity();
    let rec = records
        .iter()
        .find(|r| !active.is_empty() && r.udid.eq_ignore_ascii_case(&active))
        .or_else(|| records.first())
        .ok_or("Set up Wi-Fi once over USB first, then connect by IP.")?;
    let udid = rec.udid.clone();
    iphone_link_apple::wifi::update_device_wifi_state(&udid, Some(true), Some(&ip), false, None, None, false, false, None);
    iphone_link_apple::diag_log::record("wifi_manual_ip", "connect requested");
    let _ = e.api("POST", "/api/settings", r#"{"transport":"wifi"}"#);
    e.prepare_start();
    e.notice(&format!("Connecting to {ip}..."), false);
    std::thread::spawn(move || {
        let _ = iphone_link_apple::mirror::start_real_physical_wifi_lockdown_screen(&udid, &ip);
    });
    Ok(json!({"udid": rec.udid}))
}

/// The tilt for this frame in degrees (yaw, pitch) when it follows the iPhone.
fn motion_tilt() -> Value {
    let Some(att) = motion::latest(Duration::from_millis(600)).and_then(|m| m.attitude) else {
        return json!({"fresh": false});
    };
    let base = {
        let mut b = MOTION_BASE.lock().unwrap_or_else(|p| p.into_inner());
        *b.get_or_insert((att[0], att[1]))
    };
    let (yaw, pitch) = crate::tilt::attitude_to_tilt(att[0], att[1], base);
    json!({"fresh": true, "yaw": yaw, "pitch": pitch})
}

/// The Developer commands; `None` when `cmd` is not one of them.
pub fn command(e: &'static Engine, cmd: &str, req: &Value) -> Option<Result<Value, String>> {
    let res = match cmd {
        "dev_state" => Ok(json!({
            "prefs": prefs_json(),
            "agent": agent_text(),
            "motion": motion_summary(),
            "logs": devtools::log_capture_state().0,
        })),
        "connect_ip" => connect_ip(e, str_arg(req, "ip")),
        "device_rotate" => {
            let dir = str_arg(req, "direction").to_string();
            e.background_job("Turning the iPhone...", move || {
                let (o, locked) = devtools::rotate(&dir)?;
                Ok(if locked {
                    format!("Orientation {o}; the iPhone's rotation lock is on.")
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
                    e.background_job("Setting location...", move || {
                        devtools::set_location(lat, lon)?;
                        Ok(format!("Location set to {lat:.5}, {lon:.5}."))
                    });
                    Ok(Value::Null)
                }
                _ => Err("Type a latitude and longitude, for example 51.5072, -0.1276.".into()),
            }
        }
        "clear_location" => {
            e.background_job("Restoring location...", || {
                devtools::clear_location()?;
                Ok("The iPhone uses its real location again.".into())
            });
            Ok(Value::Null)
        }
        "open_app" => {
            let q = str_arg(req, "query").trim().to_string();
            if q.is_empty() {
                Err("Type an app's name or bundle ID.".into())
            } else {
                e.background_job("Opening the app...", move || {
                    let (bundle, _) = agent_api::open_app(&q, false)?;
                    Ok(format!("Opened {bundle}."))
                });
                Ok(Value::Null)
            }
        }
        "list_apps" => {
            let include_system = req.get("system").and_then(Value::as_bool).unwrap_or(false);
            devtools::list_apps(include_system).map(|apps| {
                json!({"apps": apps.iter().map(|a| json!({"bundle": a.bundle_id, "name": a.name})).collect::<Vec<_>>()})
            })
        }
        "logs" => {
            let on = req.get("on").and_then(Value::as_bool).unwrap_or(true);
            if on {
                devtools::start_log_capture().map(|()| json!({"logs": true}))
            } else {
                // The capture keeps running; the page only stops showing it.
                Ok(json!({"logs": false}))
            }
        }
        "logs_since" => {
            let since = req.get("since").and_then(Value::as_u64).unwrap_or(0);
            let filter = Some(str_arg(req, "filter").trim()).filter(|f| !f.is_empty());
            let (lines, latest) = devtools::logs_since(since, filter, 400);
            Ok(json!({"lines": lines.into_iter().map(|(_, l)| l).collect::<Vec<_>>(), "latest": latest}))
        }
        "logs_clear" => {
            devtools::clear_logs();
            Ok(Value::Null)
        }
        "probe_audio" => {
            e.background_job("Asking the iPhone (startaudiooutput)...", || {
                iphone_link_apple::physical_stream::probe_coredevice_feature(
                    "com.apple.coredevice.feature.startaudiooutput",
                )
            });
            Ok(Value::Null)
        }
        "start_wda" => {
            e.background_job("Starting WebDriverAgent (up to a minute)...", || {
                wda_agent::start(None).map(|b| format!("WebDriverAgent running ({b})."))
            });
            Ok(Value::Null)
        }
        "remote_mcp" => {
            let on = req.get("on").and_then(Value::as_bool).unwrap_or(false);
            save_pref("remote_mcp", json!(on));
            apply_remote_mcp(on);
            let msg = if !on {
                "Tailscale access is off.".to_string()
            } else if let Some(ip) = agent_api::tailscale_ipv4() {
                format!("Agents on your tailnet can use http://{ip}:8765/mcp with the token. Copy setup to get it.")
            } else {
                "Tailscale access is on, but Tailscale isn't running on this PC.".to_string()
            };
            Ok(json!({"message": msg}))
        }
        // Live output: the mirrored video over a local WebSocket for a web
        // page on this PC (the Slint app's Developer card of the same name).
        "live_output" => {
            let on = req.get("on").and_then(Value::as_bool).unwrap_or(false);
            if on {
                iphone_link_apple::live_output::start().map(|_| {
                    iphone_link_apple::mirror::request_live_pli();
                    save_pref("live_output", json!(true));
                    json!({"on": true, "message": "Live output is on. Copy the link into the page that shows the phone."})
                })
            } else {
                iphone_link_apple::live_output::stop();
                save_pref("live_output", json!(false));
                Ok(json!({"on": false, "message": "Live output is off."}))
            }
        }
        "live_link" => iphone_link_apple::live_output::link().map(|link| json!({"text": link})),
        "new_mcp_token" => {
            let token = agent_api::new_remote_token();
            save_pref("remote_mcp_token", json!(token));
            agent_api::set_remote(pref_bool("remote_mcp"), &token);
            Ok(json!({"message": "New token made. Agents using the old one are locked out; Copy setup again."}))
        }
        "mcp_setup" => Ok(json!({"text": mcp_setup_command(), "remote": agent_api::remote_on()})),
        "tilt_mode" => {
            let mode = match str_arg(req, "mode") {
                m @ ("mouse" | "motion") => m.to_string(),
                _ => "off".to_string(),
            };
            motion::set_enabled(mode == "motion");
            *MOTION_BASE.lock().unwrap_or_else(|p| p.into_inner()) = None;
            save_pref("tiltMode", json!(mode));
            if mode == "motion" && iphone_link_apple::mirror::current_screen_phase() == "running" {
                ensure_motion_app(e);
            }
            Ok(json!({"mode": mode}))
        }
        "tilt_recenter" => {
            *MOTION_BASE.lock().unwrap_or_else(|p| p.into_inner()) = None;
            Ok(Value::Null)
        }
        "motion_tilt" => Ok(motion_tilt()),
        "auto_dim" => {
            let on = req.get("on").and_then(Value::as_bool).unwrap_or(false);
            save_pref("autoDim", json!(on));
            Ok(json!({"autoDim": on}))
        }
        _ => return None,
    };
    Some(res)
}
