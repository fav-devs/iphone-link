//! Connection supervisor: lists iPhones (USB through usbmuxd, Wi-Fi through the
//! RemotePairing records this app made), starts mirroring over the cable or
//! Wi-Fi with the same shared entry points as the Windows app, watches the
//! session and reconnects after it ends.
//!
//! The UI talks to it through [`Controller`] and gets [`Snapshot`]s back.

use std::collections::HashMap;
use std::net::ToSocketAddrs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iphone_link_apple::{diag_log, mirror, physical_stream, wifi};

use crate::plan::{self, Plan, Transport, WifiDevice};

pub use crate::ui_model::DeviceRow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    /// The user pressed Stop.
    #[default]
    Stopped,
    /// Nothing to connect to yet.
    Waiting,
    /// A session is starting (pairing, tunnel, DDI, first frame).
    Connecting,
    /// Frames are flowing.
    Streaming,
    /// The last attempt failed; retrying soon.
    Error,
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub phase: Phase,
    pub title: String,
    pub detail: String,
    /// The mirror runtime's stage ("connecting", "downloading_ddi", ...).
    pub stage: String,
    pub stage_progress: u8,
    pub devices: Vec<DeviceRow>,
    pub transport: Option<Transport>,
    pub active_udid: String,
    pub active_transport: Option<Transport>,
    pub wifi_address: String,
    pub wifi_note: String,
}

struct Desired {
    transport: Transport,
    selected: String,
    manual_address: String,
    running: bool,
    /// Bumped on every change, so the supervisor restarts a session that no
    /// longer matches.
    generation: u64,
    /// Run Wi-Fi pairing over USB on the next pass.
    pair_now: bool,
}

struct Shared {
    desired: Mutex<Desired>,
    snapshot: Mutex<Snapshot>,
    kick: AtomicBool,
    /// Scan for devices now instead of on the next interval.
    rescan: AtomicBool,
}

#[derive(Clone)]
pub struct Controller {
    shared: Arc<Shared>,
}

impl Controller {
    pub fn new(transport: Transport, selected: &str, manual_address: &str) -> Controller {
        Controller {
            shared: Arc::new(Shared {
                desired: Mutex::new(Desired {
                    transport,
                    selected: selected.to_string(),
                    manual_address: manual_address.to_string(),
                    running: true,
                    generation: 1,
                    pair_now: false,
                }),
                snapshot: Mutex::new(Snapshot::default()),
                kick: AtomicBool::new(false),
                rescan: AtomicBool::new(false),
            }),
        }
    }

    fn change(&self, f: impl FnOnce(&mut Desired)) {
        {
            let mut d = self.shared.desired.lock().unwrap_or_else(|e| e.into_inner());
            f(&mut d);
            d.generation += 1;
        }
        self.shared.kick.store(true, Ordering::Release);
    }

    pub fn set_transport(&self, t: Transport) {
        let same = self.shared.desired.lock().map(|d| d.transport == t).unwrap_or(false);
        if !same {
            diag_log::record("mac_session", &format!("transport -> {}", t.as_str()));
            self.change(|d| {
                d.transport = t;
                d.running = true;
            });
        }
    }

    pub fn transport(&self) -> Transport {
        self.shared
            .desired
            .lock()
            .map(|d| d.transport)
            .unwrap_or(Transport::Cable)
    }

    pub fn select_device(&self, udid: &str) {
        let same = self
            .shared
            .desired
            .lock()
            .map(|d| d.selected.eq_ignore_ascii_case(udid))
            .unwrap_or(false);
        if !same {
            diag_log::record("mac_session", "device selected");
            let udid = udid.to_string();
            self.change(|d| {
                d.selected = udid;
                d.running = true;
            });
        }
    }

