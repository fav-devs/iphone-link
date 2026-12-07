//! Window geometry and pixel helpers: aspect-fit placement of the phone image,
//! window point -> iOS HID digitizer coordinates (0..=65535), the visible crop
//! of a decoded buffer, and BGRA -> RGBA row copies.
//!
//! Pure Rust, no platform code, so it is unit-tested on any host.

/// A rectangle in window (logical pixel) coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Where an image of `frame_w` x `frame_h` lands inside a `view_w` x `view_h`
/// area when scaled to fit (aspect kept, centered), like Slint's
/// `image-fit: contain`. `None` if either size is empty.
pub fn fit_rect(view_w: f32, view_h: f32, frame_w: f32, frame_h: f32) -> Option<Rect> {
    if !(view_w > 0.0 && view_h > 0.0 && frame_w > 0.0 && frame_h > 0.0) {
        return None;
    }
    let scale = (view_w / frame_w).min(view_h / frame_h);
    let w = frame_w * scale;
    let h = frame_h * scale;
    Some(Rect {
        x: (view_w - w) / 2.0,
        y: (view_h - h) / 2.0,
        w,
        h,
    })
}

fn to_hid(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
}

/// Maps a window point to iOS HID digitizer coordinates. Returns `None` when
/// the point is outside the image (the letterbox bars), so a press there does
/// not touch the phone.
pub fn view_to_hid(
    px: f32,
    py: f32,
    view_w: f32,
    view_h: f32,
    frame_w: f32,
    frame_h: f32,
) -> Option<(u16, u16)> {
    let r = fit_rect(view_w, view_h, frame_w, frame_h)?;
    let nx = (px - r.x) / r.w;
    let ny = (py - r.y) / r.h;
    if !(0.0..=1.0).contains(&nx) || !(0.0..=1.0).contains(&ny) {
        return None;
    }
    Some((to_hid(nx), to_hid(ny)))
}

/// Like [`view_to_hid`], but clamps points outside the image to its edge. Used
/// while a drag that started on the image is in progress.
pub fn view_to_hid_clamped(
    px: f32,
    py: f32,
    view_w: f32,
    view_h: f32,
    frame_w: f32,
    frame_h: f32,
) -> Option<(u16, u16)> {
    let r = fit_rect(view_w, view_h, frame_w, frame_h)?;
    Some((to_hid((px - r.x) / r.w), to_hid((py - r.y) / r.h)))
}

/// The visible part of a decoded buffer, in buffer pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crop {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

/// Decides which part of a `buf_w` x `buf_h` decoded buffer to show.
///
/// The iPhone's HEVC stream is coded with padding (e.g. 1216x2656 coded for a
/// 1202x2598 picture) and the SPS conformance window (`trim`, as
/// `[top, left, bottom, right]`) says what to cut. If the decoder already
/// returned the cropped size, nothing more is cut; if it returned the full
/// coded size, `trim` is applied. Anything else is shown whole.
pub fn visible_crop(
    buf_w: usize,
    buf_h: usize,
    coded_w: usize,
    coded_h: usize,
    trim: [u32; 4],
) -> Crop {
    let [top, left, bottom, right] = trim.map(|v| v as usize);
    let whole = Crop {
        x: 0,
        y: 0,
        w: buf_w,
        h: buf_h,
    };
    if buf_w == coded_w
        && buf_h == coded_h
        && left + right < buf_w
        && top + bottom < buf_h
    {
        Crop {
            x: left,
            y: top,
            w: buf_w - left - right,
            h: buf_h - top - bottom,
        }
    } else {
        whole
    }
}

