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

use crate::geometry::{view_to_hid, view_to_hid_clamped, visible_crop};
use crate::vt_decoder::{DecodeError, VtHevcDecoder};

slint::slint! {
    #[edition = "1.19"]
    export component MainWindow inherits Window {
        title: "iPhone Link";
        preferred-width: 400px;
        preferred-height: 840px;
        min-width: 200px;
        min-height: 300px;
        background: #000000;

        in property <image> frame;
        in property <bool> has-frame: false;
        in property <string> status: "Plug in and unlock your iPhone";
        in property <string> detail: "Connect it to this Mac with a USB cable.";

        // kind: 0 = press, 1 = drag, 2 = release. Positions and size in logical px.
        callback pointer(int, length, length, length, length);
        callback key-text(string, bool) -> bool;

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

/// UDID of the first iPhone that usbmuxd reports on USB.
fn first_usb_udid() -> Option<String> {
    iphone_link_apple::link::block_on(async {
        let mut mux = iphone_link_apple::link::usbmux().await.ok()?;
        let devices = mux.get_devices().await.ok()?;
        devices
            .into_iter()
            .find(|d| d.connection_type == idevice::usbmuxd::Connection::Usb)
            .map(|d| d.udid)
    })
}

/// Snapshot of the mirror runtime's user-facing state.
fn runtime_state() -> (String, String, String, Option<String>) {
    let g = mirror::mirror_runtime()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    (
        g.phase.clone(),
        g.stage_title.clone(),
        g.stage_detail.clone(),
        g.error.clone(),
    )
}

/// Waits for a USB iPhone, starts mirroring, reports progress, and starts over
/// after the stream ends.
fn run_supervisor(ui: slint::Weak<MainWindow>) {
    enum State {
        Waiting,
        Streaming,
        CoolingDown(Instant),
    }
    let mut state = State::Waiting;
    loop {
        match state {
            State::Waiting => match first_usb_udid() {
                Some(udid) => {
                    set_status(&ui, "Connecting to your iPhone...", "Keep it unlocked.");
                    let _ = mirror::start_real_physical_usb_screen(&udid);
                    state = State::Streaming;
                }
                None => set_status(
                    &ui,
                    "Plug in and unlock your iPhone",
                    "Connect it to this Mac with a USB cable.",
                ),
            },
            State::Streaming => {
                let (phase, title, detail, error) = runtime_state();
                match phase.as_str() {
                    "error" | "idle" => {
                        clear_frame(&ui);
                        let why = error.unwrap_or(detail);
                        set_status(&ui, "Connection lost", &why);
                        state = State::CoolingDown(Instant::now() + Duration::from_secs(3));
                    }
                    "running" => {}
                    _ => {
                        if !title.is_empty() {
                            set_status(&ui, &title, &detail);
                        }
                    }
                }
            }
            State::CoolingDown(until) => {
                if Instant::now() >= until {
                    state = State::Waiting;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(700));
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

pub fn run() -> Result<(), slint::PlatformError> {
    // Stage one: video and touch only. Sound stays on the phone and no Wi-Fi
    // pairing is set up behind the user's back.
    iphone_link_apple::airplay::set_coredevice_audio_to_pc(false);
    iphone_link_apple::physical_stream::set_auto_wifi_setup_over_usb(false);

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
    {
        let weak = ui.as_weak();
        std::thread::Builder::new()
            .name("iphone-link-mac-supervisor".into())
            .spawn(move || run_supervisor(weak))
            .expect("spawn supervisor thread");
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
