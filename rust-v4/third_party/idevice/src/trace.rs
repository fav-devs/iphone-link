//! iphone-link: optional hook that receives one short line per milestone
//! (HTTP requests, DDI install steps, HTTP/2 flow-control waits), so the app
//! can show in its diagnostics where a step stalls.

static TRACE_HOOK: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();

/// Installs a hook that receives a short line for each milestone.
pub fn set_trace_hook(hook: fn(&str)) {
    let _ = TRACE_HOOK.set(hook);
}

/// Sends `msg` to the hook, if one is installed.
pub fn trace(msg: &str) {
    if let Some(hook) = TRACE_HOOK.get() {
        hook(msg);
    }
}
