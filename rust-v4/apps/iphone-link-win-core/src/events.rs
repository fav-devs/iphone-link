//! Pure helpers for the engine's events, tested on any host.

use std::time::Instant;

use serde_json::{json, Value};

/// The mirroring phase the app shows, from the mirror runtime's screen status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Connecting,
    Streaming,
    Error,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::Connecting => "connecting",
            Phase::Streaming => "streaming",
            Phase::Error => "error",
        }
    }

    /// `phase` from `global_screen_status_json` ("idle", "starting",
    /// "running", "error"), with the first decoded frame: "running" without
    /// a picture yet still reads as connecting.
    pub fn from_screen(phase: &str, reconnecting: bool, has_frame: bool) -> Phase {
        match phase {
            "running" if has_frame && !reconnecting => Phase::Streaming,
            "running" | "starting" => Phase::Connecting,
            "error" => Phase::Error,
            _ => Phase::Idle,
        }
    }
}

/// The picture's size as shown: the decoded size less the encoder's padding,
/// turned for landscape.
pub fn shown_size(width: u32, height: u32, pad_trim: (u32, u32), rotation: u32) -> (u32, u32) {
    shown_size_cropped(width, height, pad_trim, rotation, (0, 0, 0, 0))
}

/// The width in points of the video view's portrait stage, which the
/// pipeline counts the crop in (`video_hwnd::NORMAL_PORTRAIT_STAGE_W`; a test
/// on Windows keeps the two the same).
pub const CROP_STAGE_W: f64 = 346.0;

/// The crop setting (top, bottom, left, right; 0..24 points of the
/// [`CROP_STAGE_W`] stage, as the pipeline counts them) in pixels of a picture
/// `width` wide.
fn crop_px(width: f64, crop: (u32, u32, u32, u32)) -> (f64, f64, f64, f64) {
    let s = (width / CROP_STAGE_W).max(1.0);
    let c = |v: u32| f64::from(v.min(24)) * s;
    (c(crop.0), c(crop.1), c(crop.2), c(crop.3))
}

/// An upright size as shown at `rotation`.
pub fn turned(size: (u32, u32), rotation: u32) -> (u32, u32) {
    if rotation % 180 == 90 {
        (size.1, size.0)
    } else {
        size
    }
}

/// [`shown_size`] less the crop, which applies to the upright picture.
pub fn shown_size_cropped(
    width: u32,
    height: u32,
    pad_trim: (u32, u32),
    rotation: u32,
    crop: (u32, u32, u32, u32),
) -> (u32, u32) {
    let w = width.saturating_sub(pad_trim.0).max(1);
    let h = height.saturating_sub(pad_trim.1).max(1);
    let (t, b, l, r) = crop_px(f64::from(w), crop);
    let w = (f64::from(w) - l - r).round().max(1.0) as u32;
    let h = (f64::from(h) - t - b).round().max(1.0) as u32;
    if rotation % 180 == 90 {
        (h, w)
    } else {
        (w, h)
    }
}

/// A point on the shown (turned, cropped) picture, 0..1 from its top-left,
/// as the iPhone's touch (0..65535), the Slint app's
/// `map_client_px_to_ios_hid_from_rect_with_crop`. `dims` is the upright
/// picture's size.
pub fn shown_norm_to_hid(nx: f64, ny: f64, rotation: u32, dims: (u32, u32), crop: (u32, u32, u32, u32)) -> (u16, u16) {
    let (nx, ny) = (nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0));
    let (ux, uy) = match rotation % 360 {
        270 => (1.0 - ny, nx),
        90 => (ny, 1.0 - nx),
        180 => (1.0 - nx, 1.0 - ny),
        _ => (nx, ny),
    };
    let (aw, ah) = if dims.0 > 0 && dims.1 > 0 {
        (f64::from(dims.0), f64::from(dims.1))
    } else {
        (1202.0, 2598.0)
    };
    let (t, b, l, r) = crop_px(aw, crop);
    let vis_w = (aw - l - r).max(1.0);
    let vis_h = (ah - t - b).max(1.0);
    let x = ((l + ux * vis_w) / aw).clamp(0.0, 1.0);
    let y = ((t + uy * vis_h) / ah).clamp(0.0, 1.0);
    ((x * 65535.0).round() as u16, (y * 65535.0).round() as u16)
}

