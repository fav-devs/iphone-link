//! Zero-PII In-Memory Diagnostic Ring Buffer & Sanitizer (Stage 293).
//!
//! Stores up to 400 recent timestamped diagnostic milestones in memory and provides
//! strict sanitization of UDIDs, private LAN IPs, MAC addresses, Windows usernames,
//! and PIN/DPAPI secrets before exporting or copying logs.

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const MAX_RING_ENTRIES: usize = 400;
/// iphone-link: once the ring is full, a category holding more than this share of it loses its
/// own oldest line instead of the globally oldest one, so a chatty category (window-resize
/// `video_geom`, per-packet traces) cannot push rare connection milestones out of a report.
const NOISY_CATEGORY_SHARE: usize = MAX_RING_ENTRIES / 4;

static BOOT_INSTANT: OnceLock<Instant> = OnceLock::new();
/// iphone-link: when on, every recorded line is also printed to stderr (off by default; the
/// macOS front end turns it on so a run from Terminal shows each connection step).
static ECHO_TO_STDERR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Also prints every recorded (sanitized) line to stderr.
pub fn set_echo_to_stderr(enabled: bool) {
    ECHO_TO_STDERR.store(enabled, std::sync::atomic::Ordering::Relaxed);
}
static RING_BUFFER: OnceLock<Mutex<VecDeque<(String, String)>>> = OnceLock::new();

/// A log file that every recorded (sanitized) line is also appended to.
struct FileSink {
    path: std::path::PathBuf,
    file: std::fs::File,
    written: u64,
}

/// When the log file passes this size it becomes `<name>.old` (replacing the
/// previous one) and a new file starts, so the two never pass twice this.
const FILE_SINK_MAX_BYTES: u64 = 2 * 1024 * 1024;

static FILE_SINK: OnceLock<Mutex<Option<FileSink>>> = OnceLock::new();

fn file_sink() -> &'static Mutex<Option<FileSink>> {
    FILE_SINK.get_or_init(|| Mutex::new(None))
}

/// Also appends every recorded (sanitized) line to `path`, after a line that
/// marks the start. The lines already in memory are written first, so the file
/// has the start-up too.
pub fn set_file_sink(path: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    let mut written = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut head = String::from("---- start ----\n");
    for line in snapshot() {
        head.push_str(&line);
        head.push('\n');
    }
    file.write_all(head.as_bytes())?;
    written += head.len() as u64;
    if let Ok(mut g) = file_sink().lock() {
        *g = Some(FileSink { path: path.to_path_buf(), file, written });
    }
    Ok(())
}

fn write_to_file_sink(line: &str) {
    use std::io::Write;
    let Ok(mut g) = file_sink().lock() else {
        return;
    };
    let Some(sink) = g.as_mut() else {
        return;
    };
    if sink.written > FILE_SINK_MAX_BYTES {
        let old = sink.path.with_extension("old");
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::rename(&sink.path, &old);
        match std::fs::OpenOptions::new().create(true).append(true).open(&sink.path) {
            Ok(f) => {
                sink.file = f;
                sink.written = 0;
            }
            Err(_) => {
                *g = None;
                return;
            }
        }
    }
    if sink.file.write_all(line.as_bytes()).and_then(|_| sink.file.write_all(b"\n")).is_ok() {
        sink.written += line.len() as u64 + 1;
    }
}

fn boot_instant() -> Instant {
    *BOOT_INSTANT.get_or_init(Instant::now)
}

fn ring_buffer() -> &'static Mutex<VecDeque<(String, String)>> {
    RING_BUFFER.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_RING_ENTRIES)))
}

