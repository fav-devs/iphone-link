import CoreMedia
import Foundation
import ScreenCaptureKit
import VideoToolbox

/// Captures one Simulator window with ScreenCaptureKit and encodes it as
/// low-latency H.264 (no B-frames, a keyframe at least every 2 seconds).
final class SimStreamer: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    /// SPS and PPS, sent before every keyframe.
    var onParameterSets: ((Data, Data) -> Void)?
    /// AVCC data (4-byte lengths) and whether it is a keyframe.
    var onFrame: ((Data, Bool) -> Void)?
    var onStopped: ((String?) -> Void)?

    private let queue = DispatchQueue(label: "simlink.capture", qos: .userInteractive)
    private var stream: SCStream?
    private var session: VTCompressionSession?
    private var sessionSize = (0, 0)
    private var forceKeyframe = true
    private var lastPixelBuffer: CVPixelBuffer?
    private var lastPTS = CMTime.zero
    private(set) var framesEncoded = 0

    /// Pixel size of the stream, known once capture starts.
    private(set) var pixelSize = CGSize.zero

    /// The Simulator window's title bar and toolbar, in points. It is cut from
    /// the picture (and from touch mapping), so the phone only sees the device.
    static let topInset: CGFloat = 52

    func start(window: SCWindow) async throws {
        await stop()
        let filter = SCContentFilter(desktopIndependentWindow: window)
        let config = SCStreamConfiguration()
        let scale = CGFloat(filter.pointPixelScale)
        let inset = filter.contentRect.height > 300 ? Self.topInset : 0
        let crop = CGRect(x: 0, y: inset, width: filter.contentRect.width, height: filter.contentRect.height - inset)
        if inset > 0 { config.sourceRect = crop }
        var w = crop.width * scale
        var h = crop.height * scale
        // Keep within what a phone decodes comfortably.
        let maxSide: CGFloat = 2400
        if max(w, h) > maxSide {
            let k = maxSide / max(w, h)
            w *= k
            h *= k
        }
        // H.264 wants even sizes.
        config.width = max(2, Int(w) & ~1)
        config.height = max(2, Int(h) & ~1)
        config.minimumFrameInterval = CMTime(value: 1, timescale: 60)
        config.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        config.showsCursor = false
        config.queueDepth = 4
        config.capturesAudio = false
        pixelSize = CGSize(width: config.width, height: config.height)

        let s = SCStream(filter: filter, configuration: config, delegate: self)
        try s.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
        try await s.startCapture()
        queue.sync {
            self.stream = s
            self.forceKeyframe = true
        }
    }

    func stop() async {
        let s: SCStream? = queue.sync {
            let s = self.stream
            self.stream = nil
            if let session = self.session {
                VTCompressionSessionInvalidate(session)
            }
            self.session = nil
            self.sessionSize = (0, 0)
            self.lastPixelBuffer = nil
            return s
        }
        try? await s?.stopCapture()
    }

    /// The next frame is a keyframe. When the window is not changing (no new
    /// frames arrive), the last frame is encoded again at once.
    func requestKeyframe() {
        queue.async {
            self.forceKeyframe = true
            if let pb = self.lastPixelBuffer {
                self.lastPTS = CMTimeAdd(self.lastPTS, CMTime(value: 1, timescale: 600))
                self.encode(pb, pts: self.lastPTS)
            }
        }
    }

    // MARK: SCStreamOutput

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen, sampleBuffer.isValid else { return }
        guard let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false)
                as? [[SCStreamFrameInfo: Any]],
              let rawStatus = attachments.first?[.status] as? Int,
              SCFrameStatus(rawValue: rawStatus) == .complete,
              let pb = sampleBuffer.imageBuffer
        else { return }
        // Called on `queue`.
        lastPixelBuffer = pb
        let pts = sampleBuffer.presentationTimeStamp
        lastPTS = CMTimeCompare(pts, lastPTS) > 0 ? pts : CMTimeAdd(lastPTS, CMTime(value: 1, timescale: 600))
        encode(pb, pts: lastPTS)
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        onStopped?(error.localizedDescription)
    }

    // MARK: Encoding (on `queue`)

    private func makeSession(width: Int, height: Int) -> VTCompressionSession? {
        var s: VTCompressionSession?
        let st = VTCompressionSessionCreate(
            allocator: kCFAllocatorDefault,
            width: Int32(width),
            height: Int32(height),
            codecType: kCMVideoCodecType_H264,
            encoderSpecification: nil,
            imageBufferAttributes: nil,
            compressedDataAllocator: nil,
            outputCallback: nil,
            refcon: nil,
            compressionSessionOut: &s)
        guard st == noErr, let s else { return nil }
        let bitrate = min(20_000_000, max(4_000_000, width * height * 6))
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_AllowFrameReordering, value: kCFBooleanFalse)
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_ProfileLevel, value: kVTProfileLevel_H264_High_AutoLevel)
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, value: 2 as CFNumber)
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_ExpectedFrameRate, value: 60 as CFNumber)
        VTSessionSetProperty(s, key: kVTCompressionPropertyKey_AverageBitRate, value: bitrate as CFNumber)
        VTCompressionSessionPrepareToEncodeFrames(s)
        return s
    }

    private func encode(_ pb: CVPixelBuffer, pts: CMTime) {
        let w = CVPixelBufferGetWidth(pb)
        let h = CVPixelBufferGetHeight(pb)
        if session == nil || sessionSize != (w, h) {
            if let old = session { VTCompressionSessionInvalidate(old) }
            session = makeSession(width: w, height: h)
            sessionSize = (w, h)
            forceKeyframe = true
        }
        guard let session else { return }
        var props: CFDictionary?
        if forceKeyframe {
            props = [kVTEncodeFrameOptionKey_ForceKeyFrame: kCFBooleanTrue] as CFDictionary
            forceKeyframe = false
        }
        VTCompressionSessionEncodeFrame(
            session,
            imageBuffer: pb,
            presentationTimeStamp: pts,
            duration: .invalid,
            frameProperties: props,
            infoFlagsOut: nil
        ) { [weak self] status, _, sampleBuffer in
            guard status == noErr, let sampleBuffer, let self else { return }
            self.handleEncoded(sampleBuffer)
        }
    }

    private func handleEncoded(_ sb: CMSampleBuffer) {
        guard CMSampleBufferDataIsReady(sb), let block = CMSampleBufferGetDataBuffer(sb) else { return }
        var keyframe = true
        if let arr = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: false) as? [[CFString: Any]],
           let first = arr.first,
           let notSync = first[kCMSampleAttachmentKey_NotSync] as? Bool {
            keyframe = !notSync
        }
        if keyframe, let fmt = CMSampleBufferGetFormatDescription(sb),
           let sps = Self.parameterSet(fmt, 0), let pps = Self.parameterSet(fmt, 1) {
            onParameterSets?(sps, pps)
        }
        let len = CMBlockBufferGetDataLength(block)
        var data = Data(count: len)
        let st = data.withUnsafeMutableBytes { raw -> OSStatus in
            guard let base = raw.baseAddress else { return -1 }
            return CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: len, destination: base)
        }
        guard st == noErr else { return }
        framesEncoded += 1
        onFrame?(data, keyframe)
    }

    private static func parameterSet(_ fmt: CMFormatDescription, _ index: Int) -> Data? {
        var ptr: UnsafePointer<UInt8>?
        var size = 0
        let st = CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
            fmt,
            parameterSetIndex: index,
            parameterSetPointerOut: &ptr,
            parameterSetSizeOut: &size,
            parameterSetCountOut: nil,
            nalUnitHeaderLengthOut: nil)
        guard st == noErr, let ptr, size > 0 else { return nil }
        return Data(bytes: ptr, count: size)
    }
}
