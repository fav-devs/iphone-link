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

/// Normalized point (0..=1) on the picture as shown, to the iPhone's portrait
/// HID digitizer, when the picture is shown turned `rotation_deg` clockwise
/// (0, 90, 180 or 270). Same convention as the Windows app's
/// `stage_norm_to_ios_hid`.
pub fn shown_norm_to_hid(nx: f32, ny: f32, rotation_deg: u32) -> (u16, u16) {
    let cx = nx.clamp(0.0, 1.0);
    let cy = ny.clamp(0.0, 1.0);
    let (ux, uy) = match rotation_deg % 360 {
        270 => (1.0 - cy, cx),
        90 => (cy, 1.0 - cx),
        180 => (1.0 - cx, 1.0 - cy),
        _ => (cx, cy),
    };
    (to_hid(ux), to_hid(uy))
}

/// Window point to normalized picture coordinates (`None` on the bars).
pub fn view_to_norm(
    px: f32,
    py: f32,
    view_w: f32,
    view_h: f32,
    frame_w: f32,
    frame_h: f32,
) -> Option<(f32, f32)> {
    let r = fit_rect(view_w, view_h, frame_w, frame_h)?;
    let nx = (px - r.x) / r.w;
    let ny = (py - r.y) / r.h;
    if !(0.0..=1.0).contains(&nx) || !(0.0..=1.0).contains(&ny) {
        return None;
    }
    Some((nx, ny))
}

/// Like [`view_to_norm`] but clamped to the picture's edges.
pub fn view_to_norm_clamped(
    px: f32,
    py: f32,
    view_w: f32,
    view_h: f32,
    frame_w: f32,
    frame_h: f32,
) -> Option<(f32, f32)> {
    let r = fit_rect(view_w, view_h, frame_w, frame_h)?;
    Some((
        ((px - r.x) / r.w).clamp(0.0, 1.0),
        ((py - r.y) / r.h).clamp(0.0, 1.0),
    ))
}

/// Size of a `w` x `h` picture after turning it `rotation_deg` clockwise.
pub fn rotated_size(w: usize, h: usize, rotation_deg: u32) -> (usize, usize) {
    if rotation_deg % 180 == 90 {
        (h, w)
    } else {
        (w, h)
    }
}

/// Like [`copy_bgra_to_rgba`], but turns the picture `rotation_deg`
/// clockwise. `dst` is tightly packed at the rotated size.
pub fn copy_bgra_to_rgba_rotated(
    src: &[u8],
    stride: usize,
    crop: Crop,
    rotation_deg: u32,
    dst: &mut [u8],
) -> bool {
    let rot = rotation_deg % 360;
    if rot == 0 {
        return copy_bgra_to_rgba(src, stride, crop, dst);
    }
    if dst.len() < crop.w * crop.h * 4 || crop.w == 0 || crop.h == 0 {
        return false;
    }
    let last_row_end = (crop.y + crop.h - 1) * stride + (crop.x + crop.w) * 4;
    if stride < (crop.x + crop.w) * 4 || src.len() < last_row_end {
        return false;
    }
    let (out_w, _) = rotated_size(crop.w, crop.h, rot);
    for sy in 0..crop.h {
        let row = (crop.y + sy) * stride + crop.x * 4;
        for sx in 0..crop.w {
            // Destination of source pixel (sx, sy) after a clockwise turn.
            let (dx, dy) = match rot {
                90 => (crop.h - 1 - sy, sx),
                180 => (crop.w - 1 - sx, crop.h - 1 - sy),
                _ => (sy, crop.w - 1 - sx), // 270
            };
            let s = row + sx * 4;
            let d = (dy * out_w + dx) * 4;
            dst[d] = src[s + 2];
            dst[d + 1] = src[s + 1];
            dst[d + 2] = src[s];
            dst[d + 3] = 0xFF;
        }
    }
    true
}

