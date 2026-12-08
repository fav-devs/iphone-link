//! The macOS window: finds the first USB iPhone through usbmuxd, starts the
//! CoreDevice screen stream, decodes it with VideoToolbox and shows it in a
//! Slint window. Mouse press/drag/release on the picture becomes touch, and
//! typed text goes to the phone as a hardware keyboard.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iphone_link_apple::hid::{self, KeyStep};
use iphone_link_apple::mirror::{self, BoundedNativeVideoQueue, NativeVideoEvent, NativeVideoSink};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

use std::cell::RefCell;
use std::rc::Rc;

use iphone_link_apple::diag_log;

use crate::geometry::{view_to_hid, view_to_hid_clamped, visible_crop};
use crate::plan::Transport;
use crate::session::{Controller, DeviceRow, Phase, Snapshot};
use crate::settings::{self, Settings};

thread_local! {
    /// Device rows behind the picker, owned by the UI thread.
    static SNAPSHOT_ROWS: RefCell<Vec<DeviceRow>> = RefCell::new(Vec::new());
}
use crate::vt_decoder::{DecodeError, VtHevcDecoder};

slint::slint! {
    #[edition = "1.19"]
    import { Button, LineEdit, ComboBox, Slider, CheckBox } from "std-widgets.slint";

    export component MainWindow inherits Window {
        title: "iPhone Link";
        preferred-width: 400px;
        preferred-height: 880px;
        min-width: 320px;
        min-height: 360px;
        background: #000000;

        in property <image> frame;
        in property <bool> has-frame: false;
        in property <string> status: "Plug in and unlock your iPhone";
        in property <string> detail: "Connect it to this Mac with a USB cable.";
        in-out property <bool> wifi: false;
        in-out property <string> address: "";
        in property <string> address-note: "";
        in property <[string]> device-names: [];
        in-out property <int> device-index: -1;
        in property <bool> running: true;
        in-out property <bool> audio-on: true;
        in-out property <bool> muted: false;
        in-out property <float> volume: 100;

        // kind: 0 = press, 1 = drag, 2 = release. Positions and size in logical px.
        callback pointer(int, length, length, length, length);
        callback key-text(string, bool) -> bool;
        callback set-wifi(bool);
        callback connect-address(string);
        callback pick-device(int);
        callback start-stop();
        callback pair-wifi();
        callback set-audio-on(bool);
        callback set-muted(bool);
        callback set-volume(float);

        VerticalLayout {
            Rectangle {
                background: #1c1c1e;
                VerticalLayout {
                    padding: 6px;
                    spacing: 4px;
                    HorizontalLayout {
                        spacing: 6px;
                        Button {
                            text: "Cable";
                            checkable: true;
                            checked: !root.wifi;
                            clicked => { root.wifi = false; root.set-wifi(false); }
                        }
                        Button {
                            text: "Wi-Fi";
                            checkable: true;
                            checked: root.wifi;
                            clicked => { root.wifi = true; root.set-wifi(true); }
                        }
                        ComboBox {
                            horizontal-stretch: 1;
                            model: root.device-names;
                            current-index <=> root.device-index;
                            selected => { root.pick-device(self.current-index); }
                        }
                        Button {
                            text: root.running ? "Stop" : "Start";
                            clicked => { root.start-stop(); }
                        }
                    }
                    if root.wifi: HorizontalLayout {
                        spacing: 6px;
                        addr := LineEdit {
                            horizontal-stretch: 1;
                            placeholder-text: "iPhone IP or Tailscale IP (empty = find it)";
                            text <=> root.address;
                            accepted(t) => { root.connect-address(t); }
                        }
                        Button {
                            text: "Connect";
                            clicked => { root.connect-address(root.address); }
                        }
                        Button {
                            text: "Set up Wi-Fi";
                            clicked => { root.pair-wifi(); }
                        }
                    }
                    HorizontalLayout {
                        spacing: 6px;
                        CheckBox {
                            text: "Sound on this Mac";
                            checked <=> root.audio-on;
                            toggled => { root.set-audio-on(self.checked); }
                        }
                        Button {
                            text: root.muted ? "Unmute" : "Mute";
                            enabled: root.audio-on;
                            clicked => { root.muted = !root.muted; root.set-muted(root.muted); }
                        }
                        Slider {
                            horizontal-stretch: 1;
                            enabled: root.audio-on;
                            minimum: 0;
                            maximum: 100;
                            value <=> root.volume;
                            changed(v) => { root.set-volume(v); }
                        }
                    }
                    if root.address-note != "": Text {
                        text: root.address-note;
                        color: #a0a0a0;
                        font-size: 11px;
                        wrap: word-wrap;
                    }
                }
            }

            Rectangle {
                vertical-stretch: 1;
                Image {
                    width: parent.width;
                    height: parent.height;
                    source: root.frame;
                    image-fit: contain;
                    visible: root.has-frame;
                }

                if !root.has-frame: VerticalLayout {
                    alignment: center;
                    padding: 24px;
                    spacing: 10px;
                    Text {
                        text: root.status;
                        color: #ffffff;
                        font-size: 18px;
                        horizontal-alignment: center;
                        wrap: word-wrap;
                    }
                    Text {
                        text: root.detail;
                        color: #a0a0a0;
                        font-size: 13px;
                        horizontal-alignment: center;
                        wrap: word-wrap;
                    }
                }

                keys := FocusScope {
                    key-pressed(event) => {
                        if (root.key-text(event.text, event.modifiers.control || event.modifiers.meta)) {
                            return accept;
                        }
                        return reject;
                    }

                    TouchArea {
                        pointer-event(event) => {
                            if (event.button == PointerEventButton.left) {
                                if (event.kind == PointerEventKind.down) {
                                    keys.focus();
                                    root.pointer(0, self.mouse-x, self.mouse-y, self.width, self.height);
                                } else if (event.kind == PointerEventKind.up || event.kind == PointerEventKind.cancel) {
                                    root.pointer(2, self.mouse-x, self.mouse-y, self.width, self.height);
                                }
                            }
                        }
                        moved => {
                            if (self.pressed) {
                                root.pointer(1, self.mouse-x, self.mouse-y, self.width, self.height);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Hands decoded frames to the UI thread, keeping only the newest one if the
/// UI falls behind.
struct FrameMailbox {
    latest: Mutex<Option<SharedPixelBuffer<Rgba8Pixel>>>,
    scheduled: AtomicBool,
}

impl FrameMailbox {
    fn post(self: &Arc<Self>, buf: SharedPixelBuffer<Rgba8Pixel>, ui: &slint::Weak<MainWindow>) {
        *self.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(buf);
        if self.scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        let me = self.clone();
        let _ = ui.upgrade_in_event_loop(move |ui| {
            me.scheduled.store(false, Ordering::Release);
            if let Some(buf) = me.latest.lock().unwrap_or_else(|e| e.into_inner()).take() {
                ui.set_frame(Image::from_rgba8(buf));
                ui.set_has_frame(true);
            }
        });
    }
}

fn set_status(ui: &slint::Weak<MainWindow>, status: &str, detail: &str) {
    let (status, detail) = (status.to_string(), detail.to_string());
    let _ = ui.upgrade_in_event_loop(move |ui| {
        ui.set_status(status.into());
        ui.set_detail(detail.into());
    });
}

fn clear_frame(ui: &slint::Weak<MainWindow>) {
    let _ = ui.upgrade_in_event_loop(|ui| {
        ui.set_has_frame(false);
        ui.set_frame(Image::default());
    });
}

/// Decodes `NativeVideoEvent`s from the mirror runtime and posts RGBA frames.
fn run_video_thread(queue: BoundedNativeVideoQueue, ui: slint::Weak<MainWindow>) {
    let mailbox = Arc::new(FrameMailbox {
        latest: Mutex::new(None),
        scheduled: AtomicBool::new(false),
    });
    let mut decoder = VtHevcDecoder::new();
    let mut coded = (0usize, 0usize);
    let mut last_keyframe_request: Option<Instant> = None;
    let mut last_error_log: Option<Instant> = None;
    loop {
        let Some(event) = queue.recv_timeout(Duration::from_millis(500)) else {
            continue;
        };
        match event {
            NativeVideoEvent::HevcConfig { width, height, .. } => {
                coded = (width as usize, height as usize);
            }
            NativeVideoEvent::HevcFrame { annex_b, trim, .. } => match decoder.decode(&annex_b) {
                Ok(Some(frame)) => {
                    let (bw, bh) = frame.size();
                    let crop = visible_crop(bw, bh, coded.0, coded.1, trim);
                    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(crop.w as u32, crop.h as u32);
                    if frame.copy_rgba(crop, buf.make_mut_bytes()) {
                        mailbox.post(buf, &ui);
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    let now = Instant::now();
                    if last_keyframe_request.map_or(true, |t| now - t > Duration::from_secs(1)) {
                        last_keyframe_request = Some(now);
                        mirror::request_live_pli();
                    }
                    if !matches!(err, DecodeError::NeedKeyframe)
                        && last_error_log.map_or(true, |t| now - t > Duration::from_secs(5))
                    {
                        last_error_log = Some(now);
                        eprintln!("iphone-link-mac: video decode: {err}");
                        set_status(&ui, "The video could not be decoded", &err.to_string());
                    }
                }
            },
            NativeVideoEvent::Stopped => {
                decoder.reset();
                clear_frame(&ui);
            }
            // H.264 events come from AirPlay, which this front end does not start.
            NativeVideoEvent::H264Avcc { .. } | NativeVideoEvent::H264Frame { .. } => {}
        }
    }
}

/// HID usage for keys that have no text of their own (Slint's key codes).
fn special_key_usage(text: &str) -> Option<u8> {
    match text {
        "\u{8}" => Some(0x2A),      // Backspace
        "\u{7f}" => Some(0x4C),     // Delete forward
        "\u{1b}" => Some(0x29),     // Escape
        "\u{F702}" => Some(0x50),   // Left arrow
        "\u{F703}" => Some(0x4F),   // Right arrow
        "\u{F700}" => Some(0x52),   // Up arrow
        "\u{F701}" => Some(0x51),   // Down arrow
        _ => None,
    }
}

fn send_key_text(text: &str, command_held: bool) -> bool {
    if command_held || text.is_empty() {
        return false;
    }
    if let Some(usage) = special_key_usage(text) {
        let steps = [
            KeyStep {
                keys: vec![usage],
                duration_ms: 20,
            },
            KeyStep {
                keys: vec![],
                duration_ms: 15,
            },
        ];
        hid::dispatch_physical_key_steps(&steps);
        return true;
    }
    let (steps, typed) = hid::generate_key_steps_for_text(text);
    if typed == 0 {
        return false;
    }
    hid::dispatch_physical_key_steps(&steps);
    true
}

/// Shows a supervisor snapshot in the window.
fn show_snapshot(ui: &MainWindow, snap: &Snapshot, rows: &RefCell<Vec<DeviceRow>>) {
    ui.set_running(snap.phase != Phase::Stopped);
    if !snap.title.is_empty() || snap.phase != Phase::Streaming {
        ui.set_status(snap.title.clone().into());
        ui.set_detail(snap.detail.clone().into());
    }
    if snap.phase != Phase::Streaming && snap.phase != Phase::Connecting {
        ui.set_has_frame(false);
    }
    let names: Vec<slint::SharedString> = snap
        .devices
        .iter()
        .map(|d| {
            let link = match (d.usb, d.wifi_paired, d.wifi_online) {
                (true, true, _) => "Cable, Wi-Fi ready",
                (true, false, _) => "Cable",
                (false, _, true) => "Wi-Fi",
                (false, _, false) => "Wi-Fi, not found",
            };
            format!("{} ({link})", d.name).into()
        })
        .collect();
    let idx = snap
        .devices
        .iter()
        .position(|d| !snap.active_udid.is_empty() && d.udid.eq_ignore_ascii_case(&snap.active_udid))
        .map(|i| i as i32)
        .unwrap_or(if names.is_empty() { -1 } else { ui.get_device_index().clamp(0, names.len() as i32 - 1) });
    ui.set_device_names(std::rc::Rc::new(slint::VecModel::from(names)).into());
    ui.set_device_index(idx);
    ui.set_address_note(snap.wifi_note.clone().into());
    *rows.borrow_mut() = snap.devices.clone();
}

pub fn run() -> Result<(), slint::PlatformError> {
    diag_log::set_echo_to_stderr(true);
    let data_dir = iphone_link_apple::app_paths::resolve_app_data_dir();
    eprintln!("iphone-link-mac: app data in {}", data_dir.display());
    let settings_file = settings::settings_path(&data_dir);
    let settings = Rc::new(RefCell::new(Settings::load_from(&settings_file)));
    let save_settings = {
        let settings = settings.clone();
        let file = settings_file.clone();
        move || {
            if let Err(e) = settings.borrow().save_to(&file) {
                eprintln!("iphone-link-mac: could not save settings: {e}");
            }
        }
    };

    // Wi-Fi pairing is set up over USB the first time a phone is mirrored on
    // the cable, as on Windows. Sound comes to the Mac unless turned off.
    {
        let st = settings.borrow();
        iphone_link_apple::airplay::set_coredevice_audio_to_pc(st.audio_enabled);
        iphone_link_apple::airplay::apply_live_audio_config(
            Some(u32::from(st.volume)),
            None,
            None,
            Some(st.audio_muted),
        );
    }
    iphone_link_apple::physical_stream::set_auto_wifi_setup_over_usb(true);

    let ui = MainWindow::new()?;

    let queue = BoundedNativeVideoQueue::default();
    let sink: Arc<dyn NativeVideoSink> = Arc::new(queue.clone());
    mirror::register_native_video_sink(Some(sink));

    {
        let weak = ui.as_weak();
        std::thread::Builder::new()
            .name("iphone-link-mac-video".into())
            .spawn(move || run_video_thread(queue, weak))
            .expect("spawn video thread");
    }
    let controller = {
        let st = settings.borrow();
        Controller::new(Transport::parse(&st.transport), &st.selected_udid, &st.wifi_address)
    };
    {
        let st = settings.borrow();
        ui.set_wifi(Transport::parse(&st.transport) == Transport::Wifi);
        ui.set_address(st.wifi_address.clone().into());
    }
    {
        let weak = ui.as_weak();
        controller.spawn(move |snap| {
            let snap = snap.clone();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                SNAPSHOT_ROWS.with(|rows| show_snapshot(&ui, &snap, rows));
            });
        });
    }
    {
        let c = controller.clone();
        let settings = settings.clone();
        let save = save_settings.clone();
        ui.on_set_wifi(move |on| {
            let t = if on { Transport::Wifi } else { Transport::Cable };
            settings.borrow_mut().transport = t.as_str().into();
            save();
            c.set_transport(t);
        });
    }
    {
        let c = controller.clone();
        let settings = settings.clone();
        let save = save_settings.clone();
        let weak = ui.as_weak();
        ui.on_connect_address(move |addr| {
            let Some(ui) = weak.upgrade() else { return };
            match c.connect_address(addr.as_str()) {
                Ok(()) => {
                    let mut st = settings.borrow_mut();
                    st.wifi_address = addr.trim().to_string();
                    st.transport = "wifi".into();
                    drop(st);
                    save();
                    ui.set_wifi(true);
                    ui.set_address_note(if addr.trim().is_empty() {
                        "Looking for the iPhone on this network.".into()
                    } else {
                        format!("Connecting to {}...", addr.trim()).into()
                    });
                }
                Err(e) => ui.set_address_note(e.into()),
            }
        });
    }
    {
        let c = controller.clone();
        let settings = settings.clone();
        let save = save_settings.clone();
        ui.on_pick_device(move |i| {
            let udid = SNAPSHOT_ROWS.with(|rows| rows.borrow().get(i as usize).map(|d| d.udid.clone()));
            if let Some(udid) = udid {
                settings.borrow_mut().selected_udid = udid.clone();
                save();
                c.select_device(&udid);
            }
        });
    }
    {
        let c = controller.clone();
        let weak = ui.as_weak();
        ui.on_start_stop(move || {
            let Some(ui) = weak.upgrade() else { return };
            if ui.get_running() {
                c.stop();
            } else {
                c.start();
            }
        });
    }
    {
        let c = controller.clone();
        ui.on_pair_wifi(move || c.pair_wifi_now());
    }
    {
        let st = settings.borrow();
        ui.set_audio_on(st.audio_enabled);
        ui.set_muted(st.audio_muted);
        ui.set_volume(f32::from(st.volume));
    }
    {
        let c = controller.clone();
        let settings = settings.clone();
        let save = save_settings.clone();
        ui.on_set_audio_on(move |on| {
            settings.borrow_mut().audio_enabled = on;
            save();
            diag_log::record("audio", if on { "mac: sound to this Mac on" } else { "mac: sound to this Mac off" });
            iphone_link_apple::airplay::set_coredevice_audio_to_pc(on);
            // The phone is asked for its sound when a session starts.
            c.restart();
        });
    }
    {
        let settings = settings.clone();
        let save = save_settings.clone();
        ui.on_set_muted(move |m| {
            settings.borrow_mut().audio_muted = m;
            save();
            iphone_link_apple::airplay::set_airplay_audio_muted(m);
        });
    }
    {
        let settings = settings.clone();
        let save = save_settings.clone();
        ui.on_set_volume(move |v| {
            let v = v.round().clamp(0.0, 100.0) as u8;
            settings.borrow_mut().volume = v;
            save();
            iphone_link_apple::airplay::apply_live_audio_config(Some(u32::from(v)), None, None, None);
        });
    }

    // A press that lands on the picture starts a touch; drags clamp to the
    // picture's edges; release lifts the finger. `touch` holds the last HID
    // point while a finger is down.
    let touch: std::rc::Rc<std::cell::Cell<Option<(u16, u16)>>> = Default::default();
    {
        let weak = ui.as_weak();
        ui.on_pointer(move |kind, x, y, w, h| {
            let Some(ui) = weak.upgrade() else { return };
            let size = ui.get_frame().size();
            let (fw, fh) = (size.width as f32, size.height as f32);
            match (kind, touch.get()) {
                (0, _) if ui.get_has_frame() => {
                    if let Some(p) = view_to_hid(x, y, w, h, fw, fh) {
                        touch.set(Some(p));
                        hid::dispatch_physical_touch(true, p.0, p.1);
                    }
                }
                (1, Some(_)) => {
                    if let Some(p) = view_to_hid_clamped(x, y, w, h, fw, fh) {
                        touch.set(Some(p));
                        hid::dispatch_physical_touch(true, p.0, p.1);
                    }
                }
                (2, Some(last)) => {
                    touch.set(None);
                    let p = view_to_hid_clamped(x, y, w, h, fw, fh).unwrap_or(last);
                    hid::dispatch_physical_touch(false, p.0, p.1);
                }
                _ => {}
            }
        });
    }
    ui.on_key_text(|text, command_held| send_key_text(text.as_str(), command_held));

    let result = ui.run();
    mirror::register_native_video_sink(None);
    let _ = mirror::global_stop_screen();
    result
}
