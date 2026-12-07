//! WebDriverAgent bridge (USB or the live Wi-Fi tunnel): the real accessibility tree for the agent.
//!
//! WebDriverAgent (WDA) is an XCUITest runner app. Once it is installed on the
//! iPhone (signed with the user's own Apple ID) and Settings > Developer >
//! "Enable UI Automation" is on, testmanagerd can start it with no Mac. While it
//! runs it answers HTTP on device port 8100. Its `/source` call returns every
//! on-screen element with its type, label and frame: far better than OCR for
//! finding buttons.
//!
//! With the iPhone on USB, everything goes through usbmuxd. Otherwise (Wi-Fi
//! mirroring) testmanagerd, installation_proxy and port 8100 are reached over
//! the live mirroring tunnel, with the phone's Wi-Fi address as a fallback
//! for port 8100. Over Wi-Fi the runner lives as long as the mirroring session.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use idevice::dvt::xctest::{TestConfig, WdaRunHandle, XCUITestService};
use idevice::RsdService as _;
use idevice::installation_proxy::InstallationProxyClient;
use idevice::provider::{IdeviceProvider, UsbmuxdProvider};
use idevice::usbmuxd::{Connection, UsbmuxdAddr};
use idevice::wda::WdaClient;
use idevice::IdeviceService as _;

/// How long to wait for a freshly started runner to answer `/status`.
const START_TIMEOUT: Duration = Duration::from_secs(60);
/// Per-request timeout for `/source` (large trees take a while to build).
const SOURCE_TIMEOUT: Duration = Duration::from_secs(25);

/// One on-screen element from the accessibility tree. The frame is in points
/// (UIKit logical coordinates), relative to `screen_w` x `screen_h`.
#[derive(Debug, Clone, PartialEq)]
pub struct UiElement {
    pub kind: String,
    pub name: String,
    pub label: String,
    pub value: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub enabled: bool,
    pub visible: bool,
    pub depth: usize,
}

impl UiElement {
    /// The most useful human-readable text of the element.
    pub fn text(&self) -> &str {
        [&self.label, &self.name, &self.value]
            .into_iter()
            .map(String::as_str)
            .find(|s| !s.trim().is_empty())
            .unwrap_or("")
    }
}

/// A parsed accessibility tree.
#[derive(Debug, Clone)]
pub struct UiTree {
    /// Screen size in points (the root application element's frame).
    pub screen_w: f64,
    pub screen_h: f64,
    pub elements: Vec<UiElement>,
}

struct Runner {
    udid: String,
    bundle_id: String,
    handle: WdaRunHandle,
}

fn runner_slot() -> &'static Mutex<Option<Runner>> {
    static SLOT: OnceLock<Mutex<Option<Runner>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn last_error_slot() -> &'static Mutex<Option<String>> {
    static SLOT: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn set_last_error(e: Option<String>) {
    if let Ok(mut g) = last_error_slot().lock() {
        *g = e;
    }
}

/// The USB iPhone to talk to: the one being mirrored when it is on USB, else the first.
async fn usb_provider() -> Result<(String, UsbmuxdProvider), String> {
    let mut mux = crate::link::usbmux().await?;
    let devs = mux
        .get_devices()
        .await
        .map_err(|e| format!("usbmuxd list: {e}"))?;
    let usb: Vec<_> = devs
        .into_iter()
        .filter(|d| d.connection_type == Connection::Usb && !d.udid.is_empty())
        .collect();
    let (active_udid, _, _, _) = crate::physical_stream::active_session_device_identity();
    let dev = usb
        .iter()
        .find(|d| !active_udid.is_empty() && d.udid.eq_ignore_ascii_case(&active_udid))
        .or_else(|| usb.first())
        .cloned()
        .ok_or_else(|| "No iPhone on USB.".to_string())?;
    let addr = UsbmuxdAddr::from_env_var().map_err(|e| format!("usbmuxd addr: {e}"))?;
    Ok((dev.udid.clone(), dev.to_provider(addr, "iphone-link")))
}

/// Where WDA is reached: a USB iPhone through usbmuxd, else the live mirroring tunnel.
enum Route {
    Usb(UsbmuxdProvider),
    Tunnel(crate::physical_stream::TunnelIdeviceProvider),
}

impl Route {
    fn provider(&self) -> &dyn IdeviceProvider {
        match self {
            Route::Usb(p) => p,
            Route::Tunnel(p) => p,
        }
    }
}

async fn route() -> Result<Route, String> {
    match usb_provider().await {
        Ok((_, p)) => Ok(Route::Usb(p)),
        Err(usb_err) => match crate::physical_stream::live_xctest_target() {
            Some((p, _, _, _)) => Ok(Route::Tunnel(p)),
            None => Err(format!(
                "{usb_err} Over Wi-Fi, start mirroring first: WebDriverAgent then runs over the mirroring connection."
            )),
        },
    }
}

