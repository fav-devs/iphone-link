//! Sends input to the iPhone through the shared HID code: key reports,
//! hardware buttons (Home, App Switcher, Lock, volume) and system gestures.

use std::sync::Arc;
use std::time::Duration;

use iphone_link_apple::{diag_log, hid, mirror};

use crate::keys::Step;
use crate::rotation::Rotation;

pub fn send_key_steps(steps: &[Step]) -> bool {
    let steps: Vec<hid::KeyStep> = steps
        .iter()
        .map(|s| hid::KeyStep {
            keys: s.keys.clone(),
            duration_ms: s.ms,
        })
        .collect();
    hid::dispatch_physical_key_steps(&steps)
}

/// Presses a hardware button or runs a system gesture by name: "home",
/// "recent" (App Switcher), "lock", "wake", "volume-up", "volume-down",
/// "mute", "notifications", "control_center", "back" (edge swipe) and
/// "right". Runs on its own thread because some
/// of these hold the button for a while.
pub fn press(name: &str, rotation: &Arc<Rotation>) {
    let name = match name.trim().to_ascii_lowercase().as_str() {
        // The shared UI's names for the volume keys.
        "volume_up" => "volume-up".to_string(),
        "volume_down" => "volume-down".to_string(),
        other => other.to_string(),
    };
    if matches!(name.as_str(), "home" | "recent" | "app-switcher") {
        rotation.notify_home();
    }
    let rot = rotation.current();
    std::thread::spawn(move || {
        hid::set_active_rotation_deg(rot);
        let res: Result<bool, String> = match name.as_str() {
            "home" => hid::dispatch_physical_button_name("home", "press"),
            "recent" | "app-switcher" => {
                // A double press of Home, as the Windows app does.
                let a = hid::dispatch_physical_button_name("home", "press");
                std::thread::sleep(Duration::from_millis(120));
                let b = hid::dispatch_physical_button_name("home", "press");
                a.and(b)
            }
            "lock" | "power" => {
                let r = hid::lock_iphone_screen_with_hold(true);
                Ok(r.ok)
            }
            "notifications" | "control_center" | "back" | "right" => hid::dispatch_physical_swipe_direction(&name),
            "volume-up" | "volume-down" | "mute" | "wake" => hid::dispatch_physical_button_name(&name, "press"),
            other => Err(format!("unknown button {other}")),
        };
        if matches!(name.as_str(), "home" | "recent" | "app-switcher" | "notifications" | "control_center") {
            mirror::request_live_pli();
        }
        match res {
            Ok(sent) => diag_log::record("button", &format!("{name} sent={sent}")),
            Err(e) => diag_log::record("button", &format!("{name} failed: {e}")),
        }
    });
}
