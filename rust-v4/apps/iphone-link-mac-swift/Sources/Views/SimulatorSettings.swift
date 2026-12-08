import SwiftUI

/// Share the Mac's Simulator with the Link Motion app on the iPhone.
struct SimulatorSettings: View {
    @AppStorage(Pref.simLink) private var enabled = false
    @AppStorage(Pref.simHideFrame) private var hideFrame = true
    @ObservedObject private var server = SimServer.shared

    var body: some View {
        Form {
            Section {
                Toggle("Share the Simulator with the iPhone", isOn: Binding(
                    get: { enabled },
                    set: { on in
                        enabled = on
                        if on { server.start() } else { server.stop() }
                    }
                ))
                if enabled {
                    HStack {
                        Circle()
                            .fill(server.streaming ? Color.green : (server.client != nil ? Color.orange : Color.gray))
                            .frame(width: 9, height: 9)
                        Text(server.status).lineLimit(2)
                    }
                    if server.streaming {
                        Text("\(server.fps) fps to \(server.client ?? "the iPhone")")
                            .font(.footnote.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                    if let e = server.lastError {
                        Text(e).font(.footnote).foregroundStyle(.red)
                    }
                }
            }

            if enabled {
                Section("Simulator window") {
                    Toggle("Hide the device frame (just the screen)", isOn: $hideFrame)
                    if server.windows.isEmpty {
                        Text("Open a Simulator.")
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
                    LabeledContent("Screen Recording") {
                        Button("Ask") { server.askScreenRecording() }
                    }
                    LabeledContent("Accessibility") {
                        if server.accessibilityOK {
                            Text("Allowed").foregroundStyle(.green)
                        } else {
                            Button("Ask") { server.askAccessibility() }
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
    }
}
