import SwiftUI

struct ContentView: View {
    // An explicit selection: without one, the Simulator tab swapping its picker
    // for the stream threw the person back to the Motion tab.
    @State private var tab = 0
    @EnvironmentObject private var client: SimClient

    var body: some View {
        TabView(selection: $tab) {
            MotionView()
                .tabItem { Label("Motion", systemImage: "gyroscope") }
                .tag(0)
            SimulatorView()
                .tabItem { Label("Simulator", systemImage: "iphone") }
                .tag(1)
        }
        .toolbar(client.fullscreen ? .hidden : .visible, for: .tabBar)
    }
}

struct MotionView: View {
    @EnvironmentObject private var server: MotionServer

    var body: some View {
        NavigationStack {
            List {
                Section {
                    HStack {
                        Circle()
                            .fill(server.clients > 0 ? Color.green : (server.running ? Color.orange : Color.gray))
                            .frame(width: 10, height: 10)
                        Text(server.status)
                    }
                    if server.clients > 0 {
                        Text("\(server.samplesSent) samples sent")
                            .font(.footnote.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                    Button(server.running ? "Stop" : "Start") {
                        if server.running { server.stop() } else { server.start() }
                    }
                    Toggle("Keep running in background", isOn: Binding(
                        get: { server.keepAlive },
                        set: { server.setKeepAlive($0) }
                    ))
                } footer: {
                    Text((server.backgroundNote.isEmpty ? "" : server.backgroundNote + " ")
                        + "On the PC: iPhone Link → Settings → Developer → 3D phone → iPhone.")
                }

                Section("Tilt") {
                    PhoneTilt(roll: server.roll, pitch: server.pitch)
                        .frame(maxWidth: .infinity)
                        .frame(height: 180)
                    reading("Roll", degrees(server.roll))
                    reading("Pitch", degrees(server.pitch))
                    reading("Yaw", degrees(server.yaw))
                }

                Section("Barometer and compass") {
                    reading("Air pressure", server.pressureKPa.map { String(format: "%.1f hPa", $0 * 10) } ?? "–")
                    reading("Relative altitude", server.relativeAltitude.map { String(format: "%+.2f m", $0) } ?? "–")
                    reading("Heading", server.heading.map { String(format: "%.0f°", $0) } ?? "–")
                }

                Section {
                    if server.addresses.isEmpty {
                        Text("No network address (USB still works)")
                            .foregroundStyle(.secondary)
                    }
                    ForEach(server.addresses, id: \.self) { Text($0).font(.body.monospaced()) }
                } header: {
                    Text("Addresses")
                } footer: {
                    Text("USB needs no address. Over Wi-Fi or Tailscale the PC connects to port \(String(MotionServer.port)) on one of these.")
                }
            }
            .navigationTitle("iPhone Link Motion")
        }
    }

    private func degrees(_ r: Double) -> String {
        String(format: "%.0f°", r * 180 / .pi)
    }

    private func reading(_ label: String, _ value: String) -> some View {
        HStack {
            Text(label)
            Spacer()
            Text(value).monospacedDigit().foregroundStyle(.secondary)
        }
    }
}

/// A small phone outline that tilts like the real one.
private struct PhoneTilt: View {
    let roll: Double
    let pitch: Double

    var body: some View {
        RoundedRectangle(cornerRadius: 18, style: .continuous)
            .strokeBorder(.primary, lineWidth: 3)
            .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(.tint.opacity(0.15)))
            .frame(width: 80, height: 160)
            .rotation3DEffect(.radians(roll), axis: (x: 0, y: 1, z: 0), perspective: 0.6)
            .rotation3DEffect(.radians(-pitch), axis: (x: 1, y: 0, z: 0), perspective: 0.6)
    }
}