/// Picks the installed XCUITest runner: an exact `wanted` bundle id, else the
/// first `.xctrunner` app whose id mentions WebDriverAgent, else any `.xctrunner`.
fn pick_runner(installed: &[String], wanted: Option<&str>) -> Option<String> {
    if let Some(w) = wanted.map(str::trim).filter(|w| !w.is_empty()) {
        return installed.iter().find(|b| b.eq_ignore_ascii_case(w)).cloned();
    }
    let runners: Vec<&String> = installed
        .iter()
        .filter(|b| b.to_ascii_lowercase().ends_with(".xctrunner"))
        .collect();
    runners
        .iter()
        .find(|b| b.to_ascii_lowercase().contains("webdriveragent"))
        .or_else(|| runners.first())
        .map(|b| (*b).clone())
}

async fn installed_bundle_ids(provider: &UsbmuxdProvider) -> Result<Vec<String>, String> {
    let mut proxy = InstallationProxyClient::connect(provider)
        .await
        .map_err(|e| format!("installation_proxy: {e}"))?;
    let apps = proxy
        .get_apps(Some("User"), None)
        .await
        .map_err(|e| format!("list apps: {e}"))?;
    let mut ids: Vec<String> = apps.into_keys().collect();
    ids.sort();
    Ok(ids)
}

/// Whether WebDriverAgent answers on the USB iPhone right now (started by this
/// app, by an earlier run, or by another tool). Fails fast without USB or WDA.
pub fn answering() -> bool {
    crate::link::block_on(async {
        match route().await {
            Ok(r) => tokio::time::timeout(
                Duration::from_secs(5),
                WdaClient::new(r.provider()).with_timeout(Duration::from_secs(4)).status(),
            )
            .await
            .is_ok_and(|r| r.is_ok()),
            Err(_) => false,
        }
    })
}

/// Status for the UI and the agent.
pub fn status_json() -> serde_json::Value {
    let (bundle, udid) = runner_slot()
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|r| (r.bundle_id.clone(), r.udid.clone())))
        .unzip();
    serde_json::json!({
        "running": answering(),
        "runner": bundle,
        "device_tag": udid.map(|u: String| crate::diag_log::sanitize_ui_no_raw_udid(&u)),
        "last_error": last_error_slot().lock().ok().and_then(|g| g.clone()),
    })
}

/// Starts WebDriverAgent through testmanagerd and waits until it answers.
/// Returns the runner's bundle id. Already running: returns at once.
pub fn start(runner_bundle_id: Option<&str>) -> Result<String, String> {
    if answering() {
        let b = runner_slot()
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|r| r.bundle_id.clone()))
            .unwrap_or_else(|| "already running".to_string());
        return Ok(b);
    }
    stop();
    let wanted = runner_bundle_id.map(str::to_string);
    let res = crate::link::block_on(async move {
        match usb_provider().await {
            Ok((udid, provider)) => start_usb(udid, provider, wanted).await,
            Err(usb_err) => start_tunnel(wanted).await.map_err(|e| {
                if e.starts_with("no-session") {
                    format!("{usb_err} Over Wi-Fi, start mirroring first.")
                } else {
                    e
                }
            }),
        }
    });
    match res {
        Ok(r) => {
            let b = r.bundle_id.clone();
            if let Ok(mut g) = runner_slot().lock() {
                *g = Some(r);
            }
            set_last_error(None);
            Ok(b)
        }
        Err(e) => {
            crate::diag_log::record("wda", &format!("start failed: {e}"));
            set_last_error(Some(e.clone()));
            Err(e)
        }
    }
}

const NOT_INSTALLED: &str = "WebDriverAgent is not installed on the iPhone. Install WebDriverAgentRunner (signed with your Apple ID), trust it in Settings > General > VPN & Device Management, and turn on Settings > Developer > Enable UI Automation.";

