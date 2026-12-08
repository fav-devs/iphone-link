//! HEVC decoding with VideoToolbox (`VTDecompressionSession`), output as
//! IOSurface-backed BGRA `CVPixelBuffer`s: the Slint app copies them into RGBA
//! images, the SwiftUI app shows them on a layer as they are.
//!
//! The iPhone stream repeats VPS/SPS/PPS before every key frame, so the session
//! is (re)built from the in-band parameter sets whenever they change; until the
//! first set arrives, frames are refused with [`DecodeError::NeedKeyframe`].

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Mutex;

use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_media::{
    kCMBlockBufferAssureMemoryNowFlag, CMBlockBuffer, CMFormatDescription, CMSampleBuffer, CMTime,
    CMVideoFormatDescriptionCreateFromHEVCParameterSets,
};
use objc2_core_video::{
    kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA, CVImageBuffer,
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_video_toolbox::{
    kVTInvalidSessionErr, VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionOutputCallbackRecord,
    VTDecompressionSession,
};

use crate::annexb::{prepare_hevc_au, ParamSets};

#[derive(Debug)]
pub enum DecodeError {
    /// No usable session yet (no parameter sets seen, or the session was lost).
    /// The caller should ask the phone for a key frame.
    NeedKeyframe,
    /// A CoreMedia / VideoToolbox call failed with this `OSStatus`.
    Os(&'static str, i32),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::NeedKeyframe => write!(f, "waiting for a key frame"),
            DecodeError::Os(what, st) => write!(f, "{what} failed (OSStatus {st})"),
        }
    }
}

/// Where the output callback leaves the decoded image.
struct OutputSlot {
    frame: Mutex<Option<CFRetained<CVImageBuffer>>>,
    status: AtomicI32,
}

unsafe extern "C-unwind" fn on_decoded(
    refcon: *mut c_void,
    _source_frame_refcon: *mut c_void,
    status: i32,
    _info: VTDecodeInfoFlags,
    image: *mut CVImageBuffer,
    _pts: CMTime,
    _duration: CMTime,
) {
    // SAFETY: `refcon` is the `OutputSlot` boxed in `VtHevcDecoder`, which
    // outlives the session (the session is invalidated before the box drops).
    let slot = unsafe { &*(refcon as *const OutputSlot) };
    slot.status.store(status, Ordering::Relaxed);
    if status != 0 {
        return;
    }
    if let Some(img) = NonNull::new(image) {
        // SAFETY: VideoToolbox hands us a valid image buffer for the duration of
        // the callback; retaining it keeps it alive after.
        let retained = unsafe { CFRetained::retain(img) };
        *slot.frame.lock().unwrap_or_else(|e| e.into_inner()) = Some(retained);
    }
}

/// A decoded frame (a retained BGRA `CVPixelBuffer`).
pub struct DecodedFrame {
    buffer: CFRetained<CVImageBuffer>,
}

impl DecodedFrame {
    pub fn size(&self) -> (usize, usize) {
        (
            CVPixelBufferGetWidth(&self.buffer),
            CVPixelBufferGetHeight(&self.buffer),
        )
    }

    /// Hands the `CVPixelBuffer` over as a +1 retained pointer (for the
    /// SwiftUI app, which takes ownership with `takeRetainedValue()`).
    #[allow(dead_code)] // used by iphone-link-mac-core, not the Slint app
    pub fn into_raw_retained(self) -> *mut c_void {
        CFRetained::into_raw(self.buffer).as_ptr().cast()
    }

    /// Runs `f(bgra, bytes_per_row, width, height)` on the locked pixels.
    /// Returns `false` if the buffer is not BGRA or cannot be locked.
    pub fn with_bgra(&self, f: impl FnOnce(&[u8], usize, usize, usize) -> bool) -> bool {
        if CVPixelBufferGetPixelFormatType(&self.buffer) != kCVPixelFormatType_32BGRA {
            return false;
        }
        // SAFETY: the buffer is locked read-only around the reads below, and the
        // slice covers exactly `height * bytes_per_row` bytes of its memory.
        unsafe {
            if CVPixelBufferLockBaseAddress(&self.buffer, CVPixelBufferLockFlags::ReadOnly) != 0 {
                return false;
            }
            let base = CVPixelBufferGetBaseAddress(&self.buffer) as *const u8;
            let stride = CVPixelBufferGetBytesPerRow(&self.buffer);
            let height = CVPixelBufferGetHeight(&self.buffer);
            let width = CVPixelBufferGetWidth(&self.buffer);
            let ok = if base.is_null() {
                false
            } else {
                let src = std::slice::from_raw_parts(base, stride * height);
                f(src, stride, width, height)
            };
            CVPixelBufferUnlockBaseAddress(&self.buffer, CVPixelBufferLockFlags::ReadOnly);
            ok
        }
    }
}

