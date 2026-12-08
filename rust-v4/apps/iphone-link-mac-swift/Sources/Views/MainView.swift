import SwiftUI

/// The window: the launch screen until a picture arrives, then the mirror.
/// The toolbar is the system's (Liquid Glass on macOS 26).
struct MainView: View {
    @Environment(Core.self) private var core
    @AppStorage(Pref.windowStyle) private var style = "standard"
    @AppStorage(Pref.fitMode) private var fitMode = "fit"

    /// Immersive and phone styles hide the toolbar while mirroring.
    private var chromeless: Bool { core.showsMirror && style != "standard" }
    private var clearWindow: Bool { core.showsMirror && style == "phone" }

    var body: some View {
        HStack(spacing: 0) {
            ZStack {
                if core.showsMirror {
                    MirrorView()
                        .transition(.opacity)
                } else {
                    LaunchView()
                        .transition(.opacity)
                }
            }
            .animation(.smooth(duration: 0.35), value: core.showsMirror)
            .frame(maxWidth: .infinity, maxHeight: .infinity)

            if core.panelOpen && style != "phone" {
                Divider()
                SidePanel()
                    .transition(.move(edge: .trailing))
            }
        }
        .frame(minWidth: 300 + (core.panelOpen && style != "phone" ? Core.panelWidth : 0), minHeight: 420)
        .background(WindowAccessor())
        .overlay(alignment: .top) { NoticeBanner() }
        .toolbar {
            MainToolbar(
                core: core,
                showsMirror: core.showsMirror,
                recording: core.status.recording,
                readingText: core.readingText
            )
        }
        .toolbarVisibility(chromeless ? .hidden : .automatic, for: .windowToolbar)
        .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
        .containerBackground(clearWindow ? AnyShapeStyle(Color.clear) : AnyShapeStyle(.windowBackground), for: .window)
        .navigationTitle("iPhone Link")
        .onChange(of: core.showsMirror) { core.applyWindowStyle() }
        .onChange(of: style) {
            core.applyWindowStyle()
            if core.showsMirror { core.fitWindowToVideo() }
        }
        .onChange(of: fitMode) {
            if core.showsMirror { core.fitWindowToVideo() }
        }
    }
}

/// Status on the left; phone actions, then capture, then settings on the right.
struct MainToolbar: ToolbarContent {
    let core: Core
    // Passed as values so the toolbar is rebuilt when they change.
    let showsMirror: Bool
    let recording: Bool
    let readingText: Bool

    var body: some ToolbarContent {
        ToolbarItem(placement: .navigation) {
            StatusPill()
        }

        ToolbarSpacer(.flexible, placement: .primaryAction)

        if showsMirror {
            ToolbarItemGroup(placement: .primaryAction) {
                Button("Home", systemImage: "house") { core.button("home") }
                    .help("Home (⇧⌘H)")
                Button("App Switcher", systemImage: "square.stack") { core.button("recent") }
                    .help("App Switcher (⇧⌘A)")
                Button("Rotate", systemImage: "rotate.right") { core.rotate() }
                    .help("Portrait / landscape (⇧⌘←)")
            }
            ToolbarSpacer(.fixed, placement: .primaryAction)
            ToolbarItemGroup(placement: .primaryAction) {
                Button("Copy Text", systemImage: "text.viewfinder") { core.copyScreenText() }
                    .disabled(readingText)
                    .help("Copy the text on the screen (⇧⌘C)")
                Button("Screenshot", systemImage: "camera") { core.screenshot() }
                    .help("Take a screenshot (⇧⌘S)")
                Button(
                    recording ? "Stop Recording" : "Record",
                    systemImage: recording ? "stop.circle.fill" : "record.circle"
                ) { core.toggleRecording() }
                    .foregroundStyle(recording ? Color.red : Color.primary)
                    .help(recording ? "Stop recording (⇧⌘R)" : "Record the screen (⇧⌘R)")
                MoreMenu()
            }
        } else {
            ToolbarItem(placement: .primaryAction) {
                Button("Look for iPhones", systemImage: "arrow.clockwise") { core.command("rescan") }
                    .help("Look for iPhones on USB and Wi-Fi now")
            }
        }

        ToolbarSpacer(.fixed, placement: .primaryAction)
        ToolbarItem(placement: .primaryAction) {
            Button("Controls and Settings", systemImage: "sidebar.trailing") { core.togglePanel() }
                .help("Controls and settings (⌘,)")
        }
    }
}

/// Everything else the phone can do, in one menu.
struct MoreMenu: View {
    @Environment(Core.self) private var core
    @AppStorage(Pref.windowStyle) private var style = "standard"
    @AppStorage(Pref.fitMode) private var fitMode = "fit"

