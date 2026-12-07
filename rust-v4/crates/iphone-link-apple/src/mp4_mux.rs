//! Minimal MP4 writer for screen recording: one H.265 or H.264 video track,
//! samples passed through as received (no re-encoding).
//!
//! Layout: `ftyp`, then `mdat` streamed to disk while recording, then `moov`
//! written by [`Mp4Writer::finish`]. Parameter sets stay in-band too (`hev1` /
//! `avc3`), so a resolution change mid-recording (rotation) still decodes.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

/// Media timescale: 90 kHz, the usual video clock.
pub const TIMESCALE: u32 = 90_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    Hevc,
    H264,
}

struct Sample {
    offset: u64,
    size: u32,
    pts_us: u64,
    sync: bool,
}

pub struct Mp4Writer {
    out: BufWriter<File>,
    codec: VideoCodec,
    /// `hvcC` / `avcC` record body (without the box header).
    config: Vec<u8>,
    width: u16,
    height: u16,
    mdat_start: u64,
    pos: u64,
    samples: Vec<Sample>,
}

fn be16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}
fn be32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}
fn be64(v: &mut Vec<u8>, x: u64) {
    v.extend_from_slice(&x.to_be_bytes());
}

fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(body.len() + 8);
    be32(&mut v, (body.len() + 8) as u32);
    v.extend_from_slice(kind);
    v.extend_from_slice(body);
    v
}

fn full_box(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(body.len() + 4);
    be32(&mut b, (u32::from(version) << 24) | (flags & 0x00FF_FFFF));
    b.extend_from_slice(body);
    mp4_box(kind, &b)
}

const UNITY_MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];

/// Splits an Annex B buffer into NAL units (start codes removed).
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
    for (k, &(sc, payload)) in starts.iter().enumerate() {
        let _ = sc;
        let mut end = starts.get(k + 1).map(|&(s, _)| s).unwrap_or(data.len());
        // A 4-byte start code leaves one zero before the next 3-byte code.
        while end > payload && data[end - 1] == 0 && k + 1 < starts.len() {
            end -= 1;
        }
        if end > payload {
            out.push(&data[payload..end]);
        }
    }
    out
}

/// NAL units -> 4-byte length-prefixed sample, dropping access unit delimiters.
pub fn nalus_to_sample(codec: VideoCodec, nalus: &[&[u8]]) -> Vec<u8> {
    let mut v = Vec::with_capacity(nalus.iter().map(|n| n.len() + 4).sum());
    for n in nalus {
        let is_aud = match codec {
            VideoCodec::Hevc => n.first().is_some_and(|b| (b >> 1) & 0x3f == 35),
            VideoCodec::H264 => n.first().is_some_and(|b| b & 0x1f == 9),
        };
        if n.is_empty() || is_aud {
            continue;
        }
        be32(&mut v, n.len() as u32);
        v.extend_from_slice(n);
    }
    v
}

