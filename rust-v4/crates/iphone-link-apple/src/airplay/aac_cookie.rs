//! AAC configuration helpers for decoders that need an MPEG-4 `esds` magic
//! cookie (AudioToolbox on macOS). Pure Rust, tested on every host.

/// Audio object type from an AudioSpecificConfig (39 = ER AAC-ELD, 2 = AAC-LC).
pub fn asc_object_type(asc: &[u8]) -> u32 {
    if asc.is_empty() {
        return 0;
    }
    let first5 = u32::from(asc[0] >> 3);
    if first5 == 31 && asc.len() >= 2 {
        // Escape: 32 + next 6 bits.
        let next6 = ((u32::from(asc[0]) & 0x07) << 3) | (u32::from(asc[1]) >> 5);
        32 + next6
    } else {
        first5
    }
}

/// Wraps an AudioSpecificConfig in an MPEG-4 `esds` ES_Descriptor, the magic
/// cookie AudioToolbox expects for AAC (the same layout FFmpeg's
/// AudioToolbox decoder builds).
pub fn esds_cookie(asc: &[u8]) -> Vec<u8> {
    fn put_descr(out: &mut Vec<u8>, tag: u8, size: usize) {
        out.push(tag);
        for i in (1..=3).rev() {
            out.push(((size >> (7 * i)) as u8 & 0x7F) | 0x80);
        }
        out.push((size & 0x7F) as u8);
    }
    let mut out = Vec::with_capacity(5 + 3 + 5 + 13 + 5 + asc.len());
    put_descr(&mut out, 0x03, 3 + 5 + 13 + 5 + asc.len());
    out.extend_from_slice(&[0x00, 0x00]); // ES_ID
    out.push(0x00); // flags
    put_descr(&mut out, 0x04, 13 + 5 + asc.len());
    out.push(0x40); // object type: MPEG-4 audio
    out.push(0x15); // stream type: audio
    out.extend_from_slice(&[0, 0, 0]); // buffer size
    out.extend_from_slice(&[0, 0, 0, 0]); // max bitrate
    out.extend_from_slice(&[0, 0, 0, 0]); // avg bitrate
    put_descr(&mut out, 0x05, asc.len());
    out.extend_from_slice(asc);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_type_of_known_configs() {
        assert_eq!(asc_object_type(&[0xF8, 0xE6, 0x50, 0x00]), 39);
        assert_eq!(asc_object_type(&[0x12, 0x10]), 2);
    }

    #[test]
    fn esds_wraps_the_config() {
        let asc = [0xF8, 0xE6, 0x50, 0x00];
        let c = esds_cookie(&asc);
        assert_eq!(c[0], 0x03);
        assert_eq!(&c[c.len() - 4..], &asc);
        assert_eq!(c.len(), 5 + 3 + 5 + 13 + 5 + asc.len());
    }
}