    var body: some View {
        Menu {
            Section("Buttons") {
                Button("Lock Screen", systemImage: "lock") { core.button("lock") }
                Button("Wake & Unlock", systemImage: "lock.open") { core.wakeAndUnlock() }
                Button("Volume Up", systemImage: "speaker.plus") { core.button("volume-up") }
                Button("Volume Down", systemImage: "speaker.minus") { core.button("volume-down") }
                Button("Control Center", systemImage: "switch.2") { core.button("control_center") }
                Button("Notifications", systemImage: "bell") { core.button("notifications") }
                Button("Swipe Back", systemImage: "chevron.backward") { core.button("back") }
                Button("Swipe Forward", systemImage: "chevron.forward") { core.button("right") }
                Button("On-Screen Keyboard", systemImage: "keyboard") { core.toggleOnscreenKeyboard() }
            }
            Section("iPhone Screen") {
                Button(
                    core.status.stealth ? "Restore Brightness" : "Dim iPhone Screen",
                    systemImage: core.status.stealth ? "sun.max" : "moon"
                ) { core.toggleStealth() }
            }
            Section("Picture") {
                Button("Rotate Right", systemImage: "rotate.right") { core.rotateQuarterTurn() }
                Toggle("Auto-Rotate", isOn: Binding(
                    get: { core.settings.autoRotate },
                    set: { core.settings.autoRotate = $0; core.set("auto_rotate", $0) }
                ))
                Toggle("Zoom to Fill", isOn: Binding(
                    get: { fitMode == "fill" },
                    set: { fitMode = $0 ? "fill" : "fit" }
                ))
                Picker("Window", selection: Binding(
                    get: { style },
                    set: { core.setWindowStyle($0) }
                )) {
                    Text("Standard").tag("standard")
                    Text("Immersive").tag("immersive")
                    Text("Phone").tag("phone")
                }
                if core.settings.tiltMode == "motion" {
                    Button("Recenter Tilt", systemImage: "scope") { core.recenterTilt() }
                }
            }
            Section("Text and Links") {
                Button("Copy Text from Screen", systemImage: "text.viewfinder") { core.copyScreenText() }
                Button("Grab Link", systemImage: "link") { core.grabLink() }
                Button("Paste Mac Clipboard", systemImage: "doc.on.clipboard") { core.pasteClipboardToPhone() }
                Button("Type Mac Clipboard", systemImage: "character.cursor.ibeam") { core.pasteToPhone() }
            }
            Section {
                Button("Show Screenshots", systemImage: "photo.on.rectangle") { core.openMediaFolder("Pictures") }
                Button("Show Recordings", systemImage: "film") { core.openMediaFolder("Videos") }
            }
            Section {
                Button("Stop Mirroring", systemImage: "stop.fill", role: .destructive) { core.stopMirroring() }
            }
        } label: {
            Label("More", systemImage: "ellipsis")
        }
        .menuIndicator(.hidden)
        .help("More")
    }
}

/// The device and connection state, at the leading edge of the toolbar.
struct StatusPill: View {
    @Environment(Core.self) private var core

    private var color: Color {
        switch core.state.phase {
        case .streaming: .green
        case .connecting: .orange
        case .error: .red
        case .stopped: .secondary
        case .waiting: core.state.ready ? .blue : .secondary
        }
    }

    private var text: String {
        let s = core.state
        switch s.phase {
        case .streaming:
            let via = s.transport == "wifi" ? "Wi-Fi" : "USB"
            if core.status.recording {
                return "Recording \(core.status.recordingLabel)"
            }
            return "\(s.modelName) · \(via) · \(core.fps) fps"
        case .connecting: return "Connecting..."
        case .error: return "Retrying..."
        case .stopped: return "Stopped"
        case .waiting: return s.devices.isEmpty ? "Looking for iPhones" : s.statusPill
        }
    }

    var body: some View {
        HStack(spacing: 7) {
            Circle()
                .fill(core.status.recording ? Color.red : color)
                .frame(width: 8, height: 8)
                .symbolEffect(.pulse, isActive: core.state.phase == .connecting)
            Text(text)
                .font(.callout.weight(.medium))
                .monospacedDigit()
                .lineLimit(1)
        }
        .padding(.horizontal, 6)
    }
}

/// Results and errors, floating under the toolbar.
struct NoticeBanner: View {
    @Environment(Core.self) private var core

    var body: some View {
        ZStack {
            if let n = core.notice {
                HStack(spacing: 8) {
                    if n.busy {
                        ProgressView().controlSize(.small)
                    } else {
                        Image(systemName: n.error ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                            .foregroundStyle(n.error ? Color.orange : Color.green)
                    }
                    Text(n.text)
                        .font(.callout)
                        .lineLimit(3)
                        .multilineTextAlignment(.leading)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .glassEffect(.regular, in: .capsule)
                .padding(.top, 8)
                .padding(.horizontal, 16)
                .onTapGesture { core.notice = nil }
                .transition(.move(edge: .top).combined(with: .opacity))
                .id(n.id)
            }
        }
        .animation(.spring(duration: 0.35), value: core.notice)
    }
}
