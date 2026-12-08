//! macOS audio: AAC / AAC-ELD decoding with AudioToolbox's `AudioConverter`
//! and playback with an `AudioQueue`. These take the place of `zlaac.dll` and
//! `waveOut` on Windows; the jitter queue, gain ramp and framing logic in
//! `audio.rs` are shared.
//!
//! Plain FFI against the system frameworks, so no extra crates are needed.

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::aac_cookie::{asc_object_type, esds_cookie};

type OSStatus = i32;
type AudioConverterRef = *mut c_void;
type AudioQueueRef = *mut c_void;
type AudioQueueBufferRef = *mut AudioQueueBuffer;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct AudioStreamBasicDescription {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AudioStreamPacketDescription {
    start_offset: i64,
    variable_frames_in_packet: u32,
    data_byte_size: u32,
}

#[repr(C)]
struct AudioBuffer {
    number_channels: u32,
    data_byte_size: u32,
    data: *mut c_void,
}

#[repr(C)]
struct AudioBufferList {
    number_buffers: u32,
    buffers: [AudioBuffer; 1],
}

#[repr(C)]
struct AudioQueueBuffer {
    audio_data_bytes_capacity: u32,
    audio_data: *mut c_void,
    audio_data_byte_size: u32,
    user_data: *mut c_void,
    packet_description_capacity: u32,
    packet_descriptions: *mut AudioStreamPacketDescription,
    packet_description_count: u32,
}

type InputDataProc = unsafe extern "C" fn(
    converter: AudioConverterRef,
    io_number_data_packets: *mut u32,
    io_data: *mut AudioBufferList,
    out_packet_desc: *mut *mut AudioStreamPacketDescription,
    user_data: *mut c_void,
) -> OSStatus;

type OutputCallback =
    unsafe extern "C" fn(user_data: *mut c_void, aq: AudioQueueRef, buffer: AudioQueueBufferRef);

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioConverterNew(
        src: *const AudioStreamBasicDescription,
        dst: *const AudioStreamBasicDescription,
        out: *mut AudioConverterRef,
    ) -> OSStatus;
    fn AudioConverterSetProperty(
        conv: AudioConverterRef,
        id: u32,
        size: u32,
        data: *const c_void,
    ) -> OSStatus;
    fn AudioConverterFillComplexBuffer(
        conv: AudioConverterRef,
        input: InputDataProc,
        user_data: *mut c_void,
        io_output_packets: *mut u32,
        out_data: *mut AudioBufferList,
        out_desc: *mut AudioStreamPacketDescription,
    ) -> OSStatus;
    fn AudioConverterDispose(conv: AudioConverterRef) -> OSStatus;
    fn AudioFormatGetProperty(
        id: u32,
        specifier_size: u32,
        specifier: *const c_void,
        io_size: *mut u32,
        out: *mut c_void,
    ) -> OSStatus;

    fn AudioQueueNewOutput(
        format: *const AudioStreamBasicDescription,
        callback: OutputCallback,
        user_data: *mut c_void,
        run_loop: *const c_void,
        run_loop_mode: *const c_void,
        flags: u32,
        out: *mut AudioQueueRef,
    ) -> OSStatus;
    fn AudioQueueAllocateBuffer(aq: AudioQueueRef, size: u32, out: *mut AudioQueueBufferRef) -> OSStatus;
    fn AudioQueueEnqueueBuffer(
        aq: AudioQueueRef,
        buffer: AudioQueueBufferRef,
        n_desc: u32,
        desc: *const AudioStreamPacketDescription,
    ) -> OSStatus;
    fn AudioQueueStart(aq: AudioQueueRef, start_time: *const c_void) -> OSStatus;
    fn AudioQueueReset(aq: AudioQueueRef) -> OSStatus;
    fn AudioQueueDispose(aq: AudioQueueRef, immediate: u8) -> OSStatus;
    fn AudioQueueSetParameter(aq: AudioQueueRef, id: u32, value: f32) -> OSStatus;
}

const fn fourcc(s: &[u8; 4]) -> u32 {
    ((s[0] as u32) << 24) | ((s[1] as u32) << 16) | ((s[2] as u32) << 8) | (s[3] as u32)
}

const K_AUDIO_FORMAT_LINEAR_PCM: u32 = fourcc(b"lpcm");
const K_AUDIO_FORMAT_MPEG4_AAC: u32 = fourcc(b"aac ");
const K_AUDIO_FORMAT_MPEG4_AAC_ELD: u32 = fourcc(b"aace");
const K_FLAG_SIGNED_INTEGER: u32 = 1 << 2;
const K_FLAG_PACKED: u32 = 1 << 3;
const K_CONVERTER_DECOMPRESSION_MAGIC_COOKIE: u32 = fourcc(b"dmgc");
const K_AUDIO_FORMAT_PROPERTY_FORMAT_INFO: u32 = fourcc(b"fmti");
const K_AUDIO_QUEUE_PARAM_VOLUME: u32 = 1;
/// Returned by our input callback when it has no more data for this call.
const NO_MORE_INPUT: OSStatus = 0x6E6F_6474; // 'nodt'