    /// Sets the typed Wi-Fi address and switches to Wi-Fi. An empty string
    /// goes back to discovery. Returns a message if the address is not valid.
    pub fn connect_address(&self, raw: &str) -> Result<(), String> {
        let addr = plan::normalize_manual_address(raw)?.unwrap_or_default();
        diag_log::record(
            "wifi_manual_ip",
            if addr.is_empty() { "cleared" } else { "connect requested" },
        );
        self.change(|d| {
            d.manual_address = addr;
            d.transport = Transport::Wifi;
            d.running = true;
        });
        Ok(())
    }

    pub fn start(&self) {
        self.change(|d| d.running = true);
    }

    pub fn stop(&self) {
        self.change(|d| d.running = false);
    }

    /// Stops the current session and starts again.
    pub fn restart(&self) {
        self.change(|d| d.running = true);
    }

    /// Looks for USB and Wi-Fi iPhones now.
    pub fn rescan(&self) {
        self.shared.rescan.store(true, Ordering::Release);
        self.shared.kick.store(true, Ordering::Release);
    }

    /// Creates the Wi-Fi pair record now (the phone must be on the cable).
    pub fn pair_wifi_now(&self) {
        self.change(|d| {
            d.pair_now = true;
        });
    }

    pub fn snapshot(&self) -> Snapshot {
        self.shared
            .snapshot
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    /// Starts the supervisor thread. `on_change` runs on that thread after
    /// every change of the snapshot.
    pub fn spawn(&self, on_change: impl Fn(&Snapshot) + Send + 'static) {
        let shared = self.shared.clone();
        std::thread::Builder::new()
            .name("iphone-link-mac-supervisor".into())
            .spawn(move || Supervisor::new(shared, Box::new(on_change)).run())
            .expect("spawn supervisor thread");
    }
}

enum State {
    Stopped,
    Waiting,
    Streaming {
        transport: Transport,
        udid: String,
        generation: u64,
        saw_frames: bool,
    },
    CoolingDown {
        until: Instant,
    },
}

struct Supervisor {
    shared: Arc<Shared>,
    on_change: Box<dyn Fn(&Snapshot) + Send>,
    state: State,
    failures: u32,
    usb: Vec<String>,
    /// usbmuxd network entries (macOS lists phones it sees on Wi-Fi): udid -> IPv4.
    mux_network: HashMap<String, String>,
    usb_info: HashMap<String, (String, String, String)>,
    wifi: Vec<WifiDevice>,
    last_usb_scan: Option<Instant>,
    last_wifi_probe: Option<Instant>,
    last: Snapshot,
    /// The desired-state generation the last tick saw.
    seen_generation: u64,
    title: String,
    detail: String,
    wifi_note: String,
}

impl Supervisor {
    fn new(shared: Arc<Shared>, on_change: Box<dyn Fn(&Snapshot) + Send>) -> Supervisor {
        Supervisor {
            shared,
            on_change,
            state: State::Waiting,
            failures: 0,
            usb: Vec::new(),
            mux_network: HashMap::new(),
            usb_info: HashMap::new(),
            wifi: Vec::new(),
            last_usb_scan: None,
            last_wifi_probe: None,
            seen_generation: 0,
            last: Snapshot::default(),
            title: String::new(),
            detail: String::new(),
            wifi_note: String::new(),
        }
    }

    fn desired(&self) -> (Transport, String, String, bool, u64, bool) {
        let mut d = self.shared.desired.lock().unwrap_or_else(|e| e.into_inner());
        let pair = std::mem::take(&mut d.pair_now);
        (
            d.transport,
            d.selected.clone(),
            d.manual_address.clone(),
            d.running,
            d.generation,
            pair,
        )
    }

    fn set_status(&mut self, title: &str, detail: &str) {
        self.title = title.to_string();
        self.detail = detail.to_string();
    }

