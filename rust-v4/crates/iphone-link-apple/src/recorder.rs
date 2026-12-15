//! Screen recording: writes the mirrored video stream to an MP4 file as it
//! arrives, without re-encoding (H.265 over USB/Wi-Fi, H.264 over AirPlay).
//!
//! The mirror pipeline reports the codec configuration ([`set_hevc_config`],
//! [`set_h264_config`]) and every access unit ([`on_hevc_annex_b`],
//! [`on_h264_avcc`]). Recording starts at the next keyframe.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use crate::mp4_mux::{nalus_to_sample, split_annex_b, Mp4Writer, VideoCodec};

#[derive(Clone)]
struct CodecConfig {
    codec: VideoCodec,
    record: Vec<u8>,
    width: u32,
    height: u32,
}

struct Recording {
    path: PathBuf,
    started: Instant,
    writer: Option<Mp4Writer>,
    first_pts_us: Option<u64>,
    error: Option<String>,
}

static CONFIG: Mutex<Option<CodecConfig>> = Mutex::new(None);
static REC: Mutex<Option<Recording>> = Mutex::new(None);
/// Fast check on the per-frame path, so frames cost nothing when not recording.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// What a finished recording produced.
#[derive(Debug, Clone)]
pub struct RecordingSummary {
    pub path: PathBuf,
    pub frames: usize,
    pub duration_ms: u64,
}

/// Live status for the UI.
#[derive(Debug, Clone, Default)]
pub struct RecordingStatus {
    pub active: bool,
    /// Waiting for the first keyframe (or for video to start).
    pub waiting: bool,
    pub elapsed_ms: u64,
    pub frames: usize,
    pub bytes: u64,
    pub error: Option<String>,
}

/// Called when the H.265 stream's parameter sets are known.
pub fn set_hevc_config(hvcc: &[u8], width: u32, height: u32) {
    if let Ok(mut g) = CONFIG.lock() {
        *g = Some(CodecConfig {
            codec: VideoCodec::Hevc,
            record: hvcc.to_vec(),
            width,
            height,
        });
    }
}

/// Called when the AirPlay H.264 `avcC` record is known.
pub fn set_h264_config(avcc: &[u8], width: u32, height: u32) {
    iphone_link_live::set_config(iphone_link_live::Codec::H264, avcc, width, height);
    if let Ok(mut g) = CONFIG.lock() {
        *g = Some(CodecConfig {
            codec: VideoCodec::H264,
            record: avcc.to_vec(),
            width,
            height,
        });
    }
}

/// Monotonic microsecond clock for frame timestamps.
pub fn now_us() -> u64 {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_micros() as u64
}

pub fn is_recording() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Starts recording to `path` (created when the first keyframe arrives).
pub fn start(path: &Path) -> Result<(), String> {
    let mut g = REC.lock().map_err(|_| "recorder lock poisoned".to_string())?;
    if g.is_some() {
        return Err("Already recording.".into());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    *g = Some(Recording {
        path: path.to_path_buf(),
        started: Instant::now(),
        writer: None,
        first_pts_us: None,
        error: None,
    });
    ACTIVE.store(true, Ordering::SeqCst);
    crate::diag_log::record("recorder", "started");
    Ok(())
}

/// Stops and finalizes the file. With no frame written, nothing is kept.
pub fn stop() -> Result<RecordingSummary, String> {
    ACTIVE.store(false, Ordering::SeqCst);
    let rec = REC
        .lock()
        .map_err(|_| "recorder lock poisoned".to_string())?
        .take()
        .ok_or_else(|| "Not recording.".to_string())?;
    let Some(writer) = rec.writer else {
        return Err(rec
            .error
            .unwrap_or_else(|| "No video arrived while recording, so nothing was saved.".into()));
    };
    let duration_ms = writer.duration_us() / 1000;
    let frames = writer
        .finish()
        .map_err(|e| format!("finish {}: {e}", rec.path.display()))?;
    crate::diag_log::record("recorder", &format!("saved frames={frames} duration_ms={duration_ms}"));
    Ok(RecordingSummary {
        path: rec.path,
        frames,
        duration_ms,
    })
}

pub fn status() -> RecordingStatus {
    let Ok(g) = REC.lock() else {
        return RecordingStatus::default();
    };
    match g.as_ref() {
        None => RecordingStatus::default(),
        Some(r) => RecordingStatus {
            active: true,
            waiting: r.writer.is_none(),
            elapsed_ms: r.started.elapsed().as_millis() as u64,
            frames: r.writer.as_ref().map_or(0, Mp4Writer::sample_count),
            bytes: r.writer.as_ref().map_or(0, Mp4Writer::bytes_written),
            error: r.error.clone(),
        },
    }
}

fn write_frame(codec: VideoCodec, sample: Vec<u8>, is_keyframe: bool, pts_us: u64) {
    let Ok(mut g) = REC.lock() else { return };
    let Some(rec) = g.as_mut() else { return };
    if rec.error.is_some() {
        return;
    }
    if rec.writer.is_none() {
        if !is_keyframe {
            return;
        }
        let Some(cfg) = CONFIG.lock().ok().and_then(|c| c.clone()) else {
            return;
        };
        if cfg.codec != codec {
            return;
        }
        match Mp4Writer::create(&rec.path, cfg.codec, cfg.record, cfg.width, cfg.height) {
            Ok(w) => rec.writer = Some(w),
            Err(e) => {
                rec.error = Some(format!("Could not create {}: {e}", rec.path.display()));
                return;
            }
        }
    }
    let first = *rec.first_pts_us.get_or_insert(pts_us);
    if let Some(w) = rec.writer.as_mut() {
        if let Err(e) = w.write_sample(&sample, pts_us.saturating_sub(first), is_keyframe) {
            rec.error = Some(format!("Write failed: {e}"));
        }
    }
}

/// One H.265 access unit in Annex B form.
pub fn on_hevc_annex_b(au: &[u8], is_keyframe: bool, pts_us: u64) {
    let live = iphone_link_live::is_enabled();
    if !is_recording() && !live {
        return;
    }
    let nalus = split_annex_b(au);
    let sample = nalus_to_sample(VideoCodec::Hevc, &nalus);
    if live {
        iphone_link_live::on_sample(
            iphone_link_live::Codec::Hevc,
            sample.clone(),
            is_keyframe,
            pts_us,
        );
    }
    if is_recording() {
        write_frame(VideoCodec::Hevc, sample, is_keyframe, pts_us);
    }
}

/// One H.264 access unit, already 4-byte length-prefixed (AirPlay).
pub fn on_h264_avcc(payload: &[u8], is_keyframe: bool, pts_us: u64) {
    if iphone_link_live::is_enabled() && is_length_prefixed(payload) {
        iphone_link_live::on_sample(
            iphone_link_live::Codec::H264,
            payload.to_vec(),
            is_keyframe,
            pts_us,
        );
    }
    if !is_recording() || !is_length_prefixed(payload) {
        return;
    }
    write_frame(VideoCodec::H264, payload.to_vec(), is_keyframe, pts_us);
}

fn is_length_prefixed(p: &[u8]) -> bool {
    let mut i = 0usize;
    while i + 4 <= p.len() {
        let n = u32::from_be_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]) as usize;
        if n == 0 {
            return false;
        }
        i += 4 + n;
    }
    i == p.len() && !p.is_empty()
}

