import AppKit
import ApplicationServices
import CoreGraphics

/// Turns phone touches and buttons into mouse and keyboard events on the
/// Simulator window. Needs Accessibility permission (System Settings →
/// Privacy & Security → Accessibility).
enum SimInput {
    static var trusted: Bool { AXIsProcessTrusted() }

    /// Shows the system prompt that leads to the Accessibility setting.
    static func askForAccess() {
        let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
        _ = AXIsProcessTrustedWithOptions([key: true] as CFDictionary)
    }

    /// The window's frame in global screen points (top-left origin), now.
    static func windowBounds(_ windowID: CGWindowID) -> CGRect? {
        guard let list = CGWindowListCopyWindowInfo([.optionIncludingWindow], windowID) as? [[String: Any]],
              let info = list.first,
              let dict = info[kCGWindowBounds as String] as? NSDictionary,
              let rect = CGRect(dictionaryRepresentation: dict)
        else { return nil }
        return rect
    }

    /// Shows or hides the Simulator's device frame (Window → Show Device
    /// Bezels), so the window is just the screen. Returns true when it had to
    /// change it (the window then resizes).
    @discardableResult
    static func setDeviceBezels(visible: Bool, pid: pid_t) -> Bool {
        func attr(_ e: AXUIElement, _ name: String) -> AnyObject? {
            var v: CFTypeRef?
            return AXUIElementCopyAttributeValue(e, name as CFString, &v) == .success ? (v as AnyObject?) : nil
        }
        func children(_ e: AXUIElement) -> [AXUIElement] { (attr(e, kAXChildrenAttribute) as? [AXUIElement]) ?? [] }
        func title(_ e: AXUIElement) -> String { (attr(e, kAXTitleAttribute) as? String) ?? "" }
        let app = AXUIElementCreateApplication(pid)
        guard let bar = attr(app, kAXMenuBarAttribute) else { return false }
        let barElement = bar as! AXUIElement
        guard let windowMenu = children(barElement).first(where: { title($0) == "Window" }),
              let menu = children(windowMenu).first,
              let item = children(menu).first(where: { title($0) == "Show Device Bezels" })
        else { return false }
        let mark = (attr(item, "AXMenuItemMarkChar") as? String) ?? ""
        let isOn = !mark.isEmpty
        guard isOn != visible else { return false }
        return AXUIElementPerformAction(item, kAXPressAction as CFString) == .success
    }

    static func activate(pid: pid_t) {
        NSRunningApplication(processIdentifier: pid)?.activate()
    }

    // MARK: Touch

    private static var dragging = false
    private static var savedCursor: CGPoint?
    private static var bounds = CGRect.zero
    private static var downAt: Date?

    /// `x` and `y` are 0...1 across the captured window.
    static func touch(phase: String, x: Double, y: Double, windowID: CGWindowID, pid: pid_t) {
        if phase == "down" {
            guard let b = windowBounds(windowID) else { return }
            bounds = b
            savedCursor = CGEvent(source: nil)?.location
            activate(pid: pid)
        }
        guard bounds.width > 0 else { return }
        // The captured picture starts below the window's title bar.
        let inset: CGFloat = bounds.height > 300 ? SimStreamer.topInset : 0
        let p = CGPoint(x: bounds.minX + min(max(x, 0), 1) * bounds.width,
                        y: bounds.minY + inset + min(max(y, 0), 1) * (bounds.height - inset))
        if phase == "down" {
            // Move first and let the Simulator see the pointer arrive: system
            // alerts ignore a click that comes with no hover before it.
            CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)?
                .post(tap: .cghidEventTap)
            usleep(25_000)
            downAt = Date()
        } else if phase == "up", let t = downAt {
            // A click needs a moment between press and release.
            let held = Date().timeIntervalSince(t)
            if held < 0.06 { usleep(UInt32((0.06 - held) * 1_000_000)) }
        }
        let type: CGEventType
        switch phase {
        case "down":
            type = .leftMouseDown
            dragging = true
        case "move":
            guard dragging else { return }
            type = .leftMouseDragged
        default:
            guard dragging else { return }
            type = .leftMouseUp
            dragging = false
        }
        let e = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: p, mouseButton: .left)
        e?.post(tap: .cghidEventTap)
        if type == .leftMouseUp, let saved = savedCursor {
            // Give the cursor back where the person left it.
            CGWarpMouseCursorPosition(saved)
            savedCursor = nil
        }
    }

    // MARK: Keys

    private static func key(_ code: CGKeyCode, _ flags: CGEventFlags = []) {
        for down in [true, false] {
            let e = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)
            e?.flags = flags
            e?.post(tap: .cghidEventTap)
        }
    }

    /// Simulator menu shortcuts (Device menu in Xcode 15 and later).
    static func button(_ name: String, pid: pid_t) {
        activate(pid: pid)
        // Let the activation land before the shortcut.
        usleep(60_000)
        switch name {
        case "home": key(4, [.maskCommand, .maskShift])                       // ⇧⌘H
        case "appSwitcher": key(4, [.maskCommand, .maskShift, .maskControl])  // ⌃⇧⌘H
        case "lock": key(37, [.maskCommand])                                  // ⌘L
        case "rotateLeft": key(123, [.maskCommand])                           // ⌘←
        case "rotateRight": key(124, [.maskCommand])                          // ⌘→
        case "screenshot": key(1, [.maskCommand])                             // ⌘S
        case "shake": key(6, [.maskCommand, .maskControl])                    // ⌃⌘Z
        default: break
        }
    }

    /// Types text into the Simulator (its hardware keyboard must be connected,
    /// which is the default: I/O → Keyboard → Connect Hardware Keyboard).
    static func type(_ text: String, pid: pid_t) {
        activate(pid: pid)
        usleep(30_000)
        for ch in text {
            switch ch {
            case "\n", "\r": key(36)
            case "\u{8}", "\u{7f}": key(51)
            case "\t": key(48)
            default:
                let units = Array(String(ch).utf16)
                for down in [true, false] {
                    let e = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)
                    units.withUnsafeBufferPointer { buf in
                        e?.keyboardSetUnicodeString(stringLength: buf.count, unicodeString: buf.baseAddress)
                    }
                    e?.post(tap: .cghidEventTap)
                }
            }
        }
    }
}
