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
    @Published private(set) var state = "Looking for iPhone Link on this network..."
    @Published private(set) var connected = false
    @Published private(set) var hostName = ""
    /// Video size in pixels, from the Mac's hello.
    @Published private(set) var videoSize = CGSize(width: 1179, height: 2556)
    @Published private(set) var fps = 0
    /// The stream fills the whole screen, with no controls (the Simulator tab).
    @Published var fullscreen = false

    /// Shows the newest JPEG from the Mac.
    let imageView = UIImageView()
    private let decodeQueue = DispatchQueue(label: "simlink.decode", qos: .userInteractive)
    /// Frames waiting for the decoder; a late one is skipped, not queued.
    private let decodeBacklog = DecodeBacklog()

    private var browser: NWBrowser?
    private var connection: NWConnection?
    private var reader: SimMessageReader?
    private var frames = 0
    private var fpsTimer: Timer?

    init() {
        imageView.contentMode = .scaleAspectFit
        imageView.backgroundColor = .black
        imageView.isOpaque = true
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
                        ? "Looking for iPhone Link on this network..."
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
        fpsTimer?.invalidate()
        fpsTimer = nil
        fps = 0
        imageView.image = nil
        fullscreen = false
        UIApplication.shared.isIdleTimerDisabled = false
        state = message ?? (hosts.isEmpty ? "Looking for iPhone Link on this network..." : "Pick your Mac")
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
        case .jpeg:
            // Decode off the main thread, newest frame only.
            guard decodeBacklog.add(payload) else { return }
            decodeQueue.async { [weak self] in
                guard let data = self?.decodeBacklog.take(),
                      let source = CGImageSourceCreateWithData(data as CFData, nil),
                      let image = CGImageSourceCreateImageAtIndex(
                        source, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary)
                else { return }
                DispatchQueue.main.async {
                    MainActor.assumeIsolated {
                        guard let self else { return }
                        self.imageView.image = UIImage(cgImage: image)
                        self.frames += 1
                    }
                }
            }
        default:
            break
        }
    }
}

/// Holds the newest undecoded frame.
final class DecodeBacklog: @unchecked Sendable {
    private let lock = NSLock()
    private var newest: Data?

    /// Stores `data`, replacing an older frame. Returns true when a decode
    /// needs scheduling (nothing was waiting).
    func add(_ data: Data) -> Bool {
        lock.lock(); defer { lock.unlock() }
        let schedule = newest == nil
        newest = data
        return schedule
    }

    func take() -> Data? {
        lock.lock(); defer { lock.unlock() }
        let d = newest
        newest = nil
        return d
    }
}

/// Hosts the client's picture in SwiftUI.
struct SimVideoView: UIViewRepresentable {
    let view: UIImageView

    func makeUIView(context: Context) -> UIView {
        let host = UIView()
        host.backgroundColor = .black
        view.translatesAutoresizingMaskIntoConstraints = false
        host.addSubview(view)
        NSLayoutConstraint.activate([
            view.leadingAnchor.constraint(equalTo: host.leadingAnchor),
            view.trailingAnchor.constraint(equalTo: host.trailingAnchor),
            view.topAnchor.constraint(equalTo: host.topAnchor),
            view.bottomAnchor.constraint(equalTo: host.bottomAnchor),
        ])
        return host
    }

    func updateUIView(_ uiView: UIView, context: Context) {}
}
