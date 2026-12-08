import AppKit
import CoreImage
import Vision

/// Reads text on the iPhone's screen with Apple's Vision framework: "Copy
/// Text", "Grab Link", and the agent API's `ocr` tool (through the engine).
enum TextReader {
    struct Line {
        var text: String
        /// Pixels from the top-left of the image.
        var box: CGRect
    }

    /// Recognizes text in `image`, top to bottom. Runs synchronously.
    static func lines(in image: CIImage) -> [Line] {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.usesLanguageCorrection = true
        request.automaticallyDetectsLanguage = true
        let handler = VNImageRequestHandler(ciImage: image, options: [:])
        do {
            try handler.perform([request])
        } catch {
            return []
        }
        let w = image.extent.width, h = image.extent.height
        let lines: [Line] = (request.results ?? []).compactMap { obs in
            guard let text = obs.topCandidates(1).first?.string, !text.isEmpty else { return nil }
            let b = obs.boundingBox
            return Line(text: text, box: CGRect(x: b.minX * w, y: (1 - b.maxY) * h, width: b.width * w, height: b.height * h))
        }
        return lines.sorted { a, b in
            abs(a.box.midY - b.box.midY) < min(a.box.height, b.box.height) / 2 ? a.box.minX < b.box.minX : a.box.minY < b.box.minY
        }
    }

    /// The frame's visible picture, turned upright.
    static func image(of frame: DecodedFrame) -> CIImage {
        let i = frame.info
        let full = CIImage(cvPixelBuffer: frame.buffer)
        // Core Image's origin is bottom-left.
        let crop = CGRect(
            x: CGFloat(i.crop_x), y: CGFloat(i.buffer_h) - CGFloat(i.crop_y) - CGFloat(i.crop_h),
            width: CGFloat(i.crop_w), height: CGFloat(i.crop_h)
        )
        let orientation: CGImagePropertyOrientation
        switch frame.rotation {
        case 90: orientation = .right
        case 180: orientation = .down
        case 270: orientation = .left
        default: orientation = .up
        }
        let cropped = full.cropped(to: crop)
        return cropped.transformed(by: CGAffineTransform(translationX: -crop.minX, y: -crop.minY)).oriented(orientation)
    }

    /// The text's links (http and https), in reading order, without repeats.
    static func links(in text: String) -> [URL] {
        guard let detector = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue) else { return [] }
        var seen = Set<String>()
        var out: [URL] = []
        for match in detector.matches(in: text, range: NSRange(text.startIndex..., in: text)) {
            guard var url = match.url else { continue }
            if url.scheme == nil, let fixed = URL(string: "https://" + url.absoluteString) { url = fixed }
            guard let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https" else { continue }
            if seen.insert(url.absoluteString).inserted { out.append(url) }
        }
        return out
    }
}

/// The engine's text recognizer (`ipl_set_ocr_provider`): RGBA bytes in, a
/// malloc'ed JSON array out. Runs on the engine's threads.
let engineOCRProvider: IplOcrCallback = { rgba, width, height in
    guard let rgba, width > 0, height > 0 else { return nil }
    // A CGImage's first row is its top, as in the engine's buffer.
    let data = Data(bytes: rgba, count: width * height * 4)
    guard let provider = CGDataProvider(data: data as CFData),
          let cg = CGImage(
              width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
              space: CGColorSpaceCreateDeviceRGB(),
              bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
              provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent
          )
    else { return nil }
    let image = CIImage(cgImage: cg)
    let items: [[String: Any]] = TextReader.lines(in: image).map {
        ["text": $0.text, "x1": $0.box.minX, "y1": $0.box.minY, "x2": $0.box.maxX, "y2": $0.box.maxY]
    }
    guard let json = try? JSONSerialization.data(withJSONObject: items),
          let text = String(data: json, encoding: .utf8)
    else { return nil }
    return strdup(text)
}
