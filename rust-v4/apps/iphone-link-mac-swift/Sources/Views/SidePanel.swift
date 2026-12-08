import SwiftUI

/// Controls and settings on the right of the window, instead of a separate
/// Settings window or pop-ups. One row of tabs, then the page.
struct SidePanel: View {
    @Environment(Core.self) private var core

    private let tabs: [(id: String, title: String, icon: String)] = [
        ("controls", "Controls", "slider.horizontal.3"),
        ("general", "Window", "macwindow"),
        ("iphone", "iPhone", "iphone"),
        ("connection", "Connection", "cable.connector"),
        ("sound", "Sound", "speaker.wave.2"),
        ("shortcuts", "Shortcuts", "keyboard"),
        ("simulator", "Simulator", "macbook.and.iphone"),
        ("developer", "Developer", "hammer"),
        ("about", "About", "info.circle"),
    ]

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 2) {
                ForEach(tabs, id: \.id) { tab in
                    Button {
                        core.panelTab = tab.id
                    } label: {
                        Image(systemName: tab.icon)
                            .font(.system(size: 14))
                            .frame(maxWidth: .infinity, minHeight: 30)
                            .background(
                                RoundedRectangle(cornerRadius: 7)
                                    .fill(core.panelTab == tab.id ? Color.accentColor.opacity(0.22) : .clear)
                            )
                            .foregroundStyle(core.panelTab == tab.id ? Color.accentColor : Color.secondary)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .help(tab.title)
                }
            }
            .padding(.horizontal, 10)
            .padding(.top, 10)

            Text(tabs.first { $0.id == core.panelTab }?.title ?? "")
                .font(.headline)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 16)
                .padding(.vertical, 8)

            Divider()

            Group {
                switch core.panelTab {
                case "general": GeneralSettings()
                case "iphone": PhoneSettings()
                case "connection": ConnectionSettings()
                case "sound": SoundSettings()
                case "shortcuts": ShortcutsSettings()
                case "simulator": SimulatorSettings()
                case "developer": DeveloperSettings()
                case "about": AboutSettings()
                default: ControlsPanel()
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .frame(width: Core.panelWidth)
        .background(.bar)
    }
}

// MARK: - Components

/// A small titled card.
struct PanelCard<Content: View>: View {
    let title: String
    @ViewBuilder var content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title.uppercased())
                .font(.caption2.weight(.semibold))
                .foregroundStyle(.secondary)
                .padding(.leading, 4)
            content
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 12))
        }
    }
}

/// An icon over a short label. With `isOn` it stays lit, like a switch.
struct Tile: View {
    let title: String
    let icon: String
    var isOn: Bool? = nil
    var enabled = true
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(spacing: 4) {
                Image(systemName: icon).font(.system(size: 16, weight: .medium))
                Text(title).font(.caption2).lineLimit(1).minimumScaleFactor(0.8)
            }
            .frame(maxWidth: .infinity, minHeight: 48)
            .foregroundStyle(isOn == true ? Color.white : Color.primary)
            .background(
                RoundedRectangle(cornerRadius: 9)
                    .fill(isOn == true ? Color.accentColor : Color.primary.opacity(0.07))
            )
            .contentShape(RoundedRectangle(cornerRadius: 9))
        }
        .buttonStyle(.plain)
        .opacity(enabled ? 1 : 0.4)
        .disabled(!enabled)
        .help(title)
    }
}

/// A row of icon choices, one lit.
struct IconChoice: View {
    let options: [(tag: String, icon: String, title: String)]
    let selection: String
    let onSelect: (String) -> Void

    var body: some View {
        HStack(spacing: 4) {
            ForEach(options, id: \.tag) { o in
                Tile(title: o.title, icon: o.icon, isOn: selection == o.tag) { onSelect(o.tag) }
            }
        }
    }
}

private let tileColumns = Array(repeating: GridItem(.flexible(), spacing: 6), count: 4)

/// The switches and buttons used while mirroring, always in view.
struct ControlsPanel: View {
    @Environment(Core.self) private var core
    @AppStorage(Pref.windowStyle) private var style = "standard"
    @AppStorage(Pref.fitMode) private var fitMode = "fit"

