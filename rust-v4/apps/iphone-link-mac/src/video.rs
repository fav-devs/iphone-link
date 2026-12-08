//! Video thread: takes HEVC access units from the mirror runtime, decodes them
//! with VideoToolbox, turns the picture upright for landscape apps
//! (auto-rotate, with the same content heuristics as the Windows app) and
//! hands RGBA frames to the UI.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iphone_link_apple::diag_log;
use iphone_link_apple::mirror::{self, BoundedNativeVideoQueue, NativeVideoEvent};
use iphone_link_video::autorotate::{HevcAutoRotateTracker, ProbeGrid120x260, GRID_HEIGHT, GRID_WIDTH};
use slint::{Rgba8Pixel, SharedPixelBuffer};

use crate::geometry::{copy_bgra_to_rgba_rotated, rotated_size, sample_bgra_grid, visible_crop};
use crate::vt_decoder::{DecodeError, VtHevcDecoder};

/// A decoded frame, already turned `rotation` degrees clockwise.
pub struct Frame {
    pub pixels: SharedPixelBuffer<Rgba8Pixel>,
    pub rotation: u32,
}

/// Rotation shared between the UI and the video thread.
pub struct Rotation {
    auto: AtomicBool,
    /// The rotation frames are drawn with (0 or 270 from auto-rotate; any
    /// multiple of 90 by hand).
    current: AtomicU32,
    tracker: Mutex<HevcAutoRotateTracker>,
    clock: Instant,
}

impl Rotation {
    pub fn new(auto: bool) -> Arc<Rotation> {
        Arc::new(Rotation {
            auto: AtomicBool::new(auto),
            current: AtomicU32::new(0),
            tracker: Mutex::new(HevcAutoRotateTracker::new()),
            clock: Instant::now(),
        })
    }

    fn now_ms(&self) -> u64 {
        self.clock.elapsed().as_millis() as u64
    }

    pub fn current(&self) -> u32 {
        self.current.load(Ordering::Relaxed)
    }

    pub fn auto(&self) -> bool {
        self.auto.load(Ordering::Relaxed)
    }

    pub fn set_auto(&self, on: bool) {
        self.auto.store(on, Ordering::Relaxed);
        if let Ok(mut t) = self.tracker.lock() {
            t.reset();
        }
        if !on {
            self.current.store(0, Ordering::Relaxed);
        }
    }

    /// The Rotate button: portrait <-> landscape. Auto-rotate leaves it alone
    /// for 30 s, as on Windows.
    pub fn toggle_by_hand(&self) -> u32 {
        let next = if self.current() == 0 { 270 } else { 0 };
        self.current.store(next, Ordering::Relaxed);
        if let Ok(mut t) = self.tracker.lock() {
            t.notify_manual_override(self.now_ms(), next != 0);
        }
        diag_log::record("rotate", &format!("manual {next}"));
        next
    }

    /// The Windows "cycle rotation" action: a quarter turn clockwise.
    pub fn cycle_by_hand(&self) -> u32 {
        let next = (self.current() + 90) % 360;
        self.current.store(next, Ordering::Relaxed);
        if let Ok(mut t) = self.tracker.lock() {
            t.notify_manual_override(self.now_ms(), next != 0);
        }
        diag_log::record("rotate", &format!("manual {next}"));
        next
    }

    /// Home or App Switcher pressed: back to portrait now.
    pub fn notify_home(&self) {
        if let Ok(mut t) = self.tracker.lock() {
            t.notify_nav_home_recent(self.now_ms());
        }
        if self.auto() {
            self.current.store(0, Ordering::Relaxed);
        }
    }

    pub fn reset(&self) {
        if let Ok(mut t) = self.tracker.lock() {
            t.reset();
        }
        self.current.store(0, Ordering::Relaxed);
    }

    /// Feeds one probe sample; updates the rotation on a transition.
    fn sample(&self, grid: &ProbeGrid120x260, w: u32, h: u32) {
        if !self.auto() {
            return;
        }
        let now = self.now_ms();
        let Ok(mut t) = self.tracker.lock() else { return };
        if let Some(deg) = t.update_sample(grid, w, h, now, false) {
            let deg = u32::from(deg);
            self.current.store(deg, Ordering::Relaxed);
            diag_log::record("rotate", &format!("auto {deg} ({})", t.last_reason()));
        }
    }
}

