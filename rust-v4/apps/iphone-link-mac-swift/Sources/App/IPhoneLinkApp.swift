import SwiftUI

@main
struct IPhoneLinkApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @State private var core = Core.shared

    var body: some Scene {
        Window("iPhone Link", id: "main") {
            MainView()
                .environment(core)
        }
        .windowToolbarStyle(.unified(showsTitle: false))
        .windowResizability(.contentMinSize)
        .defaultSize(width: 460, height: 780)
        .commands { DeviceCommands(core: core) }

        Settings {
            SettingsView()
                .environment(core)
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        MainActor.assumeIsolated { Core.shared.start() }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func applicationWillTerminate(_ notification: Notification) {
        MainActor.assumeIsolated { Core.shared.command("shutdown") }
    }
}
