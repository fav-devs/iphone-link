import AppKit
import QuartzCore
import SwiftUI
import VideoToolbox

/// How the picture is laid out (from the app's preferences).
struct VideoLayout: Equatable {
    /// "standard", "immersive" or "phone".
    var style = "standard"
    /// Zoom until the view is full instead of showing the whole picture.
    var fill = false
    var crop = EdgeCrop()
    /// "off", "mouse" or "motion" (the engine's tilt mode).
    var tiltMode = "off"
    /// Largest tilt, in degrees.
    var tiltAngle: CGFloat = 14

    var phone: Bool { style == "phone" }
}

/// Shows the iPhone's screen and sends the mouse, trackpad and keyboard to it.
///
/// Frames are IOSurface-backed pixel buffers set straight on a Core Animation
/// layer: the GPU composites them, nothing is copied. The layers:
///
///     root (perspective) > phone (tilt, bezel, shadow) > viewport (the
///     visible part, rounded) > container (turns the picture) > image
///
/// The container cuts the buffer to its visible part (the encoder pads it)
/// and turns it for landscape apps. Mouse points go back through the same
/// steps, the tilt included, so a click lands where it looks like it does.
final class VideoSurfaceView: NSView {
    private let phone = CALayer()
    private let viewport = CALayer()
    private let container = CALayer()
    private let image = CALayer()
    /// Keeps the shown buffer alive (and out of the decoder's pool) while
    /// Core Animation reads its surface.
    private var current: DecodedFrame?
    private(set) var config = VideoLayout()

    // The layout, origin top-left: the phone's size, the viewport inside the
    // phone, and the whole shown picture inside the viewport.
    private var phoneSize: CGSize = .zero
    private var viewportRect: CGRect = .zero
    private var pictureRect: CGRect = .zero

