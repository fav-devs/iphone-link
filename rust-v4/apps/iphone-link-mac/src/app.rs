//! The macOS window. The supervisor (`session.rs`) finds the iPhone and runs
//! the stream; the video thread (`video.rs`) decodes and turns frames upright;
//! this file shows them and turns mouse, trackpad and keyboard input into
//! iPhone touches, swipes, keys and buttons.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iphone_link_apple::mirror::{self, BoundedNativeVideoQueue, NativeVideoSink};
use iphone_link_apple::{diag_log, hid};
use slint::{ComponentHandle, Image};

use crate::geometry::{shown_norm_to_hid, view_to_norm, view_to_norm_clamped};
use crate::keys::{self, KeyAction, Mods};
use crate::plan::Transport;
use crate::scroll::ScrollGesture;
use crate::session::{Controller, DeviceRow, Phase, Snapshot};
use crate::settings::{self, Settings};
use crate::video::{self, Frame, Rotation};

thread_local! {
    /// Device rows behind the picker, owned by the UI thread.
    static SNAPSHOT_ROWS: RefCell<Vec<DeviceRow>> = RefCell::new(Vec::new());
}

slint::slint! {
    #[edition = "1.19"]
    import { Button, LineEdit, ComboBox, Slider, CheckBox } from "std-widgets.slint";

    export component MainWindow inherits Window {
        title: "iPhone Link";
        preferred-width: 420px;
        preferred-height: 900px;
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
        in-out property <bool> auto-rotate: true;

        // kind: 0 = press, 1 = drag, 2 = release. Positions and size in logical px.
        callback pointer(int, length, length, length, length);
        callback scrolled(length, length, length, length, length, length);
        // text, command, option, control, shift
        callback key(string, bool, bool, bool, bool) -> bool;
        callback set-wifi(bool);
        callback connect-address(string);
        callback pick-device(int);
        callback start-stop();
        callback pair-wifi();
        callback set-audio-on(bool);
        callback set-muted(bool);
        callback set-volume(float);
        callback button(string);
        callback rotate();
        callback set-auto-rotate(bool);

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
                        LineEdit {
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
                    HorizontalLayout {
                        spacing: 4px;
                        Button { text: "Home"; clicked => { root.button("home"); } }
                        Button { text: "Apps"; clicked => { root.button("recent"); } }
                        Button { text: "Lock"; clicked => { root.button("lock"); } }
                        Button { text: "Vol -"; clicked => { root.button("volume-down"); } }
                        Button { text: "Vol +"; clicked => { root.button("volume-up"); } }
                        Button { text: "Rotate"; clicked => { root.rotate(); } }
                        CheckBox {
                            text: "Auto";
                            checked <=> root.auto-rotate;
                            toggled => { root.set-auto-rotate(self.checked); }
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
                    init => { self.focus(); }
                    key-pressed(event) => {
                        // On macOS Slint reports Command as `control` and Control as `meta`.
                        if (root.key(event.text, event.modifiers.control, event.modifiers.alt,
                                     event.modifiers.meta, event.modifiers.shift)) {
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
                        scroll-event(event) => {
                            root.scrolled(self.mouse-x, self.mouse-y, event.delta-x, event.delta-y,
                                          self.width, self.height);
                            return accept;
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
    latest: Mutex<Option<Frame>>,
    scheduled: AtomicBool,
}

/// What the UI shows, for mapping input back to the phone.
#[derive(Default)]
struct Shown {
    rotation: Cell<u32>,
    landscape: Cell<Option<bool>>,
}

thread_local! {
    static SHOWN: Shown = Shown::default();
}

impl FrameMailbox {
    fn post(self: &Arc<Self>, frame: Frame, ui: &slint::Weak<MainWindow>) {
        *self.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(frame);
        if self.scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        let me = self.clone();
        let _ = ui.upgrade_in_event_loop(move |ui| {
            me.scheduled.store(false, Ordering::Release);
            if let Some(f) = me.latest.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let landscape = f.pixels.width() > f.pixels.height();
                SHOWN.with(|s| {
                    s.rotation.set(f.rotation);
                    let before = s.landscape.replace(Some(landscape));
                    if before.is_some() && before != Some(landscape) {
                        turn_window(&ui, landscape);
                    }
                });
                ui.set_frame(Image::from_rgba8(f.pixels));
                ui.set_has_frame(true);
            }
        });
    }
}

/// Swaps the window between portrait and landscape shape when the picture
/// turns: the video area's width and height trade places, the toolbar keeps
/// its height.
fn turn_window(ui: &MainWindow, landscape: bool) {
    const TOOLBAR: f32 = 140.0;
    let win = ui.window();
    let size = win.size().to_logical(win.scale_factor());
    let video_w = size.width;
    let video_h = (size.height - TOOLBAR).max(1.0);
    if (video_w > video_h) == landscape {
        return;
    }
    win.set_size(slint::LogicalSize::new(video_h.max(320.0), video_w.max(200.0) + TOOLBAR));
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
        .unwrap_or(if names.is_empty() {
            -1
        } else {
            ui.get_device_index().clamp(0, names.len() as i32 - 1)
        });
    ui.set_device_names(Rc::new(slint::VecModel::from(names)).into());
    ui.set_device_index(idx);
    ui.set_address_note(snap.wifi_note.clone().into());
    *rows.borrow_mut() = snap.devices.clone();
}

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn send_finger(down: bool, nx: f32, ny: f32) {
    let rot = SHOWN.with(|s| s.rotation.get());
    let (x, y) = shown_norm_to_hid(nx, ny, rot);
    hid::dispatch_physical_touch(down, x, y);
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
    let rotation = Rotation::new(settings.borrow().auto_rotate);

    let queue = BoundedNativeVideoQueue::default();
    let sink: Arc<dyn NativeVideoSink> = Arc::new(queue.clone());
    mirror::register_native_video_sink(Some(sink));

    {
        let mailbox = Arc::new(FrameMailbox {
            latest: Mutex::new(None),
            scheduled: AtomicBool::new(false),
        });
        let w_frame = ui.as_weak();
        let w_err = ui.as_weak();
        let w_stop = ui.as_weak();
        video::spawn(
            queue,
            rotation.clone(),
            move |f| mailbox.post(f, &w_frame),
            move |err| {
                let err = err.to_string();
                let _ = w_err.upgrade_in_event_loop(move |ui| {
                    ui.set_status("The video could not be decoded".into());
                    ui.set_detail(err.into());
                });
            },
            move || {
                let _ = w_stop.upgrade_in_event_loop(|ui| {
                    ui.set_has_frame(false);
                    ui.set_frame(Image::default());
                });
            },
        );
    }

    let controller = {
        let st = settings.borrow();
        Controller::new(Transport::parse(&st.transport), &st.selected_udid, &st.wifi_address)
    };
    {
        let st = settings.borrow();
        ui.set_wifi(Transport::parse(&st.transport) == Transport::Wifi);
        ui.set_address(st.wifi_address.clone().into());
        ui.set_audio_on(st.audio_enabled);
        ui.set_muted(st.audio_muted);
        ui.set_volume(f32::from(st.volume));
        ui.set_auto_rotate(st.auto_rotate);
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

    // Connection controls.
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
                    {
                        let mut st = settings.borrow_mut();
                        st.wifi_address = addr.trim().to_string();
                        st.transport = "wifi".into();
                    }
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

    // Sound.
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

    // Buttons and rotation.
    {
        let rot = rotation.clone();
        ui.on_button(move |name| crate::input::press(name.as_str(), &rot));
    }
    {
        let rot = rotation.clone();
        ui.on_rotate(move || {
            rot.toggle_by_hand();
            mirror::request_live_pli();
        });
    }
    {
        let rot = rotation.clone();
        let settings = settings.clone();
        let save = save_settings.clone();
        ui.on_set_auto_rotate(move |on| {
            settings.borrow_mut().auto_rotate = on;
            save();
            rot.set_auto(on);
            mirror::request_live_pli();
        });
    }

    // Touch: a press on the picture starts a touch; drags clamp to the
    // picture's edges; release lifts the finger.
    let touch: Rc<Cell<Option<(f32, f32)>>> = Default::default();
    let scroll: Rc<RefCell<ScrollGesture>> = Default::default();
    {
        let weak = ui.as_weak();
        let touch = touch.clone();
        let scroll = scroll.clone();
        ui.on_pointer(move |kind, x, y, w, h| {
            let Some(ui) = weak.upgrade() else { return };
            let size = ui.get_frame().size();
            let (fw, fh) = (size.width as f32, size.height as f32);
            match (kind, touch.get()) {
                (0, _) if ui.get_has_frame() => {
                    if let Some(f) = scroll.borrow_mut().cancel() {
                        send_finger(false, f.nx, f.ny);
                    }
                    if let Some(p) = view_to_norm(x, y, w, h, fw, fh) {
                        touch.set(Some(p));
                        send_finger(true, p.0, p.1);
                    }
                }
                (1, Some(_)) => {
                    if let Some(p) = view_to_norm_clamped(x, y, w, h, fw, fh) {
                        touch.set(Some(p));
                        send_finger(true, p.0, p.1);
                    }
                }
                (2, Some(last)) => {
                    touch.set(None);
                    let p = view_to_norm_clamped(x, y, w, h, fw, fh).unwrap_or(last);
                    send_finger(false, p.0, p.1);
                }
                _ => {}
            }
        });
    }

    // Scroll wheel and trackpad: a finger that follows the scroll.
    {
        let weak = ui.as_weak();
        let touch = touch.clone();
        let scroll = scroll.clone();
        let settings = settings.clone();
        ui.on_scrolled(move |x, y, dx, dy, w, h| {
            let Some(ui) = weak.upgrade() else { return };
            if !ui.get_has_frame() || touch.get().is_some() {
                return;
            }
            let size = ui.get_frame().size();
            let (fw, fh) = (size.width as f32, size.height as f32);
            let Some(r) = crate::geometry::fit_rect(w, h, fw, fh) else { return };
            let at = view_to_norm_clamped(x, y, w, h, fw, fh).unwrap_or((0.5, 0.5));
            let speed = settings.borrow().scroll_speed;
            for f in scroll.borrow_mut().on_scroll(at, dx, dy, r.w, r.h, speed, now_ms()) {
                send_finger(f.down, f.nx, f.ny);
            }
        });
    }
    let scroll_timer = slint::Timer::default();
    {
        let scroll = scroll.clone();
        scroll_timer.start(slint::TimerMode::Repeated, Duration::from_millis(16), move || {
            if let Some(f) = scroll.borrow_mut().on_tick(now_ms()) {
                send_finger(false, f.nx, f.ny);
            }
        });
    }

    // Keyboard: modifiers go straight through; Cmd+Q / Cmd+W stay with the Mac.
    {
        let weak = ui.as_weak();
        ui.on_key(move |text, command, option, control, shift| {
            let mods = Mods {
                command,
                option,
                control,
                shift,
            };
            match keys::map_key(text.as_str(), mods) {
                KeyAction::Send(steps) => {
                    crate::input::send_key_steps(&steps);
                    true
                }
                KeyAction::Ignore => true,
                KeyAction::MacQuit => {
                    let _ = slint::quit_event_loop();
                    true
                }
                KeyAction::MacCloseWindow => {
                    if let Some(ui) = weak.upgrade() {
                        let _ = ui.hide();
                    }
                    let _ = slint::quit_event_loop();
                    true
                }
                KeyAction::Pass => false,
            }
        });
    }

    let result = ui.run();
    drop(scroll_timer);
    mirror::register_native_video_sink(None);
    let _ = mirror::global_stop_screen();
    result
}
