//! The macOS window: the Windows app's UI (`main_window.slint`, with its
//! `host-video` mode on: the video is a Slint Image in the hole and input on
//! it comes here) wired to the Mac supervisor (`session.rs`), the
//! video thread (`video.rs`) and the shared HID code.
//!
//! Only what the Mac supports is wired. Windows-only controls (tray, updater,
//! OCR, stealth, Bluetooth audio, AirPlay H.264, driver repair, edge crop,
//! immersive mode, phone window) do nothing here.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iphone_link_apple::mirror::{self, BoundedNativeVideoQueue, NativeVideoSink};
use iphone_link_apple::{airplay, diag_log, hid};
use slint::{ComponentHandle, Image, SharedString, VecModel};

use crate::geometry::{shown_norm_to_hid, view_to_norm, view_to_norm_clamped};
use crate::keys::{self, KeyAction, Mods};
use crate::plan::Transport;
use crate::scroll::ScrollGesture;
use crate::session::{Controller, Phase, Snapshot};
use crate::settings::{self, Settings};
use crate::ui_model::{self, DeviceRow};
use crate::video::{self, Frame, Rotation};

slint::include_modules!();

/// UI-thread state behind the window.
#[derive(Default)]
struct UiState {
    rows: RefCell<Vec<DeviceRow>>,
    phase: Cell<Phase>,
    /// Rotation the shown frame was drawn with.
    rotation: Cell<u32>,
    /// Size of the shown frame.
    frame_size: Cell<(u32, u32)>,
    landscape: Cell<bool>,
    /// Frame size the video hole was last placed for.
    laid_out_for: Cell<(u32, u32)>,
    frames_this_second: Cell<u32>,
    /// A touch in progress (normalized position).
    touch: Cell<Option<(f32, f32)>>,
    scroll: RefCell<ScrollGesture>,
}

type FrameSink = Box<dyn Fn(&MainWindow, Frame)>;
type SnapshotSink = Box<dyn Fn(&MainWindow, &Snapshot)>;

thread_local! {
    /// Puts a decoded frame on screen (UI thread only).
    static SHOW_FRAME: RefCell<Option<FrameSink>> = RefCell::new(None);
    /// Shows a supervisor snapshot (UI thread only).
    static SHOW_SNAPSHOT: RefCell<Option<SnapshotSink>> = RefCell::new(None);
}

/// Hands decoded frames to the UI thread, keeping only the newest one if the
/// UI falls behind.
struct FrameMailbox {
    latest: Mutex<Option<Frame>>,
    scheduled: AtomicBool,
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
            let Some(f) = me.latest.lock().unwrap_or_else(|e| e.into_inner()).take() else {
                return;
            };
            SHOW_FRAME.with(|s| {
                if let Some(show) = s.borrow().as_ref() {
                    show(&ui, f);
                }
            });
        });
    }
}

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

fn send_finger(st: &UiState, down: bool, nx: f32, ny: f32) {
    let (x, y) = shown_norm_to_hid(nx, ny, st.rotation.get());
    hid::dispatch_physical_touch(down, x, y);
}

/// Resizes the window for the orientation and the drawer (not in full
/// screen), like the Windows app.
fn fit_window(ui: &MainWindow) {
    if ui.get_is_fullscreen() {
        return;
    }
    let (w, h) = ui_model::window_size(ui.get_drawer_open(), ui.get_is_landscape());
    ui.window().set_size(slint::LogicalSize::new(w, h));
}

/// Puts the video hole where the stage is, for the window's current size.
/// Returns the window size it used.
fn layout(ui: &MainWindow, st: &UiState) -> (f32, f32) {
    let win = ui.window();
    let size = win.size().to_logical(win.scale_factor());
    let (fw, fh) = st.frame_size.get();
    let (x, y, w, h) = ui_model::video_hole(size.width, size.height, ui.get_drawer_animated_w(), fw as f32, fh as f32);
    ui.set_video_hole_x(x);
    ui.set_video_hole_y(y);
    ui.set_video_hole_w(w);
    ui.set_video_hole_h(h);
    (size.width, size.height)
}