    // Tilt, in degrees: yaw > 0 turns the right edge away, pitch > 0 the top.
    private var tilt = CGPoint.zero
    private var tiltTarget = CGPoint.zero
    private var motionBase: (roll: Float, pitch: Float)?
    private var tiltLink: CADisplayLink?
    private var mouseIsDown = false
    private var tracking: NSTrackingArea?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true
        layer?.backgroundColor = NSColor.black.cgColor
        layer?.masksToBounds = true
        viewport.masksToBounds = true
        viewport.cornerCurve = .continuous
        viewport.backgroundColor = NSColor.black.cgColor
        phone.cornerCurve = .continuous
        container.masksToBounds = true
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
        viewport.addSublayer(container)
        phone.addSublayer(viewport)
        layer?.addSublayer(phone)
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
        updateDisplayLink()
    }

    override func layout() {
        super.layout()
        relayout()
    }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        relayout()
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(
            rect: .zero,
            options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
            owner: self
        )
        addTrackingArea(area)
        tracking = area
    }

    // MARK: Configuration

    func apply(_ layout: VideoLayout) {
        guard layout != config else { return }
        let tiltChanged = layout.tiltMode != config.tiltMode
        config = layout
        if tiltChanged {
            motionBase = nil
            tiltTarget = .zero
        }
        layer?.backgroundColor = layout.phone ? NSColor.clear.cgColor : NSColor.black.cgColor
        relayout()
        updateDisplayLink()
    }

    /// Takes the iPhone's current position as flat (motion tilt).
    func recenterTilt() {
        motionBase = nil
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

    // MARK: Layout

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

    /// `rect` (origin top-left, in a parent `height` tall) in layer coordinates.
    private func place(_ rect: CGRect, inHeight height: CGFloat, down: Bool) -> CGRect {
        down ? rect : CGRect(x: rect.minX, y: height - rect.maxY, width: rect.width, height: rect.height)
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
        // Reset the turn first: setting a frame under a transform is undefined.
        container.transform = CATransform3DIdentity
        phone.transform = CATransform3DIdentity
        guard let f = current, bounds.width > 0, bounds.height > 0, f.shownSize.width > 0, f.shownSize.height > 0 else {
            phone.frame = bounds
            viewport.frame = phone.bounds
            container.frame = viewport.bounds
            phoneSize = bounds.size
            viewportRect = CGRect(origin: .zero, size: bounds.size)
            pictureRect = viewportRect
            return
        }
        let down = yDown(inside: root)
        let shown = f.shownSize
        let visible = config.crop.visible(in: shown)

        // Room for the phone's shadow and bezel in phone style.
        let margin: CGFloat = config.phone ? 28 : 0
        let bezel: CGFloat = config.phone ? max(6, (min(bounds.width, bounds.height) - 2 * margin) * 0.035) : 0
        let availW = max(bounds.width - 2 * (margin + bezel), 1)
        let availH = max(bounds.height - 2 * (margin + bezel), 1)
        let fill = config.fill && !config.phone
        let scale = fill
            ? max(availW / visible.width, availH / visible.height)
            : min(availW / visible.width, availH / visible.height)
        let vpSize = CGSize(width: min(visible.width * scale, availW), height: min(visible.height * scale, availH))

        phoneSize = CGSize(width: vpSize.width + 2 * bezel, height: vpSize.height + 2 * bezel)
        viewportRect = CGRect(x: bezel, y: bezel, width: vpSize.width, height: vpSize.height)
        pictureRect = CGRect(
            x: vpSize.width / 2 - visible.midX * scale,
            y: vpSize.height / 2 - visible.midY * scale,
            width: shown.width * scale,
            height: shown.height * scale
        )

        phone.bounds = CGRect(origin: .zero, size: phoneSize)
        phone.position = CGPoint(x: bounds.midX, y: bounds.midY)
        viewport.frame = place(viewportRect, inHeight: phoneSize.height, down: down)

        if config.phone {
            let screenRadius = min(vpSize.width, vpSize.height) * 0.11
            viewport.cornerRadius = screenRadius
            phone.cornerRadius = screenRadius + bezel
            phone.backgroundColor = NSColor(white: 0.07, alpha: 1).cgColor
            phone.borderColor = NSColor(white: 0.32, alpha: 1).cgColor
            phone.borderWidth = 1
            phone.shadowColor = NSColor.black.cgColor
            phone.shadowOpacity = 0.45
            phone.shadowRadius = 16
            phone.shadowOffset = CGSize(width: 0, height: down ? 8 : -8)
            phone.shadowPath = CGPath(
                roundedRect: phone.bounds, cornerWidth: phone.cornerRadius, cornerHeight: phone.cornerRadius, transform: nil
            )
        } else {
            viewport.cornerRadius = 0
            phone.cornerRadius = 0
            phone.backgroundColor = nil
            phone.borderWidth = 0
            phone.shadowOpacity = 0
            phone.shadowPath = nil
        }

        // The container holds the crop unturned; turning it gives the picture.
        let quarter = f.rotation % 180 == 90
        let unturned = quarter
            ? CGSize(width: pictureRect.height, height: pictureRect.width)
            : pictureRect.size
        let picture = place(pictureRect, inHeight: vpSize.height, down: down)
        container.bounds = CGRect(origin: .zero, size: unturned)
        container.position = CGPoint(x: picture.midX, y: picture.midY)
        // Clockwise on screen: a positive angle turns clockwise where y grows
        // downwards, anticlockwise where it grows upwards.
        let radians = CGFloat(f.rotation) * .pi / 180
        container.transform = CATransform3DMakeRotation(down ? radians : -radians, 0, 0, 1)

        // The whole buffer, placed so its visible part fills the container.
        let s = unturned.width / CGFloat(max(f.info.crop_w, 1))
        let bw = CGFloat(f.info.buffer_w) * s
        let bh = CGFloat(f.info.buffer_h) * s
        let left = CGFloat(f.info.crop_x) * s
        let top = CGFloat(f.info.crop_y) * s
        let y = down ? -top : unturned.height + top - bh
        image.frame = CGRect(x: -left, y: y, width: bw, height: bh)

        applyTilt()
    }

    // MARK: Tilt

    private func updateDisplayLink() {
        let wanted = window != nil && (config.tiltMode != "off" || tilt != .zero)
        if wanted, tiltLink == nil {
            let link = displayLink(target: self, selector: #selector(step(_:)))
            link.add(to: .main, forMode: .common)
            tiltLink = link
        } else if !wanted, let link = tiltLink {
            link.invalidate()
            tiltLink = nil
        }
    }

    @objc private func step(_ link: CADisplayLink) {
        let maxAngle = min(max(config.tiltAngle, 0), 25)
        switch config.tiltMode {
        case "motion":
            var roll: Float = 0, pitch: Float = 0
            if ipl_motion_attitude(&roll, &pitch) {
                let base = motionBase ?? (roll: roll, pitch: pitch)
                motionBase = base
                // Tilting the iPhone right turns the picture right; tipping
                // its top away turns the picture's top away.
                tiltTarget = CGPoint(
                    x: clamp(CGFloat(roll - base.roll) * 180 / .pi * 0.8, maxAngle),
                    y: clamp(CGFloat(pitch - base.pitch) * 180 / .pi * 0.8, maxAngle)
                )
            }
        case "mouse":
            break // set by mouseMoved
        default:
            tiltTarget = .zero
        }
        let next = CGPoint(x: tilt.x + (tiltTarget.x - tilt.x) * 0.18, y: tilt.y + (tiltTarget.y - tilt.y) * 0.18)
        let settled = abs(next.x - tiltTarget.x) < 0.01 && abs(next.y - tiltTarget.y) < 0.01
        let value = settled ? tiltTarget : next
        if value != tilt {
            tilt = value
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            applyTilt()
            CATransaction.commit()
        }
        if config.tiltMode == "off", tilt == .zero {
            updateDisplayLink()
        }
    }

    private func clamp(_ v: CGFloat, _ limit: CGFloat) -> CGFloat { min(max(v, -limit), limit) }

    private func applyTilt() {
        guard let root = layer else { return }
        guard tilt != .zero else {
            phone.transform = CATransform3DIdentity
            return
        }
        let down = yDown(inside: root)
        let yaw = tilt.x * .pi / 180
        let pitch = tilt.y * .pi / 180
        // Shrink with the tilt so the nearer edge stays in the window.
        let s = 1 - 0.6 * sin(max(abs(yaw), abs(pitch)))
        var t = CATransform3DMakeScale(s, s, s)
        // A positive turn about y takes the right edge away. About x it brings
        // the +y edge closer: the bottom where y grows down, the top otherwise.
        t = CATransform3DConcat(t, CATransform3DMakeRotation(yaw, 0, 1, 0))
        t = CATransform3DConcat(t, CATransform3DMakeRotation(down ? pitch : -pitch, 1, 0, 0))
        // The perspective goes in the phone's own transform, which applies
        // about its centre. (The view's backing layer has its anchor at a
        // corner, so a sublayerTransform there would pull towards it.)
        var perspective = CATransform3DIdentity
        perspective.m34 = -1 / (1.8 * max(phoneSize.width, phoneSize.height, 1))
        phone.transform = CATransform3DConcat(t, perspective)
    }

    // MARK: Mouse and trackpad

    /// The event's point in the view, origin top-left.
    private func point(_ event: NSEvent) -> CGPoint {
        let p = convert(event.locationInWindow, from: nil)
        return CGPoint(x: p.x, y: isFlipped ? p.y : bounds.height - p.y)
    }

    /// Where a view point (origin top-left) falls on the phone, origin
    /// top-left, undoing the tilt. Nil if it misses the phone's plane.
    private func phonePoint(_ p: CGPoint) -> CGPoint? {
        guard let root = layer else { return nil }
        let down = yDown(inside: root)
        // Relative to the centre, in the root layer's directions.
        let rx = Double(p.x - bounds.width / 2)
        let ry = Double(down ? p.y - bounds.height / 2 : bounds.height / 2 - p.y)
        // The phone sits at the view's centre; its transform (tilt and
        // perspective) applies about that centre.
        let m = phone.transform
        // A point (x, y, 0) of the phone lands at (X/W, Y/W): a homography.
        let h = [
            [Double(m.m11), Double(m.m12), Double(m.m14)],
            [Double(m.m21), Double(m.m22), Double(m.m24)],
            [Double(m.m41), Double(m.m42), Double(m.m44)],
        ]
        guard let q = Self.unproject(h, rx, ry) else { return nil }
        let x = CGFloat(q.0) + phoneSize.width / 2
        let y = down ? CGFloat(q.1) + phoneSize.height / 2 : phoneSize.height / 2 - CGFloat(q.1)
        return CGPoint(x: x, y: y)
    }

    /// Solves `[x y 1] * h ~ [sx sy 1]` for (x, y).
    private static func unproject(_ h: [[Double]], _ sx: Double, _ sy: Double) -> (Double, Double)? {
        let a = h[0][0], b = h[0][1], c = h[0][2]
        let d = h[1][0], e = h[1][1], f = h[1][2]
        let g = h[2][0], i = h[2][1], k = h[2][2]
        let det = a * (e * k - f * i) - b * (d * k - f * g) + c * (d * i - e * g)
        guard abs(det) > 1e-12 else { return nil }
        // Row vector times the inverse.
        let inv = [
            [(e * k - f * i) / det, (c * i - b * k) / det, (b * f - c * e) / det],
            [(f * g - d * k) / det, (a * k - c * g) / det, (c * d - a * f) / det],
            [(d * i - e * g) / det, (b * g - a * i) / det, (a * e - b * d) / det],
        ]
        let v = [sx, sy, 1.0]
        let r = (0..<3).map { j in (0..<3).reduce(0.0) { $0 + v[$1] * inv[$1][j] } }
        guard abs(r[2]) > 1e-9 else { return nil }
        return (r[0] / r[2], r[1] / r[2])
    }

    /// The point on the shown picture, 0...1 from its top-left, and whether
    /// it is on the visible part. With `clamped`, points off it move onto it.
    private func pictureNorm(_ event: NSEvent, clamped: Bool) -> (CGPoint, Bool)? {
        guard current != nil, pictureRect.width > 0, pictureRect.height > 0,
              let p = phonePoint(point(event))
        else { return nil }
        let inside = viewportRect.contains(p)
        var v = CGPoint(x: p.x - viewportRect.minX, y: p.y - viewportRect.minY)
        if clamped {
            v.x = min(max(v.x, 0), viewportRect.width)
            v.y = min(max(v.y, 0), viewportRect.height)
        }
        let n = CGPoint(x: (v.x - pictureRect.minX) / pictureRect.width, y: (v.y - pictureRect.minY) / pictureRect.height)
        return (n, inside)
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        let hit = pictureNorm(event, clamped: false)
        // In phone style the bezel moves the window. (Clicks on the clear
        // space around it go to whatever is behind the window.)
        if config.phone, hit?.1 != true {
            window?.performDrag(with: event)
            return
        }
        guard let hit, hit.1 else { return }
        mouseIsDown = true
        ipl_pointer_norm(0, Float(hit.0.x), Float(hit.0.y))
    }

    override func mouseDragged(with event: NSEvent) {
        guard mouseIsDown, let n = pictureNorm(event, clamped: true)?.0 else { return }
        ipl_pointer_norm(1, Float(n.x), Float(n.y))
    }

    override func mouseUp(with event: NSEvent) {
        guard mouseIsDown else { return }
        mouseIsDown = false
        let n = pictureNorm(event, clamped: true)?.0 ?? CGPoint(x: 0.5, y: 0.5)
        ipl_pointer_norm(2, Float(n.x), Float(n.y))
    }

    override func mouseMoved(with event: NSEvent) {
        super.mouseMoved(with: event)
        guard config.tiltMode == "mouse", !mouseIsDown, bounds.width > 0, bounds.height > 0 else { return }
        let p = point(event)
        // Relative to the phone's centre, over half the view: the side under
        // the pointer comes towards you.
        let dx = min(max((p.x - bounds.midX) / (bounds.width / 2), -1), 1)
        let dy = min(max((p.y - bounds.midY) / (bounds.height / 2), -1), 1)
        let a = min(max(config.tiltAngle, 0), 25)
        tiltTarget = CGPoint(x: -dx * a, y: dy * a)
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        if config.tiltMode == "mouse" { tiltTarget = .zero }
    }

    override func scrollWheel(with event: NSEvent) {
        guard let n = pictureNorm(event, clamped: true)?.0 else { return }
        // Trackpads give points; a mouse wheel gives lines.
        let lines: CGFloat = event.hasPreciseScrollingDeltas ? 1 : 24
        ipl_scroll_norm(
            Float(n.x), Float(n.y),
            Float(event.scrollingDeltaX * lines), Float(event.scrollingDeltaY * lines),
            Float(pictureRect.width), Float(pictureRect.height)
        )
    }

    // MARK: Keyboard

    /// Shortcuts that stay with the Mac while the iPhone has the keyboard:
    /// the app's own menu items and the usual window keys.
    private static let macShortcuts: Set<String> = [
        "⌘q", "⌘w", "⌘,", "⌘h", "⌥⌘h", "⌘m", "⌃⌘f", "⌘`",
        // Device and View menus (DeviceCommands).
        "⇧⌘h", "⇧⌘a", "⇧⌘l", "⇧⌘s", "⇧⌘r", "⇧⌘v", "⇧⌘\u{F703}", "⇧⌘\u{F702}", "⇧⌘↩", "⇧⌘.",
        "⇧⌘u", "⇧⌘d", "⇧⌘t", "⇧⌘k", "⇧⌘c", "⇧⌘i", "⇧⌘p", "⇧⌘f",
    ]

    private static func shortcutKey(_ event: NSEvent) -> String {
        let f = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        var s = ""
        if f.contains(.control) { s += "⌃" }
        if f.contains(.option) { s += "⌥" }
        if f.contains(.shift) { s += "⇧" }
        if f.contains(.command) { s += "⌘" }
        // The key itself, without Shift turning "." into ">".
        var key = (event.characters(byApplyingModifiers: []) ?? event.charactersIgnoringModifiers ?? "").lowercased()
        if key == "\r" { key = "↩" }
        return s + key
    }

    private static func modBits(_ event: NSEvent) -> UInt32 {
        var f = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
        // Windows habits: Control-C copies on the iPhone.
        if UserDefaults.standard.bool(forKey: Pref.controlAsCommand), f.contains(.control), !f.contains(.command) {
            f.remove(.control)
            f.insert(.command)
        }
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
        let bits = Self.modBits(event)
        // Command-V pastes the Mac's clipboard, if that is turned on.
        if bits == UInt32(IPL_MOD_COMMAND), chars.lowercased() == "v",
           UserDefaults.standard.bool(forKey: Pref.pasteMacClipboard) {
            Core.shared.pasteClipboardToPhone()
            return true
        }
        let result = chars.withCString { ipl_key($0, bits) }
        // Quit and Close only for a real Command key, not Control working as
        // Command.
        let realCommand = event.modifierFlags.contains(.command)
        switch result {
        case 1: return true
        case 2:
            if realCommand { NSApp.terminate(nil) }
            return true
        case 3:
            if realCommand { window?.performClose(nil) }
            return true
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

/// The video view in SwiftUI. Reads the layout preferences, so a change in
/// Settings shows at once.
struct VideoSurface: NSViewRepresentable {
    @Environment(Core.self) private var core
    @AppStorage(Pref.windowStyle) private var style = "standard"
    @AppStorage(Pref.fitMode) private var fitMode = "fit"
    @AppStorage(Pref.cropTop) private var cropTop = 0
    @AppStorage(Pref.cropBottom) private var cropBottom = 0
    @AppStorage(Pref.cropLeft) private var cropLeft = 0
    @AppStorage(Pref.cropRight) private var cropRight = 0
    @AppStorage(Pref.tiltAngle) private var tiltAngle = 14.0

    private var layout: VideoLayout {
        VideoLayout(
            style: style,
            fill: fitMode == "fill",
            crop: EdgeCrop(top: cropTop, bottom: cropBottom, left: cropLeft, right: cropRight),
            tiltMode: core.settings.tiltMode,
            tiltAngle: CGFloat(tiltAngle)
        )
    }

    func makeNSView(context: Context) -> VideoSurfaceView {
        let view = VideoSurfaceView(frame: .zero)
        view.apply(layout)
        Core.shared.videoView = view
        return view
    }

    func updateNSView(_ view: VideoSurfaceView, context: Context) {
        view.apply(layout)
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
