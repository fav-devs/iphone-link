import SwiftUI

/// The Device menu. Its shortcuts use Shift-Command so plain Command keys
/// can go to the iPhone; VideoSurfaceView keeps these for the Mac.
struct DeviceCommands: Commands {
    let core: Core

    var body: some Commands {
        CommandGroup(replacing: .newItem) {}

        CommandMenu("Device") {
            if core.state.isRunning {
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
            Button("Control Center") { core.button("control_center") }
            Button("Notifications") { core.button("notifications") }
            Divider()
            Button("Volume Up") { core.button("volume-up") }
            Button("Volume Down") { core.button("volume-down") }
            Divider()
            Button("Rotate Right") { core.rotateQuarterTurn() }
                .keyboardShortcut(.rightArrow, modifiers: [.command, .shift])
            Button("Portrait / Landscape") { core.rotate() }
                .keyboardShortcut(.leftArrow, modifiers: [.command, .shift])
            Divider()
            Button("Paste to iPhone") { core.pasteToPhone() }
                .keyboardShortcut("v", modifiers: [.command, .shift])
            Button("Take Screenshot") { core.screenshot() }
                .keyboardShortcut("s", modifiers: [.command, .shift])
            Button(core.status.recording ? "Stop Recording" : "Record Screen") { core.toggleRecording() }
                .keyboardShortcut("r", modifiers: [.command, .shift])
        }
    }
}