/// Starts the runner over the live mirroring tunnel (Wi-Fi, or USB without usbmuxd).
async fn start_tunnel(wanted: Option<String>) -> Result<Runner, String> {
    let (provider, tunnel, mut rsd_provider, mut handshake) =
        crate::physical_stream::live_xctest_target().ok_or_else(|| "no-session".to_string())?;
    let mut proxy = InstallationProxyClient::connect_rsd(&mut rsd_provider, &mut handshake)
        .await
        .map_err(|e| format!("installation_proxy over the tunnel: {e}"))?;
    let apps = proxy
        .get_apps(Some("User"), None)
        .await
        .map_err(|e| format!("list apps: {e}"))?;
    let mut installed: Vec<String> = apps.into_keys().collect();
    installed.sort();
    let bundle = pick_runner(&installed, wanted.as_deref()).ok_or_else(|| NOT_INSTALLED.to_string())?;
    crate::diag_log::record("wda", &format!("starting runner {bundle} over the mirroring tunnel"));
    let cfg = TestConfig::from_installation_proxy(&mut proxy, &bundle, None)
        .await
        .map_err(|e| format!("runner info for {bundle}: {e}"))?;
    let (udid, _, _, _) = crate::physical_stream::active_session_device_identity();
    let provider_arc: Arc<dyn IdeviceProvider> = Arc::new(provider);
    let handle = XCUITestService::new_over_tunnel(provider_arc, tunnel)
        .run_until_wda_ready(cfg, START_TIMEOUT)
        .await
        .map_err(|e| {
            format!("WebDriverAgent did not start over Wi-Fi ({e}). Check Settings > Developer > Enable UI Automation, and that the runner's developer profile is trusted.")
        })?;
    crate::diag_log::record("wda", "runner answering (tunnel)");
    Ok(Runner {
        udid,
        bundle_id: bundle,
        handle,
    })
}

async fn start_usb(udid: String, provider: UsbmuxdProvider, wanted: Option<String>) -> Result<Runner, String> {
    {
        let installed = installed_bundle_ids(&provider).await?;
        let bundle = pick_runner(&installed, wanted.as_deref()).ok_or_else(|| NOT_INSTALLED.to_string())?;
        crate::diag_log::record("wda", &format!("starting runner {bundle}"));
        let mut proxy = InstallationProxyClient::connect(&provider)
            .await
            .map_err(|e| format!("installation_proxy: {e}"))?;
        let cfg = TestConfig::from_installation_proxy(&mut proxy, &bundle, None)
            .await
            .map_err(|e| format!("runner info for {bundle}: {e}"))?;
        let provider_arc: Arc<dyn IdeviceProvider> = Arc::new(provider);
        let handle = XCUITestService::new(provider_arc)
            .run_until_wda_ready(cfg, START_TIMEOUT)
            .await
            .map_err(|e| {
                format!("WebDriverAgent did not start ({e}). Check Settings > Developer > Enable UI Automation, and that the runner's developer profile is trusted.")
            })?;
        crate::diag_log::record("wda", "runner answering");
        Ok::<_, String>(Runner {
            udid,
            bundle_id: bundle,
            handle,
        })
    }
}

/// Stops the runner this app started (if any).
pub fn stop() {
    if let Ok(mut g) = runner_slot().lock() {
        if let Some(r) = g.take() {
            r.handle.abort();
        }
    }
}

/// Raw `/source` XML from WDA.
pub fn source_xml() -> Result<String, String> {
    crate::link::block_on(async {
        let r = route().await?;
        let client = WdaClient::new(r.provider()).with_timeout(SOURCE_TIMEOUT);
        client.source(None).await.map_err(|e| {
            format!("WebDriverAgent /source failed ({e}). Start it first with the start_wda tool.")
        })
    })
}

/// The parsed accessibility tree.
pub fn ui_tree() -> Result<UiTree, String> {
    Ok(parse_source_xml(&source_xml()?))
}

