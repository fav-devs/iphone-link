import AppKit
import SwiftUI
import VideoToolbox

/// Shows the iPhone's screen and sends the mouse, trackpad and keyboard to it.
///
/// Frames are IOSurface-backed pixel buffers set straight on a Core Animation
/// layer: the GPU composites them, nothing is copied. A container layer cuts
/// the buffer to its visible part (the encoder pads it) and turns it for
/// landscape apps.
final class VideoSurfaceView: NSView {
    private let container = CALayer()
    private let image = CALayer()
    /// Keeps the shown buffer alive (and out of the decoder's pool) while
    /// Core Animation reads its surface.
    private var current: DecodedFrame?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor.black.cgColor
        layer?.masksToBounds = true
        container.masksToBounds = true
        container.isGeometryFlipped = false
        image.contentsGravity = .resize
        image.minificationFilter = .trilinear
        image.magnificationFilter = .linear
        image.isOpaque = true
        // Escape hatch if a Mac shows the picture upside down:
        // defaults write io.github.fav-devs.iphone-link FlipVideo -bool YES
        if UserDefaults.standard.bool(forKey: "FlipVideo") {
            image.transform = CATransform3DMakeScale(1, -1, 1)
        }
        container.addSublayer(image)
        layer?.addSublayer(container)
        layerContentsRedrawPolicy = .never
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override var mouseDownCanMoveWindow: Bool { false }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        window?.makeFirstResponder(self)
        window?.acceptsMouseMovedEvents = true
    }

    override func layout() {
        super.layout()
        relayout()
    }

    // MARK: Frames

    func show(_ frame: DecodedFrame) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        if let surface = CVPixelBufferGetIOSurface(frame.buffer)?.takeUnretainedValue() {
            image.contents = surface
        } else {
            // Not expected (the decoder asks for IOSurface buffers), but keep
            // the picture on screen if it happens.
            var cg: CGImage?
            VTCreateCGImageFromCVPixelBuffer(frame.buffer, options: nil, imageOut: &cg)
            image.contents = cg
        }
        let geometryChanged = current.map {
            $0.info.crop_w != frame.info.crop_w || $0.info.crop_h != frame.info.crop_h
                || $0.info.crop_x != frame.info.crop_x || $0.info.crop_y != frame.info.crop_y
                || $0.info.buffer_w != frame.info.buffer_w || $0.info.buffer_h != frame.info.buffer_h
                || $0.info.rotation != frame.info.rotation
        } ?? true
        current = frame
        if geometryChanged {
            relayoutLocked()
        }
        CATransaction.commit()
    }

    func clear() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        image.contents = nil
        current = nil
        CATransaction.commit()
    }

    /// Whether `layer`'s sublayers are laid out with y growing downwards, on
    /// screen. Each flipped layer up the tree turns it over once.
    private func yDown(inside layer: CALayer) -> Bool {
        var flipped = false
        var l: CALayer? = layer
        while let x = l {
            if x.isGeometryFlipped { flipped.toggle() }
            l = x.superlayer
        }
        return flipped
    }

    private func relayout() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        relayoutLocked()
        CATransaction.commit()
    }

    private func relayoutLocked() {
        guard let root = layer else { return }
        let bounds = root.bounds
        guard let f = current, bounds.width > 0, bounds.height > 0 else {
            container.frame = bounds
            return
        }
        let shown = f.shownSize
        guard shown.width > 0, shown.height > 0 else { return }
        // The picture fitted into the view, as shown.
        let scale = min(bounds.width / shown.width, bounds.height / shown.height)
        let fitted = CGSize(width: shown.width * scale, height: shown.height * scale)
        // The container holds the crop unturned; turning it gives `fitted`.
        let quarter = f.rotation % 180 == 90
        let unturned = quarter ? CGSize(width: fitted.height, height: fitted.width) : fitted
        container.transform = CATransform3DIdentity
        container.bounds = CGRect(origin: .zero, size: unturned)
        container.position = CGPoint(x: bounds.midX, y: bounds.midY)
        // Clockwise on screen: a positive angle turns clockwise where y grows
        // downwards, anticlockwise where it grows upwards.
        let down = yDown(inside: root)
        let radians = CGFloat(f.rotation) * .pi / 180
        container.transform = CATransform3DMakeRotation(down ? radians : -radians, 0, 0, 1)

        // The whole buffer, placed so its visible part fills the container.
        let s = unturned.width / CGFloat(max(f.info.crop_w, 1))
        let bw = CGFloat(f.info.buffer_w) * s
        let bh = CGFloat(f.info.buffer_h) * s
        let left = CGFloat(f.info.crop_x) * s
        let top = CGFloat(f.info.crop_y) * s
        // The container itself is not flipped, so its sublayers follow the
        // same direction as `root`'s.
        let y = down ? -top : unturned.height + top - bh
        image.frame = CGRect(x: -left, y: y, width: bw, height: bh)
    }

    // MARK: Mouse and trackpad

    /// The event's point in the view, origin top-left.
    private func point(_ event: NSEvent) -> CGPoint {
        let p = convert(event.locationInWindow, from: nil)
        return CGPoint(x: p.x, y: isFlipped ? p.y : bounds.height - p.y)
    }

    private func pointer(_ kind: Int32, _ event: NSEvent) {
        let p = point(event)
        ipl_pointer(kind, Float(p.x), Float(p.y), Float(bounds.width), Float(bounds.height))
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        pointer(0, event)
    }

    override func mouseDragged(with event: NSEvent) { pointer(1, event) }
    override func mouseUp(with event: NSEvent) { pointer(2, event) }

    override func scrollWheel(with event: NSEvent) {
        let p = point(event)
        // Trackpads give points; a mouse wheel gives lines.
        let lines: CGFloat = event.hasPreciseScrollingDeltas ? 1 : 24
        ipl_scroll(
            Float(p.x), Float(p.y),
            Float(event.scrollingDeltaX * lines), Float(event.scrollingDeltaY * lines),
            Float(bounds.width), Float(bounds.height)
        )
    }

    // MARK: Keyboard

    /// Shortcuts that stay with the Mac while the iPhone has the keyboard:
    /// the app's own menu items and the usual window keys.
    private static let macShortcuts: Set<String> = [
        "⌘q", "⌘w", "⌘,", "⌘h", "⌥⌘h", "⌘m", "⌃⌘f", "⌘`",
        // Device menu (DeviceCommands).
        "⇧⌘h", "⇧⌘a", "⇧⌘l", "⇧⌘s", "⇧⌘r", "⇧⌘v", "⇧⌘\u{F703}", "⇧⌘\u{F702}", "⇧⌘↩", "⇧⌘.",
    ]

    private static func shortcutKey(_ event: NSEvent) -> String {
        let f = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        var s = ""
        if f.contains(.control) { s += "⌃" }
        if f.contains(.option) { s += "⌥" }
        if f.contains(.shift) { s += "⇧" }
        if f.contains(.command) { s += "⌘" }
        var key = (event.charactersIgnoringModifiers ?? "").lowercased()
        if key == "\r" { key = "↩" }
        return s + key
    }

    private static func modBits(_ event: NSEvent) -> UInt32 {
        let f = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        var bits: UInt32 = 0
        if f.contains(.command) { bits |= UInt32(IPL_MOD_COMMAND) }
        if f.contains(.option) { bits |= UInt32(IPL_MOD_OPTION) }
        if f.contains(.control) { bits |= UInt32(IPL_MOD_CONTROL) }
        if f.contains(.shift) { bits |= UInt32(IPL_MOD_SHIFT) }
        return bits
    }

    /// Sends a key to the iPhone. Returns whether it was used.
    private func forward(_ event: NSEvent) -> Bool {
        let chars = event.charactersIgnoringModifiers ?? ""
        guard !chars.isEmpty else { return false }
        let result = chars.withCString { ipl_key($0, Self.modBits(event)) }
        switch result {
        case 1: return true
        case 2: NSApp.terminate(nil); return true
        case 3: window?.performClose(nil); return true
        default: return false
        }
    }

    override func keyDown(with event: NSEvent) {
        if !forward(event) {
            super.keyDown(with: event)
        }
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        // Command shortcuts go to the iPhone (Cmd+C, Cmd+Space, ...) unless
        // the Mac needs them.
        guard window?.firstResponder === self, event.type == .keyDown else {
            return super.performKeyEquivalent(with: event)
        }
        if Self.macShortcuts.contains(Self.shortcutKey(event)) {
            return super.performKeyEquivalent(with: event)
        }
        return forward(event) || super.performKeyEquivalent(with: event)
    }
}

/// The video view in SwiftUI.
struct VideoSurface: NSViewRepresentable {
    func makeNSView(context: Context) -> VideoSurfaceView {
        let view = VideoSurfaceView(frame: .zero)
        Core.shared.videoView = view
        return view
    }

    func updateNSView(_ view: VideoSurfaceView, context: Context) {
        if Core.shared.videoView !== view {
            Core.shared.videoView = view
        }
    }

    static func dismantleNSView(_ view: VideoSurfaceView, coordinator: ()) {
        MainActor.assumeIsolated {
            if Core.shared.videoView === view {
                Core.shared.videoView = nil
            }
        }
    }
}
