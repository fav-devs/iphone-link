//! The app's side of the live output (`iphone-link-live`): turning it on and off, with its
//! key kept in the app's data folder, and telling it when a mirroring session is running.
//! The frames themselves reach it from the recorder hooks and the codec setup in `mirror.rs`.

pub use iphone_link_live::{current_link, current_page_link, is_enabled, viewers, DEFAULT_PORT};

/// Turns the live output on and returns the link for a page (`ws://127.0.0.1:8766/live?key=…`).
pub fn start() -> Result<String, String> {
    start_on(DEFAULT_PORT)
}

pub fn start_on(port: u16) -> Result<String, String> {
    iphone_link_live::set_session_probe(crate::mirror::is_mirror_starting_or_running_fast);
    iphone_link_live::set_keyframe_request(crate::mirror::request_live_pli);
    let link = iphone_link_live::start(port, &crate::app_paths::resolve_app_data_dir())?;
    crate::diag_log::record("live_output", &format!("on, port {port}"));
    Ok(link)
}

pub fn stop() {
    iphone_link_live::stop();
    crate::diag_log::record("live_output", "off");
}

/// The link "Copy link" gives: the page that shows the phone in a browser
/// (`http://127.0.0.1:8766/?key=…`), whether the output is on or off (the key is made if
/// needed). A page of your own connects to the same address's `/live` as a WebSocket
/// ([`socket_link`]).
pub fn link() -> Result<String, String> {
    if let Some(link) = current_page_link() {
        return Ok(link);
    }
    let key = iphone_link_live::key_in(&crate::app_paths::resolve_app_data_dir())?;
    Ok(iphone_link_live::page_link_for(DEFAULT_PORT, &key))
}

/// The WebSocket link (`ws://127.0.0.1:8766/live?key=…`), for a page of your own.
pub fn socket_link() -> Result<String, String> {
    if let Some(link) = current_link() {
        return Ok(link);
    }
    let key = iphone_link_live::key_in(&crate::app_paths::resolve_app_data_dir())?;
    Ok(iphone_link_live::link_for(DEFAULT_PORT, &key))
}
