//! What the shared Windows window (`main_window.slint`) shows, worked out from
//! the Mac supervisor's state: device cards and the launch screen's texts,
//! where the video goes, the window's size and the sound status. Pure Rust,
//! tested on any host; the same rules as the Windows app's `native_ui.rs`.

/// One iPhone the supervisor knows about.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceRow {
    pub udid: String,
    pub name: String,
    pub model: String,
    pub ios: String,
    pub usb: bool,
    pub wifi_paired: bool,
    pub wifi_online: bool,
    pub ip: Option<String>,
}

/// Window chrome of the shared UI, in logical px (`NATIVE_*` in native_ui.rs).
pub const TOP_BAR_H: f32 = 38.0;
pub const QUICK_NAV_H: f32 = 44.0;
pub const DRAWER_W: f32 = 360.0;
pub const PORTRAIT_W: f32 = 346.0;
pub const PORTRAIT_H: f32 = 832.0;
pub const LANDSCAPE_W: f32 = 840.0;
pub const LANDSCAPE_H: f32 = 468.0;

/// A `DeviceCardItem` of the shared UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub udid: String,
    pub name: String,
    /// The second line of the card.
    pub line: String,
    /// "USB", "Wi-Fi", "USB + Wi-Fi" or "Offline" (the UI matches on these).
    pub badge: &'static str,
    pub online: bool,
    pub selected: bool,
}

/// The launch screen and status texts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Launchpad {
    pub cards: Vec<Card>,
    pub selected_udid: String,
    pub model_name: String,
    pub hero_title: String,
    pub pill_title: String,
    pub pill_detail: String,
    pub status_pill: String,
    pub ready: bool,
    pub wifi_text: String,
}

fn badge(usb: bool, wifi_up: bool) -> &'static str {
    match (usb, wifi_up) {
        (true, true) => "USB + Wi-Fi",
        (true, false) => "USB",
        (false, true) => "Wi-Fi",
        (false, false) => "Offline",
    }
}

/// Cards and texts for `rows`. The selected device is `active` (the one being
/// mirrored), else `selected`, else the first one.
pub fn launchpad(rows: &[DeviceRow], selected: &str, active: &str) -> Launchpad {
    let pick = if !active.is_empty() { active } else { selected };
    let sel_index = rows
        .iter()
        .position(|r| !pick.is_empty() && r.udid.eq_ignore_ascii_case(pick))
        .or(if rows.is_empty() { None } else { Some(0) });
    let mut out = Launchpad::default();
    for (i, r) in rows.iter().enumerate() {
        let ip = r.ip.clone().unwrap_or_default();
        let wifi_up = r.wifi_online && !ip.is_empty();
        let online = r.usb || wifi_up;
        let model = if r.model.is_empty() { "iPhone".to_string() } else { r.model.clone() };
        let name = if !r.name.is_empty() && !r.name.eq_ignore_ascii_case(&model) {
            format!("{model} · {}", r.name)
        } else {
            model.clone()
        };
        let b = badge(r.usb, wifi_up);
        let line = if wifi_up {
            format!("Wi-Fi · {ip}")
        } else if !ip.is_empty() && !online {
            format!("Offline ({ip})")
        } else {
            b.to_string()
        };
        let selected = Some(i) == sel_index;
        if selected {
            out.selected_udid = r.udid.clone();
            out.model_name = model.clone();
            out.hero_title = if online { format!("{model} ready") } else { format!("{model} (Offline)") };
            out.pill_title = name.clone();
            out.pill_detail = if ip.is_empty() {
                format!("{model} · {b}")
            } else {
                format!("{model} · {b} · iPhone IP: {ip}")
            };
            out.ready = online;
            out.status_pill = if wifi_up {
                format!("Wi-Fi · iPhone IP: {ip}")
            } else if r.usb {
                "USB Ready".into()
            } else {
                "Ready".into()
            };
            out.wifi_text = if online && !ip.is_empty() {
                format!("Wi-Fi ready (iPhone IP: {ip})")
            } else if r.wifi_paired {
                "Wi-Fi is set up. Looking for the iPhone on this network.".into()
            } else {
                "Set up Wi-Fi once over the cable first.".into()
            };
        }
        out.cards.push(Card {
            udid: r.udid.clone(),
            name,
            line,
            badge: b,
            online,
            selected,
        });
    }
    if rows.is_empty() {
        out.model_name = "iPhone".into();
        out.hero_title = "Connect your iPhone".into();
        out.pill_title = "Looking for iPhones...".into();
        out.pill_detail = "USB / Wi-Fi".into();
        out.status_pill = "Ready".into();
        out.wifi_text = "Ready to look for iPhones on this network.".into();
    }
    out
}

/// The video's rect in the window (logical px): the stage between the top bar
/// and the quick nav, left of the drawer, with the picture fitted and
/// centered. Before the first frame the phone's usual shape is used.
pub fn video_hole(win_w: f32, win_h: f32, drawer_w: f32, frame_w: f32, frame_h: f32) -> (f32, f32, f32, f32) {
    let stage_w = (win_w - drawer_w.clamp(0.0, DRAWER_W)).max(16.0);
    let stage_y = TOP_BAR_H;
    let stage_h = (win_h - TOP_BAR_H - QUICK_NAV_H).max(16.0);
    let (fw, fh) = if frame_w > 0.0 && frame_h > 0.0 { (frame_w, frame_h) } else { (1202.0, 2598.0) };
    // Within 4% of the stage's shape the video takes the whole stage, as on
    // Windows (the Image keeps the picture's aspect inside it).
    let stage_aspect = stage_w / stage_h;
    if ((fw / fh - stage_aspect).abs() / stage_aspect) < 0.04 {
        return (0.0, stage_y, stage_w, stage_h);
    }
    let s = (stage_w / fw).min(stage_h / fh);
    let w = (fw * s).round().clamp(16.0, stage_w);
    let h = (fh * s).round().clamp(16.0, stage_h);
    (((stage_w - w) / 2.0).floor(), stage_y + ((stage_h - h) / 2.0).floor(), w, h)
}

