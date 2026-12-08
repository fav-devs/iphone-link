import AppKit
import Foundation
import Network
import ScreenCaptureKit

/// One open Simulator window the person can stream.
struct SimWindowChoice: Identifiable, Hashable {
    let id: CGWindowID
    let title: String
    let pid: pid_t
    let size: CGSize
}

/// Finds Simulator windows, streams the chosen one to the phone that connects
/// (over Wi-Fi, advertised with Bonjour) and plays its touches back.
@MainActor
final class SimServer: ObservableObject {
    @Published private(set) var windows: [SimWindowChoice] = []
    @Published var selected: CGWindowID?
    @Published private(set) var status = "Starting..."
    @Published private(set) var client: String?
    @Published private(set) var streaming = false
    @Published private(set) var fps = 0
    @Published private(set) var accessibilityOK = SimInput.trusted
    @Published private(set) var lastError: String?

    private var listener: NWListener?
    private var connection: NWConnection?
    private var reader: SimMessageReader?
    private let streamer = SimStreamer()
    private var current: SCWindow?
    private var timer: Timer?
    private var lastFrameCount = 0

    /// Bytes handed to the connection and not yet sent. Frames are dropped
    /// (until the next keyframe) when the network falls behind.
    private let sendState = SendState()

    init() {
        streamer.onParameterSets = { [sendState] sps, pps in
            sendState.send(SimProtocol.encode(.parameterSets, SimProtocol.parameterSets(sps: sps, pps: pps)),
                           droppable: false)
        }
        streamer.onFrame = { [weak streamer, sendState] data, key in
            var payload = Data([key ? 1 : 0])
            payload.append(data)
            let sent = sendState.sendFrame(SimProtocol.encode(.frame, payload), keyframe: key)
            if !sent { streamer?.requestKeyframe() }
        }
        streamer.onStopped = { [weak self] err in
            Task { @MainActor in
                self?.streaming = false
                self?.lastError = err
                self?.status = "Capture stopped" + (err.map { ": \($0)" } ?? "")
            }
        }
    }

    func start() {
        startListener()
        Task { await refreshWindows() }
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
    }

    /// Stops sharing: closes the listener and the phone, ends the capture.
    func stop() {
        timer?.invalidate()
        timer = nil
        listener?.cancel()
        listener = nil
        dropClient()
        windows = []
        status = "Off"
    }

    private func tick() {
        accessibilityOK = SimInput.trusted
        let n = streamer.framesEncoded
        fps = max(0, n - lastFrameCount)
        lastFrameCount = n
        // Restart capture when the window changes size (zoom, rotation).
        if streaming, let cur = current, let b = SimInput.windowBounds(cur.windowID),
           abs(b.width - cur.frame.width) > 2 || abs(b.height - cur.frame.height) > 2 {
            Task { await self.restartCapture() }
        }
        if !streaming || windows.isEmpty {
            Task { await refreshWindows() }
        }
    }

    // MARK: Windows

