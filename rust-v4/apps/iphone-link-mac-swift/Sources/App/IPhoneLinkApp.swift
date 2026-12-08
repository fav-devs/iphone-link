import SwiftUI

@main
struct IPhoneLinkApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @State private var core = Core.shared
    @AppStorage(Pref.menuBarExtra) private var menuBarExtra = true

    init() {
        Pref.register()
    }

    var body: some Scene {
        Window("iPhone Link", id: "main") {
            MainView()
                .environment(core)
        }
        .windowToolbarStyle(.unified(showsTitle: false))
        .windowResizability(.contentMinSize)
        .defaultSize(width: 460, height: 780)
        .commands {
            // Values, so the menus follow the engine's state.
            DeviceCommands(
                core: core,
                isRunning: core.state.isRunning,
                recording: core.status.recording,
                stealth: core.status.stealth
            )
        }

        MenuBarExtra("iPhone Link", systemImage: "iphone", isInserted: $menuBarExtra) {
            MenuBarMenu()
                .environment(core)
        }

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

    /// With the menu bar item, the app keeps running without its window.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        !UserDefaults.standard.bool(forKey: Pref.menuBarExtra)
    }

    func applicationWillTerminate(_ notification: Notification) {
        MainActor.assumeIsolated { Core.shared.command("shutdown") }
    }
}
