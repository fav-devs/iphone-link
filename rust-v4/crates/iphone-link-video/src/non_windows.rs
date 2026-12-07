//! Non-Windows stand-ins for the few Win32 functions this crate links statically.
//!
//! Every Windows code path in this crate loads its real work (D3D11, DXGI, Media
//! Foundation, D3DCompiler) through `LoadLibraryW` + `GetProcAddress`. Off Windows
//! `LoadLibraryW` always returns null, so each caller takes the path it already has
//! for a missing DLL, and nothing here ever touches a real COM object. This keeps the
//! pure-Rust parts of the crate (auto-rotate, Annex-B parsing, frame ring, touch
//! mapping) usable on macOS without changing the Windows build.

#![allow(non_snake_case)]

use std::ffi::c_void;

/// `E_NOTIMPL`.
const E_NOTIMPL: i32 = 0x8000_4001_u32 as i32;

pub(crate) unsafe fn LoadLibraryW(_lpLibFileName: *const u16) -> *mut c_void {
    std::ptr::null_mut()
}

pub(crate) unsafe fn GetProcAddress(_hModule: *mut c_void, _lpProcName: *const u8) -> *const c_void {
    std::ptr::null()
}

pub(crate) unsafe fn FreeLibrary(_hLibModule: *mut c_void) -> i32 {
    0
}

pub(crate) unsafe fn GetModuleHandleW(_lpModuleName: *const u16) -> isize {
    0
}

pub(crate) unsafe fn CoInitializeEx(_pvReserved: *mut c_void, _dwCoInit: u32) -> i32 {
    E_NOTIMPL
}

pub(crate) unsafe fn CoTaskMemFree(_pv: *mut c_void) {}
