// iphone-link: helpers iPhone Link needs on top of the upstream display stream:
// HEVC parameter-set parsing (picture size, crop, codec string, hvcC record),
// Annex-B splitting, and the compound RTCP packets it sends.

use super::rtcp::{ReportBlock, SenderReport, build_fir, build_pli, build_receiver_report, build_sdes};

/// Pixels to crop from each edge of the coded picture (the SPS conformance
/// window, already scaled to luma samples).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct FrameTrim {
    pub top: u32,
    pub left: u32,
    pub bottom: u32,
    pub right: u32,
}

impl FrameTrim {
    pub const fn zero() -> Self {
        Self {
            top: 0,
            left: 0,
            bottom: 0,
            right: 0,
        }
    }
}

/// Splits an Annex-B byte stream into NAL units (without start codes).
/// Accepts both 3- and 4-byte start codes.
pub fn split_annexb_nalus(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push((i, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (n, &(_, payload_start)) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).map(|&(s, _)| s).unwrap_or(data.len());
        // Drop the leading zero of a following 4-byte start code (and any
        // trailing_zero_8bits).
        while end > payload_start && data[end - 1] == 0 && n + 1 < starts.len() {
            end -= 1;
        }
        if end > payload_start {
            out.push(&data[payload_start..end]);
        }
    }
    out
}

/// Removes emulation-prevention bytes (`00 00 03` -> `00 00`).
fn nal_to_rbsp(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        out.push(b);
        zeros = if b == 0 { zeros + 1 } else { 0 };
    }
    out
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.pos / 8)?;
        let v = (byte >> (7 - (self.pos % 8))) & 1;
        self.pos += 1;
        Some(v as u32)
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | self.bit()?;
        }
        Some(v)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        if self.pos + n > self.data.len() * 8 {
            return None;
        }
        self.pos += n;
        Some(())
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        if zeros == 0 {
            return Some(0);
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }
}

/// The fields of an HEVC SPS that iPhone Link uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HevcSpsInfo {
    pub max_sub_layers_minus1: u8,
    pub temporal_id_nesting: bool,
    /// The 12 `general_profile_tier_level` bytes, as coded.
    pub general_ptl: [u8; 12],
    pub chroma_format_idc: u32,
    pub width: u32,
    pub height: u32,
    pub trim: FrameTrim,
    pub bit_depth_luma: u32,
    pub bit_depth_chroma: u32,
}

/// Parses an HEVC SPS NAL unit (including its 2-byte NAL header).
pub fn parse_hevc_sps(sps_nal: &[u8]) -> Option<HevcSpsInfo> {
    if sps_nal.len() < 3 || (sps_nal[0] >> 1) & 0x3f != 33 {
        return None;
    }
    let rbsp = nal_to_rbsp(&sps_nal[2..]);
    let mut r = BitReader::new(&rbsp);
    r.bits(4)?; // sps_video_parameter_set_id
    let max_sub_layers_minus1 = r.bits(3)? as u8;
    let temporal_id_nesting = r.bit()? == 1;

    // general_profile_tier_level: 96 bits, byte aligned at RBSP byte 1.
    let general_ptl: [u8; 12] = rbsp.get(1..13)?.try_into().ok()?;
    r.skip(96)?;
    let n = max_sub_layers_minus1 as usize;
    let mut profile_present = [false; 8];
    let mut level_present = [false; 8];
    for i in 0..n {
        profile_present[i] = r.bit()? == 1;
        level_present[i] = r.bit()? == 1;
    }
    if n > 0 {
        r.skip(2 * (8 - n))?;
    }
    for i in 0..n {
        if profile_present[i] {
            r.skip(88)?;
        }
        if level_present[i] {
            r.skip(8)?;
        }
    }

    r.ue()?; // sps_seq_parameter_set_id
    let chroma_format_idc = r.ue()?;
    let mut separate_colour_plane = false;
    if chroma_format_idc == 3 {
        separate_colour_plane = r.bit()? == 1;
    }
    let width = r.ue()?;
    let height = r.ue()?;
    let (sub_w, sub_h) = match (chroma_format_idc, separate_colour_plane) {
        (1, false) => (2, 2),
        (2, false) => (2, 1),
        _ => (1, 1),
    };
    let mut trim = FrameTrim::zero();
    if r.bit()? == 1 {
        let left = r.ue()?;
        let right = r.ue()?;
        let top = r.ue()?;
        let bottom = r.ue()?;
        trim = FrameTrim {
            top: top * sub_h,
            left: left * sub_w,
            bottom: bottom * sub_h,
            right: right * sub_w,
        };
    }
    // Bit depths follow; a truncated SPS (as in some tests) defaults to 8-bit.
    let bit_depth_luma = r.ue().map(|v| v + 8).unwrap_or(8);
    let bit_depth_chroma = r.ue().map(|v| v + 8).unwrap_or(8);

    if width == 0 || height == 0 {
        return None;
    }
    Some(HevcSpsInfo {
        max_sub_layers_minus1,
        temporal_id_nesting,
        general_ptl,
        chroma_format_idc,
        width,
        height,
        trim,
        bit_depth_luma,
        bit_depth_chroma,
    })
}

/// Coded picture size and conformance-window crop from an HEVC SPS.
pub fn parse_hevc_sps_dimensions_and_trim(sps_nal: &[u8]) -> Option<(u32, u32, FrameTrim)> {
    let info = parse_hevc_sps(sps_nal)?;
    Some((info.width, info.height, info.trim))
}

