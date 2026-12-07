import AVFoundation
import CoreMedia
import Network
import SwiftUI
import UIKit

/// A Mac running Sim Link, found with Bonjour or typed in.
struct SimHostEntry: Identifiable, Hashable {
    let id: String
    let name: String
    let endpoint: NWEndpoint
}

/// Receives the Simulator stream from Sim Link on a Mac and sends touches back.
@MainActor
final class SimClient: ObservableObject {
    @Published private(set) var hosts: [SimHostEntry] = []
    @Published private(set) var state = "Looking for Sim Link on this network..."
    @Published private(set) var connected = false
    @Published private(set) var hostName = ""
    /// Video size in pixels, from the Mac's hello.
    @Published private(set) var videoSize = CGSize(width: 1179, height: 2556)
    @Published private(set) var fps = 0

    let displayLayer = AVSampleBufferDisplayLayer()

    private var browser: NWBrowser?
    private var connection: NWConnection?
    private var reader: SimMessageReader?
    private var format: CMVideoFormatDescription?
    private var waitingForKeyframe = true
    private var frames = 0
    private var fpsTimer: Timer?

    init() {
        displayLayer.videoGravity = .resizeAspect
        displayLayer.backgroundColor = UIColor.black.cgColor
    }

    // MARK: Discovery

    func startBrowsing() {
        guard browser == nil else { return }
        let params = NWParameters.tcp
        params.includePeerToPeer = true
        let b = NWBrowser(for: .bonjour(type: SimProtocol.bonjourType, domain: nil), using: params)
        b.browseResultsChangedHandler = { [weak self] results, _ in
            MainActor.assumeIsolated {
                self?.hosts = results.compactMap { r in
                    guard case let .service(name, _, _, _) = r.endpoint else { return nil }
                    return SimHostEntry(id: name, name: name, endpoint: r.endpoint)
                }
                .sorted { $0.name < $1.name }
                if self?.connected == false {
                    self?.state = (self?.hosts.isEmpty ?? true)
                        ? "Looking for Sim Link on this network..."
                        : "Pick your Mac"
                }
            }
        }
        b.stateUpdateHandler = { [weak self] st in
            MainActor.assumeIsolated {
                if case .failed(let e) = st {
                    self?.state = "Can't search the network: \(e.localizedDescription)"
                    self?.browser = nil
                }
            }
        }
        b.start(queue: .main)
        browser = b
    }

    func stopBrowsing() {
        browser?.cancel()
        browser = nil
    }

    // MARK: Connection

    func connect(_ host: SimHostEntry) {
        connect(endpoint: host.endpoint, name: host.name)
    }

    /// Connects to a typed address (Tailscale, or when Bonjour is blocked).
    func connect(address: String) {
        let trimmed = address.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, let port = NWEndpoint.Port(rawValue: SimProtocol.port) else { return }
        connect(endpoint: .hostPort(host: NWEndpoint.Host(trimmed), port: port), name: trimmed)
    }

