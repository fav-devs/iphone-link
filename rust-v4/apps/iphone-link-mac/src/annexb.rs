//! HEVC Annex-B helpers for the VideoToolbox decoder: split an access unit into
//! NAL units, pull out the parameter sets, and repack the rest with 4-byte
//! big-endian length prefixes (the layout `CMSampleBuffer` expects).
//!
//! Pure Rust, no platform code, so it is unit-tested on any host.

pub const NAL_VPS: u8 = 32;
pub const NAL_SPS: u8 = 33;
pub const NAL_PPS: u8 = 34;

/// HEVC `nal_unit_type` of a NAL unit (first header byte, bits 1..=6).
pub fn hevc_nal_type(nal: &[u8]) -> Option<u8> {
    nal.first().map(|b| (b >> 1) & 0x3F)
}

/// IRAP pictures (BLA, IDR, CRA: types 16..=21) start a decodable sequence.
pub fn is_irap(nal_type: u8) -> bool {
    (16..=21).contains(&nal_type)
}

/// Video coding layer NAL units (types 0..=31) carry picture data.
pub fn is_vcl(nal_type: u8) -> bool {
    nal_type < 32
}

/// Splits Annex-B data on 3- or 4-byte start codes. Trailing zero bytes of each
/// NAL unit (the leading zero of a following 4-byte start code, or
/// `trailing_zero_8bits`) are dropped. Empty NAL units are skipped.
pub fn split_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut start: Option<usize> = None;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            if let Some(s) = start {
                push_trimmed(&mut out, &data[s..i]);
            }
            i += 3;
            start = Some(i);
        } else {
            i += 1;
        }
    }
    if let Some(s) = start {
        push_trimmed(&mut out, &data[s..]);
    }
    out
}

fn push_trimmed<'a>(out: &mut Vec<&'a [u8]>, nal: &'a [u8]) {
    let mut end = nal.len();
    while end > 0 && nal[end - 1] == 0 {
        end -= 1;
    }
    if end > 0 {
        out.push(&nal[..end]);
    }
}

/// One VPS, SPS and PPS, each a raw NAL unit (header included, no start code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamSets {
    pub vps: Vec<u8>,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
}

/// An access unit ready for a `CMSampleBuffer`.
#[derive(Debug, Default)]
pub struct PreparedAu {
    /// The parameter sets, if this access unit carries all three (the last of
    /// each kind wins).
    pub params: Option<ParamSets>,
    /// Every other NAL unit, each prefixed with its 4-byte big-endian length.
    pub sample: Vec<u8>,
    /// The access unit holds picture data.
    pub has_vcl: bool,
    /// The access unit holds an IRAP (key) picture.
    pub is_irap: bool,
}

pub fn prepare_hevc_au(au: &[u8]) -> PreparedAu {
    let mut vps = None;
    let mut sps = None;
    let mut pps = None;
    let mut out = PreparedAu::default();
    for nal in split_nals(au) {
        let Some(t) = hevc_nal_type(nal) else { continue };
        match t {
            NAL_VPS => vps = Some(nal),
            NAL_SPS => sps = Some(nal),
            NAL_PPS => pps = Some(nal),
            _ => {
                out.has_vcl |= is_vcl(t);
                out.is_irap |= is_irap(t);
                out.sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                out.sample.extend_from_slice(nal);
            }
        }
    }
    if let (Some(v), Some(s), Some(p)) = (vps, sps, pps) {
        out.params = Some(ParamSets {
            vps: v.to_vec(),
            sps: s.to_vec(),
            pps: p.to_vec(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Two-byte HEVC NAL headers: type << 1, then layer/tid byte 0x01.
    const VPS: [u8; 4] = [0x40, 0x01, 0xAA, 0xBB];
    const SPS: [u8; 4] = [0x42, 0x01, 0xCC, 0x00];
    const PPS: [u8; 3] = [0x44, 0x01, 0xDD];
    const IDR: [u8; 5] = [0x26, 0x01, 0x11, 0x22, 0x33]; // type 19
    const TRAIL: [u8; 3] = [0x02, 0x01, 0x44]; // type 1

    fn annexb(nals: &[&[u8]], four_byte: bool) -> Vec<u8> {
        let mut v = Vec::new();
        for n in nals {
            if four_byte {
                v.push(0);
            }
            v.extend_from_slice(&[0, 0, 1]);
            v.extend_from_slice(n);
        }
        v
    }

    #[test]
    fn splits_three_and_four_byte_start_codes() {
        let mut data = annexb(&[&VPS, &SPS], true);
        data.extend(annexb(&[&PPS], false));
        let nals = split_nals(&data);
        assert_eq!(nals, vec![&VPS[..], &SPS[..3], &PPS[..]]);
    }

    #[test]
    fn sps_trailing_zero_is_trimmed_like_any_trailing_zero() {
        // A NAL can't legally end in 0x00 (rbsp_stop_one_bit), so trimming is safe.
        let data = annexb(&[&SPS, &TRAIL], true);
        let nals = split_nals(&data);
        assert_eq!(nals[0], &SPS[..3]);
        assert_eq!(nals[1], &TRAIL[..]);
    }

    #[test]
    fn no_start_code_means_no_nals() {
        assert!(split_nals(&[1, 2, 3, 4]).is_empty());
        assert!(split_nals(&[]).is_empty());
    }

    #[test]
    fn keyframe_au_yields_params_and_length_prefixed_slice() {
        let au = annexb(&[&VPS, &SPS, &PPS, &IDR], true);
        let p = prepare_hevc_au(&au);
        let ps = p.params.expect("param sets");
        assert_eq!(ps.vps, VPS);
        assert_eq!(ps.pps, PPS);
        assert!(p.has_vcl && p.is_irap);
        let mut want = vec![0, 0, 0, 5];
        want.extend_from_slice(&IDR);
        assert_eq!(p.sample, want);
    }

    #[test]
    fn delta_au_has_no_params() {
        let p = prepare_hevc_au(&annexb(&[&TRAIL, &TRAIL], false));
        assert!(p.params.is_none());
        assert!(p.has_vcl && !p.is_irap);
        assert_eq!(p.sample.len(), 2 * (4 + TRAIL.len()));
    }

    #[test]
    fn partial_params_are_not_reported() {
        let p = prepare_hevc_au(&annexb(&[&SPS, &PPS, &IDR], true));
        assert!(p.params.is_none());
        assert!(p.is_irap);
    }
}