    var body: some View {
        let live = core.showsMirror
        ScrollView {
            VStack(spacing: 14) {
                PanelCard(title: "Buttons") {
                    LazyVGrid(columns: tileColumns, spacing: 6) {
                        Tile(title: "Home", icon: "house", enabled: live) { core.button("home") }
                        Tile(title: "Switcher", icon: "square.stack", enabled: live) { core.button("recent") }
                        Tile(title: "Back", icon: "chevron.backward", enabled: live) { core.button("back") }
                        Tile(title: "Keyboard", icon: "keyboard", enabled: live) { core.toggleOnscreenKeyboard() }
                        Tile(title: "Lock", icon: "lock", enabled: live) { core.button("lock") }
                        Tile(title: "Unlock", icon: "lock.open", enabled: live) { core.wakeAndUnlock() }
                        Tile(title: "Control", icon: "switch.2", enabled: live) { core.button("control_center") }
                        Tile(title: "Alerts", icon: "bell", enabled: live) { core.button("notifications") }
                        Tile(title: "Vol +", icon: "speaker.plus", enabled: live) { core.button("volume-up") }
                        Tile(title: "Vol −", icon: "speaker.minus", enabled: live) { core.button("volume-down") }
                    }
                }

                PanelCard(title: "Picture") {
                    VStack(spacing: 6) {
                        LazyVGrid(columns: tileColumns, spacing: 6) {
                            Tile(title: "Dim", icon: "moon", isOn: core.status.stealth, enabled: live) { core.toggleStealth() }
                            Tile(title: "Auto turn", icon: "rotate.right", isOn: core.settings.autoRotate) {
                                core.settings.autoRotate.toggle()
                                core.set("auto_rotate", core.settings.autoRotate)
                            }
                            Tile(title: "Fill", icon: "arrow.up.left.and.arrow.down.right", isOn: fitMode == "fill") {
                                fitMode = fitMode == "fill" ? "fit" : "fill"
                            }
                            Tile(title: "Turn", icon: "arrow.clockwise", enabled: live) { core.rotateQuarterTurn() }
                        }
                        IconChoice(
                            options: [("standard", "macwindow", "Standard"), ("immersive", "rectangle.inset.filled", "Immersive"), ("phone", "iphone", "Phone")],
                            selection: style
                        ) { core.setWindowStyle($0) }
                        IconChoice(
                            options: [("off", "circle.slash", "No tilt"), ("mouse", "cursorarrow.motionlines", "Mouse tilt"), ("motion", "gyroscope", "iPhone tilt")],
                            selection: core.settings.tiltMode
                        ) { core.settings.tiltMode = $0; core.set("tilt_mode", $0) }
                    }
                }

                PanelCard(title: "Capture") {
                    LazyVGrid(columns: tileColumns, spacing: 6) {
                        Tile(title: "Shot", icon: "camera", enabled: live) { core.screenshot() }
                        Tile(title: core.status.recording ? "Stop" : "Record",
                             icon: core.status.recording ? "stop.circle.fill" : "record.circle",
                             isOn: core.status.recording ? true : nil, enabled: live) { core.toggleRecording() }
                        Tile(title: "Text", icon: "text.viewfinder", enabled: live && !core.readingText) { core.copyScreenText() }
                        Tile(title: "Link", icon: "link", enabled: live) { core.grabLink() }
                        Tile(title: "Paste", icon: "doc.on.clipboard", enabled: live) { core.pasteClipboardToPhone() }
                        Tile(title: "Type", icon: "character.cursor.ibeam", enabled: live) { core.pasteToPhone() }
                        Tile(title: "Photos", icon: "photo.on.rectangle") { core.openMediaFolder("Pictures") }
                        Tile(title: "Videos", icon: "film") { core.openMediaFolder("Videos") }
                    }
                }

                Button {
                    if live { core.stopMirroring() } else { core.startMirroring() }
                } label: {
                    Label(live ? "Stop mirroring" : "Start mirroring", systemImage: live ? "stop.fill" : "play.fill")
                        .frame(maxWidth: .infinity, minHeight: 30)
                }
                .buttonStyle(.borderedProminent)
                .tint(live ? .red : .accentColor)
            }
            .padding(14)
        }
    }
}
