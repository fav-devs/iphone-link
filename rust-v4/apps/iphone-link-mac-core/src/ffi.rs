//! The C interface the SwiftUI app calls (declared in
//! `include/IPhoneLinkCore.h`). Every function catches panics, so a Rust bug
//! never unwinds into Swift.

use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};

use serde_json::{json, Value};

use crate::engine::{engine, Engine, EventCallback, FrameCallback};

fn guard<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

/// # Safety
/// `s` is null or a NUL-terminated string valid for the call.
unsafe fn read_str<'a>(s: *const c_char) -> &'a str {
    if s.is_null() {
        return "";
    }
    // SAFETY: the caller passes a valid C string.
    unsafe { CStr::from_ptr(s) }.to_str().unwrap_or("")
}

fn into_c(v: Value) -> *mut c_char {
    CString::new(v.to_string()).map(CString::into_raw).unwrap_or(std::ptr::null_mut())
}

/// Starts the engine (once). `ctx` is passed back to both callbacks, which
/// run on the engine's threads.
#[no_mangle]
pub extern "C" fn ipl_start(ctx: *mut c_void, on_event: EventCallback, on_frame: FrameCallback) {
    guard((), || Engine::start(ctx, on_event, on_frame));
}

/// Runs a JSON command (`{"cmd": "start"}`, ...). Returns a JSON reply that
/// the caller frees with `ipl_string_free`.
///
/// # Safety
/// `json` is a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn ipl_command(json_text: *const c_char) -> *mut c_char {
    // SAFETY: forwarded from the caller.
    let text = unsafe { read_str(json_text) };
    let reply = guard(json!({"ok": false, "error": "the engine panicked"}), || {
        let Some(e) = engine() else {
            return json!({"ok": false, "error": "the engine is not started"});
        };
        match serde_json::from_str::<Value>(text) {
            Ok(req) => e.command(&req),
            Err(err) => json!({"ok": false, "error": format!("bad command: {err}")}),
        }
    });
    into_c(reply)
}

/// Frees a string returned by `ipl_command`.
///
/// # Safety
/// `s` came from `ipl_command` and is freed once.
#[no_mangle]
pub unsafe extern "C" fn ipl_string_free(s: *mut c_char) {
    if !s.is_null() {
        // SAFETY: made by CString::into_raw in `into_c`.
        drop(unsafe { CString::from_raw(s) });
    }
}

/// Mouse on the video view: `kind` 0 down, 1 drag, 2 up; point and view
/// size in points, origin top-left.
#[no_mangle]
pub extern "C" fn ipl_pointer(kind: i32, x: f32, y: f32, w: f32, h: f32) {
    guard((), || {
        if let Some(e) = engine() {
            e.pointer(kind, x, y, w, h);
        }
    });
}

/// Scroll wheel or trackpad on the video view (AppKit scrolling deltas).
#[no_mangle]
pub extern "C" fn ipl_scroll(x: f32, y: f32, dx: f32, dy: f32, w: f32, h: f32) {
    guard((), || {
        if let Some(e) = engine() {
            e.scroll(x, y, dx, dy, w, h);
        }
    });
}

/// A key on the video view: `NSEvent.charactersIgnoringModifiers` and the
/// `IPL_MOD_*` bits. Returns 1 used, 0 not used, 2 Quit, 3 Close Window.
///
/// # Safety
/// `chars` is a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn ipl_key(chars: *const c_char, mods: u32) -> i32 {
    // SAFETY: forwarded from the caller.
    let chars = unsafe { read_str(chars) };
    guard(0, || engine().map(|e| e.key(chars, mods)).unwrap_or(0))
}

/// Like `ipl_pointer`, with the point on the picture as shown: 0..1 from its
/// top-left, after the app's own zoom, crop and tilt. A press outside 0..1
/// is ignored; drags are clamped.
#[no_mangle]
pub extern "C" fn ipl_pointer_norm(kind: i32, nx: f32, ny: f32) {
    guard((), || {
        if let Some(e) = engine() {
            e.pointer_norm(kind, nx, ny);
        }
    });
}

/// Like `ipl_scroll`, with the point on the picture as shown (0..1) and the
/// picture's size on screen in points.
#[no_mangle]
pub extern "C" fn ipl_scroll_norm(nx: f32, ny: f32, dx: f32, dy: f32, shown_w: f32, shown_h: f32) {
    guard((), || {
        if let Some(e) = engine() {
            e.scroll_norm(nx, ny, dx, dy, shown_w, shown_h);
        }
    });
}

/// The iPhone's latest attitude from the Link Motion app, in radians.
/// Returns false (and leaves the outputs alone) with no recent sample.
///
/// # Safety
/// `roll` and `pitch` are valid for writes.
#[no_mangle]
pub unsafe extern "C" fn ipl_motion_attitude(roll: *mut f32, pitch: *mut f32) -> bool {
    let sample = guard(None, || {
        iphone_link_apple::motion::latest(std::time::Duration::from_millis(500)).and_then(|s| s.attitude)
    });
    match sample {
        Some(a) if !roll.is_null() && !pitch.is_null() => {
            // SAFETY: the caller passes writable pointers.
            unsafe {
                *roll = a[0] as f32;
                *pitch = a[1] as f32;
            }
            true
        }
        _ => false,
    }
}

/// Sets the text recognizer the agent API's `ocr` and `find_text` tools use
/// (see `crate::ocr::OcrCallback`). Set it once, before or after `ipl_start`.
#[no_mangle]
pub extern "C" fn ipl_set_ocr_provider(cb: crate::ocr::OcrCallback) {
    guard((), || crate::ocr::set_callback(cb));
}