impl Mp4Writer {
    /// Creates the file and writes `ftyp` and the `mdat` header.
    pub fn create(
        path: &Path,
        codec: VideoCodec,
        config: Vec<u8>,
        width: u32,
        height: u32,
    ) -> std::io::Result<Self> {
        let mut out = BufWriter::with_capacity(1 << 20, File::create(path)?);
        let mut ftyp = Vec::new();
        ftyp.extend_from_slice(b"isom");
        be32(&mut ftyp, 0x200);
        for b in [b"isom", b"iso2", b"mp41"] {
            ftyp.extend_from_slice(b);
        }
        ftyp.extend_from_slice(match codec {
            VideoCodec::Hevc => b"hvc1",
            VideoCodec::H264 => b"avc1",
        });
        let ftyp = mp4_box(b"ftyp", &ftyp);
        out.write_all(&ftyp)?;
        let mdat_start = ftyp.len() as u64;
        // 64-bit mdat: size 1 + "mdat" + largesize (patched in finish).
        let mut hdr = Vec::new();
        be32(&mut hdr, 1);
        hdr.extend_from_slice(b"mdat");
        be64(&mut hdr, 0);
        out.write_all(&hdr)?;
        Ok(Self {
            out,
            codec,
            config,
            width: width.min(u32::from(u16::MAX)) as u16,
            height: height.min(u32::from(u16::MAX)) as u16,
            mdat_start,
            pos: mdat_start + 16,
            samples: Vec::new(),
        })
    }

    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }

    pub fn bytes_written(&self) -> u64 {
        self.pos
    }

    /// Duration so far, from the first to the last sample timestamp.
    pub fn duration_us(&self) -> u64 {
        match (self.samples.first(), self.samples.last()) {
            (Some(a), Some(b)) => b.pts_us.saturating_sub(a.pts_us),
            _ => 0,
        }
    }

    /// Appends one access unit, already length-prefixed. Timestamps must not go backwards.
    pub fn write_sample(&mut self, sample: &[u8], pts_us: u64, sync: bool) -> std::io::Result<()> {
        if sample.is_empty() {
            return Ok(());
        }
        let pts_us = self
            .samples
            .last()
            .map(|s| pts_us.max(s.pts_us + 1))
            .unwrap_or(pts_us);
        self.out.write_all(sample)?;
        self.samples.push(Sample {
            offset: self.pos,
            size: sample.len() as u32,
            pts_us,
            sync,
        });
        self.pos += sample.len() as u64;
        Ok(())
    }

    fn durations(&self) -> Vec<u32> {
        let to_ticks = |us: u64| (us * u64::from(TIMESCALE) / 1_000_000).max(1) as u32;
        let mut d: Vec<u32> = self
            .samples
            .windows(2)
            .map(|w| to_ticks(w[1].pts_us - w[0].pts_us))
            .collect();
        if !self.samples.is_empty() {
            // Last frame: repeat the median gap (60 fps if unknown).
            let mut sorted = d.clone();
            sorted.sort_unstable();
            d.push(sorted.get(sorted.len() / 2).copied().unwrap_or(TIMESCALE / 60));
        }
        d
    }

    fn sample_entry(&self) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&[0u8; 6]);
        be16(&mut v, 1); // data_reference_index
        v.extend_from_slice(&[0u8; 16]); // pre_defined + reserved
        be16(&mut v, self.width);
        be16(&mut v, self.height);
        be32(&mut v, 0x0048_0000);
        be32(&mut v, 0x0048_0000);
        be32(&mut v, 0);
        be16(&mut v, 1); // frame_count
        let mut name = [0u8; 32];
        let label = b"iPhone Link";
        name[0] = label.len() as u8;
        name[1..=label.len()].copy_from_slice(label);
        v.extend_from_slice(&name);
        be16(&mut v, 0x0018);
        be16(&mut v, 0xFFFF);
        let (entry, cfg) = match self.codec {
            VideoCodec::Hevc => (b"hvc1", b"hvcC"),
            VideoCodec::H264 => (b"avc1", b"avcC"),
        };
        v.extend_from_slice(&mp4_box(cfg, &self.config));
        mp4_box(entry, &v)
    }

    fn moov(&self) -> Vec<u8> {
        let durations = self.durations();
        let media_dur: u64 = durations.iter().map(|&d| u64::from(d)).sum();
        let movie_dur = media_dur * 1000 / u64::from(TIMESCALE);

        let mut mvhd = Vec::new();
        be64(&mut mvhd, 0);
        be64(&mut mvhd, 0);
        be32(&mut mvhd, 1000);
        be64(&mut mvhd, movie_dur);
        be32(&mut mvhd, 0x0001_0000);
        be16(&mut mvhd, 0x0100);
        mvhd.extend_from_slice(&[0u8; 10]);
        for m in UNITY_MATRIX {
            be32(&mut mvhd, m);
        }
        mvhd.extend_from_slice(&[0u8; 24]);
        be32(&mut mvhd, 2);
        let mvhd = full_box(b"mvhd", 1, 0, &mvhd);

        let mut tkhd = Vec::new();
        be64(&mut tkhd, 0);
        be64(&mut tkhd, 0);
        be32(&mut tkhd, 1);
        be32(&mut tkhd, 0);
        be64(&mut tkhd, movie_dur);
        tkhd.extend_from_slice(&[0u8; 8]);
        be16(&mut tkhd, 0);
        be16(&mut tkhd, 0);
        be16(&mut tkhd, 0);
        be16(&mut tkhd, 0);
        for m in UNITY_MATRIX {
            be32(&mut tkhd, m);
        }
        be32(&mut tkhd, u32::from(self.width) << 16);
        be32(&mut tkhd, u32::from(self.height) << 16);
        let tkhd = full_box(b"tkhd", 1, 3, &tkhd);

        let mut mdhd = Vec::new();
        be64(&mut mdhd, 0);
        be64(&mut mdhd, 0);
        be32(&mut mdhd, TIMESCALE);
        be64(&mut mdhd, media_dur);
        be16(&mut mdhd, 0x55C4); // "und"
        be16(&mut mdhd, 0);
        let mdhd = full_box(b"mdhd", 1, 0, &mdhd);

        let mut hdlr = Vec::new();
        be32(&mut hdlr, 0);
        hdlr.extend_from_slice(b"vide");
        hdlr.extend_from_slice(&[0u8; 12]);
        hdlr.extend_from_slice(b"iPhone Link video\0");
        let hdlr = full_box(b"hdlr", 0, 0, &hdlr);

        let vmhd = full_box(b"vmhd", 0, 1, &[0u8; 8]);
        let url = full_box(b"url ", 0, 1, &[]);
        let mut dref = Vec::new();
        be32(&mut dref, 1);
        dref.extend_from_slice(&url);
        let dinf = mp4_box(b"dinf", &full_box(b"dref", 0, 0, &dref));

        let mut stsd = Vec::new();
        be32(&mut stsd, 1);
        stsd.extend_from_slice(&self.sample_entry());
        let stsd = full_box(b"stsd", 0, 0, &stsd);

        // stts: run-length durations
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for &d in &durations {
            match runs.last_mut() {
                Some((n, dd)) if *dd == d => *n += 1,
                _ => runs.push((1, d)),
            }
        }
        let mut stts = Vec::new();
        be32(&mut stts, runs.len() as u32);
        for (n, d) in runs {
            be32(&mut stts, n);
            be32(&mut stts, d);
        }
        let stts = full_box(b"stts", 0, 0, &stts);

        let syncs: Vec<u32> = self
            .samples
            .iter()
            .enumerate()
            .filter(|(_, s)| s.sync)
            .map(|(i, _)| i as u32 + 1)
            .collect();
        let mut stss = Vec::new();
        be32(&mut stss, syncs.len() as u32);
        for s in syncs {
            be32(&mut stss, s);
        }
        let stss = full_box(b"stss", 0, 0, &stss);

        // One sample per chunk.
        let mut stsc = Vec::new();
        be32(&mut stsc, 1);
        be32(&mut stsc, 1);
        be32(&mut stsc, 1);
        be32(&mut stsc, 1);
        let stsc = full_box(b"stsc", 0, 0, &stsc);

        let mut stsz = Vec::new();
        be32(&mut stsz, 0);
        be32(&mut stsz, self.samples.len() as u32);
        for s in &self.samples {
            be32(&mut stsz, s.size);
        }
        let stsz = full_box(b"stsz", 0, 0, &stsz);

        let mut co64 = Vec::new();
        be32(&mut co64, self.samples.len() as u32);
        for s in &self.samples {
            be64(&mut co64, s.offset);
        }
        let co64 = full_box(b"co64", 0, 0, &co64);

        let stbl = mp4_box(b"stbl", &[stsd, stts, stss, stsc, stsz, co64].concat());
        let minf = mp4_box(b"minf", &[vmhd, dinf, stbl].concat());
        let mdia = mp4_box(b"mdia", &[mdhd, hdlr, minf].concat());
        let trak = mp4_box(b"trak", &[tkhd, mdia].concat());
        mp4_box(b"moov", &[mvhd, trak].concat())
    }

    /// Patches the `mdat` size and appends `moov`. Returns the sample count.
    pub fn finish(mut self) -> std::io::Result<usize> {
        let moov = self.moov();
        let mdat_size = self.pos - self.mdat_start;
        self.out.write_all(&moov)?;
        self.out.seek(SeekFrom::Start(self.mdat_start + 8))?;
        self.out.write_all(&mdat_size.to_be_bytes())?;
        self.out.flush()?;
        Ok(self.samples.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_annex_b_with_mixed_start_codes() {
        let data = [0, 0, 0, 1, 0x40, 1, 2, 0, 0, 1, 0x42, 3, 0, 0, 0, 1, 0x44, 5];
        let n = split_annex_b(&data);
        assert_eq!(n, vec![&[0x40, 1, 2][..], &[0x42, 3][..], &[0x44, 5][..]]);
    }

    #[test]
    fn sample_drops_aud_and_prefixes_lengths() {
        let aud = [0x46u8, 0x01, 0x50];
        let slice = [0x26u8, 0x01, 0xAF];
        let s = nalus_to_sample(VideoCodec::Hevc, &[&aud, &slice]);
        assert_eq!(s, vec![0, 0, 0, 3, 0x26, 0x01, 0xAF]);
    }

    #[test]
    fn writes_consistent_boxes() {
        let dir = std::env::temp_dir().join(format!("mp4mux-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.mp4");
        let mut w = Mp4Writer::create(&path, VideoCodec::Hevc, vec![1, 2, 3], 1184, 2576).unwrap();
        for i in 0..5u64 {
            w.write_sample(&[0, 0, 0, 2, 0x26, 0x01], i * 16_667, i == 0).unwrap();
        }
        assert_eq!(w.finish().unwrap(), 5);
        let bytes = std::fs::read(&path).unwrap();
        // ftyp then a 64-bit mdat whose size covers exactly the samples.
        let ftyp_len = u32::from_be_bytes(bytes[0..4].try_into().unwrap()) as usize;
        assert_eq!(&bytes[ftyp_len + 4..ftyp_len + 8], b"mdat");
        let mdat_len = u64::from_be_bytes(bytes[ftyp_len + 8..ftyp_len + 16].try_into().unwrap()) as usize;
        assert_eq!(mdat_len, 16 + 5 * 6);
        let moov_at = ftyp_len + mdat_len;
        assert_eq!(&bytes[moov_at + 4..moov_at + 8], b"moov");
        let moov_len = u32::from_be_bytes(bytes[moov_at..moov_at + 4].try_into().unwrap()) as usize;
        assert_eq!(moov_at + moov_len, bytes.len());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