pub struct VtHevcDecoder {
    slot: Box<OutputSlot>,
    params: Option<ParamSets>,
    format: Option<CFRetained<CMFormatDescription>>,
    session: Option<CFRetained<VTDecompressionSession>>,
}

impl Default for VtHevcDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl VtHevcDecoder {
    pub fn new() -> Self {
        Self {
            slot: Box::new(OutputSlot {
                frame: Mutex::new(None),
                status: AtomicI32::new(0),
            }),
            params: None,
            format: None,
            session: None,
        }
    }

    /// Drops the session; the next key frame builds a new one.
    pub fn reset(&mut self) {
        if let Some(s) = self.session.take() {
            // SAFETY: tearing down a session we created.
            unsafe { s.invalidate() };
        }
        self.format = None;
        self.params = None;
    }

    fn configure(&mut self, ps: &ParamSets) -> Result<(), DecodeError> {
        self.reset();

        let sets: [&[u8]; 3] = [&ps.vps, &ps.sps, &ps.pps];
        let ptrs: [NonNull<u8>; 3] = sets.map(|s| NonNull::from(&s[0]));
        let sizes: [usize; 3] = sets.map(<[u8]>::len);
        let mut fmt: *const CMFormatDescription = ptr::null();
        // SAFETY: three valid parameter-set pointers/sizes; `fmt` receives a +1 object.
        let st = unsafe {
            CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                None,
                3,
                NonNull::new(ptrs.as_ptr() as *mut NonNull<u8>).expect("array pointer"),
                NonNull::new(sizes.as_ptr() as *mut usize).expect("array pointer"),
                4,
                None,
                NonNull::from(&mut fmt),
            )
        };
        let fmt = match NonNull::new(fmt as *mut CMFormatDescription) {
            // SAFETY: a Create function returned this object with a +1 retain.
            Some(p) if st == 0 => unsafe { CFRetained::from_raw(p) },
            _ => return Err(DecodeError::Os("CMVideoFormatDescriptionCreateFromHEVCParameterSets", st)),
        };

        // Ask VideoToolbox for BGRA output so no YUV conversion is needed here,
        // in IOSurface-backed buffers that a Core Animation layer (the SwiftUI
        // app) or Metal can show without a copy.
        // SAFETY: reading immutable CoreVideo constants.
        let (fmt_key, io_key, metal_key): (&CFString, &CFString, &CFString) = unsafe {
            (
                kCVPixelBufferPixelFormatTypeKey,
                kCVPixelBufferIOSurfacePropertiesKey,
                kCVPixelBufferMetalCompatibilityKey,
            )
        };
        let fmt_value = CFNumber::new_i32(kCVPixelFormatType_32BGRA as i32);
        let io_value = CFDictionary::<CFString, CFType>::empty();
        let metal_value = CFBoolean::new(true);
        let values: [&CFType; 3] = [fmt_value.as_ref(), (*io_value).as_ref(), metal_value.as_ref()];
        let attrs = CFDictionary::<CFString, CFType>::from_slices(&[fmt_key, io_key, metal_key], &values);

        let record = VTDecompressionOutputCallbackRecord {
            decompressionOutputCallback: Some(on_decoded),
            decompressionOutputRefCon: &*self.slot as *const OutputSlot as *mut c_void,
        };
        let mut session: *mut VTDecompressionSession = ptr::null_mut();
        // SAFETY: valid format description, attributes dictionary and callback
        // record; `session` receives a +1 object.
        let st = unsafe {
            VTDecompressionSession::create(
                None,
                &fmt,
                None,
                Some(AsRef::<CFDictionary>::as_ref(&*attrs)),
                &record,
                NonNull::from(&mut session),
            )
        };
        let session = match NonNull::new(session) {
            // SAFETY: a Create function returned this object with a +1 retain.
            Some(p) if st == 0 => unsafe { CFRetained::from_raw(p) },
            _ => return Err(DecodeError::Os("VTDecompressionSessionCreate", st)),
        };

