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
    /// The controls panel on the right of the window.
    var panelOpen = UserDefaults.standard.bool(forKey: "panelOpen")
    var panelTab = "controls"

    /// The newest frame, for Copy Text and Grab Link.
    @ObservationIgnored private(set) var lastFrame: DecodedFrame?
    /// Text recognition is running.
    var readingText = false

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
        ipl_set_ocr_provider(engineOCRProvider)
        if UserDefaults.standard.bool(forKey: Pref.simLink) { SimServer.shared.start() }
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

    /// Puts the Mac clipboard's text on the iPhone's clipboard and pastes it
    /// (Command-V on the picture). Falls back to typing it.
    func pasteClipboardToPhone() {
        guard let text = NSPasteboard.general.string(forType: .string), !text.isEmpty else {
            show(Notice(text: "The clipboard has no text.", error: true))
            return
        }
        command("paste_clipboard", ["text": text])
    }

    // MARK: Screen, lock and keyboard

    /// Darkens the iPhone's own screen while mirroring, or brings it back.
    func toggleStealth() {
        command("stealth", ["on": !status.stealth])
    }

    /// Wakes the iPhone and types the saved passcode, if there is one.
    func wakeAndUnlock() {
        command("wake_unlock", ["pin": PasscodeStore.load()])
    }

    func toggleOnscreenKeyboard() { command("onscreen_keyboard") }

    func unlockDeveloperMode() { command("unlock_developer_mode") }

    /// Forgets the passcode, clears the device log and brings the iPhone's
    /// brightness back.
    func wipePrivacyData() {
        PasscodeStore.save("")
        if send(["cmd": "wipe_privacy"]).bool("ok") {
            show(Notice(text: "Forgot the passcode and cleared the device log."))
        }
    }

    // MARK: Text on screen

    /// Reads the text on the iPhone's screen and copies it.
    func copyScreenText() {
        readScreen { lines in
            let text = lines.map(\.text).joined(separator: "\n")
            guard !text.isEmpty else {
                Core.shared.show(Notice(text: "No text found on the screen.", error: true))
                return
            }
            Core.shared.copyToClipboard(text, confirmation: "Copied \(lines.count) lines of text.")
        }
    }

    /// Finds a link on the iPhone's screen and copies it.
    func grabLink() {
        readScreen { lines in
            let links = TextReader.links(in: lines.map(\.text).joined(separator: "\n"))
            guard let first = links.first else {
                Core.shared.show(Notice(text: "No link found on the screen.", error: true))
                return
            }
            let more = links.count > 1 ? " (\(links.count - 1) more on screen)" : ""
            Core.shared.copyToClipboard(first.absoluteString, confirmation: "Copied \(first.absoluteString)\(more)")
        }
    }

    private func readScreen(_ done: @escaping @MainActor ([TextReader.Line]) -> Void) {
        guard let frame = lastFrame, showsMirror else {
            show(Notice(text: "Start mirroring first.", error: true))
            return
        }
        guard !readingText else { return }
        readingText = true
        show(Notice(text: "Reading the screen...", busy: true))
        let image = TextReader.image(of: frame)
        Task.detached(priority: .userInitiated) {
            let lines = TextReader.lines(in: image)
            await MainActor.run {
                Core.shared.readingText = false
                done(lines)
            }
        }
    }

    // MARK: Shortcuts bridge

    struct ShortcutInfo {
        var url = ""
        var siriPrompt = ""
        var icloud = ""
    }

    func shortcutInfo() -> ShortcutInfo {
        let r = send(["cmd": "shortcut_info"])
        return ShortcutInfo(url: r.string("url"), siriPrompt: r.string("siri_prompt"), icloud: r.string("icloud"))
    }

    // MARK: Tilt

    func recenterTilt() {
        videoView?.recenterTilt()
        show(Notice(text: "The iPhone's position now reads as flat."))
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

    /// The live output's link (with its key) for a web page such as a slide deck.
    func copyLiveOutputLink() {
        let link = send(["cmd": "live_output_link"]).string("link")
        guard !link.isEmpty else { return }
        copyToClipboard(link, confirmation: "Copied the live output link. Paste it into the page that shows the phone.")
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
                lastFrame = nil
                videoView?.clear()
            }
            // Back to the launch screen's size when mirroring ends, not
            // while it reconnects.
            if previous == .streaming, !state.isRunning {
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
            lastFrame = nil
            videoView?.clear()
        case "shortcut_url":
            let url = j.string("url")
            guard !url.isEmpty else { break }
            copyToClipboard(url, confirmation: "Link from the iPhone copied: \(url)")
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
        lastFrame = frame
        if !hasFrame {
            hasFrame = true
            videoError = ""
        }
        if fittedLandscape != isLandscape {
            applyWindowStyle()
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
        let shown = EdgeCrop.saved.visible(in: videoSize)
        let style = windowStyle
        // The phone style draws a bezel and leaves room for its shadow.
        let bezel: CGFloat = style == "phone" ? 1.12 : 1
        let aspect = shown.width / shown.height
        let visible = (w.screen ?? NSScreen.main)?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        // Immersive and phone styles draw under the title bar.
        let layout = style == "standard" ? w.contentLayoutRect.size : w.frame.size
        let chromeW = w.frame.width - layout.width
        let chromeH = w.frame.height - layout.height
        var pictureW: CGFloat
        var pictureH: CGFloat
        if aspect < 1 {
            pictureH = min(visible.height * 0.88 - chromeH, 920) / bezel
            pictureW = pictureH * aspect
        } else {
            pictureW = min(visible.width * 0.66, 1180) / bezel
            pictureH = pictureW / aspect
            if pictureH * bezel + chromeH > visible.height * 0.9 {
                pictureH = (visible.height * 0.9 - chromeH) / bezel
                pictureW = pictureH * aspect
            }
        }
        setWindowSize(NSSize(width: pictureW * bezel + chromeW + (panelVisible ? Core.panelWidth : 0), height: pictureH * bezel + chromeH))
    }

    // MARK: Controls panel

    static let panelWidth: CGFloat = 380

    /// The panel is not drawn in the phone style (a bare phone on the desktop).
    var panelVisible: Bool { panelOpen && windowStyle != "phone" }

    func togglePanel(tab: String? = nil) {
        if windowStyle == "phone" { setWindowStyle("standard") }
        if let tab { panelTab = tab }
        setPanel(tab != nil && panelOpen ? true : !panelOpen)
    }

    /// Opens or closes the panel; the window grows or shrinks by its width,
    /// so the picture keeps its size.
    func setPanel(_ open: Bool) {
        guard open != panelOpen else { return }
        panelOpen = open
        UserDefaults.standard.set(open, forKey: "panelOpen")
        guard let w = window, !w.styleMask.contains(.fullScreen), windowStyle != "phone" else { return }
        let visible = (w.screen ?? NSScreen.main)?.visibleFrame ?? w.frame
        var frame = w.frame
        frame.size.width += open ? Core.panelWidth : -Core.panelWidth
        frame.size.width = min(frame.size.width, visible.width)
        frame.origin.x = min(max(frame.origin.x, visible.minX), visible.maxX - frame.width)
        w.setFrame(frame, display: true, animate: true)
    }

    // MARK: Window style

    var windowStyle: String { UserDefaults.standard.string(forKey: Pref.windowStyle) ?? "standard" }

    /// The phone style: a borderless phone floating on the desktop, while
    /// the mirror is on screen. Immersive only hides the toolbar (MainView).
    func applyWindowStyle() {
        guard let w = window else { return }
        let phone = windowStyle == "phone" && showsMirror
        w.isOpaque = !phone
        w.backgroundColor = phone ? .clear : .windowBackgroundColor
        w.hasShadow = !phone
        w.styleMask.insert(.fullSizeContentView)
        for kind in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
            w.standardWindowButton(kind)?.isHidden = phone
        }
        w.invalidateShadow()
    }

    func setWindowStyle(_ style: String) {
        UserDefaults.standard.set(style, forKey: Pref.windowStyle)
        applyWindowStyle()
        if showsMirror {
            Task { @MainActor in self.fitWindowToVideo() }
        }
    }

    /// Back to the launch screen's size.
    func fitWindowForLaunch() {
        fittedLandscape = nil
        applyWindowStyle()
        guard let w = window, !w.styleMask.contains(.fullScreen) else { return }
        let panel = panelVisible ? Core.panelWidth : 0
        setWindowSize(NSSize(width: max(440, min(w.frame.width - panel, 520)) + panel, height: 780))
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
