import SwiftUI

/// The Device and View menus. Their shortcuts use Shift-Command so plain
/// Command keys can go to the iPhone; VideoSurfaceView keeps these for the Mac.
struct DeviceCommands: Commands {
    let core: Core
    let isRunning: Bool
    let recording: Bool
    let stealth: Bool

    var body: some Commands {
        CommandGroup(replacing: .newItem) {}

        CommandGroup(replacing: .appSettings) {
            Button("Settings...") { core.togglePanel() }
                .keyboardShortcut(",", modifiers: .command)
        }

        CommandGroup(after: .toolbar) {
            WindowStyleCommands(core: core)
        }

        CommandMenu("Device") {
            if isRunning {
                Button("Stop Mirroring") { core.stopMirroring() }
                    .keyboardShortcut(".", modifiers: [.command, .shift])
            } else {
                Button("Start Mirroring") { core.startMirroring() }
                    .keyboardShortcut(.return, modifiers: [.command, .shift])
            }
            Divider()
            Button("Home") { core.button("home") }
                .keyboardShortcut("h", modifiers: [.command, .shift])
            Button("App Switcher") { core.button("recent") }
                .keyboardShortcut("a", modifiers: [.command, .shift])
            Button("Lock Screen") { core.button("lock") }
                .keyboardShortcut("l", modifiers: [.command, .shift])
            Button("Wake & Unlock") { core.wakeAndUnlock() }
                .keyboardShortcut("k", modifiers: [.command, .shift])
            Button("Swipe Back") { core.button("back") }
            Button("Swipe Forward") { core.button("right") }
            Button("Control Center") { core.button("control_center") }
            Button("Notifications") { core.button("notifications") }
            Button("On-Screen Keyboard") { core.toggleOnscreenKeyboard() }
                .keyboardShortcut("t", modifiers: [.command, .shift])
            Divider()
            Button("Volume Up") { core.button("volume-up") }
            Button("Volume Down") { core.button("volume-down") }
            Button(stealth ? "Restore iPhone Brightness" : "Dim iPhone Screen") { core.toggleStealth() }
                .keyboardShortcut("d", modifiers: [.command, .shift])
            Divider()
            Button("Rotate Right") { core.rotateQuarterTurn() }
                .keyboardShortcut(.rightArrow, modifiers: [.command, .shift])
            Button("Portrait / Landscape") { core.rotate() }
                .keyboardShortcut(.leftArrow, modifiers: [.command, .shift])
            Divider()
            Button("Copy Text from Screen") { core.copyScreenText() }
                .keyboardShortcut("c", modifiers: [.command, .shift])
            Button("Grab Link") { core.grabLink() }
                .keyboardShortcut("u", modifiers: [.command, .shift])
            Button("Paste to iPhone") { core.pasteClipboardToPhone() }
                .keyboardShortcut("v", modifiers: [.command, .shift])
            Button("Type Clipboard on iPhone") { core.pasteToPhone() }
            Divider()
            Button("Take Screenshot") { core.screenshot() }
                .keyboardShortcut("s", modifiers: [.command, .shift])
            Button(recording ? "Stop Recording" : "Record Screen") { core.toggleRecording() }
                .keyboardShortcut("r", modifiers: [.command, .shift])
        }
    }
}

/// View menu: window style and zoom.
private struct WindowStyleCommands: View {
    let core: Core
    @AppStorage(Pref.windowStyle) private var style = "standard"
    @AppStorage(Pref.fitMode) private var fitMode = "fit"

    var body: some View {
        Divider()
        Button(style == "immersive" ? "Exit Immersive" : "Immersive") {
            core.setWindowStyle(style == "immersive" ? "standard" : "immersive")
        }
        .keyboardShortcut("i", modifiers: [.command, .shift])
        Button(style == "phone" ? "Exit Phone Style" : "Phone Style") {
            core.setWindowStyle(style == "phone" ? "standard" : "phone")
        }
        .keyboardShortcut("p", modifiers: [.command, .shift])
        Toggle("Zoom to Fill", isOn: Binding(
            get: { fitMode == "fill" },
            set: { fitMode = $0 ? "fill" : "fit" }
        ))
        .keyboardShortcut("f", modifiers: [.command, .shift])
        Divider()
    }
}

/// The menu bar item's menu.
struct MenuBarMenu: View {
    @Environment(Core.self) private var core
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Text(core.state.phase == .streaming ? "Mirroring \(core.state.modelName)" : core.state.pillTitle)
        Divider()
        if core.state.isRunning {
            Button("Stop Mirroring") { core.stopMirroring() }
        } else {
            Button("Start Mirroring") {
                core.startMirroring()
                showWindow()
            }
        }
        Button("Show iPhone Link") { showWindow() }
        Divider()
        Button("Home") { core.button("home") }
        Button("Lock Screen") { core.button("lock") }
        Button("Wake & Unlock") { core.wakeAndUnlock() }
        Button(core.status.stealth ? "Restore iPhone Brightness" : "Dim iPhone Screen") { core.toggleStealth() }
        Divider()
        Button("Copy Text from Screen") { core.copyScreenText() }
        Button("Grab Link") { core.grabLink() }
        Button("Paste Mac Clipboard on iPhone") { core.pasteClipboardToPhone() }
        Button("Take Screenshot") { core.screenshot() }
        Divider()
        Button("Settings...") { showWindow(); core.setPanel(true) }
        Button("Quit iPhone Link") { NSApp.terminate(nil) }
            .keyboardShortcut("q")
    }

    private func showWindow() {
        openWindow(id: "main")
        NSApp.activate()
    }
}
