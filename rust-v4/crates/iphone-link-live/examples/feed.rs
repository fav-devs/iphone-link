//! Feeds a video file through the live output exactly as the mirroring path does, so a page
//! can be tested without an iPhone. Test tool only: it prints the link, key included.
//!
//! Make a stream (an access unit delimiter before each frame marks where frames start):
//!   ffmpeg -f lavfi -i testsrc2=size=390x844:rate=30 -t 10 -c:v libx264 -profile:v high \
//!     -g 60 -bsf:v h264_metadata=aud=insert -f h264 phone.h264
//! Then: cargo run -p iphone-link-live --example feed -- phone.h264 [port] [key-folder]
//! It loops the file at 30 frames a second until stopped; `--once` plays it once and then
//! goes quiet, as a phone that stops mirroring does.

use std::time::{Duration, Instant};

use iphone_link_live::codec::{avcc_from, length_prefixed, split_annex_b};
use iphone_link_live::Codec;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let once = args.iter().any(|a| a == "--once");
    let positional: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    let path = positional.first().expect("the .h264 file to play");
    let port: u16 = positional
        .get(1)
        .and_then(|p| p.parse().ok())
        .unwrap_or(iphone_link_live::DEFAULT_PORT);
    let key_dir = positional
        .get(2)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(iphone_link_live::default_key_dir);
    let data = std::fs::read(path).expect("read the stream");
    let nalus = split_annex_b(&data);

    // Frames: the NAL units between access unit delimiters (type 9).
    let mut frames: Vec<Vec<&[u8]>> = Vec::new();
    let (mut sps, mut pps) = (None, None);
    for nalu in nalus {
        match nalu[0] & 0x1f {
            9 => frames.push(Vec::new()),
            7 => sps = Some(nalu),
            8 => pps = Some(nalu),
            _ => {
                if let Some(frame) = frames.last_mut() {
                    frame.push(nalu);
                }
            }
        }
    }
    frames.retain(|f| !f.is_empty());
    let record = avcc_from(sps.expect("an SPS"), pps.expect("a PPS"));
    let (width, height) = sps_size(sps.unwrap()).unwrap_or((390, 844));

    let link = iphone_link_live::start(port, &key_dir).expect("start the live output");
    println!("{link}");
    iphone_link_live::set_config(Codec::H264, &record, width, height);
    let started = Instant::now();
    let mut index: u64 = 0;
    loop {
        let frame = &frames[(index as usize) % frames.len()];
        if once && index as usize >= frames.len() {
            std::thread::sleep(Duration::from_secs(3600));
        }
        let is_keyframe = frame.iter().any(|n| n[0] & 0x1f == 5);
        iphone_link_live::on_sample(
            Codec::H264,
            length_prefixed(frame),
            is_keyframe,
            index * 33_333,
        );
        index += 1;
        let due = started + Duration::from_micros(index * 33_333);
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
    }
}

/// Width and height from an SPS (enough of it for test streams: no cropping beyond the frame).
fn sps_size(sps: &[u8]) -> Option<(u32, u32)> {
    let raw = unescape(&sps[1..]);
    let mut bits = Bits::new(&raw);
    let profile = bits.read(8)?;
    bits.read(16)?;
    bits.exp_golomb()?;
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        let chroma = bits.exp_golomb()?;
        if chroma == 3 {
            bits.read(1)?;
        }
        bits.exp_golomb()?;
        bits.exp_golomb()?;
        bits.read(1)?;
        if bits.read(1)? == 1 {
            return None;
        }
    }
    bits.exp_golomb()?;
    let order = bits.exp_golomb()?;
    if order == 0 {
        bits.exp_golomb()?;
    } else if order == 1 {
        return None;
    }
    bits.exp_golomb()?;
    bits.read(1)?;
    let width_mbs = bits.exp_golomb()? + 1;
    let height_units = bits.exp_golomb()? + 1;
    let frame_only = bits.read(1)?;
    if frame_only == 0 {
        bits.read(1)?;
    }
    bits.read(1)?;
    let (mut crop_x, mut crop_y) = (0, 0);
    if bits.read(1)? == 1 {
        let (l, r, t, b) = (
            bits.exp_golomb()?,
            bits.exp_golomb()?,
            bits.exp_golomb()?,
            bits.exp_golomb()?,
        );
        crop_x = (l + r) * 2;
        crop_y = (t + b) * 2 * (2 - frame_only);
    }
    Some((
        width_mbs * 16 - crop_x,
        height_units * 16 * (2 - frame_only) - crop_y,
    ))
}

fn unescape(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0;
    for &b in data {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

struct Bits<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    fn read(&mut self, count: usize) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..count {
            let byte = *self.data.get(self.position / 8)?;
            value = (value << 1) | u32::from((byte >> (7 - self.position % 8)) & 1);
            self.position += 1;
        }
        Some(value)
    }

    fn exp_golomb(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.read(1)? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.read(zeros)?)
    }
}