/// Gives up on a connection that is stuck (the Slint app's watchdog): DDI
/// download and mounting get longer.
pub fn connecting_watchdog(phase: &str, airplay: bool, stage: &str, stagnant_ms: u64, total_ms: u64) -> Option<&'static str> {
    if phase != "starting" || airplay || stage == "waiting_airplay" {
        return None;
    }
    let ddi = stage == "downloading_ddi" || stage == "mounting_ddi";
    let (total, stagnant) = if ddi { (120_000, 45_000) } else { (90_000, 25_000) };
    if total_ms >= total {
        Some("total_timeout")
    } else if stagnant_ms >= stagnant {
        Some("stage_stagnant")
    } else {
        None
    }
}

/// The watchdog's clocks, as the Slint app keeps them (`connecting_started_at`,
/// `last_stage_key`, `last_stage_change_at`): they start afresh with every
/// connection (a new session generation, or any tick that is not
/// connecting), and a new step (stage or detail) restarts the stuck clock.
#[derive(Debug, Default)]
pub struct ConnectWatch {
    gen: u64,
    started: Option<Instant>,
    key: String,
    changed: Option<Instant>,
}

impl ConnectWatch {
    /// One tick; `Some(reason)` when the connection should be given up.
    pub fn observe(
        &mut self,
        gen: u64,
        phase: &str,
        airplay: bool,
        stage: &str,
        detail: &str,
        now: Instant,
    ) -> Option<&'static str> {
        if phase != "starting" || airplay || stage == "waiting_airplay" || gen != self.gen {
            *self = ConnectWatch { gen, ..ConnectWatch::default() };
            if phase != "starting" || airplay || stage == "waiting_airplay" {
                return None;
            }
        }
        let started = *self.started.get_or_insert(now);
        let key = format!("{stage}|{}", detail.trim());
        if self.changed.is_none() || self.key != key {
            self.key = key;
            self.changed = Some(now);
        }
        let stagnant = now.saturating_duration_since(self.changed.unwrap_or(now)).as_millis() as u64;
        let total = now.saturating_duration_since(started).as_millis() as u64;
        let reason = connecting_watchdog(phase, airplay, stage, stagnant, total);
        if reason.is_some() {
            *self = ConnectWatch { gen, ..ConnectWatch::default() };
        }
        reason
    }
}

/// One iPhone for the device cards, from `/api/status`'s `devices`.
pub fn device_card(d: &Value, selected: &str) -> Option<Value> {
    let udid = d.get("udid").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let s = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let model = Some(s("model")).filter(|m| !m.is_empty()).unwrap_or_else(|| "iPhone".into());
    let name = Some(s("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| model.clone());
    let ip = Some(s("ip")).filter(|i| !i.is_empty()).unwrap_or_else(|| s("wifiIp"));
    let usb = d.get("usb").and_then(Value::as_bool).unwrap_or(false);
    let wifi = d.get("wifiOnline").and_then(Value::as_bool).unwrap_or(false) && !ip.is_empty();
    let badge = match (usb, wifi) {
        (true, true) => "USB + Wi-Fi",
        (true, false) => "USB",
        (false, true) => "Wi-Fi",
        _ => "Offline",
    };
    let line = match (usb, wifi) {
        (_, true) if !usb => format!("Wi-Fi · {ip}"),
        (true, true) => format!("USB · Wi-Fi {ip}"),
        (true, false) => "USB".to_string(),
        _ => "Not connected".to_string(),
    };
    let title = if name.eq_ignore_ascii_case(&model) { name.clone() } else { format!("{model} · {name}") };
    Some(json!({
        "udid": udid,
        "name": name,
        "model": model,
        "title": title,
        "line": line,
        "badge": badge,
        "usb": usb,
        "wifi": wifi,
        "ip": ip,
        "online": usb || wifi,
        "selected": udid == selected,
    }))
}

/// The `devices` event: cards plus the selected iPhone.
pub fn devices_event(status: &Value) -> Value {
    let selected = status.get("selectedUdid").and_then(Value::as_str).unwrap_or("");
    let cards: Vec<Value> = status
        .get("devices")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|d| device_card(d, selected)).collect())
        .unwrap_or_default();
    json!({"type": "devices", "selected_udid": selected, "devices": cards})
}