fn short_fnv1a_tag(s: &str) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for b in s.as_bytes() {
        hash ^= u32::from(*b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("UDID#{:04x}", hash & 0xFFFF)
}

fn is_hex_or_udid_char(b: u8) -> bool {
    b.is_ascii_hexdigit() || b == b'-'
}

fn is_raw_udid_token(token: &str) -> bool {
    let hex_only_len = token.bytes().filter(|b| b.is_ascii_hexdigit()).count();
    let looks_modern_udid = token.len() == 25
        && token.as_bytes().get(8) == Some(&b'-')
        && token[..8].bytes().all(|b| b.is_ascii_hexdigit())
        && token[9..].bytes().all(|b| b.is_ascii_hexdigit());
    let looks_legacy_udid = hex_only_len == 40 && !token.contains('-');
    let looks_dash_udid = token.len() >= 20
        && token.contains('-')
        && token.to_ascii_lowercase().starts_with("00008")
        && hex_only_len >= 18;
    looks_modern_udid || looks_legacy_udid || looks_dash_udid
}

fn replace_udid_tokens(input: &str, replacement: Option<&str>) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        // Match modern 24-hex + '-' UDID (`00008xxx-00xxxxxxxxxxxxxxxx`, len 25) or 40-hex legacy UDID
        if bytes[i].is_ascii_hexdigit() {
            let mut j = i;
            while j < bytes.len() && is_hex_or_udid_char(bytes[j]) {
                j += 1;
            }
            let token = &input[i..j];
            if is_raw_udid_token(token) {
                match replacement {
                    Some(rep) => out.push_str(rep),
                    None => out.push_str(&short_fnv1a_tag(token)),
                }
                i = j;
                continue;
            }
        }
        // Safe char boundary copy
        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn redact_udids(input: &str) -> String {
    replace_udid_tokens(input, None)
}

/// Replaces any raw Apple UDID (25-char modern or 40-char legacy) in UI-facing error messages
/// with `"iPhone"`, keeping LAN IPs, model names, and punctuation intact.
pub fn sanitize_ui_no_raw_udid(input: &str) -> String {
    let replaced = replace_udid_tokens(input, Some("iPhone"));
    replaced
        .replace("iPhone USB iPhone", "iPhone USB")
        .replace("iPhone iPhone", "iPhone")
}

fn is_rfc1918_v4(octets: [u8; 4]) -> bool {
    octets[0] == 10
        || (octets[0] == 172 && (16..=31).contains(&octets[1]))
        || (octets[0] == 192 && octets[1] == 168)
}

fn redact_private_ipv4_and_mac(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        // Check MAC address: XX:XX:XX:XX:XX:XX or XX-XX-XX-XX-XX-XX (17 chars)
        if i + 17 <= bytes.len() {
            let slice = &bytes[i..i + 17];
            let sep = slice[2];
            if (sep == b':' || sep == b'-')
                && [2, 5, 8, 11, 14].iter().all(|&p| slice[p] == sep)
                && [0, 1, 3, 4, 6, 7, 9, 10, 12, 13, 15, 16]
                    .iter()
                    .all(|&p| slice[p].is_ascii_hexdigit())
            {
                let prev_ok = i == 0 || !bytes[i - 1].is_ascii_hexdigit();
                let next_ok = i + 17 == bytes.len() || !bytes[i + 17].is_ascii_hexdigit();
                if prev_ok && next_ok {
                    out.push_str("<MAC>");
                    i += 17;
                    continue;
                }
            }
        }

        // Check IPv4 candidate
        if bytes[i].is_ascii_digit() {
            let prev_ok = i == 0 || !(bytes[i - 1].is_ascii_digit() || bytes[i - 1] == b'.');
            if prev_ok {
                let mut j = i;
                while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b'.') {
                    j += 1;
                }
                let cand = &input[i..j];
                if let Ok(ip) = cand.parse::<std::net::Ipv4Addr>() {
                    if is_rfc1918_v4(ip.octets()) {
                        out.push_str("<LAN-IP>");
                        i = j;
                        continue;
                    }
                }
            }
        }

        // Check IPv6 link-local `fe80:...`
        if i + 5 <= bytes.len() && input[i..i + 5].eq_ignore_ascii_case("fe80:") {
            let mut j = i + 5;
            while j < bytes.len()
                && (bytes[j].is_ascii_hexdigit() || bytes[j] == b':' || bytes[j] == b'%')
            {
                j += 1;
            }
            out.push_str("<LINK-LOCAL-IP>");
            i = j;
            continue;
        }

        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn redact_user_paths(input: &str) -> String {
    let mut current = input.to_string();
    for prefix in [r"C:\Users\", "C:/Users/", r"c:\users\", "c:/users/"] {
        while let Some(pos) = current.find(prefix) {
            let after_pos = pos + prefix.len();
            let rest = &current[after_pos..];
            let end_rel = rest
                .find(['\\', '/', '"', '\'', ' ', '\t', '\r', '\n'])
                .unwrap_or(rest.len());
            let mut next = String::with_capacity(current.len());
            next.push_str(&current[..pos]);
            next.push_str("<USERPROFILE>");
            next.push_str(&rest[end_rel..]);
            current = next;
        }
    }
    current
}

fn redact_secrets(input: &str) -> String {
    let mut s = input.to_string();
    // Redact dpapi:<base64>
    while let Some(pos) = s.to_ascii_lowercase().find("dpapi:") {
        let rest = &s[pos + 6..];
        let end_rel = rest
            .find(['"', '\'', ' ', '\t', '\r', '\n', ',', '}'])
            .unwrap_or(rest.len());
        let mut next = String::with_capacity(s.len());
        next.push_str(&s[..pos]);
        next.push_str("<PIN-REDACTED>");
        next.push_str(&rest[end_rel..]);
        s = next;
    }
    // Redact JSON/log unlockPin variants (`"unlockPin":"..."`, `unlockPin":"..."`, `unlockPin=...`)
    for key in [
        r#""unlockPin":""#,
        r#""unlockPin": ""#,
        r#"unlockPin":""#,
        r#"unlockPin": ""#,
        r#""unlock_pin":""#,
        r#"unlock_pin":""#,
    ] {
        let mut search_from = 0;
        while let Some(rel_pos) = s[search_from..].find(key) {
            let val_start = search_from + rel_pos + key.len();
            if let Some(end_q) = s[val_start..].find('"') {
                let val_slice = &s[val_start..val_start + end_q];
                if val_slice == "<PIN-REDACTED>" {
                    search_from = val_start + end_q + 1;
                    continue;
                }
                let mut next = String::with_capacity(s.len());
                next.push_str(&s[..val_start]);
                next.push_str("<PIN-REDACTED>");
                next.push_str(&s[val_start + end_q..]);
                s = next;
                search_from = val_start + "<PIN-REDACTED>".len();
            } else {
                break;
            }
        }
    }
    for eq_key in ["unlockPin=", "unlock_pin="] {
        let mut search_from = 0;
        while let Some(rel_pos) = s[search_from..].find(eq_key) {
            let val_start = search_from + rel_pos + eq_key.len();
            let rest = &s[val_start..];
            let end_rel = rest
                .find(['"', '\'', ' ', '\t', '\r', '\n', ',', '}'])
                .unwrap_or(rest.len());
            if &rest[..end_rel] == "<PIN-REDACTED>" {
                search_from = val_start + end_rel;
                continue;
            }
            let mut next = String::with_capacity(s.len());
            next.push_str(&s[..val_start]);
            next.push_str("<PIN-REDACTED>");
            next.push_str(&rest[end_rel..]);
            s = next;
            search_from = val_start + "<PIN-REDACTED>".len();
        }
    }
    s
}

/// Sanitizes an arbitrary diagnostic string so zero private UDIDs, private LAN IPs,
/// MAC addresses, Windows usernames, or PIN/DPAPI secrets remain.
pub fn sanitize_pii_for_diagnostic_log(input: &str) -> String {
    let s1 = redact_secrets(input);
    let s2 = redact_user_paths(&s1);
    let s3 = redact_udids(&s2);
    let s4 = redact_private_ipv4_and_mac(&s3);
    s4.replace('\u{2014}', "-").replace('\u{2013}', "-")
}

/// Records a sanitized milestone entry into the 400-entry diagnostic ring buffer.
pub fn record(category: &str, msg: &str) {
    let elapsed_ms = boot_instant().elapsed().as_millis();
    let cat = category.trim();
    let clean = sanitize_pii_for_diagnostic_log(msg.trim());
    let line = format!("[+{elapsed_ms}ms] [{cat}] {clean}");
    if ECHO_TO_STDERR.load(std::sync::atomic::Ordering::Relaxed) {
        eprintln!("iphone-link {line}");
    }
    write_to_file_sink(&line);
    if let Ok(mut g) = ring_buffer().lock() {
        if g.len() >= MAX_RING_ENTRIES {
            evict_one(&mut g);
        }
        g.push_back((cat.to_string(), line));
    }
}

fn evict_one(g: &mut VecDeque<(String, String)>) {
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (c, _) in g.iter() {
        *counts.entry(c.as_str()).or_default() += 1;
    }
    let noisiest = counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .filter(|(_, n)| *n > NOISY_CATEGORY_SHARE)
        .map(|(c, _)| c.to_string());
    match noisiest.and_then(|c| g.iter().position(|(x, _)| *x == c)) {
        Some(idx) => {
            g.remove(idx);
        }
        None => {
            g.pop_front();
        }
    }
}

/// Returns a chronological snapshot of the sanitized diagnostic log entries.
pub fn snapshot() -> Vec<String> {
    ring_buffer()
        .lock()
        .map(|g| g.iter().map(|(_, l)| l.clone()).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod file_sink_tests {
    use super::*;

    #[test]
    fn file_sink_gets_each_line_sanitized() {
        let dir = std::env::temp_dir().join(format!("ipl-diag-{}", std::process::id()));
        let path = dir.join("test.log");
        let _ = std::fs::remove_dir_all(&dir);
        set_file_sink(&path).unwrap();
        record("filesink", "hello from the sink test");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("---- start ----"));
        assert!(text.contains("[filesink] hello from the sink test"));
        if let Ok(mut g) = file_sink().lock() {
            *g = None;
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Clears the ring buffer for isolated unit tests.
pub fn clear_for_test() {
    if let Ok(mut g) = ring_buffer().lock() {
        g.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tahap296_ui_error_sanitizer_strips_raw_udid_everywhere() {
        let modern_udid = "00008101-0011223344556677";
        let legacy_udid = "0123456789abcdef0123456789abcdef01234567";

        let s_id = format!("iPhone USB {modern_udid} not found in usbmuxd.");
        let c_id = sanitize_ui_no_raw_udid(&s_id);
        assert!(!c_id.contains(modern_udid), "raw modern UDID leaked: {c_id}");
        assert_eq!(c_id, "iPhone USB not found in usbmuxd.");

        let s_pf = format!("Lockdown PairingFile for {modern_udid} not found.");
        let c_pf = sanitize_ui_no_raw_udid(&s_pf);
        assert!(!c_pf.contains(modern_udid), "raw modern UDID leaked: {c_pf}");
        assert_eq!(c_pf, "Lockdown PairingFile for iPhone not found.");

        let s_leg = format!("USB device {legacy_udid} on 198.51.100.55 (iPhone 12) not found");
        let c_leg = sanitize_ui_no_raw_udid(&s_leg);
        assert!(!c_leg.contains(legacy_udid), "raw legacy UDID leaked: {c_leg}");
        assert!(c_leg.contains("198.51.100.55"), "must preserve LAN IP: {c_leg}");
        assert!(c_leg.contains("iPhone 12"), "must preserve model name: {c_leg}");
    }

    #[test]
    fn noisy_category_cannot_evict_rare_milestones() {
        clear_for_test();
        record("wifi_preflight", "has_record=true");
        for i in 0..(MAX_RING_ENTRIES * 3) {
            record("video_geom", &format!("stage={i}"));
        }
        let snap = snapshot();
        assert_eq!(snap.len(), MAX_RING_ENTRIES);
        assert!(snap.iter().any(|l| l.contains("[wifi_preflight] has_record=true")));
        clear_for_test();
    }
}