/// Starts the video thread.
pub fn spawn(
    queue: BoundedNativeVideoQueue,
    rotation: Arc<Rotation>,
    on_frame: impl Fn(Frame) + Send + 'static,
    on_error: impl Fn(&str) + Send + 'static,
    on_stopped: impl Fn() + Send + 'static,
) {
    std::thread::Builder::new()
        .name("iphone-link-mac-video".into())
        .spawn(move || run(queue, rotation, on_frame, on_error, on_stopped))
        .expect("spawn video thread");
}

fn run(
    queue: BoundedNativeVideoQueue,
    rotation: Arc<Rotation>,
    on_frame: impl Fn(Frame),
    on_error: impl Fn(&str),
    on_stopped: impl Fn(),
) {
    let mut decoder = VtHevcDecoder::new();
    let mut coded = (0usize, 0usize);
    let mut last_keyframe_request: Option<Instant> = None;
    let mut last_error_log: Option<Instant> = None;
    let mut last_probe: Option<Instant> = None;
    let mut grid = ProbeGrid120x260::new();
    let mut frames: u64 = 0;
    loop {
        let Some(event) = queue.recv_timeout(Duration::from_millis(500)) else {
            continue;
        };
        match event {
            NativeVideoEvent::HevcConfig { width, height, .. } => {
                coded = (width as usize, height as usize);
                diag_log::record("video", &format!("hevc config {width}x{height}"));
            }
            NativeVideoEvent::HevcFrame { annex_b, trim, .. } => match decoder.decode(&annex_b) {
                Ok(Some(frame)) => {
                    frames += 1;
                    if frames == 1 {
                        let (w, h) = frame.size();
                        diag_log::record("video", &format!("first decoded frame {w}x{h}"));
                    }
                    // Auto-rotate probe about twice a second, on the whole
                    // decoded surface like the Windows probe.
                    if rotation.auto() && last_probe.is_none_or(|t| t.elapsed() >= Duration::from_millis(500)) {
                        last_probe = Some(Instant::now());
                        let ok = frame.with_bgra(|src, stride, w, h| {
                            sample_bgra_grid(src, stride, w, h, GRID_WIDTH, GRID_HEIGHT, |x, y, r, g, b| {
                                grid.set_pixel(x, y, r, g, b)
                            })
                        });
                        if ok {
                            let (w, h) = frame.size();
                            rotation.sample(&grid, w as u32, h as u32);
                        }
                    }
                    let (bw, bh) = frame.size();
                    let crop = visible_crop(bw, bh, coded.0, coded.1, trim);
                    let rot = rotation.current();
                    let (ow, oh) = rotated_size(crop.w, crop.h, rot);
                    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(ow as u32, oh as u32);
                    let ok = frame.with_bgra(|src, stride, _, _| {
                        copy_bgra_to_rgba_rotated(src, stride, crop, rot, buf.make_mut_bytes())
                    });
                    if ok {
                        on_frame(Frame {
                            pixels: buf,
                            rotation: rot,
                        });
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    let now = Instant::now();
                    if last_keyframe_request.is_none_or(|t| now - t > Duration::from_secs(1)) {
                        last_keyframe_request = Some(now);
                        mirror::request_live_pli();
                    }
                    if !matches!(err, DecodeError::NeedKeyframe)
                        && last_error_log.is_none_or(|t| now - t > Duration::from_secs(5))
                    {
                        last_error_log = Some(now);
                        eprintln!("iphone-link-mac: video decode: {err}");
                        diag_log::record("video", &format!("decode error: {err}"));
                        on_error(&err.to_string());
                    }
                }
            },
            NativeVideoEvent::Stopped => {
                decoder.reset();
                rotation.reset();
                frames = 0;
                on_stopped();
            }
            // H.264 events come from AirPlay, which this app does not start.
            NativeVideoEvent::H264Avcc { .. } | NativeVideoEvent::H264Frame { .. } => {}
        }
    }
}