fn os_err(what: &str, st: OSStatus) -> String {
    let b = st.to_be_bytes();
    if b.iter().all(|c| c.is_ascii_graphic()) {
        format!("{what} failed ('{}')", String::from_utf8_lossy(&b))
    } else {
        format!("{what} failed ({st})")
    }
}

struct InputState {
    data: *const u8,
    len: usize,
    consumed: bool,
    desc: AudioStreamPacketDescription,
}

unsafe extern "C" fn supply_one_packet(
    _conv: AudioConverterRef,
    io_packets: *mut u32,
    io_data: *mut AudioBufferList,
    out_desc: *mut *mut AudioStreamPacketDescription,
    user: *mut c_void,
) -> OSStatus {
    let st = &mut *(user as *mut InputState);
    if st.consumed || st.len == 0 {
        *io_packets = 0;
        return NO_MORE_INPUT;
    }
    st.consumed = true;
    *io_packets = 1;
    (*io_data).number_buffers = 1;
    (*io_data).buffers[0].data = st.data as *mut c_void;
    (*io_data).buffers[0].data_byte_size = st.len as u32;
    st.desc = AudioStreamPacketDescription {
        start_offset: 0,
        variable_frames_in_packet: 0,
        data_byte_size: st.len as u32,
    };
    if !out_desc.is_null() {
        *out_desc = &mut st.desc;
    }
    0
}

/// Decodes AAC-LC or AAC-ELD access units to interleaved 16-bit stereo PCM.
pub struct MacAacDecoder {
    conv: AudioConverterRef,
    out_channels: u32,
    asc: Vec<u8>,
    in_rate: u32,
    out_rate: u32,
    raw_cookie: bool,
    decoded_ok: u64,
    errors_in_a_row: u32,
    out_buf: Vec<i16>,
}

unsafe impl Send for MacAacDecoder {}

impl MacAacDecoder {
    pub fn open(asc: &[u8], in_rate: u32, out_rate: u32) -> Result<Self, String> {
        let mut d = MacAacDecoder {
            conv: ptr::null_mut(),
            out_channels: 2,
            asc: asc.to_vec(),
            in_rate,
            out_rate,
            raw_cookie: false,
            decoded_ok: 0,
            errors_in_a_row: 0,
            out_buf: vec![0; 8192 * 2],
        };
        d.build()?;
        Ok(d)
    }

    fn build(&mut self) -> Result<(), String> {
        self.dispose();
        let aot = asc_object_type(&self.asc);
        let eld = aot == 39;
        let cookie = if self.raw_cookie {
            self.asc.clone()
        } else {
            esds_cookie(&self.asc)
        };
        let mut src = AudioStreamBasicDescription {
            sample_rate: f64::from(self.in_rate),
            format_id: if eld {
                K_AUDIO_FORMAT_MPEG4_AAC_ELD
            } else {
                K_AUDIO_FORMAT_MPEG4_AAC
            },
            frames_per_packet: if eld { 480 } else { 1024 },
            channels_per_frame: 2,
            ..Default::default()
        };
        // Let AudioToolbox read the real parameters from the cookie when it can.
        let mut parsed = src;
        let mut size = std::mem::size_of::<AudioStreamBasicDescription>() as u32;
        let st = unsafe {
            AudioFormatGetProperty(
                K_AUDIO_FORMAT_PROPERTY_FORMAT_INFO,
                cookie.len() as u32,
                cookie.as_ptr().cast(),
                &mut size,
                (&mut parsed as *mut AudioStreamBasicDescription).cast(),
            )
        };
        if st == 0 && parsed.sample_rate > 0.0 && parsed.channels_per_frame > 0 {
            src = parsed;
        }
        let out_ch = src.channels_per_frame.clamp(1, 2);
        let dst = AudioStreamBasicDescription {
            sample_rate: f64::from(self.out_rate),
            format_id: K_AUDIO_FORMAT_LINEAR_PCM,
            format_flags: K_FLAG_SIGNED_INTEGER | K_FLAG_PACKED,
            bytes_per_packet: 2 * out_ch,
            frames_per_packet: 1,
            bytes_per_frame: 2 * out_ch,
            channels_per_frame: out_ch,
            bits_per_channel: 16,
            reserved: 0,
        };
        let mut conv: AudioConverterRef = ptr::null_mut();
        let st = unsafe { AudioConverterNew(&src, &dst, &mut conv) };
        if st != 0 || conv.is_null() {
            return Err(os_err("AudioConverterNew", st));
        }
        let st = unsafe {
            AudioConverterSetProperty(
                conv,
                K_CONVERTER_DECOMPRESSION_MAGIC_COOKIE,
                cookie.len() as u32,
                cookie.as_ptr().cast(),
            )
        };
        if st != 0 {
            crate::diag_log::record(
                "audio",
                &format!("mac decoder: cookie ({}) not taken: {}", if self.raw_cookie { "asc" } else { "esds" }, os_err("set cookie", st)),
            );
        }
        self.conv = conv;
        self.out_channels = out_ch;
        crate::diag_log::record(
            "audio",
            &format!(
                "mac decoder ready: aot={aot} {} Hz {} ch -> {} Hz {} ch ({} cookie)",
                src.sample_rate,
                src.channels_per_frame,
                self.out_rate,
                out_ch,
                if self.raw_cookie { "asc" } else { "esds" }
            ),
        );
        Ok(())
    }

