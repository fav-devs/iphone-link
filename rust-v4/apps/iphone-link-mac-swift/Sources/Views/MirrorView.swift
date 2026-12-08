import SwiftUI

/// The iPhone's screen, with the phone's buttons in a Liquid Glass dock that
/// rises when the pointer is near the bottom.
struct MirrorView: View {
    @Environment(Core.self) private var core
    @AppStorage(Pref.windowStyle) private var style = "standard"
    @State private var dockShown = false
    @State private var overDock = false
    @State private var hideTask: Task<Void, Never>?

    var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .bottom) {
                VideoSurface()

                if dockShown {
                    PhoneDock()
                        .padding(.bottom, 16)
                        .transition(.move(edge: .bottom).combined(with: .opacity))
                        .onHover { inside in
                            overDock = inside
                            if inside { hideTask?.cancel() } else { scheduleHide() }
                        }
                }

                if core.state.phase != .streaming {
                    ReconnectingBadge()
                        .frame(maxHeight: .infinity, alignment: .top)
                        .padding(.top, 12)
                }
            }
            .onContinuousHover { phase in
                switch phase {
                case .active(let p):
                    // The bottom quarter of the picture brings the dock up.
                    if p.y > geo.size.height * 0.75 {
                        show()
                    }
                case .ended:
                    scheduleHide()
                }
            }
        }
        .background(style == "phone" ? Color.clear : Color.black)
        // Immersive and phone styles use the whole window, title bar included.
        .ignoresSafeArea(edges: style == "standard" ? [] : .all)
        .animation(.spring(duration: 0.35, bounce: 0.2), value: dockShown)
    }

    private func show() {
        hideTask?.cancel()
        if !dockShown { dockShown = true }
        scheduleHide(after: 2.5)
    }

    private func scheduleHide(after seconds: Double = 0.8) {
        hideTask?.cancel()
        hideTask = Task { @MainActor in
            try? await Task.sleep(for: .seconds(seconds))
            // A still pointer over the dock keeps it up.
            guard !Task.isCancelled, !overDock else { return }
            dockShown = false
        }
    }
}

/// Back, Home, Forward, App Switcher, Lock and a menu with the rest:
/// separate glass buttons that merge into one shape as they come together.
private struct PhoneDock: View {
    @Environment(Core.self) private var core

    var body: some View {
        GlassEffectContainer(spacing: 12) {
            HStack(spacing: 8) {
                DockButton("Swipe Back", "chevron.backward") { core.button("back") }
                DockButton("Home", "house.fill", prominent: true) { core.button("home") }
                DockButton("Swipe Forward", "chevron.forward") { core.button("right") }
                DockButton("App Switcher", "square.stack") { core.button("recent") }
                DockButton("Lock", "lock.fill") { core.button("lock") }
                DockMenu()
            }
        }
        .controlSize(.large)
    }
}

/// The dock's less used buttons.
private struct DockMenu: View {
    @Environment(Core.self) private var core
    @AppStorage(Pref.windowStyle) private var style = "standard"

    var body: some View {
        Menu {
            Button("Wake & Unlock", systemImage: "lock.open") { core.wakeAndUnlock() }
            Button("On-Screen Keyboard", systemImage: "keyboard") { core.toggleOnscreenKeyboard() }
            Button(
                core.status.stealth ? "Restore Brightness" : "Dim iPhone Screen",
                systemImage: core.status.stealth ? "sun.max" : "moon"
            ) { core.toggleStealth() }
            Divider()
            Button("Volume Up", systemImage: "speaker.plus") { core.button("volume-up") }
            Button("Volume Down", systemImage: "speaker.minus") { core.button("volume-down") }
            Button("Control Center", systemImage: "switch.2") { core.button("control_center") }
            Button("Notifications", systemImage: "bell") { core.button("notifications") }
            Divider()
            Button("Copy Text from Screen", systemImage: "text.viewfinder") { core.copyScreenText() }
            Button("Grab Link", systemImage: "link") { core.grabLink() }
            if style != "standard" {
                Divider()
                // The toolbar is hidden in these styles: the way back.
                Button("Standard Window", systemImage: "macwindow") { core.setWindowStyle("standard") }
                Button("Stop Mirroring", systemImage: "stop.fill") { core.stopMirroring() }
            }
        } label: {
            Image(systemName: "ellipsis")
                .font(.system(size: 15, weight: .semibold))
                .frame(width: 22, height: 22)
                .accessibilityLabel("More")
        }
        .menuStyle(.button)
        .menuIndicator(.hidden)
        .buttonStyle(.glass)
        .buttonBorderShape(.circle)
        .help("More")
    }
}

private struct DockButton: View {
    let title: String
    let symbol: String
    var prominent = false
    let action: () -> Void

    init(_ title: String, _ symbol: String, prominent: Bool = false, action: @escaping () -> Void) {
        self.title = title
        self.symbol = symbol
        self.prominent = prominent
        self.action = action
    }

    var body: some View {
        if prominent {
            Button(action: action) { icon }
                .buttonStyle(.glassProminent)
                .buttonBorderShape(.circle)
                .help(title)
        } else {
            Button(action: action) { icon }
                .buttonStyle(.glass)
                .buttonBorderShape(.circle)
                .help(title)
        }
    }

    private var icon: some View {
        Image(systemName: symbol)
            .font(.system(size: 15, weight: .semibold))
            .frame(width: 22, height: 22)
            .accessibilityLabel(title)
    }
}

/// Shown over the last picture while the session reconnects.
private struct ReconnectingBadge: View {
    @Environment(Core.self) private var core

    var body: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text(core.state.title.isEmpty ? "Reconnecting..." : core.state.title)
                .font(.callout)
                .lineLimit(1)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .glassEffect(.regular, in: .capsule)
    }
}