/// RFC 6381 / ISO 14496-15 codec string for an HEVC SPS, e.g. `hev1.1.6.L150.B0`.
pub fn hevc_codec_string_from_sps(sps_nal: &[u8]) -> Option<String> {
    let info = parse_hevc_sps(sps_nal)?;
    let ptl = info.general_ptl;
    let profile_space = ptl[0] >> 6;
    let tier_flag = (ptl[0] >> 5) & 1;
    let profile_idc = ptl[0] & 0x1f;
    let compat = u32::from_be_bytes([ptl[1], ptl[2], ptl[3], ptl[4]]).reverse_bits();
    let level_idc = ptl[11];
    let space = match profile_space {
        1 => "A",
        2 => "B",
        3 => "C",
        _ => "",
    };
    let mut s = format!(
        "hev1.{space}{profile_idc}.{compat:X}.{}{level_idc}",
        if tier_flag == 1 { 'H' } else { 'L' }
    );
    let constraints = &ptl[5..11];
    let last = constraints.iter().rposition(|&b| b != 0);
    if let Some(last) = last {
        for b in &constraints[..=last] {
            s.push_str(&format!(".{b:X}"));
        }
    }
    Some(s)
}

/// Builds an `HEVCDecoderConfigurationRecord` (hvcC) from the three parameter
/// sets, with 4-byte NAL length fields.
pub fn build_hvcc_record(vps: &[u8], sps: &[u8], pps: &[u8]) -> Option<Vec<u8>> {
    let info = parse_hevc_sps(sps)?;
    let mut out = Vec::with_capacity(23 + 15 + vps.len() + sps.len() + pps.len());
    out.push(1); // configurationVersion
    out.extend_from_slice(&info.general_ptl[..1]); // profile_space, tier, profile_idc
    out.extend_from_slice(&info.general_ptl[1..5]); // compatibility flags
    out.extend_from_slice(&info.general_ptl[5..11]); // constraint indicator flags
    out.push(info.general_ptl[11]); // level_idc
    out.extend_from_slice(&[0xF0, 0x00]); // min_spatial_segmentation_idc = 0
    out.push(0xFC); // parallelismType = 0
    out.push(0xFC | (info.chroma_format_idc as u8 & 0x03));
    out.push(0xF8 | (info.bit_depth_luma.saturating_sub(8) as u8 & 0x07));
    out.push(0xF8 | (info.bit_depth_chroma.saturating_sub(8) as u8 & 0x07));
    out.extend_from_slice(&[0x00, 0x00]); // avgFrameRate
    let num_temporal_layers = (info.max_sub_layers_minus1 + 1) & 0x07;
    out.push((num_temporal_layers << 3) | (u8::from(info.temporal_id_nesting) << 2) | 0x03);
    out.push(3); // numOfArrays
    for (nal_type, nal) in [(32u8, vps), (33, sps), (34, pps)] {
        out.push(0x80 | nal_type); // array_completeness = 1
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&(nal.len() as u16).to_be_bytes());
        out.extend_from_slice(nal);
    }
    Some(out)
}

/// The sender SSRC and the middle 32 bits of the NTP time (the LSR value) of
/// the first Sender Report in an RTCP datagram.
pub fn parse_rtcp_sender_report(buf: &[u8]) -> Option<(u32, u32)> {
    SenderReport::parse_first(buf).map(|sr| (sr.ssrc, sr.ntp_middle))
}

/// A PLI followed by a FIR for `media_ssrc` (32 bytes).
pub fn build_rtcp_pli_fir(our_ssrc: u32, media_ssrc: u32, fir_seq: u8) -> Vec<u8> {
    let mut out = build_pli(our_ssrc, media_ssrc);
    out.extend_from_slice(&build_fir(our_ssrc, media_ssrc, fir_seq));
    out
}

/// A compound Receiver Report (one block for `their_ssrc`) plus SDES CNAME.
pub fn build_rtcp_receiver_report_sdes(
    our_ssrc: u32,
    their_ssrc: u32,
    highest_seq: u32,
    cname: &str,
) -> Vec<u8> {
    let block = ReportBlock {
        source_ssrc: their_ssrc,
        highest_seq,
        ..Default::default()
    };
    let mut out = build_receiver_report(our_ssrc, &[block]);
    out.extend_from_slice(&build_sdes(our_ssrc, cname));
    out
}

/// Builds a REMB (receiver estimated maximum bitrate) feedback packet.
pub fn build_rtcp_remb(our_ssrc: u32, media_ssrc: u32, bitrate_bps: u64) -> Vec<u8> {
    let mut exp = 0u32;
    let mut mantissa = bitrate_bps;
    while mantissa > 0x3_FFFF {
        mantissa >>= 1;
        exp += 1;
    }
    let mut out = Vec::with_capacity(24);
    out.push(0x80 | 15); // V=2, FMT=15 (application layer feedback)
    out.push(206); // PSFB
    out.extend_from_slice(&[0, 5]); // length: 6 words - 1
    out.extend_from_slice(&our_ssrc.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes()); // media source SSRC (unused)
    out.extend_from_slice(b"REMB");
    out.push(1); // number of SSRCs
    let br = (exp << 18) | (mantissa as u32 & 0x3_FFFF);
    out.extend_from_slice(&br.to_be_bytes()[1..]);
    out.extend_from_slice(&media_ssrc.to_be_bytes());
    out
}

/// A compound RR, then SDES CNAME when `cname` is non-empty, then REMB when
/// `bitrate_bps` is non-zero.
pub fn build_rtcp_rr_sdes_remb(
    our_ssrc: u32,
    block: ReportBlock,
    cname: &str,
    bitrate_bps: u64,
) -> Vec<u8> {
    let mut out = build_receiver_report(our_ssrc, &[block]);
    if !cname.is_empty() {
        out.extend_from_slice(&build_sdes(our_ssrc, cname));
    }
    if bitrate_bps > 0 {
        out.extend_from_slice(&build_rtcp_remb(our_ssrc, block.source_ssrc, bitrate_bps));
    }
    out
}