fn set_drawer(ui: &MainWindow, open: bool) {
    ui.set_drawer_open(open);
    ui.set_drawer_animated_w(if open { ui_model::DRAWER_W } else { 0.0 });
    ui.set_drawer_slide_progress(if open { 1.0 } else { 0.0 });
    fit_window(ui);
}

/// Shows a supervisor snapshot in the window.
fn show_snapshot(ui: &MainWindow, st: &UiState, snap: &Snapshot, selected: &str) {
    st.phase.set(snap.phase);
    let streaming = snap.phase == Phase::Streaming;
    let connecting = snap.phase == Phase::Connecting;
    ui.set_phase(ss(ui_model::ui_phase(streaming, connecting)));
    ui.set_stage(ss(if streaming { "streaming" } else { snap.stage.as_str() }));
    ui.set_stage_progress(i32::from(snap.stage_progress));
    ui.set_stage_title(ss(&snap.title));
    ui.set_stage_detail(ss(&snap.detail));
    ui.set_connecting_detail(ss(&snap.detail));
    if !streaming && !connecting {
        ui.set_first_frame_ready(false);
    }
    ui.set_video_layer_active((streaming || connecting) && ui.get_first_frame_ready());
    ui.set_error_text(ss(if snap.phase == Phase::Error { snap.detail.as_str() } else { "" }));
    if let Some(t) = snap.transport {
        ui.set_transport_tab(ss(t.as_str()));
    }

    let lp = ui_model::launchpad(&snap.devices, selected, &snap.active_udid);
    let cards: Vec<DeviceCardItem> = lp
        .cards
        .iter()
        .map(|c| DeviceCardItem {
            udid: ss(&c.udid),
            name: ss(&c.name),
            model: ss(&c.line),
            transport_badge: ss(c.badge),
            online: c.online,
            selected: c.selected,
        })
        .collect();
    ui.set_devices(Rc::new(VecModel::from(cards)).into());
    ui.set_selected_udid(ss(&lp.selected_udid));
    ui.set_device_model_name(ss(&lp.model_name));
    ui.set_device_title(ss(&lp.hero_title));
    ui.set_device_subtitle(ss("Unlock the iPhone, then press Start mirroring."));
    ui.set_device_pill_title(ss(&lp.pill_title));
    ui.set_device_pill_detail(ss(&lp.pill_detail));
    ui.set_device_ready(lp.ready);
    ui.set_scanning(snap.devices.is_empty() && snap.phase != Phase::Stopped);
    ui.set_status_pill(ss(if streaming { "Mirroring" } else { lp.status_pill.as_str() }));
    ui.set_status_pill_compact(ss(&lp.status_pill));
    ui.set_wifi_status_text(ss(if snap.wifi_note.is_empty() {
        lp.wifi_text.as_str()
    } else {
        snap.wifi_note.as_str()
    }));
    if !snap.wifi_note.is_empty() {
        ui.set_wifi_ip_status(ss(&snap.wifi_note));
    }
    *st.rows.borrow_mut() = snap.devices.clone();
}

/// The Connect page's checks, from what the Mac can see.
fn diagnostics(st: &UiState) -> Vec<DiagRow> {
    let rows = st.rows.borrow();
    let usbmuxd = std::path::Path::new("/var/run/usbmuxd").exists();
    let usb = rows.iter().any(|r| r.usb);
    let paired = rows.iter().any(|r| r.wifi_paired);
    let online = rows.iter().any(|r| r.wifi_online);
    let streaming = st.phase.get() == Phase::Streaming;
    let row = |label: &str, ok: bool, yes: &str, no: &str| DiagRow {
        label: ss(label),
        status: ss(if ok { yes } else { no }),
        ok,
    };
    vec![
        row("usbmuxd", usbmuxd, "Running", "Not found"),
        row("iPhone on USB", usb, "Connected", "Not connected"),
        row("Wi-Fi pairing", paired, "Set up", "Not set up"),
        row("iPhone on Wi-Fi", online, "Found", "Not found"),
        row("Screen stream", streaming, "Running", "Stopped"),
    ]
}

