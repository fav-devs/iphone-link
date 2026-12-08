//! Text recognition for the agent API (the MCP `ocr` and `find_text`
//! tools): the SwiftUI app reads the text with Apple's Vision framework and
//! hands it back as JSON through a C callback set with
//! `ipl_set_ocr_provider`.

use std::ffi::{c_char, c_void, CStr};
use std::sync::OnceLock;

use serde_json::Value;

use crate::ocr_engine::OcrLineBox;

/// `rgba` is `width * height * 4` bytes. Returns a `malloc`ed, NUL-terminated
/// JSON array of `{"text", "x1", "y1", "x2", "y2"}` in pixels from the top
/// left (or null), which Rust frees with `free`.
pub type OcrCallback = extern "C" fn(rgba: *const u8, width: usize, height: usize) -> *mut c_char;

static CALLBACK: OnceLock<OcrCallback> = OnceLock::new();

pub fn set_callback(cb: OcrCallback) {
    let _ = CALLBACK.set(cb);
}

extern "C" {
    fn free(p: *mut c_void);
}

/// The [`crate::ocr_engine::OcrProvider`] the engine installs.
pub fn recognize(rgba: &[u8], width: usize, height: usize) -> Vec<OcrLineBox> {
    let Some(cb) = CALLBACK.get() else { return Vec::new() };
    if width == 0 || height == 0 || rgba.len() < width * height * 4 {
        return Vec::new();
    }
    let raw = cb(rgba.as_ptr(), width, height);
    if raw.is_null() {
        return Vec::new();
    }
    // SAFETY: the callback returns a NUL-terminated string from malloc.
    let text = unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned();
    // SAFETY: allocated with malloc by the callback, freed once here.
    unsafe { free(raw.cast()) };
    parse_lines(&text)
}

/// Reads the callback's JSON; skips entries without text.
pub fn parse_lines(json: &str) -> Vec<OcrLineBox> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let num = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    items
        .iter()
        .filter_map(|v| {
            let text = v.get("text")?.as_str()?.trim();
            if text.is_empty() {
                return None;
            }
            let (x1, x2) = (num(v, "x1"), num(v, "x2"));
            let (y1, y2) = (num(v, "y1"), num(v, "y2"));
            Some(OcrLineBox {
                text: text.to_string(),
                min_x: x1.min(x2),
                max_x: x1.max(x2),
                min_y: y1.min(y2),
                max_y: y1.max(y2),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lines_and_orders_corners() {
        let lines = parse_lines(r#"[{"text":" Hello ","x1":30,"y1":5,"x2":10,"y2":15},{"text":"","x1":0}]"#);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "Hello");
        assert_eq!((lines[0].min_x, lines[0].max_x), (10.0, 30.0));
        assert_eq!((lines[0].min_y, lines[0].max_y), (5.0, 15.0));
    }

    #[test]
    fn bad_json_is_empty() {
        assert!(parse_lines("nope").is_empty());
        assert!(parse_lines("{}").is_empty());
    }
}