fn attr<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let mut rest = tag;
    let needle = format!("{key}=\"");
    while let Some(pos) = rest.find(&needle) {
        let before_ok = pos == 0
            || rest.as_bytes()[pos - 1].is_ascii_whitespace();
        let after = &rest[pos + needle.len()..];
        if before_ok {
            let end = after.find('"')?;
            return Some(&after[..end]);
        }
        rest = after;
    }
    None
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(semi) = tail.find(';').filter(|&k| k <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let ent = &tail[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=semi]),
        }
        rest = &tail[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// Parses WDA's XML page source: one element per start tag, attributes `type`,
/// `name`, `label`, `value`, `enabled`, `visible`, `x`, `y`, `width`, `height`.
pub fn parse_source_xml(xml: &str) -> UiTree {
    let mut elements = Vec::new();
    let mut depth = 0usize;
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else { break };
        let tag = &rest[..gt];
        rest = &rest[gt + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if tag.starts_with('/') {
            depth = depth.saturating_sub(1);
            continue;
        }
        let self_closing = tag.ends_with('/');
        let tag = tag.trim_end_matches('/');
        let elem_name = tag.split_whitespace().next().unwrap_or("");
        if elem_name.starts_with("XCUIElementType") {
            let num = |k: &str| attr(tag, k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            let s = |k: &str| attr(tag, k).map(unescape).unwrap_or_default();
            let kind = attr(tag, "type")
                .unwrap_or(elem_name)
                .trim_start_matches("XCUIElementType")
                .to_string();
            elements.push(UiElement {
                kind,
                name: s("name"),
                label: s("label"),
                value: s("value"),
                x: num("x"),
                y: num("y"),
                w: num("width"),
                h: num("height"),
                enabled: attr(tag, "enabled") != Some("false"),
                visible: attr(tag, "visible") != Some("false"),
                depth,
            });
        }
        if !self_closing {
            depth += 1;
        }
    }
    let (screen_w, screen_h) = elements
        .iter()
        .find(|e| e.kind == "Application" && e.w > 0.0 && e.h > 0.0)
        .or_else(|| elements.iter().find(|e| e.w > 0.0 && e.h > 0.0))
        .map(|e| (e.x + e.w, e.y + e.h))
        .unwrap_or((0.0, 0.0));
    UiTree {
        screen_w,
        screen_h,
        elements,
    }
}

/// The elements worth showing an agent: visible, on screen, not zero-sized, and
/// either interactive or carrying text. Containers with no text are dropped.
pub fn interesting_elements(tree: &UiTree) -> Vec<UiElement> {
    const INTERACTIVE: &[&str] = &[
        "Button", "Cell", "Link", "TextField", "SecureTextField", "SearchField", "Switch",
        "Slider", "Stepper", "Tab", "SegmentedControl", "Icon", "Key", "MenuItem", "TextView",
        "PickerWheel", "Toggle", "PageIndicator",
    ];
    tree.elements
        .iter()
        .filter(|e| e.visible && e.w >= 2.0 && e.h >= 2.0)
        .filter(|e| {
            tree.screen_w <= 0.0
                || (e.x + e.w > 0.0 && e.y + e.h > 0.0 && e.x < tree.screen_w && e.y < tree.screen_h)
        })
        .filter(|e| e.kind != "Application" && e.kind != "Window")
        .filter(|e| INTERACTIVE.contains(&e.kind.as_str()) || !e.text().trim().is_empty())
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<XCUIElementTypeApplication type="XCUIElementTypeApplication" name=" " label=" " enabled="true" visible="true" accessible="false" x="0" y="0" width="393" height="852" index="0">
  <XCUIElementTypeWindow type="XCUIElementTypeWindow" enabled="true" visible="true" accessible="false" x="0" y="0" width="393" height="852" index="0">
    <XCUIElementTypeOther type="XCUIElementTypeOther" enabled="true" visible="true" accessible="false" x="0" y="0" width="393" height="852" index="0">
      <XCUIElementTypeIcon type="XCUIElementTypeIcon" name="Settings" label="Settings" enabled="true" visible="true" accessible="true" x="112" y="160" width="68" height="85" index="1"/>
      <XCUIElementTypeButton type="XCUIElementTypeButton" name="Back" label="&lt;Back &amp; forth" enabled="false" visible="true" accessible="true" x="10" y="50" width="60" height="44" index="2"/>
      <XCUIElementTypeOther type="XCUIElementTypeOther" enabled="true" visible="false" accessible="false" x="0" y="0" width="10" height="10" index="3"/>
    </XCUIElementTypeOther>
  </XCUIElementTypeWindow>
</XCUIElementTypeApplication>"#;

    #[test]
    fn parses_wda_source() {
        let t = parse_source_xml(SAMPLE);
        assert_eq!((t.screen_w, t.screen_h), (393.0, 852.0));
        assert_eq!(t.elements.len(), 6);
        let icon = &t.elements[3];
        assert_eq!(icon.kind, "Icon");
        assert_eq!(icon.text(), "Settings");
        assert_eq!((icon.x, icon.y, icon.w, icon.h), (112.0, 160.0, 68.0, 85.0));
        assert_eq!(icon.depth, 3);
        let back = &t.elements[4];
        assert_eq!(back.label, "<Back & forth");
        assert!(!back.enabled);
        assert_eq!(back.depth, 3);
    }

    #[test]
    fn interesting_drops_containers_and_hidden() {
        let t = parse_source_xml(SAMPLE);
        let kinds: Vec<String> = interesting_elements(&t).into_iter().map(|e| e.kind).collect();
        assert_eq!(kinds, vec!["Icon", "Button"]);
    }

    #[test]
    fn picks_webdriveragent_runner() {
        let ids = vec![
            "com.example.app".to_string(),
            "com.other.UITests.xctrunner".to_string(),
            "com.me.WebDriverAgentRunner.xctrunner".to_string(),
        ];
        assert_eq!(
            pick_runner(&ids, None).as_deref(),
            Some("com.me.WebDriverAgentRunner.xctrunner")
        );
        assert_eq!(
            pick_runner(&ids, Some("com.other.UITests.xctrunner")).as_deref(),
            Some("com.other.UITests.xctrunner")
        );
        assert_eq!(pick_runner(&ids[..1], None), None);
    }

    #[test]
    fn unescapes_entities() {
        assert_eq!(unescape("a &amp; b &#65;&#x42; &bogus; &"), "a & b AB &bogus; &");
    }
}
