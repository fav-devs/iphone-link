//! AppKit key events in the form `keys.rs` takes (Slint's key text).
//!
//! The Swift view passes `NSEvent.charactersIgnoringModifiers` and a modifier
//! bit set. AppKit and Slint agree on the function-key characters (arrows,
//! F1-F12, Home, End, Page Up/Down are U+F700..), but not on Delete and
//! Return, which are fixed here. Pure Rust, tested on any host.

use crate::keys::Mods;

/// Modifier bits of `ipl_key` (same values in `IPhoneLinkCore.h`).
pub const MOD_COMMAND: u32 = 1;
pub const MOD_OPTION: u32 = 2;
pub const MOD_CONTROL: u32 = 4;
pub const MOD_SHIFT: u32 = 8;

/// `NSEvent.charactersIgnoringModifiers` to Slint's key text.
pub fn appkit_to_slint(chars: &str) -> String {
    chars
        .chars()
        .map(|c| match c {
            // The Delete key (backspace) is DEL in AppKit, BS in Slint.
            '\u{7f}' => '\u{8}',
            // Forward Delete (fn+Delete) is DEL in Slint.
            '\u{F728}' => '\u{7f}',
            // Return and the keypad's Enter.
            '\r' | '\u{3}' => '\n',
            c => c,
        })
        .collect()
}

pub fn mods(bits: u32) -> Mods {
    Mods {
        command: bits & MOD_COMMAND != 0,
        option: bits & MOD_OPTION != 0,
        control: bits & MOD_CONTROL != 0,
        shift: bits & MOD_SHIFT != 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{map_key, KeyAction};

    fn usages(a: KeyAction) -> Vec<Vec<u8>> {
        match a {
            KeyAction::Send(s) => s.iter().map(|s| s.keys.clone()).collect(),
            other => panic!("not Send: {other:?}"),
        }
    }

    #[test]
    fn delete_return_and_forward_delete() {
        assert_eq!(appkit_to_slint("\u{7f}"), "\u{8}");
        assert_eq!(appkit_to_slint("\u{F728}"), "\u{7f}");
        assert_eq!(appkit_to_slint("\r"), "\n");
        assert_eq!(appkit_to_slint("\u{3}"), "\n");
        assert_eq!(appkit_to_slint("a"), "a");
        // Backspace and Return reach the iPhone as their HID keys.
        let bs = usages(map_key(&appkit_to_slint("\u{7f}"), mods(0)));
        assert!(bs.iter().any(|k| k.contains(&0x2A)), "{bs:?}");
        let ret = usages(map_key(&appkit_to_slint("\r"), mods(0)));
        assert!(ret.iter().any(|k| k.contains(&0x28)), "{ret:?}");
    }

    #[test]
    fn arrows_pass_through() {
        let up = usages(map_key(&appkit_to_slint("\u{F700}"), mods(0)));
        assert!(up.iter().any(|k| k.contains(&0x52)), "{up:?}");
    }

    #[test]
    fn modifier_bits() {
        let m = mods(MOD_COMMAND | MOD_SHIFT);
        assert!(m.command && m.shift && !m.option && !m.control);
        assert_eq!(map_key("q", mods(MOD_COMMAND)), KeyAction::MacQuit);
        assert_eq!(map_key("w", mods(MOD_COMMAND)), KeyAction::MacCloseWindow);
    }
}
