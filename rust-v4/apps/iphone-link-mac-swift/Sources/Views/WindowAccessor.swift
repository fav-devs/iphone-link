import AppKit
import SwiftUI

/// Hands the hosting NSWindow to `Core` (for sizing the window around the
/// picture) once the view is in it.
struct WindowAccessor: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { WindowProbe() }
    func updateNSView(_ nsView: NSView, context: Context) {}

    private final class WindowProbe: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            MainActor.assumeIsolated {
                Core.shared.window = window
            }
            window.isMovableByWindowBackground = true
            window.titlebarAppearsTransparent = true
        }
    }
}