fn audio_ui(ui: &MainWindow) {
    let snap = airplay::get_airplay_audio_snapshot();
    let to_mac = ui.get_audio_pc_active();
    let streaming = ui.get_phase() == "running";
    let state = ui_model::audio_state(to_mac, ui.get_audio_muted(), streaming, snap.active);
    ui.set_audio_live_state(ss(state));
    ui.set_audio_live_active(snap.active);
    ui.set_airplay_audio_active(snap.active);
    ui.set_airplay_audio_telemetry(ss(if snap.active {
        format!("{} Hz · {} packets", snap.sample_rate, snap.decoded_packets)
    } else {
        "Standby".to_string()
    }));
    ui.set_audio_status_banner(ss(match state {
        "device" => "Sound plays on the iPhone",
        "muted" => "Muted on this Mac",
        "active" => "iPhone sound is playing on this Mac",
        "connecting" => "Waiting for the iPhone's sound",
        _ => "Mac sound ready (turns on when mirroring)",
    }));
}

/// The Mac clipboard's text.
pub(crate) fn pbpaste() -> String {
    std::process::Command::new("/usr/bin/pbpaste")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// Puts text on the Mac clipboard.
pub(crate) fn pbcopy(text: &str) -> bool {
    use std::io::Write;
    let Ok(mut child) = std::process::Command::new("/usr/bin/pbcopy")
        .stdin(std::process::Stdio::piped())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

/// Opens a web link or a folder in the default app.
pub(crate) fn open_url(url: &str) {
    let url = url.trim();
    if url.starts_with("http://") || url.starts_with("https://") || url.starts_with('/') {
        let _ = std::process::Command::new("/usr/bin/open").arg(url).spawn();
    }
}

/// Runs a key action from either key path. Returns whether it was used.
fn run_key_action(ui: &slint::Weak<MainWindow>, action: KeyAction) -> bool {
    match action {
        KeyAction::Send(steps) => {
            crate::input::send_key_steps(&steps);
            true
        }
        KeyAction::Ignore => true,
        KeyAction::MacQuit | KeyAction::MacCloseWindow => {
            if let Some(ui) = ui.upgrade() {
                let _ = ui.hide();
            }
            let _ = slint::quit_event_loop();
            true
        }
        KeyAction::Pass => false,
    }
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

    // Sound comes to the Mac unless turned off; Wi-Fi pairing is set up over
    // USB the first time a phone is mirrored on the cable, as on Windows.
    {
        let st = settings.borrow();
        airplay::set_coredevice_audio_to_pc(st.audio_enabled);
        airplay::apply_live_audio_config(
            Some(u32::from(st.volume)),
            Some(st.audio_buffer.as_str()),
            Some(st.lip_sync),
            Some(st.audio_muted),
        );
    }
    iphone_link_apple::physical_stream::set_auto_wifi_setup_over_usb(true);

    let ui = MainWindow::new()?;
    // The Mac draws the video itself, in a normal framed window.
    ui.set_host_video(true);
    let state = Rc::new(UiState::default());
    let rotation = Rotation::new(settings.borrow().auto_rotate);

    {
        let st = settings.borrow();
        ui.set_dark_mode(st.dark_mode);
        ui.set_transport_tab(ss(Transport::parse(&st.transport).as_str()));
        ui.set_wifi_manual_ip(ss(&st.wifi_address));
        ui.set_audio_pc_active(st.audio_enabled);
        ui.set_audio_muted(st.audio_muted);
        ui.set_airplay_volume(i32::from(st.volume));
        ui.set_airplay_buffer(ss(&st.audio_buffer));
        ui.set_airplay_lip_sync(st.lip_sync);
        ui.set_auto_rotate(st.auto_rotate);
        ui.set_trackpad_speed(st.scroll_speed as i32);
        ui.set_tilt_mode(ss(&st.tilt_mode));
        ui.set_update_status_text(ss(format!("iPhone Link for Mac v{}", env!("CARGO_PKG_VERSION"))));
        ui.set_latest_version(ss(env!("CARGO_PKG_VERSION")));
        ui.set_auto_check_update(false);
    }

    // Frames from the video thread.
    {
        let state = state.clone();
        let show: FrameSink = Box::new(move |ui, f| {
            let (w, h) = (f.pixels.width(), f.pixels.height());
            state.rotation.set(f.rotation);
            state.frame_size.set((w, h));
            state.frames_this_second.set(state.frames_this_second.get() + 1);
            let landscape = w > h;
            if landscape != state.landscape.get() {
                state.landscape.set(landscape);
                ui.set_is_landscape(landscape);
                fit_window(ui);
            }
            ui.set_rotation_deg(f.rotation as i32);
            if state.frame_size.get() != state.laid_out_for.get() {
                state.laid_out_for.set(state.frame_size.get());
                layout(ui, &state);
            }
                        ui.set_host_video_frame(Image::from_rgba8(f.pixels));
            if !ui.get_first_frame_ready() {
                ui.set_first_frame_ready(true);
                diag_log::record("mac_ui", &format!("first frame shown {w}x{h}"));
            }
            let phase = state.phase.get();
            ui.set_video_layer_active(phase == Phase::Streaming || phase == Phase::Connecting);
        });
        SHOW_FRAME.with(|s| *s.borrow_mut() = Some(show));
    }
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
                    ui.set_stage_title(ss("The video could not be decoded"));
                    ui.set_stage_detail(ss(err));
                });
            },
            move || {
                let _ = w_stop.upgrade_in_event_loop(|ui| {
                    ui.set_first_frame_ready(false);
                    ui.set_video_layer_active(false);
                    ui.set_host_video_frame(Image::default());
                });
            },
        );
    }

    // Supervisor.
    let controller = {
        let st = settings.borrow();
        Controller::new(Transport::parse(&st.transport), &st.selected_udid, &st.wifi_address)
    };
    {
        let state = state.clone();
        let settings = settings.clone();
        let show: SnapshotSink = Box::new(move |ui, snap| {
            let selected = settings.borrow().selected_udid.clone();
            show_snapshot(ui, &state, snap, &selected);
        });
        SHOW_SNAPSHOT.with(|s| *s.borrow_mut() = Some(show));
        let weak = ui.as_weak();
        controller.spawn(move |snap| {
            let snap = snap.clone();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                SHOW_SNAPSHOT.with(|s| {
                    if let Some(show) = s.borrow().as_ref() {
                        show(&ui, &snap);
                    }
                });
            });
        });
    }

    // Window.
    {
        let weak = ui.as_weak();
        ui.on_minimize_window(move || {
            if let Some(ui) = weak.upgrade() {
                ui.window().set_minimized(true);
            }
        });
        let weak = ui.as_weak();
        ui.on_hide_to_tray(move || {
            if let Some(ui) = weak.upgrade() {
                ui.window().set_minimized(true);
            }
        });
        ui.on_close_window(|| {
            let _ = slint::quit_event_loop();
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_toggle_fullscreen(move || {
            let Some(ui) = weak.upgrade() else { return };
            let fs = !ui.get_is_fullscreen();
            ui.set_is_fullscreen(fs);
            ui.window().set_fullscreen(fs);
            if !fs {
                fit_window(&ui);
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_toggle_drawer(move || {
            if let Some(ui) = weak.upgrade() {
                let open = !ui.get_drawer_open();
                set_drawer(&ui, open);
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_reset_window_size(move || {
            if let Some(ui) = weak.upgrade() {
                if ui.get_is_fullscreen() {
                    ui.set_is_fullscreen(false);
                    ui.window().set_fullscreen(false);
                }
                fit_window(&ui);
            }
        });
    }
    {
        let weak = ui.as_weak();
        let settings = settings.clone();
        let save = save_settings.clone();
        let apply = Rc::new(move |dark: bool| {
            if let Some(ui) = weak.upgrade() {
                ui.set_dark_mode(dark);
            }
            settings.borrow_mut().dark_mode = dark;
            save();
        });
        let weak = ui.as_weak();
        let a = apply.clone();
        ui.on_toggle_theme(move || {
            if let Some(ui) = weak.upgrade() {
                a(!ui.get_dark_mode());
            }
        });
        ui.on_set_theme(move |dark| apply(dark));
    }
    {
        let weak = ui.as_weak();
        ui.on_set_fit_mode(move |m| {
            if let Some(ui) = weak.upgrade() {
                ui.set_fit_mode(m);
            }
        });
        let weak = ui.as_weak();
        ui.on_set_device_profile(move |p| {
            if let Some(ui) = weak.upgrade() {
                ui.set_device_profile(p);
            }
        });
    }
    // Not on the Mac: these stay off.
    {
        let weak = ui.as_weak();
        ui.on_set_immersive(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.set_immersive(false);
            }
        });
        let weak = ui.as_weak();
        ui.on_set_phone_window(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.set_phone_window(false);
            }
        });
        let weak = ui.as_weak();
        ui.on_set_zoom_to_fill(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.set_zoom_to_fill(false);
            }
        });
    }

    // Connection.
    {
        let c = controller.clone();
        let settings = settings.clone();
        let save = save_settings.clone();
        let weak = ui.as_weak();
        ui.on_set_transport(move |t| {
            let t = Transport::parse(t.as_str());
            if let Some(ui) = weak.upgrade() {
                ui.set_transport_tab(ss(t.as_str()));
            }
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
        ui.on_select_device(move |udid| {
            if let Some(ui) = weak.upgrade() {
                ui.set_selected_udid(udid.clone());
            }
            settings.borrow_mut().selected_udid = udid.to_string();
            save();
            c.select_device(udid.as_str());
        });
    }
    {
        let c = controller.clone();
        ui.on_start_mirror(move || c.start());
        let c = controller.clone();
        ui.on_stop_mirror(move || c.stop());
        let c = controller.clone();
        ui.on_restart_mirror(move || c.restart());
        let c = controller.clone();
        ui.on_scan_devices(move || c.rescan());
        let c = controller.clone();
        ui.on_scan_wifi(move || c.rescan());
        let c = controller.clone();
        ui.on_pair_wifi(move || c.pair_wifi_now());
    }
    {
        let weak = ui.as_weak();
        let c = controller.clone();
        ui.on_clear_error(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_error_text(ss(""));
            }
            c.start();
        });
    }
    {
        let c = controller.clone();
        let settings = settings.clone();
        let save = save_settings.clone();
        let weak = ui.as_weak();
        ui.on_connect_wifi_ip(move |addr| {
            let Some(ui) = weak.upgrade() else { return };
            match c.connect_address(addr.as_str()) {
                Ok(()) => {
                    {
                        let mut st = settings.borrow_mut();
                        st.wifi_address = addr.trim().to_string();
                        st.transport = "wifi".into();
                    }
                    save();
                    ui.set_transport_tab(ss("wifi"));
                    ui.set_wifi_ip_status(ss(if addr.trim().is_empty() {
                        "Looking for the iPhone on this network.".to_string()
                    } else {
                        format!("Connecting to {}...", addr.trim())
                    }));
                }
                Err(e) => ui.set_wifi_ip_status(ss(e)),
            }
        });
    }

    // Sound.
    {
        let c = controller.clone();
        let settings = settings.clone();
        let save = save_settings.clone();
        let weak = ui.as_weak();
        ui.on_set_audio_routing(move |route| {
            // "pc" and "bluetooth" both mean this Mac here.
            let to_mac = route.as_str() != "device";
            if let Some(ui) = weak.upgrade() {
                ui.set_audio_pc_active(to_mac);
                ui.set_bt_audio_active(false);
                audio_ui(&ui);
            }
            if settings.borrow().audio_enabled == to_mac {
                return;
            }
            settings.borrow_mut().audio_enabled = to_mac;
            save();
            diag_log::record("audio", if to_mac { "mac: sound to this Mac on" } else { "mac: sound to this Mac off" });
            airplay::set_coredevice_audio_to_pc(to_mac);
            // The phone is asked for its sound when a session starts.
            c.restart();
        });
    }
    {
        let settings = settings.clone();
        let save = save_settings.clone();
        let weak = ui.as_weak();
        ui.on_toggle_audio_mute(move || {
            let Some(ui) = weak.upgrade() else { return };
            let m = !ui.get_audio_muted();
            ui.set_audio_muted(m);
            settings.borrow_mut().audio_muted = m;
            save();
            airplay::set_airplay_audio_muted(m);
            audio_ui(&ui);
        });
    }
    {
        let settings = settings.clone();
        let save = save_settings.clone();
        let weak = ui.as_weak();
        ui.on_set_airplay_volume(move |v| {
            let v = v.clamp(0, 100) as u8;
            if let Some(ui) = weak.upgrade() {
                ui.set_airplay_volume(i32::from(v));
            }
            settings.borrow_mut().volume = v;
            save();
            airplay::apply_live_audio_config(Some(u32::from(v)), None, None, None);
        });
    }
    {
        let settings = settings.clone();
        let save = save_settings.clone();
        let weak = ui.as_weak();
        ui.on_set_airplay_buffer(move |b| {
            let preset = match b.as_str() {
                "low" => "low",
                "high" => "high",
                _ => "normal",
            };
            if let Some(ui) = weak.upgrade() {
                ui.set_airplay_buffer(ss(preset));
            }
            settings.borrow_mut().audio_buffer = preset.into();
            save();
            airplay::apply_live_audio_config(None, Some(preset), None, None);
        });
    }
    {
        let settings = settings.clone();
        let save = save_settings.clone();
        let weak = ui.as_weak();
        ui.on_set_airplay_lip_sync(move |on| {
            if let Some(ui) = weak.upgrade() {
                ui.set_airplay_lip_sync(on);
            }
            settings.borrow_mut().lip_sync = on;
            save();
            airplay::apply_live_audio_config(None, None, Some(on), None);
        });
    }

    // Buttons, gestures and rotation.
    {
        let rot = rotation.clone();
        ui.on_hardware_button(move |name| crate::input::press(name.as_str(), &rot));
        let rot = rotation.clone();
        ui.on_nav_home(move || crate::input::press("home", &rot));
        let rot = rotation.clone();
        ui.on_nav_recent(move || crate::input::press("recent", &rot));
        let rot = rotation.clone();
        ui.on_nav_swipe_back(move || crate::input::press("back", &rot));
        let rot = rotation.clone();
        ui.on_nav_swipe_right(move || crate::input::press("right", &rot));
        let rot = rotation.clone();
        ui.on_lock_screen(move || crate::input::press("lock", &rot));
        let rot = rotation.clone();
        ui.on_wake_unlock(move || crate::input::press("wake", &rot));
    }
    {
        let rot = rotation.clone();
        ui.on_cycle_rotation(move || {
            rot.cycle_by_hand();
            mirror::request_live_pli();
        });
        let rot = rotation.clone();
        ui.on_toggle_landscape(move || {
            rot.toggle_by_hand();
            mirror::request_live_pli();
        });
    }
    {
        let rot = rotation.clone();
        let settings = settings.clone();
        let save = save_settings.clone();
        let weak = ui.as_weak();
        ui.on_set_auto_rotate(move |on| {
            if let Some(ui) = weak.upgrade() {
                ui.set_auto_rotate(on);
            }
            settings.borrow_mut().auto_rotate = on;
            save();
            rot.set_auto(on);
            mirror::request_live_pli();
        });
    }

    // Input settings and clipboard.
    {
        let settings = settings.clone();
        let save = save_settings.clone();
        let weak = ui.as_weak();
        ui.on_set_trackpad_speed(move |v| {
            let v = v.clamp(30, 200);
            if let Some(ui) = weak.upgrade() {
                ui.set_trackpad_speed(v);
            }
            settings.borrow_mut().scroll_speed = v as u32;
            save();
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_paste_to_iphone(move || {
            let text = pbpaste();
            let ok = match keys::text_steps(&text) {
                KeyAction::Send(steps) => crate::input::send_key_steps(&steps),
                _ => false,
            };
            diag_log::record(
                "clipboard",
                &format!("mac: typed the clipboard ({} chars) sent={ok}", text.chars().count()),
            );
            if let Some(ui) = weak.upgrade() {
                ui.set_fb_paste_state(if ok { 2 } else { 3 });
                ui.set_fb_paste_text(ss(if ok { "Typed on the iPhone" } else { "Nothing to type" }));
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_copy_shortcut_url(move || {
            if let Some(ui) = weak.upgrade() {
                pbcopy(ui.get_shortcut_bridge_url().as_str());
            }
        });
    }
    ui.on_open_external_url(|url| open_url(url.as_str()));

    // Diagnostics and About.
    {
        let weak = ui.as_weak();
        let state = state.clone();
        ui.on_refresh_diagnostics(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_diagnostics(Rc::new(VecModel::from(diagnostics(&state))).into());
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_copy_diagnostic_log(move || {
            let text = diag_log::snapshot().join("\n");
            let ok = pbcopy(&text);
            if let Some(ui) = weak.upgrade() {
                ui.set_fb_diag_copy_state(if ok { 2 } else { 3 });
                ui.set_fb_diag_copy_text(ss(if ok { "Copied" } else { "Copy failed" }));
                ui.set_diag_feedback_text(ss(if ok {
                    "Log copied to the clipboard"
                } else {
                    "Could not copy the log"
                }));
                ui.set_diag_feedback_ok(ok);
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_check_updates(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_update_status_text(ss("The Mac build updates from source: git pull, then build again."));
            }
        });
    }

    // Touch, scrolling and keyboard on the video.
    {
        let weak = ui.as_weak();
        let state = state.clone();
        ui.on_host_video_pointer(move |kind, x, y, w, h| {
            let Some(ui) = weak.upgrade() else { return };
            if ui.get_phase() != "running" {
                return;
            }
            let (fw, fh) = state.frame_size.get();
            let (fw, fh) = (fw as f32, fh as f32);
            match (kind, state.touch.get()) {
                (0, _) => {
                    let lift = state.scroll.borrow_mut().cancel();
                    if let Some(f) = lift {
                        send_finger(&state, false, f.nx, f.ny);
                    }
                    if let Some(p) = view_to_norm(x, y, w, h, fw, fh) {
                        state.touch.set(Some(p));
                        send_finger(&state, true, p.0, p.1);
                    }
                }
                (1, Some(_)) => {
                    if let Some(p) = view_to_norm_clamped(x, y, w, h, fw, fh) {
                        state.touch.set(Some(p));
                        send_finger(&state, true, p.0, p.1);
                    }
                }
                (2, Some(last)) => {
                    state.touch.set(None);
                    let p = view_to_norm_clamped(x, y, w, h, fw, fh).unwrap_or(last);
                    send_finger(&state, false, p.0, p.1);
                }
                _ => {}
            }
        });
    }
    {
        let weak = ui.as_weak();
        let state = state.clone();
        let settings = settings.clone();
        ui.on_host_video_scroll(move |x, y, dx, dy, w, h| {
            let Some(ui) = weak.upgrade() else { return };
            if ui.get_phase() != "running" || state.touch.get().is_some() {
                return;
            }
            let (fw, fh) = state.frame_size.get();
            let (fw, fh) = (fw as f32, fh as f32);
            let Some(r) = crate::geometry::fit_rect(w, h, fw, fh) else { return };
            let at = view_to_norm_clamped(x, y, w, h, fw, fh).unwrap_or((0.5, 0.5));
            let speed = settings.borrow().scroll_speed;
            let fingers = state.scroll.borrow_mut().on_scroll(at, dx, dy, r.w, r.h, speed, now_ms());
            for f in fingers {
                send_finger(&state, f.down, f.nx, f.ny);
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_host_video_key(move |text, command, option, control, shift| {
            let mods = Mods {
                command,
                option,
                control,
                shift,
            };
            run_key_action(&weak, keys::map_key(text.as_str(), mods))
        });
    }
    {
        // The shared window's own key handler, used when the video does not
        // have the keyboard focus. It has no Control flag; on the Mac its
        // `control` is Command.
        let weak = ui.as_weak();
        ui.on_key_shortcut_pressed(move |text, command, option, shift| {
            let Some(ui) = weak.upgrade() else { return };
            let mods = Mods {
                command,
                option,
                control: false,
                shift,
            };
            let action = keys::map_key(text.as_str(), mods);
            let mac_key = matches!(action, KeyAction::MacQuit | KeyAction::MacCloseWindow);
            if mac_key || ui.get_phase() == "running" {
                run_key_action(&weak, action);
            }
        });
    }

    // Developer page and the agent (MCP) server.
    let dev_timer = crate::dev::wire(&ui, settings.clone(), Rc::new(save_settings.clone()));
    if settings.borrow().agent_server {
        crate::agent_server::start();
    }

    // Timers: scroll release, frame rate and sound status.
    let scroll_timer = slint::Timer::default();
    {
        let state = state.clone();
        scroll_timer.start(slint::TimerMode::Repeated, Duration::from_millis(16), move || {
            let lift = state.scroll.borrow_mut().on_tick(now_ms());
            if let Some(f) = lift {
                send_finger(&state, false, f.nx, f.ny);
            }
        });
    }
    let status_timer = slint::Timer::default();
    {
        let weak = ui.as_weak();
        let state = state.clone();
        status_timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
            let Some(ui) = weak.upgrade() else { return };
            let fps = state.frames_this_second.replace(0);
            ui.set_live_fps(fps as i32);
            let (w, h) = state.frame_size.get();
            if w > 0 {
                ui.set_live_res(ss(format!("{w}x{h}")));
                ui.set_live_codec(ss("HEVC"));
            }
            audio_ui(&ui);
        });
    }

    // Slint has no resize event; follow the window's size.
    let layout_timer = slint::Timer::default();
    {
        let weak = ui.as_weak();
        let state = state.clone();
        let last = Cell::new((0.0f32, 0.0f32, -1.0f32));
        layout_timer.start(slint::TimerMode::Repeated, Duration::from_millis(50), move || {
            let Some(ui) = weak.upgrade() else { return };
            let win = ui.window();
            let size = win.size().to_logical(win.scale_factor());
            let key = (size.width, size.height, ui.get_drawer_animated_w());
            if key != last.get() {
                last.set(key);
                layout(&ui, &state);
            }
        });
    }

    ui.set_diagnostics(Rc::new(VecModel::from(diagnostics(&state))).into());
    fit_window(&ui);

    let result = ui.run();
    drop(scroll_timer);
    drop(status_timer);
    drop(layout_timer);
    drop(dev_timer);
    SHOW_FRAME.with(|s| *s.borrow_mut() = None);
    SHOW_SNAPSHOT.with(|s| *s.borrow_mut() = None);
    mirror::register_native_video_sink(None);
    let _ = mirror::global_stop_screen();
    result
}
