import AppKit
import CoreVideo
import Observation

/// The app's view of the Rust engine (`iphone-link-mac-core`): state from its
/// events, and methods that send it commands. One instance, on the main actor.
@MainActor
@Observable
final class Core {
    static let shared = Core()

    var state = EngineState()
    var settings = EngineSettings()
    var status = EngineStatus()
    var notice: Notice?
    var agentInfo = ""
    var videoError = ""
    /// The picture as shown (after rotation), in pixels; zero before a frame.
    var videoSize: CGSize = .zero
    var hasFrame = false
    var fps = 0

    /// The video view that frames go to (set by `VideoSurfaceView`).
    @ObservationIgnored weak var videoView: VideoSurfaceView?
    @ObservationIgnored weak var window: NSWindow?
    @ObservationIgnored private var framesThisSecond = 0
    @ObservationIgnored private var fpsTimer: Timer?
    @ObservationIgnored private var noticeTask: Task<Void, Never>?
    @ObservationIgnored private var started = false
    /// The orientation the window was last sized for.
    @ObservationIgnored private var fittedLandscape: Bool?

    private init() {}

    // MARK: Engine

    func start() {
        guard !started else { return }
        started = true
        ipl_start(nil, coreEventCallback, coreFrameCallback)
        fpsTimer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { _ in
            MainActor.assumeIsolated {
                let core = Core.shared
                core.fps = core.framesThisSecond
                core.framesThisSecond = 0
            }
        }
    }

    /// Sends a command; returns the engine's reply.
    @discardableResult
    func send(_ command: [String: Any]) -> JSONObject {
        guard let data = try? JSONSerialization.data(withJSONObject: command),
              let text = String(data: data, encoding: .utf8)
        else { return JSONObject([:]) }
        guard let reply = text.withCString({ ipl_command($0) }) else { return JSONObject([:]) }
        defer { ipl_string_free(reply) }
        let out = JSONObject(data: Data(String(cString: reply).utf8)) ?? JSONObject([:])
        if !out.bool("ok"), !out.string("error").isEmpty {
            show(Notice(text: out.string("error"), error: true))
        } else if !out.string("message").isEmpty {
            show(Notice(text: out.string("message")))
        }
        return out
    }

    func command(_ name: String, _ args: [String: Any] = [:]) {
        var c = args
        c["cmd"] = name
        send(c)
    }

    func set(_ key: String, _ value: Any) {
        send(["cmd": "set", "key": key, "value": value])
    }

    // MARK: Actions

    func startMirroring() { command("start") }
    func stopMirroring() { command("stop") }
    func button(_ name: String) { command("button", ["name": name]) }
    func rotate() { command("rotate", ["how": "toggle"]) }
    func rotateQuarterTurn() { command("rotate", ["how": "cycle"]) }
    func screenshot() { command("screenshot") }
    func toggleRecording() { command("record") }
    func selectDevice(_ udid: String) { command("select_device", ["udid": udid]) }

    func setTransport(_ transport: String) {
        state.transport = transport
        command("set_transport", ["value": transport])
    }

    func connect(address: String) {
        command("connect_address", ["value": address])
    }

    /// Types the Mac clipboard's text on the iPhone.
    func pasteToPhone() {
        guard let text = NSPasteboard.general.string(forType: .string), !text.isEmpty else {
            show(Notice(text: "The clipboard has no text.", error: true))
            return
        }
        if send(["cmd": "type_text", "text": text]).bool("ok") {
            show(Notice(text: "Typed the clipboard on the iPhone"))
        }
    }

    func openMediaFolder(_ folder: String) {
        let path = send(["cmd": "media_dir", "folder": folder]).string("path")
        guard !path.isEmpty else { return }
        NSWorkspace.shared.open(URL(fileURLWithPath: path, isDirectory: true))
    }

    func copyToClipboard(_ text: String, confirmation: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        show(Notice(text: confirmation))
    }

    func copyMCPSetup() {
        let reply = send(["cmd": "mcp_setup"])
        let command = reply.string("command")
        guard !command.isEmpty else { return }
        copyToClipboard(
            command,
            confirmation: reply.bool("remote")
                ? "Copied the Tailscale setup. It contains the access token: keep it private."
                : "Copied the setup command."
        )
    }