/// Samples a BGRA buffer down to a `grid_w` x `grid_h` RGB grid (nearest
/// pixel), for the auto-rotate heuristics. Calls `put(x, y, r, g, b)`.
pub fn sample_bgra_grid(
    src: &[u8],
    stride: usize,
    w: usize,
    h: usize,
    grid_w: usize,
    grid_h: usize,
    mut put: impl FnMut(usize, usize, u8, u8, u8),
) -> bool {
    if w == 0 || h == 0 || stride < w * 4 || src.len() < (h - 1) * stride + w * 4 {
        return false;
    }
    for gy in 0..grid_h {
        let sy = ((gy * h) / grid_h).min(h - 1);
        for gx in 0..grid_w {
            let sx = ((gx * w) / grid_w).min(w - 1);
            let i = sy * stride + sx * 4;
            put(gx, gy, src[i + 2], src[i + 1], src[i]);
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
        let hid = |x, y| view_to_norm(x, y, 1000.0, 500.0, 100.0, 200.0).map(|(nx, ny)| shown_norm_to_hid(nx, ny, 0));
        assert_eq!(hid(375.0, 0.0), Some((0, 0)));
        assert_eq!(hid(625.0, 500.0), Some((65535, 65535)));
        assert_eq!(hid(500.0, 250.0), Some((32768, 32768)));
    }

    #[test]
    fn clicks_on_the_bars_are_ignored_but_drags_clamp() {
        assert_eq!(view_to_norm(100.0, 250.0, 1000.0, 500.0, 100.0, 200.0), None);
        assert_eq!(view_to_norm_clamped(100.0, 250.0, 1000.0, 500.0, 100.0, 200.0), Some((0.0, 0.5)));
        assert_eq!(view_to_norm_clamped(900.0, -20.0, 1000.0, 500.0, 100.0, 200.0), Some((1.0, 0.0)));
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

    #[test]
    fn rotated_norm_maps_like_windows() {
        // Unrotated: identity.
        assert_eq!(shown_norm_to_hid(0.0, 0.0, 0), (0, 0));
        // 270: the shown top-left is the phone's top-right.
        assert_eq!(shown_norm_to_hid(0.0, 0.0, 270), (65535, 0));
        // 90: the shown top-left is the phone's bottom-left.
        assert_eq!(shown_norm_to_hid(0.0, 0.0, 90), (0, 65535));
        assert_eq!(shown_norm_to_hid(1.0, 1.0, 180), (0, 0));
    }

    #[test]
    fn rotated_copy_turns_clockwise() {
        // 2x1 BGRA source: A (blue=1) then B (blue=2).
        let src = [1u8, 0, 0, 0, 2, 0, 0, 0];
        let crop = Crop { x: 0, y: 0, w: 2, h: 1 };
        let mut dst = [0u8; 8];
        // 90 CW: 1 wide, 2 tall; A on top.
        assert!(copy_bgra_to_rgba_rotated(&src, 8, crop, 90, &mut dst));
        assert_eq!((dst[2], dst[6]), (1, 2));
        // 270 CW: B on top.
        assert!(copy_bgra_to_rgba_rotated(&src, 8, crop, 270, &mut dst));
        assert_eq!((dst[2], dst[6]), (2, 1));
        // 180: B first.
        assert!(copy_bgra_to_rgba_rotated(&src, 8, crop, 180, &mut dst));
        assert_eq!((dst[2], dst[6]), (2, 1));
        assert_eq!(rotated_size(2, 1, 90), (1, 2));
    }

    #[test]
    fn rotation_and_touch_agree() {
        // A 3x2 picture shown turned 270: a touch on a shown pixel must land on
        // the source pixel that was drawn there.
        let (w, h) = (3usize, 2usize);
        let mut src = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                src[(y * w + x) * 4] = (y * w + x) as u8 + 1;
            }
        }
        for rot in [90u32, 180, 270] {
            let (ow, oh) = rotated_size(w, h, rot);
            let mut dst = vec![0u8; w * h * 4];
            assert!(copy_bgra_to_rgba_rotated(&src, w * 4, Crop { x: 0, y: 0, w, h }, rot, &mut dst));
            for dy in 0..oh {
                for dx in 0..ow {
                    let v = dst[(dy * ow + dx) * 4 + 2];
                    let nx = (dx as f32 + 0.5) / ow as f32;
                    let ny = (dy as f32 + 0.5) / oh as f32;
                    let (hx, hy) = shown_norm_to_hid(nx, ny, rot);
                    let sx = ((hx as f32 / 65535.0) * w as f32) as usize;
                    let sy = ((hy as f32 / 65535.0) * h as f32) as usize;
                    assert_eq!(v, (sy * w + sx) as u8 + 1, "rot {rot} at ({dx},{dy})");
                }
            }
        }
    }

    #[test]
    fn grid_sampling_reads_rgb() {
        let src = [10u8, 20, 30, 255, 40, 50, 60, 255];
        let mut got = Vec::new();
        assert!(sample_bgra_grid(&src, 8, 2, 1, 2, 1, |x, y, r, g, b| got.push((x, y, r, g, b))));
        assert_eq!(got, vec![(0, 0, 30, 20, 10), (1, 0, 60, 50, 40)]);
    }
}
