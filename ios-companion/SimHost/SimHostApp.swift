import SwiftUI

@main
struct SimHostApp: App {
    @StateObject private var server = SimServer()

    var body: some Scene {
        WindowGroup("Sim Link") {
            SimHostView()
                .environmentObject(server)
                .frame(minWidth: 420, minHeight: 360)
                .onAppear { server.start() }
        }
        .windowResizability(.contentSize)
    }
}

struct SimHostView: View {
    @EnvironmentObject private var server: SimServer

    var body: some View {
        Form {
            Section {
                HStack {
                    Circle()
                        .fill(server.streaming ? Color.green : (server.client != nil ? Color.orange : Color.gray))
                        .frame(width: 10, height: 10)
                    Text(server.status)
                }
                if server.streaming {
                    Text("\(server.fps) fps to \(server.client ?? "the phone")")
                        .font(.footnote.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                if let e = server.lastError {
                    Text(e).font(.footnote).foregroundStyle(.red)
                }
            }

            Section("Simulator window") {
                if server.windows.isEmpty {
                    Text("Boot a simulator in Xcode or with `xcrun simctl boot`, then open Simulator.")
                        .foregroundStyle(.secondary)
                } else {
                    Picker("Stream", selection: Binding(
                        get: { server.selected ?? 0 },
                        set: { server.choose($0) }
                    )) {
                        ForEach(server.windows) { w in
                            Text("\(w.title)  (\(Int(w.size.width))×\(Int(w.size.height)))").tag(w.id)
                        }
                    }
                }
                Button("Refresh") { Task { await server.refreshWindows() } }
            }

            Section("Permissions") {
                HStack {
                    Text("Screen Recording")
                    Spacer()
                    Button("Ask") { server.askScreenRecording() }
                }
                HStack {
                    Text("Accessibility (touches and buttons)")
                    Spacer()
                    if server.accessibilityOK {
                        Text("Allowed").foregroundStyle(.green)
                    } else {
                        Button("Ask") { server.askAccessibility() }
                    }
                }
            }

            Section {
                Text("On the iPhone: open Link Motion → Simulator, on the same Wi-Fi as this Mac. Touches move the Mac's pointer for a moment, then put it back.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        .padding(.vertical, 8)
    }
}