/// Copies the `crop` region of a BGRA buffer (`stride` bytes per row) into a
/// tightly packed RGBA buffer. Returns `false` (and copies nothing) if the
/// sizes don't fit.
pub fn copy_bgra_to_rgba(src: &[u8], stride: usize, crop: Crop, dst: &mut [u8]) -> bool {
    let row_bytes = crop.w * 4;
    if dst.len() < row_bytes * crop.h || crop.w == 0 || crop.h == 0 {
        return false;
    }
    let last_row_end = (crop.y + crop.h - 1) * stride + (crop.x + crop.w) * 4;
    if stride < (crop.x + crop.w) * 4 || src.len() < last_row_end {
        return false;
    }
    for row in 0..crop.h {
        let s = (crop.y + row) * stride + crop.x * 4;
        let src_row = &src[s..s + row_bytes];
        let dst_row = &mut dst[row * row_bytes..(row + 1) * row_bytes];
        for (d, p) in dst_row.chunks_exact_mut(4).zip(src_row.chunks_exact(4)) {
            d[0] = p[2];
            d[1] = p[1];
            d[2] = p[0];
            d[3] = 0xFF;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portrait_frame_in_wide_window_is_pillarboxed() {
        let r = fit_rect(1000.0, 500.0, 100.0, 200.0).unwrap();
        assert_eq!(r, Rect { x: 375.0, y: 0.0, w: 250.0, h: 500.0 });
    }

    #[test]
    fn landscape_frame_in_tall_window_is_letterboxed() {
        let r = fit_rect(400.0, 800.0, 200.0, 100.0).unwrap();
        assert_eq!(r, Rect { x: 0.0, y: 300.0, w: 400.0, h: 200.0 });
    }

    #[test]
    fn empty_sizes_have_no_fit() {
        assert!(fit_rect(0.0, 10.0, 1.0, 1.0).is_none());
        assert!(fit_rect(10.0, 10.0, 0.0, 1.0).is_none());
    }

    #[test]
    fn corners_and_center_map_to_hid_extremes() {
        // Image occupies x 375..625 in a 1000x500 window.
        assert_eq!(view_to_hid(375.0, 0.0, 1000.0, 500.0, 100.0, 200.0), Some((0, 0)));
        assert_eq!(view_to_hid(625.0, 500.0, 1000.0, 500.0, 100.0, 200.0), Some((65535, 65535)));
        assert_eq!(view_to_hid(500.0, 250.0, 1000.0, 500.0, 100.0, 200.0), Some((32768, 32768)));
    }

    #[test]
    fn clicks_on_the_bars_are_ignored_but_drags_clamp() {
        assert_eq!(view_to_hid(100.0, 250.0, 1000.0, 500.0, 100.0, 200.0), None);
        assert_eq!(
            view_to_hid_clamped(100.0, 250.0, 1000.0, 500.0, 100.0, 200.0),
            Some((0, 32768))
        );
        assert_eq!(
            view_to_hid_clamped(900.0, -20.0, 1000.0, 500.0, 100.0, 200.0),
            Some((65535, 0))
        );
    }

    #[test]
    fn crop_applies_trim_only_to_full_coded_buffers() {
        let trim = [0, 0, 58, 14];
        assert_eq!(
            visible_crop(1216, 2656, 1216, 2656, trim),
            Crop { x: 0, y: 0, w: 1202, h: 2598 }
        );
        // Decoder already cropped: show the whole buffer.
        assert_eq!(
            visible_crop(1202, 2598, 1216, 2656, trim),
            Crop { x: 0, y: 0, w: 1202, h: 2598 }
        );
        // Nonsense trim: show the whole buffer.
        assert_eq!(
            visible_crop(100, 100, 100, 100, [60, 0, 60, 0]),
            Crop { x: 0, y: 0, w: 100, h: 100 }
        );
    }

    #[test]
    fn bgra_rows_are_cropped_and_swizzled() {
        // 3x2 BGRA image with an 16-byte stride (4 bytes of row padding).
        let mut src = vec![0u8; 16 * 2];
        for y in 0..2 {
            for x in 0..3 {
                let o = y * 16 + x * 4;
                src[o..o + 4].copy_from_slice(&[x as u8, y as u8, 9, 0]);
            }
        }
        let crop = Crop { x: 1, y: 0, w: 2, h: 2 };
        let mut dst = vec![0u8; 2 * 2 * 4];
        assert!(copy_bgra_to_rgba(&src, 16, crop, &mut dst));
        assert_eq!(&dst[0..4], &[9, 0, 1, 255]);
        assert_eq!(&dst[12..16], &[9, 1, 2, 255]);
    }

    #[test]
    fn bgra_copy_rejects_bad_sizes() {
        let src = vec![0u8; 8];
        let mut dst = vec![0u8; 8];
        assert!(!copy_bgra_to_rgba(&src, 8, Crop { x: 0, y: 0, w: 2, h: 2 }, &mut dst));
        assert!(!copy_bgra_to_rgba(&src, 4, Crop { x: 0, y: 0, w: 2, h: 1 }, &mut dst));
    }
}