    fn run(mut self) {
        diag_log::record("mac_session", "supervisor started");
        loop {
            self.tick();
            self.publish();
            // Sleep up to 500 ms, but wake early on a UI change.
            for _ in 0..10 {
                if self.shared.kick.swap(false, Ordering::AcqRel) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }

    fn streaming_transport(&self) -> Option<Transport> {
        match &self.state {
            State::Streaming { transport, .. } => Some(*transport),
            _ => None,
        }
    }

    fn scan_usb(&mut self) {
        let now = Instant::now();
        if self
            .last_usb_scan
            .is_some_and(|t| now - t < Duration::from_millis(1500))
        {
            return;
        }
        self.last_usb_scan = Some(now);
        let listed = iphone_link_apple::link::block_on(async {
            let mut mux = iphone_link_apple::link::usbmux().await?;
            mux.get_devices().await.map_err(|e| e.to_string())
        });
        match listed {
            Ok(devs) => {
                let mut usb = Vec::new();
                let mut net = HashMap::new();
                for d in devs {
                    match d.connection_type {
                        idevice::usbmuxd::Connection::Usb => {
                            if !usb.contains(&d.udid) {
                                usb.push(d.udid);
                            }
                        }
                        idevice::usbmuxd::Connection::Network(std::net::IpAddr::V4(v4)) => {
                            net.insert(d.udid, v4.to_string());
                        }
                        _ => {}
                    }
                }
                if usb != self.usb {
                    diag_log::record("mac_session", &format!("usb devices: {}", usb.len()));
                }
                self.usb = usb;
                self.mux_network = net;
            }
            Err(e) => {
                if !self.usb.is_empty() {
                    diag_log::record("mac_session", &format!("usbmuxd list failed: {e}"));
                }
                self.usb.clear();
            }
        }
        // Names for new USB phones (one lockdown query each, cached).
        for udid in self.usb.clone() {
            if self.usb_info.contains_key(&udid) {
                continue;
            }
            let info = iphone_link_apple::link::block_on(iphone_link_apple::link::info(&udid));
            let entry = match info {
                Ok(i) => {
                    let model = iphone_link_apple::models::resolve_apple_model(&i.product_type)
                        .map(str::to_string)
                        .unwrap_or_else(|| i.product_type.clone());
                    (i.name, model, i.version)
                }
                Err(e) => {
                    diag_log::record("mac_session", &format!("usb info failed: {e}"));
                    (String::new(), String::new(), String::new())
                }
            };
            self.usb_info.insert(udid, entry);
        }
    }

    /// Reloads Wi-Fi pair records, and probes the network for them at most
    /// every 8 s while no Wi-Fi session runs.
    fn scan_wifi(&mut self, transport: Transport) {
        let records = wifi::all_records();
        let now = Instant::now();
        let want_probe = !records.is_empty()
            && self.streaming_transport() != Some(Transport::Wifi)
            && self
                .last_wifi_probe
                .is_none_or(|t| now - t > Duration::from_secs(if transport == Transport::Wifi { 5 } else { 15 }));
        let mut online: HashMap<String, (bool, Option<String>)> = HashMap::new();
        if want_probe {
            self.last_wifi_probe = Some(now);
            for p in wifi::probe_all_paired_wifi_devices_parallel(450) {
                online.insert(p.udid.to_ascii_lowercase(), (p.reachable, p.ip));
            }
        }
        let mut out = Vec::new();
        for r in records {
            let meta = wifi::read_device_metadata_from_wifi_state(&r.udid);
            let prev = self.wifi.iter().find(|w| w.udid == r.udid).cloned();
            let (reach, ip) = match online.get(&r.udid.to_ascii_lowercase()) {
                Some((reach, ip)) => (*reach, ip.clone()),
                None => (
                    prev.as_ref().map(|p| p.online).unwrap_or(false),
                    prev.as_ref().and_then(|p| p.ip.clone()),
                ),
            };
            let ip = ip
                .or_else(|| self.mux_network.get(&r.udid).cloned())
                .or(meta.last_ip.clone())
                .filter(|s| !s.is_empty());
            let online = reach || self.mux_network.contains_key(&r.udid);
            out.push(WifiDevice {
                udid: r.udid.clone(),
                ip,
                online,
            });
        }
        self.wifi = out;
    }

    fn device_rows(&self) -> Vec<DeviceRow> {
        let mut rows: Vec<DeviceRow> = Vec::new();
        for u in &self.usb {
            let (name, model, ios) = self.usb_info.get(u).cloned().unwrap_or_default();
            rows.push(DeviceRow {
                udid: u.clone(),
                name,
                model,
                ios,
                usb: true,
                ..Default::default()
            });
        }
        for w in &self.wifi {
            let meta = wifi::read_device_metadata_from_wifi_state(&w.udid);
            if let Some(row) = rows.iter_mut().find(|r| r.udid.eq_ignore_ascii_case(&w.udid)) {
                row.wifi_paired = true;
                row.wifi_online = w.online;
                row.ip = w.ip.clone();
                if row.name.is_empty() {
                    row.name = meta.name.clone();
                }
                continue;
            }
            rows.push(DeviceRow {
                udid: w.udid.clone(),
                name: meta.name.clone(),
                model: meta.model.clone(),
                ios: meta.ios_version.clone(),
                usb: false,
                wifi_paired: true,
                wifi_online: w.online,
                ip: w.ip.clone(),
            });
        }
        for r in &mut rows {
            if r.name.is_empty() {
                r.name = if r.model.is_empty() { "iPhone".into() } else { r.model.clone() };
            }
        }
        rows
    }

    fn stop_session(&mut self, why: &str) {
        diag_log::record("mac_session", &format!("stop session: {why}"));
        if let State::Streaming { transport, udid, .. } = &self.state {
            if *transport == Transport::Wifi {
                wifi::mark_wifi_device_online_after_clean_stop(udid, None);
            }
        }
        let _ = mirror::global_stop_screen();
    }

    fn tick(&mut self) {
        let (transport, selected, manual, running, generation, pair_now) = self.desired();
        if self.shared.rescan.swap(false, Ordering::AcqRel) {
            self.last_usb_scan = None;
            self.last_wifi_probe = None;
        }
        self.scan_usb();
        self.scan_wifi(transport);

        if pair_now {
            self.pair_wifi(&selected);
        }

        // A change in the UI ends a session that no longer matches it.
        if let State::Streaming { generation: g, .. } = &self.state {
            if *g != generation {
                self.stop_session("settings changed");
                self.state = if running { State::Waiting } else { State::Stopped };
                self.failures = 0;
            }
        }
        // A UI change (Start, Try again, another device) also ends a wait
        // after an error.
        let changed = generation != self.seen_generation;
        self.seen_generation = generation;
        if changed && matches!(self.state, State::CoolingDown { .. }) {
            self.state = State::Waiting;
        }
        if !running {
            if !matches!(self.state, State::Stopped) {
                if matches!(self.state, State::Streaming { .. }) {
                    self.stop_session("stop pressed");
                }
                self.state = State::Stopped;
            }
            self.set_status("Mirroring is stopped", "Press Start to mirror your iPhone again.");
            return;
        }
        if matches!(self.state, State::Stopped) {
            self.state = State::Waiting;
        }

        match &mut self.state {
            State::Stopped => {}
            State::CoolingDown { until } => {
                if Instant::now() >= *until {
                    self.state = State::Waiting;
                }
            }
            State::Waiting => self.try_start(transport, &selected, &manual, generation),
            State::Streaming {
                transport: t,
                saw_frames,
                ..
            } => {
                let t = *t;
                let (phase, title, detail, error, stage) = runtime_state();
                match phase.as_str() {
                    "error" | "idle" => {
                        let why = error.unwrap_or(detail);
                        diag_log::record("mac_session", &format!("session ended: {why}"));
                        eprintln!("iphone-link-mac: session ended: {why}");
                        self.failures += 1;
                        let wait = plan::retry_delay_secs(t, self.failures);
                        self.set_status(
                            "Connection lost",
                            &format!("{why}\nTrying again in {wait} s."),
                        );
                        self.state = State::CoolingDown {
                            until: Instant::now() + Duration::from_secs(wait),
                        };
                    }
                    "running" if mirror::is_mirror_streaming_fast() => {
                        if !*saw_frames {
                            *saw_frames = true;
                            diag_log::record("mac_session", "first frame");
                        }
                        self.failures = 0;
                        self.title.clear();
                        self.detail.clear();
                    }
                    _ => {
                        if !title.is_empty() {
                            self.title = title;
                            self.detail = detail;
                        }
                        let _ = stage;
                    }
                }
            }
        }
    }

    fn resolve_manual(&mut self, manual: &str) -> Result<Option<String>, String> {
        if manual.is_empty() {
            return Ok(None);
        }
        if manual.parse::<std::net::IpAddr>().is_ok() {
            return Ok(Some(manual.to_string()));
        }
        let addrs: Vec<_> = (manual, 0u16)
            .to_socket_addrs()
            .map_err(|e| format!("Could not find {manual}: {e}"))?
            .collect();
        addrs
            .iter()
            .find(|a| a.is_ipv4())
            .or_else(|| addrs.first())
            .map(|a| Some(a.ip().to_string()))
            .ok_or_else(|| format!("Could not find {manual}."))
    }

    fn try_start(&mut self, transport: Transport, selected: &str, manual: &str, generation: u64) {
        let manual_ip = if transport == Transport::Wifi {
            match self.resolve_manual(manual) {
                Ok(ip) => ip,
                Err(e) => {
                    self.set_status("Wi-Fi address not found", &e);
                    self.state = State::CoolingDown {
                        until: Instant::now() + Duration::from_secs(5),
                    };
                    return;
                }
            }
        } else {
            None
        };
        let sel = (!selected.is_empty()).then_some(selected);
        match plan::plan_start(transport, sel, manual_ip.as_deref(), &self.usb, &self.wifi) {
            Plan::Wait { title, detail } => self.set_status(&title, &detail),
            Plan::SetupWifiOverUsb { udid } => {
                self.pair_wifi(&udid);
                if wifi::find_record(&udid).is_none() {
                    self.failures += 1;
                    self.state = State::CoolingDown {
                        until: Instant::now()
                            + Duration::from_secs(plan::retry_delay_secs(transport, self.failures)),
                    };
                }
            }
            Plan::StartUsb { udid } => {
                diag_log::record("mac_session", "start usb");
                let (name, model, _) = self.usb_info.get(&udid).cloned().unwrap_or_default();
                physical_stream::set_active_session_device_identity(
                    &udid,
                    (!name.is_empty()).then_some(name.as_str()),
                    (!model.is_empty()).then_some(model.as_str()),
                    None,
                );
                self.set_status("Connecting to your iPhone...", "Keep it unlocked.");
                let _ = mirror::start_real_physical_usb_screen(&udid);
                self.state = State::Streaming {
                    transport,
                    udid,
                    generation,
                    saw_frames: false,
                };
            }
            Plan::StartWifi { udid, ip } => {
                diag_log::record(
                    "mac_session",
                    &format!("start wifi (address {})", if ip.is_empty() { "from mDNS" } else { "known" }),
                );
                let meta = wifi::read_device_metadata_from_wifi_state(&udid);
                if !ip.is_empty() {
                    wifi::update_device_wifi_state(
                        &udid,
                        Some(true),
                        Some(&ip),
                        false,
                        None,
                        None,
                        false,
                        false,
                        None,
                    );
                }
                physical_stream::set_active_session_device_identity(
                    &udid,
                    (!meta.name.is_empty()).then_some(meta.name.as_str()),
                    (!meta.model.is_empty()).then_some(meta.model.as_str()),
                    (!meta.bluetooth_address.is_empty()).then_some(meta.bluetooth_address.as_str()),
                );
                let target = if ip.is_empty() { "the network".to_string() } else { ip.clone() };
                self.set_status(
                    "Connecting over Wi-Fi...",
                    &format!("Looking for your iPhone on {target}. Keep it unlocked."),
                );
                let _ = mirror::start_real_physical_wifi_lockdown_screen(&udid, &ip);
                self.state = State::Streaming {
                    transport,
                    udid,
                    generation,
                    saw_frames: false,
                };
            }
        }
    }

    /// Creates the Wi-Fi pair record over USB (needs the phone on the cable,
    /// unlocked, and not mirroring: the pairing cannot run during a session).
    fn pair_wifi(&mut self, selected: &str) {
        let udid = self
            .usb
            .iter()
            .find(|u| u.eq_ignore_ascii_case(selected))
            .or_else(|| self.usb.first())
            .cloned();
        let Some(udid) = udid else {
            self.wifi_note = "Plug the iPhone in with a cable to set up Wi-Fi.".into();
            return;
        };
        if matches!(self.state, State::Streaming { .. }) {
            self.stop_session("wifi pairing");
            self.state = State::Waiting;
        }
        self.set_status(
            "Setting up Wi-Fi...",
            "Keep the iPhone unlocked. If it asks, tap Trust.",
        );
        self.publish();
        diag_log::record("wifi_pair", "mac: pairing over usb");
        match wifi::prepare_wifi_over_usb(Some(&udid)) {
            Ok(res) => {
                diag_log::record("wifi_pair", &format!("mac: ok={} {}", res.ok, res.message_en));
                self.wifi_note = if res.ok {
                    "Wi-Fi is set up. You can unplug the cable.".into()
                } else {
                    res.message_en.clone()
                };
                self.last_wifi_probe = None;
            }
            Err(e) => {
                diag_log::record("wifi_pair", &format!("mac: failed: {e}"));
                eprintln!("iphone-link-mac: Wi-Fi setup failed: {e}");
                self.wifi_note = format!("Wi-Fi setup failed: {e}");
                self.set_status("Wi-Fi setup failed", &e);
            }
        }
    }

    fn publish(&mut self) {
        let (transport, manual) = {
            let d = self.shared.desired.lock().unwrap_or_else(|e| e.into_inner());
            (d.transport, d.manual_address.clone())
        };
        let (stage, progress) = {
            let g = mirror::mirror_runtime().lock().unwrap_or_else(|e| e.into_inner());
            (g.stage.clone(), g.stage_progress)
        };
        let (phase, active_udid, active_transport) = match &self.state {
            State::Stopped => (Phase::Stopped, String::new(), None),
            State::Waiting => (Phase::Waiting, String::new(), None),
            State::CoolingDown { .. } => (Phase::Error, String::new(), None),
            State::Streaming {
                transport,
                udid,
                saw_frames,
                ..
            } => (
                if *saw_frames && mirror::is_mirror_streaming_fast() {
                    Phase::Streaming
                } else {
                    Phase::Connecting
                },
                udid.clone(),
                Some(*transport),
            ),
        };
        let snap = Snapshot {
            phase,
            title: self.title.clone(),
            detail: self.detail.clone(),
            stage,
            stage_progress: progress,
            devices: self.device_rows(),
            transport: Some(transport),
            active_udid,
            active_transport,
            wifi_address: manual,
            wifi_note: self.wifi_note.clone(),
        };
        let changed = snap.phase != self.last.phase
            || snap.title != self.last.title
            || snap.detail != self.last.detail
            || snap.stage != self.last.stage
            || snap.stage_progress != self.last.stage_progress
            || snap.devices != self.last.devices
            || snap.transport != self.last.transport
            || snap.active_udid != self.last.active_udid
            || snap.wifi_address != self.last.wifi_address
            || snap.wifi_note != self.last.wifi_note;
        if changed {
            if let Ok(mut s) = self.shared.snapshot.lock() {
                *s = snap.clone();
            }
            (self.on_change)(&snap);
            self.last = snap;
        }
    }
}

/// The mirror runtime's user-facing state: phase, stage title/detail, error, stage.
fn runtime_state() -> (String, String, String, Option<String>, String) {
    let g = mirror::mirror_runtime()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    (
        g.phase.clone(),
        g.stage_title.clone(),
        g.stage_detail.clone(),
        g.error.clone(),
        g.stage.clone(),
    )
}