/// The window's size for the orientation, with room for the drawer when it
/// is open (`compute_native_window_target_logical_size` on Windows).
pub fn window_size(drawer_open: bool, landscape: bool) -> (f32, f32) {
    let (w, h) = if landscape { (LANDSCAPE_W, LANDSCAPE_H) } else { (PORTRAIT_W, PORTRAIT_H) };
    (if drawer_open { w + DRAWER_W } else { w }, h)
}

/// `audio-live-state` of the shared UI.
pub fn audio_state(to_mac: bool, muted: bool, streaming: bool, playing: bool) -> &'static str {
    if !to_mac {
        "device"
    } else if muted {
        "muted"
    } else if playing {
        "active"
    } else if streaming {
        "connecting"
    } else {
        "standby"
    }
}

/// The Windows UI's `phase` for a supervisor phase name.
pub fn ui_phase(streaming: bool, connecting: bool) -> &'static str {
    if streaming {
        "running"
    } else if connecting {
        "starting"
    } else {
        "idle"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(udid: &str, usb: bool, wifi: bool, ip: Option<&str>) -> DeviceRow {
        DeviceRow {
            udid: udid.into(),
            name: "Favour's iPhone".into(),
            model: "iPhone 16 Pro".into(),
            usb,
            wifi_paired: wifi,
            wifi_online: wifi,
            ip: ip.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn cards_badges_and_selection() {
        let rows = vec![row("A", true, false, None), row("B", false, true, Some("100.64.0.2"))];
        let lp = launchpad(&rows, "b", "");
        assert_eq!(lp.selected_udid, "B");
        assert_eq!(lp.cards[0].badge, "USB");
        assert_eq!(lp.cards[1].badge, "Wi-Fi");
        assert_eq!(lp.cards[1].line, "Wi-Fi · 100.64.0.2");
        assert!(lp.cards[1].selected && !lp.cards[0].selected);
        assert_eq!(lp.status_pill, "Wi-Fi · iPhone IP: 100.64.0.2");
        assert_eq!(lp.hero_title, "iPhone 16 Pro ready");
        // The device being mirrored wins over the saved choice.
        let lp = launchpad(&rows, "B", "A");
        assert_eq!(lp.selected_udid, "A");
        assert_eq!(lp.status_pill, "USB Ready");
    }

    #[test]
    fn offline_and_empty() {
        let rows = vec![row("A", false, false, Some("10.0.0.5"))];
        let lp = launchpad(&rows, "", "");
        assert_eq!(lp.cards[0].badge, "Offline");
        assert_eq!(lp.cards[0].line, "Offline (10.0.0.5)");
        assert!(!lp.ready);
        let lp = launchpad(&[], "", "");
        assert!(lp.cards.is_empty());
        assert_eq!(lp.hero_title, "Connect your iPhone");
    }

    #[test]
    fn hole_sits_in_the_stage() {
        // Portrait window, portrait picture: the whole stage.
        let (x, y, w, h) = video_hole(346.0, 832.0, 0.0, 1170.0, 2532.0);
        assert_eq!((x, y, w, h), (0.0, TOP_BAR_H, 346.0, 832.0 - TOP_BAR_H - QUICK_NAV_H));
        // The drawer takes its width from the stage.
        let (x, _, w, _) = video_hole(346.0 + DRAWER_W, 832.0, DRAWER_W, 1170.0, 2532.0);
        assert!(x + w <= 346.0);
        // Landscape picture in a portrait window: letterboxed, centered.
        let (x, y, w, h) = video_hole(346.0, 832.0, 0.0, 2532.0, 1170.0);
        assert_eq!((x, w), (0.0, 346.0));
        assert!(h < 200.0 && y > TOP_BAR_H);
        // Landscape picture in a landscape window: inside the stage.
        let (x, y, w, h) = video_hole(840.0, 468.0, 0.0, 2532.0, 1170.0);
        assert!(x >= 0.0 && x + w <= 840.0);
        assert!(y >= TOP_BAR_H && y + h <= 468.0 - QUICK_NAV_H);
    }

    #[test]
    fn sizes_and_states() {
        assert_eq!(window_size(false, false), (PORTRAIT_W, PORTRAIT_H));
        assert_eq!(window_size(true, true), (LANDSCAPE_W + DRAWER_W, LANDSCAPE_H));
        assert_eq!(audio_state(false, true, true, true), "device");
        assert_eq!(audio_state(true, true, true, true), "muted");
        assert_eq!(audio_state(true, false, true, false), "connecting");
        assert_eq!(audio_state(true, false, false, false), "standby");
        assert_eq!(ui_phase(true, false), "running");
        assert_eq!(ui_phase(false, true), "starting");
        assert_eq!(ui_phase(false, false), "idle");
    }
}