        self.format = Some(fmt);
        self.session = Some(session);
        self.params = Some(ps.clone());
        Ok(())
    }

    /// Decodes one Annex-B access unit. `Ok(None)` means the unit held no
    /// picture (or the decoder dropped it).
    pub fn decode(&mut self, annex_b: &[u8]) -> Result<Option<DecodedFrame>, DecodeError> {
        let au = prepare_hevc_au(annex_b);
        if let Some(ps) = au.params.as_ref() {
            if self.params.as_ref() != Some(ps) || self.session.is_none() {
                self.configure(ps)?;
            }
        }
        let (Some(session), Some(format)) = (self.session.as_ref(), self.format.as_ref()) else {
            return Err(DecodeError::NeedKeyframe);
        };
        if !au.has_vcl || au.sample.is_empty() {
            return Ok(None);
        }

        let len = au.sample.len();
        let mut block: *mut CMBlockBuffer = ptr::null_mut();
        // SAFETY: CoreMedia allocates `len` bytes; `block` receives a +1 object.
        let st = unsafe {
            CMBlockBuffer::create_with_memory_block(
                None,
                ptr::null_mut(),
                len,
                None,
                ptr::null(),
                0,
                len,
                kCMBlockBufferAssureMemoryNowFlag,
                NonNull::from(&mut block),
            )
        };
        let block = match NonNull::new(block) {
            // SAFETY: +1 object from a Create function.
            Some(p) if st == 0 => unsafe { CFRetained::from_raw(p) },
            _ => return Err(DecodeError::Os("CMBlockBufferCreateWithMemoryBlock", st)),
        };
        // SAFETY: copies `len` bytes from our sample into the block's own memory.
        let st = unsafe {
            CMBlockBuffer::replace_data_bytes(
                NonNull::new(au.sample.as_ptr() as *mut c_void).expect("non-empty sample"),
                &block,
                0,
                len,
            )
        };
        if st != 0 {
            return Err(DecodeError::Os("CMBlockBufferReplaceDataBytes", st));
        }

        let sample_sizes = [len];
        let mut sample: *mut CMSampleBuffer = ptr::null_mut();
        // SAFETY: one sample of `len` bytes, no timing info; `sample` receives a +1 object.
        let st = unsafe {
            CMSampleBuffer::create_ready(
                None,
                Some(&block),
                Some(format),
                1,
                0,
                ptr::null(),
                1,
                sample_sizes.as_ptr(),
                NonNull::from(&mut sample),
            )
        };
        let sample = match NonNull::new(sample) {
            // SAFETY: +1 object from a Create function.
            Some(p) if st == 0 => unsafe { CFRetained::from_raw(p) },
            _ => return Err(DecodeError::Os("CMSampleBufferCreateReady", st)),
        };

        *self.slot.frame.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.slot.status.store(0, Ordering::Relaxed);
        let mut info = VTDecodeInfoFlags(0);
        // SAFETY: synchronous decode (no flags), so the callback has run when this returns;
        // waiting for asynchronous frames below makes sure of it.
        let st = unsafe {
            let st = session.decode_frame(&sample, VTDecodeFrameFlags(0), ptr::null_mut(), &mut info);
            session.wait_for_asynchronous_frames();
            st
        };
        if st != 0 {
            if st == kVTInvalidSessionErr {
                // The session died (e.g. the Mac slept); rebuild on the next key frame.
                self.reset();
                return Err(DecodeError::NeedKeyframe);
            }
            return Err(DecodeError::Os("VTDecompressionSessionDecodeFrame", st));
        }
        let cb_status = self.slot.status.load(Ordering::Relaxed);
        if cb_status != 0 {
            return Err(DecodeError::Os("decode callback", cb_status));
        }
        let frame = self.slot.frame.lock().unwrap_or_else(|e| e.into_inner()).take();
        Ok(frame.map(|buffer| DecodedFrame { buffer }))
    }
}

impl Drop for VtHevcDecoder {
    fn drop(&mut self) {
        self.reset();
    }
}