/// A timestamped file name like `iPhone 2026-12-07 at 22.15.03.mp4`.
pub fn timestamped_name(prefix: &str, ext: &str) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + local_utc_offset_secs();
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{prefix} {y:04}-{m:02}-{d:02} at {:02}.{:02}.{:02}.{ext}",
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60
    )
}

#[cfg(windows)]
fn local_utc_offset_secs() -> i64 {
    #[repr(C)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: [u16; 8],
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: [u16; 8],
        daylight_bias: i32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetTimeZoneInformation(tz: *mut TimeZoneInformation) -> u32;
    }
    // SAFETY: plain out-parameter struct with the documented layout.
    let mut tz: TimeZoneInformation = unsafe { std::mem::zeroed() };
    let r = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias_min = match r {
        2 => tz.bias + tz.daylight_bias, // TIME_ZONE_ID_DAYLIGHT
        1 => tz.bias + tz.standard_bias, // TIME_ZONE_ID_STANDARD
        _ => tz.bias,
    };
    -i64::from(bias_min) * 60
}

#[cfg(not(windows))]
fn local_utc_offset_secs() -> i64 {
    0
}

/// `%USERPROFILE%\<folder>\iPhone Link` (Pictures or Videos), else the temp dir.
pub fn user_media_dir(folder: &str) -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .map(|p| p.join(folder))
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir)
        .join("iPhone Link")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_prefix_check() {
        assert!(is_length_prefixed(&[0, 0, 0, 2, 0x65, 1, 0, 0, 0, 1, 0x41]));
        assert!(!is_length_prefixed(&[0, 0, 0, 1, 0x65, 0x88]));
        assert!(!is_length_prefixed(&[0, 0, 1, 0x65]));
        assert!(!is_length_prefixed(&[]));
    }

    #[test]
    fn file_name_shape() {
        let n = timestamped_name("iPhone", "mp4");
        assert!(n.starts_with("iPhone 2"), "{n}");
        assert!(n.ends_with(".mp4"));
        assert_eq!(n.len(), "iPhone 2026-12-07 at 22.15.03.mp4".len());
    }

    #[test]
    fn records_from_first_keyframe() {
        let dir = std::env::temp_dir().join(format!("rec-{}", std::process::id()));
        let path = dir.join("r.mp4");
        set_hevc_config(&[1, 2, 3], 100, 200);
        start(&path).unwrap();
        // A delta frame before any keyframe is skipped.
        on_hevc_annex_b(&[0, 0, 0, 1, 0x02, 0x01, 0xAA], false, 1_000);
        assert!(status().waiting);
        on_hevc_annex_b(&[0, 0, 0, 1, 0x26, 0x01, 0xAA], true, 2_000);
        on_hevc_annex_b(&[0, 0, 0, 1, 0x02, 0x01, 0xBB], false, 18_667);
        let st = status();
        assert!(st.active && !st.waiting);
        assert_eq!(st.frames, 2);
        let s = stop().unwrap();
        assert_eq!(s.frames, 2);
        assert_eq!(s.duration_ms, 16);
        assert!(!is_recording());
        assert!(stop().is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
