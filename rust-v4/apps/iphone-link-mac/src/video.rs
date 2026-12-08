//! Video thread: takes HEVC access units from the mirror runtime, decodes them
//! with VideoToolbox, turns the picture upright for landscape apps
//! (auto-rotate, with the same content heuristics as the Windows app) and
//! hands RGBA frames to the UI.

use std::sync::Arc;
use std::time::{Duration, Instant};

use iphone_link_apple::diag_log;
use iphone_link_apple::mirror::{self, BoundedNativeVideoQueue, NativeVideoEvent};
use iphone_link_video::autorotate::{ProbeGrid120x260, GRID_HEIGHT, GRID_WIDTH};
use slint::{Rgba8Pixel, SharedPixelBuffer};

use crate::geometry::{copy_bgra_to_rgba_rotated, rotated_size, sample_bgra_grid, visible_crop};
use crate::vt_decoder::{DecodeError, VtHevcDecoder};

/// A decoded frame, already turned `rotation` degrees clockwise.
pub struct Frame {
    pub pixels: SharedPixelBuffer<Rgba8Pixel>,
    pub rotation: u32,
}

pub use crate::rotation::Rotation;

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
