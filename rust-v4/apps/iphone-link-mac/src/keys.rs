//! Mac keyboard to iPhone hardware keyboard.
//!
//! The Mac's modifiers go straight through: Command is the iPhone's Command,
//! Option is Option, Control is Control, Shift is Shift. Cmd+Q and Cmd+W stay
//! with the Mac app. Pure Rust (key events in Slint's form), so it is tested
//! on any host.

/// HID keyboard modifier usages.
pub const MOD_LEFT_CTRL: u8 = 0xE0;
pub const MOD_LEFT_SHIFT: u8 = 0xE1;
pub const MOD_LEFT_ALT: u8 = 0xE2;
pub const MOD_LEFT_GUI: u8 = 0xE3;

/// One keyboard report to hold for `ms` milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub keys: Vec<u8>,
    pub ms: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    /// ⌘ (Slint reports it as `control` on macOS).
    pub command: bool,
    /// ⌥
    pub option: bool,
    /// ⌃ (Slint reports it as `meta` on macOS).
    pub control: bool,
    pub shift: bool,
}

/// What to do with a key press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    /// Send these reports to the iPhone.
    Send(Vec<Step>),
    /// Leave the key to the Mac app (Cmd+Q, Cmd+W, ...).
    MacQuit,
    MacCloseWindow,
    /// A key the iPhone has no use for (a lone modifier); swallow it.
    Ignore,
    /// Not handled here (let the UI have it).
    Pass,
}

/// HID usage for Slint's named keys (`Key.*` private-use characters).
pub fn named_key_usage(ch: char) -> Option<u8> {
    Some(match ch {
        '\u{8}' => 0x2A,        // Backspace
        '\t' | '\u{19}' => 0x2B, // Tab, Backtab
        '\n' | '\r' => 0x28,    // Return
        '\u{1b}' => 0x29,       // Escape
        '\u{7f}' => 0x4C,       // Delete forward
        ' ' => 0x2C,
        '\u{F700}' => 0x52, // Up
        '\u{F701}' => 0x51, // Down
        '\u{F702}' => 0x50, // Left
        '\u{F703}' => 0x4F, // Right
        '\u{F727}' => 0x49, // Insert
        '\u{F729}' => 0x4A, // Home
        '\u{F72B}' => 0x4D, // End
        '\u{F72C}' => 0x4B, // Page Up
        '\u{F72D}' => 0x4E, // Page Down
        c @ '\u{F704}'..='\u{F70F}' => 0x3A + (c as u32 - 0xF704) as u8, // F1..F12
        _ => return None,
    })
}

/// Slint's lone-modifier key characters.
fn is_modifier_char(ch: char) -> bool {
    matches!(ch, '\u{10}'..='\u{18}')
}

/// US-layout HID usage for a printable ASCII character, and whether Shift is
/// needed to type it.
pub fn ascii_usage(ch: char) -> Option<(u8, bool)> {
    if ch.is_ascii_lowercase() {
        return Some((0x04 + (ch as u8 - b'a'), false));
    }
    if ch.is_ascii_uppercase() {
        return Some((0x04 + (ch as u8 - b'A'), true));
    }
    if ch.is_ascii_digit() {
        return Some((if ch == '0' { 0x27 } else { 0x1E + (ch as u8 - b'1') }, false));
    }
    const PLAIN: &str = "-=[]\\;',./`";
    const PLAIN_CODES: [u8; 11] = [0x2D, 0x2E, 0x2F, 0x30, 0x31, 0x33, 0x34, 0x36, 0x37, 0x38, 0x35];
    const SHIFTED: &str = "_+{}|:\"<>?~";
    const SHIFTED_DIGITS: &str = "!@#$%^&*()";
    if let Some(i) = PLAIN.find(ch) {
        return Some((PLAIN_CODES[i], false));
    }
    if let Some(i) = SHIFTED.find(ch) {
        return Some((PLAIN_CODES[i], true));
    }
    if let Some(i) = SHIFTED_DIGITS.find(ch) {
        return Some((if i == 9 { 0x27 } else { 0x1E + i as u8 }, true));
    }
    if ch == ' ' {
        return Some((0x2C, false));
    }
    None
}

fn modifier_usages(m: Mods, extra_shift: bool) -> Vec<u8> {
    let mut v = Vec::with_capacity(4);
    if m.control {
        v.push(MOD_LEFT_CTRL);
    }
    if m.option {
        v.push(MOD_LEFT_ALT);
    }
    if m.command {
        v.push(MOD_LEFT_GUI);
    }
    if m.shift || extra_shift {
        v.push(MOD_LEFT_SHIFT);
    }
    v
}

/// Modifiers down, key down, key up, modifiers up: iOS needs the modifiers
/// latched before the key for its own shortcuts.
pub fn chord(mods: &[u8], key: u8) -> Vec<Step> {
    if mods.is_empty() {
        return vec![
            Step { keys: vec![key], ms: 20 },
            Step { keys: vec![], ms: 15 },
        ];
    }
    let with_key: Vec<u8> = mods.iter().copied().chain(std::iter::once(key)).collect();
    vec![
        Step { keys: mods.to_vec(), ms: 20 },
        Step { keys: with_key, ms: 40 },
        Step { keys: mods.to_vec(), ms: 15 },
        Step { keys: vec![], ms: 10 },
    ]
}

