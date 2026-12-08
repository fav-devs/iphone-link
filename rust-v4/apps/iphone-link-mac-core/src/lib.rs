//! The engine of the native iPhone Link for Mac (the SwiftUI app in
//! `apps/iphone-link-mac-swift`), built as a static library.
//!
//! Everything that is not drawing lives here and is shared with the Slint Mac
//! app (`apps/iphone-link-mac`, whose modules are compiled in by path) and the
//! Windows app (`agent_api.rs`): finding iPhones over USB and Wi-Fi, the
//! mirroring session, HEVC decoding with VideoToolbox, sound, touch, scroll,
//! keyboard, buttons, rotation, the Developer tools and the MCP server.
//!
//! The Swift side calls the C functions in [`ffi`] (declared in
//! `include/IPhoneLinkCore.h`) and gets JSON events and decoded frames back
//! through two callbacks. See `engine.rs` for the commands.

// Off macOS only the tests use these helpers.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

#[path = "../../iphone-link-mac/src/annexb.rs"]
mod annexb;
// Also holds the Slint window's layout and pixel-copy helpers, unused here.
#[allow(dead_code)]
#[path = "../../iphone-link-mac/src/geometry.rs"]
mod geometry;
#[path = "../../iphone-link-mac/src/keys.rs"]
mod keys;
mod keymap;
#[path = "../../iphone-link-mac/src/ocr_engine.rs"]
mod ocr_engine;
// Pure, so tested on any host; the bridge and the Vision callback are wired
// up in `engine.rs` on macOS.
mod ocr;
#[path = "../../iphone-link-mac/src/plan.rs"]
mod plan;
#[path = "../../iphone-link-mac/src/scroll.rs"]
mod scroll;
#[path = "../../iphone-link-mac/src/server_v4.rs"]
mod server_v4;
#[path = "../../iphone-link-mac/src/settings.rs"]
mod settings;
mod shortcut;
// Also holds the Slint window's layout and pixel-copy helpers, unused here.
#[allow(dead_code)]
#[path = "../../iphone-link-mac/src/ui_model.rs"]
mod ui_model;

#[cfg(target_os = "macos")]
#[path = "../../iphone-link-desktop/src/agent_api.rs"]
mod agent_api;
#[cfg(target_os = "macos")]
#[path = "../../iphone-link-mac/src/agent_server.rs"]
mod agent_server;
#[cfg(target_os = "macos")]
#[path = "../../iphone-link-mac/src/devcore.rs"]
mod devcore;
#[cfg(target_os = "macos")]
#[path = "../../iphone-link-mac/src/input.rs"]
mod input;
#[cfg(target_os = "macos")]
#[path = "../../iphone-link-mac/src/rotation.rs"]
mod rotation;
#[cfg(target_os = "macos")]
#[path = "../../iphone-link-mac/src/session.rs"]
mod session;
#[cfg(target_os = "macos")]
#[path = "../../iphone-link-mac/src/vt_decoder.rs"]
mod vt_decoder;

#[cfg(target_os = "macos")]
mod engine;
#[cfg(target_os = "macos")]
pub mod ffi;