    func show(_ notice: Notice) {
        self.notice = notice
        noticeTask?.cancel()
        guard !notice.busy else { return }
        noticeTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(notice.error ? 6 : 3.5))
            guard !Task.isCancelled, self?.notice?.id == notice.id else { return }
            self?.notice = nil
        }
    }

    // MARK: Derived

    /// Mirroring is on screen (a session runs and a frame arrived).
    var showsMirror: Bool { state.isRunning && hasFrame }

    var isLandscape: Bool { videoSize.width > videoSize.height }

    // MARK: Events

    fileprivate func handle(event data: Data) {
        guard let j = JSONObject(data: data) else { return }
        switch j.string("type") {
        case "state":
            let previous = state.phase
            state = EngineState(j)
            if !state.isRunning, hasFrame {
                hasFrame = false
                videoView?.clear()
            }
            if previous == .streaming, state.phase != .streaming {
                fitWindowForLaunch()
            }
        case "settings":
            settings = EngineSettings(j)
        case "status":
            status = EngineStatus(j)
        case "notice":
            show(Notice(text: j.string("text"), error: j.bool("error"), busy: j.bool("busy")))
        case "agent_info":
            agentInfo = j.string("text")
        case "video_error":
            videoError = j.string("text")
        case "video_stopped":
            hasFrame = false
            videoView?.clear()
        default:
            break
        }
    }

    fileprivate func present(_ frame: DecodedFrame) {
        framesThisSecond += 1
        let size = frame.shownSize
        if size != videoSize {
            videoSize = size
        }
        videoView?.show(frame)
        if !hasFrame {
            hasFrame = true
            videoError = ""
        }
        if fittedLandscape != isLandscape {
            fittedLandscape = isLandscape
            // Let the mirror view appear first, then size the window around it.
            Task { @MainActor in self.fitWindowToVideo() }
        }
    }

    // MARK: Window

    /// Sizes the window so the picture fills it: tall for portrait, wide for
    /// landscape, keeping the top edge where it is.
    func fitWindowToVideo() {
        guard let w = window, !w.styleMask.contains(.fullScreen), videoSize.width > 0, videoSize.height > 0 else { return }
        let aspect = videoSize.width / videoSize.height
        let visible = (w.screen ?? NSScreen.main)?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let layout = w.contentLayoutRect.size
        let chromeW = w.frame.width - layout.width
        let chromeH = w.frame.height - layout.height
        var contentW: CGFloat
        var contentH: CGFloat
        if aspect < 1 {
            contentH = min(visible.height * 0.88 - chromeH, 920)
            contentW = contentH * aspect
        } else {
            contentW = min(visible.width * 0.66, 1180)
            contentH = contentW / aspect
            if contentH + chromeH > visible.height * 0.9 {
                contentH = visible.height * 0.9 - chromeH
                contentW = contentH * aspect
            }
        }
        setWindowSize(NSSize(width: contentW + chromeW, height: contentH + chromeH))
    }

    /// Back to the launch screen's size.
    func fitWindowForLaunch() {
        fittedLandscape = nil
        guard let w = window, !w.styleMask.contains(.fullScreen) else { return }
        setWindowSize(NSSize(width: max(440, min(w.frame.width, 520)), height: 780))
    }

    private func setWindowSize(_ size: NSSize) {
        guard let w = window else { return }
        let visible = (w.screen ?? NSScreen.main)?.visibleFrame ?? w.frame
        var frame = w.frame
        frame.origin.x += (frame.width - size.width) / 2
        frame.origin.y += frame.height - size.height
        frame.size = size
        frame.origin.x = min(max(frame.origin.x, visible.minX), visible.maxX - frame.width)
        frame.origin.y = min(max(frame.origin.y, visible.minY), visible.maxY - frame.height)
        w.setFrame(frame, display: true, animate: true)
    }
}

/// A decoded frame from the engine: an IOSurface-backed BGRA pixel buffer
/// and where its picture is.
struct DecodedFrame {
    let buffer: CVPixelBuffer
    let info: IplFrameInfo

    var rotation: Int { Int(info.rotation % 360) }

    /// The visible picture's size after rotation.
    var shownSize: CGSize {
        let w = CGFloat(info.crop_w), h = CGFloat(info.crop_h)
        return rotation % 180 == 90 ? CGSize(width: h, height: w) : CGSize(width: w, height: h)
    }
}

/// Keeps only the newest frame between the engine's video thread and the
/// main thread, so a busy main thread skips frames instead of queueing them.
final class FrameMailbox: @unchecked Sendable {
    static let shared = FrameMailbox()
    private let lock = NSLock()
    private var latest: DecodedFrame?
    private var scheduled = false

    func post(_ frame: DecodedFrame) {
        lock.lock()
        latest = frame
        let schedule = !scheduled
        scheduled = true
        lock.unlock()
        guard schedule else { return }
        DispatchQueue.main.async {
            let frame = self.take()
            guard let frame else { return }
            MainActor.assumeIsolated { Core.shared.present(frame) }
        }
    }

    private func take() -> DecodedFrame? {
        lock.lock()
        defer { lock.unlock() }
        scheduled = false
        let f = latest
        latest = nil
        return f
    }
}

// The engine's callbacks run on its own threads; they copy what they need
// and hop to the main thread.

private let coreEventCallback: IplEventCallback = { _, json in
    guard let json else { return }
    let data = Data(bytes: json, count: strlen(json))
    DispatchQueue.main.async {
        MainActor.assumeIsolated { Core.shared.handle(event: data) }
    }
}

private let coreFrameCallback: IplFrameCallback = { _, pixelBuffer, info in
    guard let pixelBuffer else { return }
    // The engine hands over one retain; this takes it.
    let buffer = Unmanaged<CVPixelBuffer>.fromOpaque(pixelBuffer).takeRetainedValue()
    guard let info else { return }
    FrameMailbox.shared.post(DecodedFrame(buffer: buffer, info: info.pointee))
}
