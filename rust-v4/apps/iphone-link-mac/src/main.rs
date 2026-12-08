//! iPhone Link for macOS, stage one: mirror a USB-connected iPhone's screen in
//! a window and drive it with the mouse (click/drag = touch) and keyboard.
//!
//! The pure helpers (`annexb`, `geometry`) build on every platform so their
//! tests run anywhere; the app itself only exists on macOS.

// Off macOS only the tests use these helpers.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod annexb;
mod geometry;
mod keys;
mod plan;
mod scroll;
mod settings;

#[cfg(target_os = "macos")]
mod app;
#[cfg(target_os = "macos")]
mod input;
#[cfg(target_os = "macos")]
mod session;
#[cfg(target_os = "macos")]
mod video;
#[cfg(target_os = "macos")]
mod vt_decoder;

#[cfg(target_os = "macos")]
fn main() {
    if let Err(e) = app::run() {
        eprintln!("iphone-link-mac: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("iphone-link-mac runs on macOS only. On Windows use iphone-link-desktop.");
    std::process::exit(1);
}