    fn dispose(&mut self) {
        if !self.conv.is_null() {
            unsafe {
                AudioConverterDispose(self.conv);
            }
            self.conv = ptr::null_mut();
        }
    }

    /// Decodes one access unit. Returns interleaved stereo samples (may be
    /// empty while the decoder fills its delay line).
    pub fn decode(&mut self, au: &[u8]) -> Result<Vec<i16>, String> {
        if au.is_empty() {
            return Ok(Vec::new());
        }
        let res = self.decode_once(au);
        match &res {
            Ok(_) => {
                self.decoded_ok += 1;
                self.errors_in_a_row = 0;
            }
            Err(_) => {
                self.errors_in_a_row += 1;
                // Never decoded anything: try the other cookie layout once.
                if self.decoded_ok == 0 && self.errors_in_a_row == 8 {
                    self.raw_cookie = !self.raw_cookie;
                    self.errors_in_a_row = 0;
                    if let Err(e) = self.build() {
                        crate::diag_log::record("audio", &format!("mac decoder rebuild failed: {e}"));
                    }
                }
            }
        }
        res
    }

    fn decode_once(&mut self, au: &[u8]) -> Result<Vec<i16>, String> {
        if self.conv.is_null() {
            return Err("decoder not open".into());
        }
        let mut input = InputState {
            data: au.as_ptr(),
            len: au.len(),
            consumed: false,
            desc: AudioStreamPacketDescription::default(),
        };
        let frames_cap = (self.out_buf.len() as u32) / self.out_channels;
        let mut out_frames = frames_cap;
        let mut list = AudioBufferList {
            number_buffers: 1,
            buffers: [AudioBuffer {
                number_channels: self.out_channels,
                data_byte_size: frames_cap * self.out_channels * 2,
                data: self.out_buf.as_mut_ptr().cast(),
            }],
        };
        let st = unsafe {
            AudioConverterFillComplexBuffer(
                self.conv,
                supply_one_packet,
                (&mut input as *mut InputState).cast(),
                &mut out_frames,
                &mut list,
                ptr::null_mut(),
            )
        };
        if st != 0 && st != NO_MORE_INPUT {
            return Err(os_err("AudioConverterFillComplexBuffer", st));
        }
        let n = (out_frames * self.out_channels) as usize;
        let n = n.min(self.out_buf.len());
        if self.out_channels == 2 {
            Ok(self.out_buf[..n].to_vec())
        } else {
            let mut v = Vec::with_capacity(n * 2);
            for &s in &self.out_buf[..n] {
                v.push(s);
                v.push(s);
            }
            Ok(v)
        }
    }
}