    private func connect(endpoint: NWEndpoint, name: String) {
        disconnect()
        let tcp = NWProtocolTCP.Options()
        tcp.noDelay = true
        let params = NWParameters(tls: nil, tcp: tcp)
        params.includePeerToPeer = true
        let conn = NWConnection(to: endpoint, using: params)
        connection = conn
        hostName = name
        state = "Connecting to \(name)..."
        conn.stateUpdateHandler = { [weak self, weak conn] st in
            MainActor.assumeIsolated {
                guard let self, let conn, conn === self.connection else { return }
                switch st {
                case .ready:
                    self.connected = true
                    self.state = "Connected to \(name)"
                    UIApplication.shared.isIdleTimerDisabled = true
                    self.send(SimProtocol.encode(.keyframeRequest))
                case .failed(let e):
                    self.ended("Connection failed: \(e.localizedDescription)")
                case .waiting(let e):
                    self.state = "Waiting: \(e.localizedDescription)"
                case .cancelled:
                    self.ended(nil)
                default:
                    break
                }
            }
        }
        let r = SimMessageReader(connection: conn, onMessage: { [weak self] kind, payload in
            MainActor.assumeIsolated { self?.handle(kind, payload) }
        }, onEnd: { [weak self, weak conn] err in
            MainActor.assumeIsolated {
                guard let self, let conn, conn === self.connection else { return }
                self.ended(err.map { "Disconnected: \($0)" } ?? "The Mac closed the stream.")
            }
        })
        reader = r
        conn.start(queue: .main)
        r.start()
        fpsTimer?.invalidate()
        fpsTimer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.fps = self.frames
                self.frames = 0
            }
        }
    }

    func disconnect() {
        let c = connection
        connection = nil
        c?.cancel()
        reader = nil
        ended(nil)
    }

    private func ended(_ message: String?) {
        connection?.cancel()
        connection = nil
        reader = nil
        connected = false
        format = nil
        waitingForKeyframe = true
        fpsTimer?.invalidate()
        fpsTimer = nil
        fps = 0
        displayLayer.sampleBufferRenderer.flush(removingDisplayedImage: true, completionHandler: nil)
        UIApplication.shared.isIdleTimerDisabled = false
        state = message ?? (hosts.isEmpty ? "Looking for Sim Link on this network..." : "Pick your Mac")
    }

    private func send(_ data: Data) {
        connection?.send(content: data, completion: .contentProcessed { _ in })
    }

    // MARK: Input

    /// `x` and `y` are 0...1 across the video.
    func touch(_ phase: String, _ point: CGPoint) {
        send(SimProtocol.encodeJSON(.touch, ["phase": phase, "x": Double(point.x), "y": Double(point.y)]))
    }

    func button(_ name: String) {
        send(SimProtocol.encodeJSON(.button, ["button": name]))
    }

    func type(_ text: String) {
        guard !text.isEmpty else { return }
        send(SimProtocol.encodeJSON(.text, ["text": text]))
    }

    // MARK: Video

    private func handle(_ kind: SimProtocol.Kind, _ payload: Data) {
        switch kind {
        case .hello:
            let j = SimProtocol.json(payload)
            if let w = (j["w"] as? NSNumber)?.doubleValue, let h = (j["h"] as? NSNumber)?.doubleValue, w > 0, h > 0 {
                videoSize = CGSize(width: w, height: h)
            }
            if let n = j["name"] as? String, !n.isEmpty { state = n }
        case .status:
            if let t = SimProtocol.json(payload)["text"] as? String { state = t }
        case .parameterSets:
            guard let sets = SimProtocol.splitParameterSets(payload) else { return }
            format = Self.makeFormat(sps: sets.sps, pps: sets.pps)
        case .frame:
            guard payload.count > 1 else { return }
            let keyframe = payload[payload.startIndex] & 1 == 1
            if waitingForKeyframe && !keyframe { return }
            guard let format else { return }
            let renderer = displayLayer.sampleBufferRenderer
            if renderer.status == .failed || renderer.requiresFlushToResumeDecoding {
                renderer.flush()
                waitingForKeyframe = true
                send(SimProtocol.encode(.keyframeRequest))
                return
            }
            guard let sb = Self.makeSample(payload.dropFirst(), format: format) else { return }
            waitingForKeyframe = false
            renderer.enqueue(sb)
            frames += 1
        default:
            break
        }
    }

    private static func makeFormat(sps: Data, pps: Data) -> CMVideoFormatDescription? {
        var fmt: CMFormatDescription?
        let st: OSStatus = sps.withUnsafeBytes { s -> OSStatus in
            pps.withUnsafeBytes { p -> OSStatus in
                guard let sp = s.bindMemory(to: UInt8.self).baseAddress,
                      let pp = p.bindMemory(to: UInt8.self).baseAddress else { return -1 }
                let pointers = [sp, pp]
                let sizes = [sps.count, pps.count]
                return CMVideoFormatDescriptionCreateFromH264ParameterSets(
                    allocator: kCFAllocatorDefault,
                    parameterSetCount: 2,
                    parameterSetPointers: pointers,
                    parameterSetSizes: sizes,
                    nalUnitHeaderLength: 4,
                    formatDescriptionOut: &fmt)
            }
        }
        return st == noErr ? fmt : nil
    }

    private static func makeSample(_ data: Data, format: CMVideoFormatDescription) -> CMSampleBuffer? {
        let len = data.count
        var block: CMBlockBuffer?
        guard CMBlockBufferCreateWithMemoryBlock(
            allocator: kCFAllocatorDefault,
            memoryBlock: nil,
            blockLength: len,
            blockAllocator: kCFAllocatorDefault,
            customBlockSource: nil,
            offsetToData: 0,
            dataLength: len,
            flags: kCMBlockBufferAssureMemoryNowFlag,
            blockBufferOut: &block) == noErr, let block else { return nil }
        let copied: OSStatus = data.withUnsafeBytes { raw -> OSStatus in
            guard let base = raw.baseAddress else { return -1 }
            return CMBlockBufferReplaceDataBytes(with: base, blockBuffer: block, offsetIntoDestination: 0, dataLength: len)
        }
        guard copied == noErr else { return nil }
        var sample: CMSampleBuffer?
        var sizes = [len]
        guard CMSampleBufferCreateReady(
            allocator: kCFAllocatorDefault,
            dataBuffer: block,
            formatDescription: format,
            sampleCount: 1,
            sampleTimingEntryCount: 0,
            sampleTimingArray: nil,
            sampleSizeEntryCount: 1,
            sampleSizeArray: &sizes,
            sampleBufferOut: &sample) == noErr, let sample else { return nil }
        // No timestamps: show each frame as soon as it is decoded.
        if let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: true),
           CFArrayGetCount(attachments) > 0 {
            let dict = unsafeBitCast(CFArrayGetValueAtIndex(attachments, 0), to: CFMutableDictionary.self)
            CFDictionarySetValue(dict,
                                 Unmanaged.passUnretained(kCMSampleAttachmentKey_DisplayImmediately).toOpaque(),
                                 Unmanaged.passUnretained(kCFBooleanTrue).toOpaque())
        }
        return sample
    }
}

/// Hosts the client's display layer in SwiftUI.
struct SimVideoView: UIViewRepresentable {
    let layer: AVSampleBufferDisplayLayer

    func makeUIView(context: Context) -> LayerHostView {
        let v = LayerHostView()
        v.hosted = layer
        v.layer.addSublayer(layer)
        v.backgroundColor = .black
        return v
    }

    func updateUIView(_ uiView: LayerHostView, context: Context) {}

    final class LayerHostView: UIView {
        var hosted: CALayer?
        override func layoutSubviews() {
            super.layoutSubviews()
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            hosted?.frame = bounds
            CATransaction.commit()
        }
    }
}