/// Maps one Slint key press (its `text` and modifiers) to iPhone input.
pub fn map_key(text: &str, m: Mods) -> KeyAction {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return KeyAction::Pass;
    };
    let single = chars.next().is_none();

    if single && is_modifier_char(first) {
        return KeyAction::Ignore;
    }
    if m.command && single && !m.option && !m.control {
        match first.to_ascii_lowercase() {
            'q' => return KeyAction::MacQuit,
            'w' => return KeyAction::MacCloseWindow,
            _ => {}
        }
    }

    if single {
        if let Some(usage) = named_key_usage(first) {
            if first == ' ' && !(m.command || m.option || m.control) {
                return KeyAction::Send(chord(&[], usage));
            }
            return KeyAction::Send(chord(&modifier_usages(m, false), usage));
        }
        // Control+letter may arrive as an ASCII control character.
        let base = if m.control && (first as u32) >= 1 && (first as u32) <= 26 {
            char::from_u32(first as u32 + 0x60).unwrap_or(first)
        } else {
            first
        };
        if m.command || m.option || m.control {
            if let Some((usage, needs_shift)) = ascii_usage(base) {
                return KeyAction::Send(chord(&modifier_usages(m, needs_shift), usage));
            }
            // Option+key on the Mac layout gives a composed character (e.g.
            // ⌥e); send it as text instead.
            if m.option && !m.command && !m.control {
                return text_steps(text);
            }
            return KeyAction::Pass;
        }
    }
    text_steps(text)
}

/// Plain text typed as key presses (ASCII only; other characters are
/// skipped, as on Windows).
pub fn text_steps(text: &str) -> KeyAction {
    let mut steps = Vec::new();
    for ch in text.chars() {
        let ch = if ch == '\r' { '\n' } else { ch };
        let usage = named_key_usage(ch)
            .map(|u| (u, false))
            .or_else(|| ascii_usage(ch));
        if let Some((u, shift)) = usage {
            let mods = if shift { vec![MOD_LEFT_SHIFT] } else { vec![] };
            steps.extend(chord(&mods, u));
        }
    }
    if steps.is_empty() {
        KeyAction::Pass
    } else {
        KeyAction::Send(steps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys_of(a: &KeyAction) -> Vec<Vec<u8>> {
        match a {
            KeyAction::Send(s) => s.iter().map(|s| s.keys.clone()).collect(),
            _ => panic!("not Send: {a:?}"),
        }
    }

    #[test]
    fn plain_text_and_shift() {
        assert_eq!(keys_of(&map_key("a", Mods::default())), vec![vec![0x04], vec![]]);
        assert_eq!(
            keys_of(&map_key("A", Mods { shift: true, ..Default::default() })),
            vec![vec![MOD_LEFT_SHIFT], vec![MOD_LEFT_SHIFT, 0x04], vec![MOD_LEFT_SHIFT], vec![]]
        );
        assert_eq!(keys_of(&map_key("!", Mods::default()))[1], vec![MOD_LEFT_SHIFT, 0x1E]);
    }

    #[test]
    fn command_goes_through_as_command() {
        let a = map_key("c", Mods { command: true, ..Default::default() });
        assert_eq!(keys_of(&a)[1], vec![MOD_LEFT_GUI, 0x06]);
        let a = map_key("z", Mods { command: true, shift: true, ..Default::default() });
        assert_eq!(keys_of(&a)[1], vec![MOD_LEFT_GUI, MOD_LEFT_SHIFT, 0x1D]);
        // Cmd+Space (Spotlight on the iPhone).
        let a = map_key(" ", Mods { command: true, ..Default::default() });
        assert_eq!(keys_of(&a)[1], vec![MOD_LEFT_GUI, 0x2C]);
    }

    #[test]
    fn mac_keeps_quit_and_close() {
        assert_eq!(map_key("q", Mods { command: true, ..Default::default() }), KeyAction::MacQuit);
        assert_eq!(
            map_key("w", Mods { command: true, ..Default::default() }),
            KeyAction::MacCloseWindow
        );
        // Cmd+Option+W is not Close Window.
        assert!(matches!(
            map_key("w", Mods { command: true, option: true, ..Default::default() }),
            KeyAction::Send(_)
        ));
    }

    #[test]
    fn control_and_option() {
        let a = map_key("\u{3}", Mods { control: true, ..Default::default() });
        assert_eq!(keys_of(&a)[1], vec![MOD_LEFT_CTRL, 0x06]);
        let a = map_key("\u{F702}", Mods { option: true, ..Default::default() });
        assert_eq!(keys_of(&a)[1], vec![MOD_LEFT_ALT, 0x50]);
        let a = map_key("\u{F700}", Mods { shift: true, ..Default::default() });
        assert_eq!(keys_of(&a)[1], vec![MOD_LEFT_SHIFT, 0x52]);
    }

    #[test]
    fn named_keys_and_modifiers() {
        assert_eq!(keys_of(&map_key("\u{8}", Mods::default())), vec![vec![0x2A], vec![]]);
        assert_eq!(keys_of(&map_key("\n", Mods::default())), vec![vec![0x28], vec![]]);
        assert_eq!(keys_of(&map_key("\u{F704}", Mods::default())), vec![vec![0x3A], vec![]]);
        assert_eq!(keys_of(&map_key("\u{F70F}", Mods::default())), vec![vec![0x45], vec![]]);
        assert_eq!(map_key("\u{10}", Mods::default()), KeyAction::Ignore);
        assert_eq!(map_key("", Mods::default()), KeyAction::Pass);
    }

    #[test]
    fn digits() {
        assert_eq!(ascii_usage('1'), Some((0x1E, false)));
        assert_eq!(ascii_usage('0'), Some((0x27, false)));
        assert_eq!(ascii_usage(')'), Some((0x27, true)));
        assert_eq!(ascii_usage('é'), None);
    }
}
