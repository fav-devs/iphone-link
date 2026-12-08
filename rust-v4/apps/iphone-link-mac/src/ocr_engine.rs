//! Stand-ins for the Windows app's `ocr_engine` functions that the shared
//! `agent_api.rs` calls: PNG decoding with the `png` crate, and OCR through a
//! provider the app registers (the native app's is Apple's Vision; without
//! one there is no OCR and agents use WebDriverAgent's accessibility tree or
//! the screenshot itself). Tested on any host.

use std::sync::OnceLock;

/// Recognizes text in tightly packed RGBA8; boxes in image pixels.
pub type OcrProvider = fn(rgba: &[u8], width: usize, height: usize) -> Vec<OcrLineBox>;

static PROVIDER: OnceLock<OcrProvider> = OnceLock::new();

/// Sets the OCR provider (once).
#[allow(dead_code)] // only the native app has one
pub fn set_provider(p: OcrProvider) {
    let _ = PROVIDER.set(p);
}

/// A recognized text line (the fields `agent_api.rs` reads).
#[derive(Debug, Clone)]
pub struct OcrLineBox {
    pub text: String,
    pub min_y: f64,
    pub max_y: f64,
    pub min_x: f64,
    pub max_x: f64,
}

/// Decodes a PNG to tightly packed RGBA8.
pub fn decode_image_bytes_to_rgba(bytes: &[u8]) -> Option<(Vec<u8>, usize, usize)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let px = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => px.to_vec(),
        png::ColorType::Rgb => px.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 0xFF]).collect(),
        png::ColorType::GrayscaleAlpha => px.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => px.iter().flat_map(|&g| [g, g, g, 0xFF]).collect(),
        png::ColorType::Indexed => return None,
    };
    (rgba.len() == w * h * 4).then_some((rgba, w, h))
}

/// Text lines in the image, from the registered provider (none: no lines).
pub fn recognize_rgba_with_winrt_ocr(rgba: &[u8], width: usize, height: usize) -> Vec<OcrLineBox> {
    match PROVIDER.get() {
        Some(p) if width > 0 && height > 0 && rgba.len() >= width * height * 4 => p(rgba, width, height),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(color: png::ColorType, data: &[u8], w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(color);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(data).unwrap();
        }
        out
    }

    #[test]
    fn decodes_rgb_and_rgba() {
        let rgb = encode(png::ColorType::Rgb, &[1, 2, 3, 4, 5, 6], 2, 1);
        assert_eq!(decode_image_bytes_to_rgba(&rgb), Some((vec![1, 2, 3, 255, 4, 5, 6, 255], 2, 1)));
        let rgba = encode(png::ColorType::Rgba, &[9, 8, 7, 6], 1, 1);
        assert_eq!(decode_image_bytes_to_rgba(&rgba), Some((vec![9, 8, 7, 6], 1, 1)));
        assert!(decode_image_bytes_to_rgba(b"not a png").is_none());
        assert!(recognize_rgba_with_winrt_ocr(&[], 0, 0).is_empty());
    }
}
