//! Developer-page logic shared by the Slint window (`dev.rs`) and the SwiftUI
//! app's core (`iphone-link-mac-core`): where screenshots and recordings go,
//! the MCP setup line and the status texts.

use std::path::PathBuf;
use std::time::Duration;

use iphone_link_apple::{devtools, motion, recorder, wda_agent};

use crate::agent_api;

/// `~/Pictures/iPhone Link` or `~/Movies/iPhone Link`.
pub fn media_dir(folder: &str) -> PathBuf {
    let sub = match folder {
        "Videos" | "Movies" => "Movies",
        _ => "Pictures",
    };
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(sub)
        .join("iPhone Link")
}

pub fn media_file(folder: &str, ext: &str) -> PathBuf {
    media_dir(folder).join(recorder::timestamped_name("iPhone", ext))
}

pub fn fmt_clock(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The `claude mcp add` line: local, or over Tailscale with the token.
pub fn mcp_setup_command(token: &str) -> String {
    if agent_api::remote_on() {
        if let Some(ip) = agent_api::tailscale_ipv4() {
            return format!(
                "claude mcp add --transport http iphone http://{ip}:8765/mcp --header \"Authorization: Bearer {token}\""
            );
        }
    }
    "claude mcp add --transport http iphone http://127.0.0.1:8765/mcp".to_string()
}

pub fn take_screenshot() -> Result<String, String> {
    let png = devtools::screenshot_png().map_err(|e| format!("Screenshot failed: {e}"))?;
    let path = media_file("Pictures", "png");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Screenshot folder: {e}"))?;
    }
    std::fs::write(&path, &png).map_err(|e| format!("Save screenshot: {e}"))?;
    Ok(format!("Saved {}", path.display()))
}

pub fn motion_summary() -> String {
    let st = motion::status();
    if !st.enabled {
        return String::new();
    }
    if !st.connected {
        return st.last_error.unwrap_or_else(|| "Looking for the Motion app on the iPhone...".into());
    }
    let mut parts = vec![format!("Motion app connected ({})", st.via)];
    if let Some(m) = motion::latest(Duration::from_secs(2)) {
        if let Some(a) = m.attitude {
            parts.push(format!("roll {:.0}\u{b0} pitch {:.0}\u{b0}", a[0].to_degrees(), a[1].to_degrees()));
        }
        if let Some(h) = m.heading_deg {
            parts.push(format!("heading {h:.0}\u{b0}"));
        }
    }
    parts.join(" \u{b7} ")
}

/// The Developer page's agent summary: MCP address, session and WebDriverAgent.
pub fn agent_text() -> String {
    let wda = wda_agent::status_json();
    let running = wda.get("running").and_then(|v| v.as_bool()).unwrap_or(false);
    let session = devtools::is_available();
    let remote = if agent_api::remote_on() {
        match agent_api::tailscale_ipv4() {
            Some(ip) => format!("\nTailscale: http://{ip}:8765/mcp (token in Copy setup)"),
            None => "\nTailscale: on, but Tailscale is not running on this Mac".to_string(),
        }
    } else {
        String::new()
    };
    format!(
        "MCP server: http://127.0.0.1:8765/mcp{remote}\nMirroring session: {}\nWebDriverAgent: {}",
        if session { "ready for tools" } else { "start mirroring first" },
        if running {
            "running (agents get the accessibility tree)".to_string()
        } else {
            wda.get("last_error")
                .and_then(|v| v.as_str())
                .map(|e| format!("not running ({e})"))
                .unwrap_or_else(|| "not running (USB, or Wi-Fi while mirroring; agents get screenshots only without it)".to_string())
        }
    )
}
