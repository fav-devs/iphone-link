//! Pure helpers for the engine's events, tested on any host.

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

/// The crop setting (top, bottom, left, right; 0..24 points of a 390-point
/// wide iPhone, as in the Slint app) in pixels of a picture `width` wide.
fn crop_px(width: f64, crop: (u32, u32, u32, u32)) -> (f64, f64, f64, f64) {
    let s = (width / 390.0).max(1.0);
    let c = |v: u32| f64::from(v.min(24)) * s;
    (c(crop.0), c(crop.1), c(crop.2), c(crop.3))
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
        // 1170 wide: 3 px a point; 10 points top and bottom.
        assert_eq!(shown_size_cropped(1170, 2532, (0, 0), 0, (10, 10, 0, 0)), (1170, 2472));
        assert_eq!(shown_size_cropped(1170, 2532, (0, 0), 90, (10, 10, 0, 0)), (2472, 1170));
        let (x, y) = shown_norm_to_hid(0.0, 0.0, 0, (1170, 2532), (10, 10, 0, 0));
        assert_eq!(x, 0);
        assert_eq!(y, (30.0 / 2532.0 * 65535.0_f64).round() as u16);
        // No crop: the corners map to the corners, turned with the picture.
        assert_eq!(shown_norm_to_hid(1.0, 1.0, 0, (1170, 2532), (0, 0, 0, 0)), (65535, 65535));
        assert_eq!(shown_norm_to_hid(0.0, 0.0, 90, (1170, 2532), (0, 0, 0, 0)), (0, 65535));
    }
}