impl Drop for MacAacDecoder {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Buffer flags shared with the AudioQueue callback thread.
struct QueueShared {
    done: Vec<AtomicBool>,
}

unsafe extern "C" fn buffer_done(user: *mut c_void, _aq: AudioQueueRef, buf: AudioQueueBufferRef) {
    if user.is_null() || buf.is_null() {
        return;
    }
    let shared = &*(user as *const QueueShared);
    let idx = (*buf).user_data as usize;
    if let Some(flag) = shared.done.get(idx) {
        flag.store(true, Ordering::Release);
    }
}

/// An `AudioQueue` with a fixed set of buffers that are filled from the
/// caller's thread, like `waveOut` headers on Windows.
pub struct MacQueuePlayer {
    aq: AudioQueueRef,
    buffers: Vec<AudioQueueBufferRef>,
    in_flight: Vec<usize>,
    shared: *const QueueShared,
    started: bool,
    capacity_bytes: u32,
    pub sample_rate: u32,
}

unsafe impl Send for MacQueuePlayer {}

impl MacQueuePlayer {
    /// Opens a 16-bit stereo output queue on the default device.
    pub fn open(sample_rate: u32, slots: usize, capacity_bytes: u32) -> Result<Self, String> {
        let fmt = AudioStreamBasicDescription {
            sample_rate: f64::from(sample_rate),
            format_id: K_AUDIO_FORMAT_LINEAR_PCM,
            format_flags: K_FLAG_SIGNED_INTEGER | K_FLAG_PACKED,
            bytes_per_packet: 4,
            frames_per_packet: 1,
            bytes_per_frame: 4,
            channels_per_frame: 2,
            bits_per_channel: 16,
            reserved: 0,
        };
        let shared = Arc::new(QueueShared {
            done: (0..slots).map(|_| AtomicBool::new(false)).collect(),
        });
        let shared_ptr = Arc::into_raw(shared);
        let mut aq: AudioQueueRef = ptr::null_mut();
        let st = unsafe {
            AudioQueueNewOutput(
                &fmt,
                buffer_done,
                shared_ptr as *mut c_void,
                ptr::null(),
                ptr::null(),
                0,
                &mut aq,
            )
        };
        if st != 0 || aq.is_null() {
            unsafe { drop(Arc::from_raw(shared_ptr)) };
            return Err(os_err("AudioQueueNewOutput", st));
        }
        let mut buffers = Vec::with_capacity(slots);
        for i in 0..slots {
            let mut b: AudioQueueBufferRef = ptr::null_mut();
            let st = unsafe { AudioQueueAllocateBuffer(aq, capacity_bytes, &mut b) };
            if st != 0 || b.is_null() {
                unsafe {
                    AudioQueueDispose(aq, 1);
                    drop(Arc::from_raw(shared_ptr));
                }
                return Err(os_err("AudioQueueAllocateBuffer", st));
            }
            unsafe { (*b).user_data = i as *mut c_void };
            buffers.push(b);
        }
        Ok(MacQueuePlayer {
            aq,
            in_flight: vec![0; buffers.len()],
            buffers,
            shared: shared_ptr,
            started: false,
            capacity_bytes,
            sample_rate,
        })
    }

    fn shared(&self) -> &QueueShared {
        unsafe { &*self.shared }
    }

    /// Marks finished buffers free again.
    pub fn reclaim(&mut self) {
        for i in 0..self.buffers.len() {
            if self.in_flight[i] > 0 && self.shared().done[i].swap(false, Ordering::AcqRel) {
                self.in_flight[i] = 0;
            }
        }
    }

    pub fn in_flight_samples(&self) -> usize {
        self.in_flight.iter().sum()
    }

    pub fn free_slots(&self) -> usize {
        self.in_flight.iter().filter(|&&n| n == 0).count()
    }

    /// Largest block (in i16 samples) one buffer holds.
    pub fn max_block_samples(&self) -> usize {
        (self.capacity_bytes / 2) as usize
    }

    /// Queues one block of interleaved stereo samples. Returns false when no
    /// buffer is free or the queue refused it.
    pub fn submit(&mut self, block: &[i16]) -> bool {
        let Some(i) = self.in_flight.iter().position(|&n| n == 0) else {
            return false;
        };
        let n = block.len().min(self.max_block_samples());
        if n == 0 {
            return true;
        }
        let b = self.buffers[i];
        unsafe {
            ptr::copy_nonoverlapping(block.as_ptr(), (*b).audio_data as *mut i16, n);
            (*b).audio_data_byte_size = (n * 2) as u32;
        }
        self.shared().done[i].store(false, Ordering::Release);
        let st = unsafe { AudioQueueEnqueueBuffer(self.aq, b, 0, ptr::null()) };
        if st != 0 {
            return false;
        }
        self.in_flight[i] = n;
        if !self.started {
            let st = unsafe { AudioQueueStart(self.aq, ptr::null()) };
            if st == 0 {
                self.started = true;
            } else {
                crate::diag_log::record("audio", &os_err("AudioQueueStart", st));
            }
        }
        true
    }

    pub fn set_volume(&mut self, v: f32) {
        unsafe {
            AudioQueueSetParameter(self.aq, K_AUDIO_QUEUE_PARAM_VOLUME, v.clamp(0.0, 1.0));
        }
    }

    /// Drops everything queued.
    pub fn reset(&mut self) {
        unsafe {
            AudioQueueReset(self.aq);
        }
        for i in 0..self.buffers.len() {
            self.shared().done[i].store(false, Ordering::Release);
            self.in_flight[i] = 0;
        }
    }
}

impl Drop for MacQueuePlayer {
    fn drop(&mut self) {
        unsafe {
            // Immediate dispose stops the queue synchronously, so the callback
            // no longer runs when the shared flags are freed.
            AudioQueueDispose(self.aq, 1);
            drop(Arc::from_raw(self.shared));
        }
    }
}
