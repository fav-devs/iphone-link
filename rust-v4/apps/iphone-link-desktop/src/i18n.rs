//! English-only localization helpers.
//!
//! Provides:
//! - Static UI strings (English)
//! - A safety-net translator that maps any leftover Indonesian backend status text to English

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    /// Legacy Indonesian code kept so old settings files still load; the UI always renders English.
    Id,
    En,
}

impl Default for Lang {
    fn default() -> Self {
        Lang::En
    }
}

impl Lang {
    pub fn from_code(code: &str) -> Self {
        match code.to_lowercase().as_str() {
            "id" | "indonesian" => Lang::Id,
            _ => Lang::En,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Lang::Id => "id",
            Lang::En => "en",
        }
    }
}

/// Translates dynamic backend status messages to English (the language argument is ignored).
pub fn translate_dynamic_status(raw: &str, _lang: Lang) -> String {
    let trimmed = raw.trim();

    // Direct mapping of legacy Indonesian backend strings
    match trimmed {
        "Wi-Fi siap" => "Wi-Fi ready".to_string(),
        "Menunggu iPhone" => "Waiting for iPhone".to_string(),
        "Perangkat offline" => "Device offline".to_string(),
        "Kabel terputus" => "Cable disconnected".to_string(),
        "Mencari perangkat..." => "Searching for devices...".to_string(),
        "Terhubung (USB)" => "Connected (USB)".to_string(),
        "Terhubung (Wi-Fi)" => "Connected (Wi-Fi)".to_string(),
        "Layar terkunci" => "Screen locked".to_string(),
        "Layar terbuka" => "Screen unlocked".to_string(),
        "Menunggu otorisasi Trust..." => "Waiting for Trust authorization...".to_string(),
        "Memulai streaming..." => "Starting stream...".to_string(),
        "Memperbarui koneksi..." => "Updating connection...".to_string(),
        "Koneksi terputus" => "Connection lost".to_string(),
        "Kabel tersambung" => "Cable connected".to_string(),
        "Mode Tidur / Layar Mati" => "Sleep Mode / Screen Off".to_string(),
        "Otomatisasi PIN aktif" => "PIN automation active".to_string(),
        "Audio WASAPI aktif" => "WASAPI Audio active".to_string(),
        "Rotasi Otomatis 270°" => "Auto-Rotate 270°".to_string(),
        "Rotasi Otomatis 0°" => "Auto-Rotate 0°".to_string(),
        "Siap" => "Ready".to_string(),
        "Terputus" => "Disconnected".to_string(),
        _ => {
            // Contextual fallbacks for composite strings
            if trimmed.starts_with("Terhubung") {
                trimmed.replacen("Terhubung", "Connected", 1)
            } else if trimmed.starts_with("Tersambung") {
                trimmed.replacen("Tersambung", "Connected", 1)
            } else if trimmed.starts_with("Menghubungkan") {
                trimmed.replacen("Menghubungkan", "Connecting", 1)
            } else if trimmed.starts_with("Menyambungkan") {
                trimmed.replacen("Menyambungkan", "Connecting", 1)
            } else if trimmed.starts_with("Mencari") {
                trimmed.replacen("Mencari", "Searching", 1)
            } else if trimmed.starts_with("Memindai") {
                trimmed.replacen("Memindai", "Scanning", 1)
            } else if trimmed.starts_with("Menunggu") {
                trimmed.replacen("Menunggu", "Waiting for", 1)
            } else if trimmed.starts_with("Kabel") {
                trimmed.replacen("Kabel", "Cable", 1)
            } else {
                trimmed.to_string()
            }
        }
    }
}

/// Retrieves the static (English) UI string for a given key; the language argument is ignored.
pub fn get_text<'a>(key: &'a str, _lang: Lang) -> &'a str {
    match key {
        // App header & tabs
        "app_title" => "iPhone Link",
        "tab_summary" => "Summary",
        "tab_settings" => "Settings",
        "tab_gestures" => "Gestures & Keys",

        // Quick action flyout buttons
        "btn_notifications" => "Notifications",
        "btn_control_center" => "Control Center",
        "btn_lock_wake" => "Lock / Wake",
        "btn_mute" => "Mute",
        "btn_vol_up" => "Volume +",
        "btn_vol_down" => "Volume -",

        // Productivity shortcuts
        "btn_copy_text" => "Copy Text (OCR)",
        "btn_grab_link" => "Grab Link",
        "btn_clear_cache" => "Clear Copy Cache",

        // Fallback
        _ => key,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_lang_is_english() {
        assert_eq!(Lang::default(), Lang::En);
        assert_eq!(Lang::from_code("en"), Lang::En);
        assert_eq!(Lang::from_code(""), Lang::En);
    }

    #[test]
    fn test_dynamic_status_translations() {
        assert_eq!(translate_dynamic_status("Wi-Fi siap", Lang::En), "Wi-Fi ready");
        assert_eq!(translate_dynamic_status("Kabel terputus", Lang::En), "Cable disconnected");
        assert_eq!(translate_dynamic_status("Terhubung (USB)", Lang::En), "Connected (USB)");
        assert_eq!(translate_dynamic_status("Layar terkunci", Lang::En), "Screen locked");

        // English-only: a legacy Indonesian setting still yields English
        assert_eq!(translate_dynamic_status("Wi-Fi siap", Lang::Id), "Wi-Fi ready");
        assert_eq!(translate_dynamic_status("Kabel terputus", Lang::Id), "Cable disconnected");

        // English input passes through unchanged
        assert_eq!(translate_dynamic_status("Wi-Fi ready", Lang::En), "Wi-Fi ready");
    }

    #[test]
    fn test_static_ui_strings() {
        assert_eq!(get_text("tab_summary", Lang::En), "Summary");
        assert_eq!(get_text("tab_summary", Lang::Id), "Summary");
        assert_eq!(get_text("btn_notifications", Lang::En), "Notifications");
        assert_eq!(get_text("btn_notifications", Lang::Id), "Notifications");
    }
}
