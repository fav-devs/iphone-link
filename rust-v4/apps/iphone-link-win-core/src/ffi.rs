//! The C functions the WinUI app calls (see `include/IPhoneLinkWinCore.h`).
//! None of them lets a Rust panic cross into C#.

use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};

use serde_json::{json, Value};

use crate::engine::{engine, Engine, EventCallback};

fn guard<R>(fallback: R, f: impl FnOnce() -> R) -> R {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

fn into_c(v: Value) -> *mut c_char {
    CString::new(v.to_string()).map(CString::into_raw).unwrap_or(std::ptr::null_mut())
}

/// Starts the engine; events arrive on `cb` from the engine's threads.
#[no_mangle]
pub extern "C" fn ipl_start(ctx: *mut c_void, cb: EventCallback) {
    guard((), || Engine::start(ctx, cb));
}

/// Runs one JSON command; free the answer with `ipl_string_free`.
///
/// # Safety
/// `json` is a NUL-terminated UTF-8 string or null.
#[no_mangle]
pub unsafe extern "C" fn ipl_command(json: *const c_char) -> *mut c_char {
    let text = if json.is_null() {
        String::new()
    } else {
        // SAFETY: the caller passes a NUL-terminated string.
        unsafe { CStr::from_ptr(json) }.to_string_lossy().into_owned()
    };
    guard(into_c(json!({"ok": false, "error": "The engine failed."})), || {
        let Some(e) = engine() else {
            return into_c(json!({"ok": false, "error": "The engine has not started."}));
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(req) => into_c(e.command(&req)),
            Err(err) => into_c(json!({"ok": false, "error": format!("bad command: {err}")})),
        }
    })
}

/// Frees a string `ipl_command` returned.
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

/// The mouse on the picture: 0 down, 1 drag, 2 up; x and y 0..1.
#[no_mangle]
pub extern "C" fn ipl_pointer(kind: i32, nx: f32, ny: f32) {
    guard((), || {
        if let Some(e) = engine() {
            e.pointer(kind, nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0));
        }
    });
}

/// A scroll in wheel units (120 a notch), positive up and right.
#[no_mangle]
pub extern "C" fn ipl_wheel(nx: f32, ny: f32, dx: i32, dy: i32, ctrl: bool) {
    guard((), || {
        if let Some(e) = engine() {
            e.wheel(nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0), dx, dy, ctrl);
        }
    });
}

/// A key: 0 down, 1 up; `vk` is the Windows virtual-key code.
#[no_mangle]
pub extern "C" fn ipl_key(kind: i32, vk: u16, ctrl: bool, alt: bool, shift: bool, repeat: bool) {
    guard((), || {
        if let Some(e) = engine() {
            e.key(kind, vk, ctrl, alt, shift, repeat);
        }
    });
}

/// A typed character, as a Unicode code point.
#[no_mangle]
pub extern "C" fn ipl_char(codepoint: u32, ctrl: bool, alt: bool) {
    guard((), || {
        if let (Some(e), Some(ch)) = (engine(), char::from_u32(codepoint)) {
            e.char(ch, ctrl, alt);
        }
    });
}

/// The elevated helper of "Repair the Apple driver": restarts the Apple
/// Mobile Device service. Returns 0 when it worked.
#[no_mangle]
pub extern "C" fn ipl_repair_amds_elevated() -> i32 {
    guard(2, || if crate::window_dwm::restart_apple_mobile_device_service_native().ok { 0 } else { 1 })
}
