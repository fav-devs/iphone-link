//! iPhone Link for macOS: mirror an iPhone over USB or Wi-Fi in the Windows
//! app's window, play its sound, and drive it with the mouse, trackpad and
//! keyboard.
//!
//! The pure helpers (`annexb`, `geometry`, `keys`, `plan`, `scroll`,
//! `settings`, `ui_model`) build on every platform so their tests run
//! anywhere; the app itself only exists on macOS.

// Off macOS only the tests use these helpers.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod annexb;
mod geometry;
mod keys;
mod plan;
mod scroll;
mod settings;
mod ui_model;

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
