//! WebCodecs codec strings from the stream's own configuration records, so the browser is
//! told exactly the profile and level the phone sends.

/// `avc1.PPCCLL` from an `avcC` record (profile, constraint flags, level).
pub fn avc_codec_string(avcc: &[u8]) -> String {
    if avcc.len() < 4 {
        return "avc1.640028".into();
    }
    format!("avc1.{:02X}{:02X}{:02X}", avcc[1], avcc[2], avcc[3])
}

/// `hvc1.…` from an `hvcC` record, as ISO/IEC 14496-15 Annex E spells it.
pub fn hevc_codec_string(hvcc: &[u8]) -> String {
    if hvcc.len() < 13 {
        return "hvc1.1.6.L153.B0".into();
    }
    let space = hvcc[1] >> 6;
    let tier_high = (hvcc[1] >> 5) & 1 == 1;
    let profile = hvcc[1] & 0x1f;
    let compatibility = u32::from_be_bytes([hvcc[2], hvcc[3], hvcc[4], hvcc[5]]).reverse_bits();
    let level = hvcc[12];
    let space_prefix = match space {
        1 => "A",
        2 => "B",
        3 => "C",
        _ => "",
    };
    let mut out = format!(
        "hvc1.{space_prefix}{profile}.{compatibility:X}.{}{level}",
        if tier_high { "H" } else { "L" }
    );
    // The six constraint bytes, with trailing zero bytes left out.
    let constraints = &hvcc[6..12];
    let used = constraints
        .iter()
        .rposition(|&b| b != 0)
        .map_or(0, |i| i + 1);
    for byte in &constraints[..used] {
        out.push_str(&format!(".{byte:X}"));
    }
    out
}

/// An `avcC` record from one SPS and one PPS (NAL units without start codes).
pub fn avcc_from(sps: &[u8], pps: &[u8]) -> Vec<u8> {
    let mut out = vec![1, sps[1], sps[2], sps[3], 0xff, 0xe1];
    out.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    out.extend_from_slice(sps);
    out.push(1);
    out.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    out.extend_from_slice(pps);
    out
}

/// Splits Annex B data (start-code separated) into NAL units.
pub fn split_annex_b(data: &[u8]) -> Vec<&[u8]> {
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
    for (k, &(_, payload)) in starts.iter().enumerate() {
        let mut end = starts.get(k + 1).map_or(data.len(), |&(next, _)| next);
        // A four-byte start code leaves its leading zero on the previous unit.
        while end > payload && data[end - 1] == 0 && starts.get(k + 1).is_some() {
            end -= 1;
        }
        if end > payload {
            out.push(&data[payload..end]);
        }
    }
    out
}

/// NAL units as one length-prefixed sample (4-byte big-endian lengths).
pub fn length_prefixed(nalus: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nalus.iter().map(|n| n.len() + 4).sum());
    for nalu in nalus {
        out.extend_from_slice(&(nalu.len() as u32).to_be_bytes());
        out.extend_from_slice(nalu);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avc_string_from_record() {
        assert_eq!(
            avc_codec_string(&[1, 0x64, 0x00, 0x28, 0xff]),
            "avc1.640028"
        );
    }

    #[test]
    fn hevc_main_profile_string() {
        // Main profile, compatibility flag 1 and 2, main tier, level 4.0 (120), constraint 0x90.
        let mut record = vec![1, 0x01, 0x60, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 120];
        record.extend_from_slice(&[0; 10]);
        assert_eq!(hevc_codec_string(&record), "hvc1.1.6.L120.90");
    }

    #[test]
    fn splits_three_and_four_byte_start_codes() {
        let data = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3];
        let nalus = split_annex_b(&data);
        assert_eq!(nalus, vec![&[0x67, 1, 2][..], &[0x68, 3][..]]);
    }
}