    func refreshWindows() async {
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
            let sims = content.windows.filter {
                $0.owningApplication?.bundleIdentifier == "com.apple.iphonesimulator"
                    && $0.windowLayer == 0 && $0.frame.width > 120 && $0.frame.height > 120
            }
            windows = sims.map {
                SimWindowChoice(id: $0.windowID,
                                title: ($0.title?.isEmpty == false ? $0.title! : "Simulator"),
                                pid: $0.owningApplication?.processID ?? 0,
                                size: $0.frame.size)
            }
            if selected == nil || !windows.contains(where: { $0.id == selected }) {
                selected = windows.first?.id
            }
            if windows.isEmpty {
                status = "No Simulator window. Open Xcode → Open Developer Tool → Simulator."
            } else if client == nil {
                status = "Waiting for the phone (Link Motion → Simulator)"
            }
            lastError = nil
        } catch {
            status = "Screen Recording permission needed"
            lastError = error.localizedDescription
        }
    }

    func choose(_ id: CGWindowID) {
        selected = id
        if client != nil { Task { await restartCapture() } }
    }

    private func restartCapture() async {
        await streamer.stop()
        streaming = false
        guard client != nil else { return }
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
            guard let w = content.windows.first(where: { $0.windowID == selected }) else {
                status = "The Simulator window closed."
                return
            }
            current = w
            try await streamer.start(window: w)
            streaming = true
            let size = streamer.pixelSize
            sendState.reset()
            sendState.send(SimProtocol.encodeJSON(.hello, [
                "w": Int(size.width), "h": Int(size.height), "name": w.title ?? "Simulator",
            ]), droppable: false)
            streamer.requestKeyframe()
            status = "Streaming \(w.title ?? "Simulator")"
        } catch {
            status = "Could not capture the Simulator"
            lastError = error.localizedDescription
        }
    }

    // MARK: Network

    private func startListener() {
        guard listener == nil else { return }
        do {
            let tcp = NWProtocolTCP.Options()
            tcp.noDelay = true
            let params = NWParameters(tls: nil, tcp: tcp)
            params.includePeerToPeer = true
            let l = try NWListener(using: params, on: NWEndpoint.Port(rawValue: SimProtocol.port)!)
            l.service = NWListener.Service(name: Host.current().localizedName ?? "Mac", type: SimProtocol.bonjourType)
            l.newConnectionHandler = { [weak self] conn in
                MainActor.assumeIsolated { self?.accept(conn) }
            }
            l.stateUpdateHandler = { [weak self] state in
                MainActor.assumeIsolated {
                    if case .failed(let e) = state {
                        self?.status = "Network listener failed: \(e.localizedDescription)"
                        self?.listener = nil
                    }
                }
            }
            l.start(queue: .main)
            listener = l
        } catch {
            status = "Could not listen on port \(SimProtocol.port): \(error.localizedDescription)"
        }
    }

    private func accept(_ conn: NWConnection) {
        // One phone at a time: the newest wins.
        connection?.cancel()
        connection = conn
        sendState.attach(conn)
        let name: String
        switch conn.endpoint {
        case .hostPort(let host, _): name = "\(host)"
        default: name = "phone"
        }
        conn.stateUpdateHandler = { [weak self, weak conn] state in
            MainActor.assumeIsolated {
                guard let self, let conn, conn === self.connection else { return }
                switch state {
                case .ready:
                    self.client = name
                    Task { await self.restartCapture() }
                case .failed, .cancelled:
                    self.dropClient()
                default:
                    break
                }
            }
        }
        let r = SimMessageReader(connection: conn, onMessage: { [weak self] kind, payload in
            MainActor.assumeIsolated { self?.handle(kind, payload) }
        }, onEnd: { [weak self, weak conn] _ in
            MainActor.assumeIsolated {
                guard let self, let conn, conn === self.connection else { return }
                self.dropClient()
            }
        })
        reader = r
        conn.start(queue: .main)
        r.start()
    }

    private func dropClient() {
        connection?.cancel()
        connection = nil
        reader = nil
        client = nil
        sendState.attach(nil)
        Task {
            await streamer.stop()
            streaming = false
            status = windows.isEmpty ? status : "Waiting for the phone (Link Motion → Simulator)"
        }
    }

    private func handle(_ kind: SimProtocol.Kind, _ payload: Data) {
        guard let win = current, let pid = win.owningApplication?.processID else { return }
        let j = SimProtocol.json(payload)
        switch kind {
        case .touch:
            guard let phase = j["phase"] as? String,
                  let x = (j["x"] as? NSNumber)?.doubleValue,
                  let y = (j["y"] as? NSNumber)?.doubleValue else { return }
            if !SimInput.trusted { SimInput.askForAccess(); return }
            SimInput.touch(phase: phase, x: x, y: y, windowID: win.windowID, pid: pid)
        case .button:
            guard let b = j["button"] as? String else { return }
            if !SimInput.trusted { SimInput.askForAccess(); return }
            SimInput.button(b, pid: pid)
        case .text:
            guard let t = j["text"] as? String else { return }
            if !SimInput.trusted { SimInput.askForAccess(); return }
            SimInput.type(t, pid: pid)
        case .keyframeRequest:
            streamer.requestKeyframe()
        default:
            break
        }
    }

    func askAccessibility() { SimInput.askForAccess() }

    func askScreenRecording() {
        _ = CGRequestScreenCaptureAccess()
        Task { await refreshWindows() }
    }
}

/// Thread-safe sending with a small backlog limit.
final class SendState: @unchecked Sendable {
    private let lock = NSLock()
    private var conn: NWConnection?
    private var pending = 0
    private var waitingForKeyframe = false
    /// About four frames of a busy screen.
    private let maxPending = 1_500_000

    func attach(_ c: NWConnection?) {
        lock.lock()
        conn = c
        pending = 0
        waitingForKeyframe = false
        lock.unlock()
    }

    func reset() {
        lock.lock()
        waitingForKeyframe = false
        lock.unlock()
    }

    func send(_ data: Data, droppable: Bool) {
        lock.lock()
        guard let c = conn else { lock.unlock(); return }
        pending += data.count
        lock.unlock()
        c.send(content: data, completion: .contentProcessed { [weak self] _ in
            guard let self else { return }
            self.lock.lock()
            self.pending -= data.count
            self.lock.unlock()
        })
    }

    /// Returns false when the frame was dropped (the caller asks for a keyframe).
    func sendFrame(_ data: Data, keyframe: Bool) -> Bool {
        lock.lock()
        let behind = pending > maxPending
        if conn == nil {
            lock.unlock()
            return true
        }
        if !keyframe && (behind || waitingForKeyframe) {
            let first = !waitingForKeyframe
            waitingForKeyframe = true
            lock.unlock()
            return !first
        }
        if keyframe { waitingForKeyframe = false }
        lock.unlock()
        send(data, droppable: true)
        return true
    }
}

extension SimServer {
    /// The one server of the app.
    static let shared = SimServer()
}
