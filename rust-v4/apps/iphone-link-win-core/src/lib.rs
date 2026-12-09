//! The engine of iPhone Link for Windows' WinUI 3 app
//! (`apps/iphone-link-winui`), built as `iphone_link_win_core.dll`.
//!
//! It is the Windows app's own engine, compiled from
//! `apps/iphone-link-desktop/src` by path: the in-process HTTP API
//! (`server_v4::handle_request`, which the Slint UI also drives), the
//! Media Foundation and Direct3D 11 video pipeline, the input router, OCR,
//! the updater and the MCP server. Only Slint and the DirectComposition
//! presenter stay out (the `winui_host` cfg). The WinUI app shows the video
//! swap chain in a SwapChainPanel.
//!
//! The C# side calls the functions in [`ffi`] (declared in
//! `include/IPhoneLinkWinCore.h` and in `Core/Native.cs`) and gets JSON events
//! back through one callback. See `engine.rs` for the commands.

#![cfg_attr(not(windows), allow(dead_code))]

pub mod events;

#[cfg(windows)]
#[allow(dead_code, unused_imports, unused_variables, unused_mut, clippy::all)]
mod windows_app;

// The shared sources name these modules as `crate::...`.
#[cfg(windows)]
use windows_app::{
    agent_api, i18n, link_grabber, native_input, native_video_pipeline, ocr_engine, server_v4, tilt, updater,
    window_dwm,
};

#[cfg(windows)]
mod dev;
#[cfg(windows)]
mod engine;
#[cfg(windows)]
pub mod ffi;