/// What `/api/screen/start` answered.
#[derive(Debug, Clone, PartialEq)]
pub enum StartOutcome {
    Started,
    /// The app has to ask (iOS before 27, a missing HEVC decoder, ...).
    Decision { reason: String, message: String },
    Error(String),
}

pub fn start_outcome(resp: &Value) -> StartOutcome {
    let text = |k: &str| resp.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    if resp.get("requiresDecision").and_then(Value::as_bool).unwrap_or(false) {
        let message = [text("message_en"), text("message"), text("error")]
            .into_iter()
            .find(|m| !m.is_empty())
            .unwrap_or_default();
        return StartOutcome::Decision { reason: text("decisionReason"), message };
    }
    if resp.get("ok").and_then(Value::as_bool) == Some(false) {
        let msg = [text("message_en"), text("error"), text("message")]
            .into_iter()
            .find(|m| !m.is_empty())
            .unwrap_or_else(|| "Mirroring did not start.".into());
        return StartOutcome::Error(msg);
    }
    StartOutcome::Started
}

/// Escapes a string for a hand-built JSON body.
pub fn json_str(s: &str) -> String {
    Value::String(s.to_string()).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_waits_for_the_first_frame() {
        assert_eq!(Phase::from_screen("running", false, false), Phase::Connecting);
        assert_eq!(Phase::from_screen("running", false, true), Phase::Streaming);
        assert_eq!(Phase::from_screen("running", true, true), Phase::Connecting);
        assert_eq!(Phase::from_screen("starting", false, false), Phase::Connecting);
        assert_eq!(Phase::from_screen("idle", false, true), Phase::Idle);
        assert_eq!(Phase::from_screen("error", false, false), Phase::Error);
    }

    #[test]
    #[cfg(windows)]
    fn crop_stage_is_the_pipelines() {
        assert_eq!(CROP_STAGE_W, f64::from(iphone_link_video::video_hwnd::NORMAL_PORTRAIT_STAGE_W));
    }

    #[test]
    fn turned_swaps_sideways() {
        assert_eq!(turned((1170, 2532), 0), (1170, 2532));
        assert_eq!(turned((1170, 2532), 90), (2532, 1170));
        assert_eq!(turned((1170, 2532), 180), (1170, 2532));
        assert_eq!(turned((1170, 2532), 270), (2532, 1170));
    }

    #[test]
    fn shown_size_trims_and_turns() {
        assert_eq!(shown_size(1184, 2560, (0, 4), 0), (1184, 2556));
        assert_eq!(shown_size(1184, 2560, (0, 0), 90), (2560, 1184));
        assert_eq!(shown_size(0, 0, (0, 0), 0), (1, 1));
    }

    #[test]
    fn watchdog_limits() {
        assert_eq!(connecting_watchdog("starting", false, "tunnel", 26_000, 30_000), Some("stage_stagnant"));
        assert_eq!(connecting_watchdog("starting", false, "mounting_ddi", 26_000, 30_000), None);
        assert_eq!(connecting_watchdog("starting", false, "x", 0, 91_000), Some("total_timeout"));
        assert_eq!(connecting_watchdog("running", false, "x", 99_000, 99_000), None);
        assert_eq!(connecting_watchdog("starting", true, "x", 99_000, 99_000), None);
    }

    #[test]
    fn watchdog_starts_afresh_for_each_connection() {
        use std::time::Duration;
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut w = ConnectWatch::default();
        assert_eq!(w.observe(1, "starting", false, "connecting", "tunnel", at(0)), None);
        assert_eq!(w.observe(1, "starting", false, "connecting", "tunnel", at(25_000)), Some("stage_stagnant"));
        // The session failed in "connecting"; minutes later the next one
        // starts in the same stage and must get its own 25 s.
        assert_eq!(w.observe(2, "error", false, "", "", at(60_000)), None);
        assert_eq!(w.observe(3, "starting", false, "connecting", "tunnel", at(300_000)), None);
        assert_eq!(w.observe(3, "starting", false, "connecting", "tunnel", at(310_000)), None);
        // A new session between two ticks (no idle tick seen) starts afresh too.
        assert_eq!(w.observe(5, "starting", false, "connecting", "tunnel", at(330_000)), None);
        // A new step (detail) restarts the stuck clock, as in the Slint app.
        assert_eq!(w.observe(5, "starting", false, "connecting", "DisplayService", at(350_000)), None);
        assert_eq!(w.observe(5, "starting", false, "connecting", "DisplayService", at(370_000)), None);
        assert_eq!(w.observe(5, "starting", false, "connecting", "DisplayService", at(375_000)), Some("stage_stagnant"));
    }

    #[test]
    fn device_cards() {
        let status = json!({
            "selectedUdid": "b",
            "devices": [
                {"udid": "a", "name": "Favour's iPhone", "model": "iPhone 16 Pro", "usb": true},
                {"udid": "b", "model": "iPhone 15", "wifiIp": "192.168.1.9", "wifiOnline": true},
                {"udid": "", "name": "skip"},
            ]
        });
        let ev = devices_event(&status);
        let cards = ev["devices"].as_array().unwrap();
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0]["title"], "iPhone 16 Pro · Favour's iPhone");
        assert_eq!(cards[0]["badge"], "USB");
        assert_eq!(cards[1]["badge"], "Wi-Fi");
        assert_eq!(cards[1]["line"], "Wi-Fi · 192.168.1.9");
        assert_eq!(cards[1]["selected"], true);
        assert_eq!(cards[1]["title"], "iPhone 15");
    }

    #[test]
    fn start_outcomes() {
        assert_eq!(start_outcome(&json!({"ok": true})), StartOutcome::Started);
        assert_eq!(
            start_outcome(&json!({"ok": false, "requiresDecision": true, "decisionReason": "ios_below_27", "message_en": "Use AirPlay"})),
            StartOutcome::Decision { reason: "ios_below_27".into(), message: "Use AirPlay".into() }
        );
        assert_eq!(start_outcome(&json!({"ok": false, "error": "boom"})), StartOutcome::Error("boom".into()));
    }

    #[test]
    fn json_strings_escape() {
        assert_eq!(json_str("a\"b"), r#""a\"b""#);
    }

    #[test]
    fn crop_shrinks_the_shown_picture_and_moves_touch() {
        // 1170 wide on the 346-point stage: 3.38 px a point; 10 points top and
        // bottom are 33.8 px each.
        assert_eq!(shown_size_cropped(1170, 2532, (0, 0), 0, (10, 10, 0, 0)), (1170, 2464));
        assert_eq!(shown_size_cropped(1170, 2532, (0, 0), 90, (10, 10, 0, 0)), (2464, 1170));
        let (x, y) = shown_norm_to_hid(0.0, 0.0, 0, (1170, 2532), (10, 10, 0, 0));
        assert_eq!(x, 0);
        assert_eq!(y, (10.0 * 1170.0 / 346.0 / 2532.0 * 65535.0_f64).round() as u16);
        // No crop: the corners map to the corners, turned with the picture.
        assert_eq!(shown_norm_to_hid(1.0, 1.0, 0, (1170, 2532), (0, 0, 0, 0)), (65535, 65535));
        assert_eq!(shown_norm_to_hid(0.0, 0.0, 90, (1170, 2532), (0, 0, 0, 0)), (0, 65535));
    }
}
