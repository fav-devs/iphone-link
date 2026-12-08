import CoreMedia
import CoreVideo
import Foundation
import ImageIO
import ScreenCaptureKit
import UniformTypeIdentifiers

/// Captures one Simulator window with ScreenCaptureKit and sends each frame
/// to the phone as a JPEG.
///
/// JPEG instead of H.264: this Mac's H.264 encoder (software, on a Hackintosh)
/// managed ~16 fps with a second of lag, where ImageIO's JPEG takes ~4 ms a
/// frame. Frames are independent, so the phone can drop any of them, and a
/// Wi-Fi hiccup never leaves it waiting for a keyframe.
final class SimStreamer: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    /// One JPEG.
    var onFrame: ((Data) -> Void)?
    var onStopped: ((String?) -> Void)?

    /// The Simulator window's title bar and toolbar, in points. It is cut from
    /// the picture (and from touch mapping), so the phone only sees the device.
    static let topInset: CGFloat = 52
    /// JPEG quality, 0...1.
    static let quality = 0.6

    private let queue = DispatchQueue(label: "simlink.capture", qos: .userInteractive)
    private let encodeQueue = DispatchQueue(label: "simlink.jpeg", qos: .userInteractive)
    private var stream: SCStream?
    private var lastPixelBuffer: CVPixelBuffer?
    /// The newest frame waiting for the encoder; older ones are replaced.
    private var pending: CVPixelBuffer?
    private var encoding = false

    private(set) var framesEncoded = 0
    /// Frames ScreenCaptureKit delivered, and the time the JPEG encoder took
    /// (for the per-second log line).
    private(set) var framesCaptured = 0
    private(set) var encodeMs: Double = 0

    /// Pixel size of the stream, known once capture starts.
    private(set) var pixelSize = CGSize.zero

    func resetEncodeStats() { queue.async { self.encodeMs = 0 } }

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
        // Not more than a phone shows.
        let maxSide: CGFloat = 1600
        if max(w, h) > maxSide {
            let k = maxSide / max(w, h)
            w *= k
            h *= k
        }
        config.width = max(16, Int(w.rounded()) & ~1)
        config.height = max(16, Int(h.rounded()) & ~1)
        // Without this the window keeps its own size in a corner of the frame.
        config.scalesToFit = true
        config.minimumFrameInterval = CMTime(value: 1, timescale: 60)
        config.pixelFormat = kCVPixelFormatType_32BGRA
        config.showsCursor = false
        config.queueDepth = 4
        config.capturesAudio = false
        pixelSize = CGSize(width: config.width, height: config.height)

        let s = SCStream(filter: filter, configuration: config, delegate: self)
        try s.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
        try await s.startCapture()
        queue.sync { self.stream = s }
    }

    func stop() async {
        let s: SCStream? = queue.sync {
            let s = self.stream
            self.stream = nil
            self.lastPixelBuffer = nil
            self.pending = nil
            return s
        }
        try? await s?.stopCapture()
    }

    /// Sends the last frame again (a new connection, or the phone asked): a
    /// still window delivers no new frames.
    func requestKeyframe() {
        queue.async {
            guard let pb = self.lastPixelBuffer else { return }
            self.submit(pb)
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
        framesCaptured += 1
        lastPixelBuffer = pb
        submit(pb)
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        onStopped?(error.localizedDescription)
    }

    // MARK: Encoding

    /// Hands a frame to the encoder, or keeps it as the one to encode next
    /// when the encoder is busy. Call on `queue`.
    private func submit(_ pb: CVPixelBuffer) {
        if encoding {
            pending = pb
            return
        }
        encoding = true
        encodeQueue.async { self.encodeLoop(first: pb) }
    }

    private func encodeLoop(first: CVPixelBuffer) {
        var next: CVPixelBuffer? = first
        while let pb = next {
            let t0 = DispatchTime.now().uptimeNanoseconds
            let data = Self.jpeg(pb)
            let ms = Double(DispatchTime.now().uptimeNanoseconds - t0) / 1e6
            if let data { onFrame?(data) }
            next = queue.sync {
                framesEncoded += data == nil ? 0 : 1
                encodeMs += ms
                let n = pending
                pending = nil
                if n == nil { encoding = false }
                return n
            }
        }
    }

    private static func jpeg(_ pb: CVPixelBuffer) -> Data? {
        CVPixelBufferLockBaseAddress(pb, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(pb, .readOnly) }
        guard let base = CVPixelBufferGetBaseAddress(pb) else { return nil }
        let w = CVPixelBufferGetWidth(pb), h = CVPixelBufferGetHeight(pb)
        let bytesPerRow = CVPixelBufferGetBytesPerRow(pb)
        guard let provider = CGDataProvider(dataInfo: nil, data: base, size: bytesPerRow * h, releaseData: { _, _, _ in }),
              let image = CGImage(
                width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: bytesPerRow,
                space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue),
                provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
        else { return nil }
        let out = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(out, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(dest, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
        guard CGImageDestinationFinalize(dest) else { return nil }
        return out as Data
    }
}
