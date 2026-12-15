//! The Mac app's own preferences, kept as JSON in
//! `~/Library/Application Support/iPhone Link/mac_settings.json`.
//! Unknown or missing fields fall back to defaults, so older files still load.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// "usb" or "wifi".
    pub transport: String,
    /// Address typed for Wi-Fi (LAN, Tailscale or VPN). Empty = discover.
    pub wifi_address: String,
    /// Last device the user picked. Empty = first found.
    pub selected_udid: String,
    /// Play the iPhone's sound on this Mac.
    pub audio_enabled: bool,
    pub audio_muted: bool,
    /// 0..=100.
    pub volume: u8,
    /// Sound buffer: "low", "normal" or "high".
    pub audio_buffer: String,
    pub lip_sync: bool,
    /// Turn the picture upright when the phone shows a landscape app.
    pub auto_rotate: bool,
    pub dark_mode: bool,
    /// Scroll wheel / trackpad speed for swipes, percent (30..=200).
    pub scroll_speed: u32,
    /// Agent server (MCP) on 127.0.0.1:8765.
    pub agent_server: bool,
    /// Also listen on the Tailscale address, with a token.
    pub agent_remote: bool,
    pub agent_token: String,
    /// "off", "mouse" (3D tilt following the pointer; the native app only)
    /// or "motion" (the Link Motion app's sensors).
    pub tilt_mode: String,
    /// Dim the iPhone's screen when mirroring starts.
    pub auto_dim: bool,
    /// Accept links sent from the iPhone's Shortcuts app on this Mac's LAN
    /// address (`/c?u=...`), and put them on the clipboard.
    pub shortcut_bridge: bool,
    /// Live output: the mirrored video on ws://127.0.0.1:8766/live for a web page (a deck).
    pub live_output: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            transport: "usb".into(),
            wifi_address: String::new(),
            selected_udid: String::new(),
            audio_enabled: true,
            audio_muted: false,
            volume: 100,
            audio_buffer: "normal".into(),
            lip_sync: true,
            auto_rotate: true,
            dark_mode: true,
            scroll_speed: 100,
            agent_server: true,
            agent_remote: false,
            agent_token: String::new(),
            tilt_mode: "off".into(),
            auto_dim: false,
            shortcut_bridge: false,
            live_output: false,
        }
    }
}

impl Settings {
    pub fn load_from(path: &Path) -> Settings {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Settings>(&s).ok())
            .map(Settings::sanitized)
            .unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("rename {}: {e}", path.display()))
    }

    fn sanitized(mut self) -> Settings {
        self.volume = self.volume.min(100);
        self.scroll_speed = self.scroll_speed.clamp(30, 200);
        if self.transport != "wifi" {
            self.transport = "usb".into();
        }
        if !matches!(self.audio_buffer.as_str(), "low" | "normal" | "high") {
            self.audio_buffer = "normal".into();
        }
        if !matches!(self.tilt_mode.as_str(), "off" | "mouse" | "motion") {
            self.tilt_mode = "off".into();
        }
        self
    }
}

/// Where the settings file lives.
pub fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join("mac_settings.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_defaults() {
        let dir = std::env::temp_dir().join(format!("ipl-mac-settings-{}", std::process::id()));
        let path = settings_path(&dir);
        assert_eq!(Settings::load_from(&path), Settings::default());
        let mut s = Settings::default();
        s.transport = "wifi".into();
        s.wifi_address = "100.64.0.7".into();
        s.volume = 40;
        s.save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path), s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_and_bad_values_are_fixed() {
        let s: Settings = serde_json::from_str(r#"{"volume": 250, "transport": "x", "scroll_speed": 1}"#)
            .map(Settings::sanitized)
            .unwrap();
        assert_eq!(s.volume, 100);
        assert_eq!(s.transport, "usb");
        assert_eq!(s.scroll_speed, 30);
        assert!(s.audio_enabled);
    }
}
