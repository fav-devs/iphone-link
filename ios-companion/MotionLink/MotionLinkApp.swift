import SwiftUI

@main
struct MotionLinkApp: App {
    @StateObject private var server = MotionServer()
    @StateObject private var simClient = SimClient()
    @Environment(\.scenePhase) private var scenePhase

    var body: some Scene {
        WindowGroup {
            ContentView()
                .environmentObject(server)
                .environmentObject(simClient)
                .onAppear { server.start() }
        }
        .onChange(of: scenePhase) { phase in
            // iOS suspends the app in the background, which can kill the
            // listener. Start it again when the app comes back.
            if phase == .active, server.wanted { server.start() }
        }
    }
}
