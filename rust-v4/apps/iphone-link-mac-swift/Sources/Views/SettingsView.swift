import SwiftUI

/// Settings (⌘,): the standard macOS settings window, one tab per area.
struct SettingsView: View {
    var body: some View {
        TabView {
            Tab("General", systemImage: "gearshape") { GeneralSettings() }
            Tab("Connection", systemImage: "cable.connector") { ConnectionSettings() }
            Tab("Sound", systemImage: "speaker.wave.2") { SoundSettings() }
            Tab("Developer", systemImage: "hammer") { DeveloperSettings() }
            Tab("About", systemImage: "info.circle") { AboutSettings() }
        }
        .frame(width: 600)
        .frame(minHeight: 460)
    }
}

// MARK: - General

private struct GeneralSettings: View {
    @Environment(Core.self) private var core

    var body: some View {
        Form {
            Section {
                Toggle("Turn the picture for landscape apps", isOn: Binding(
                    get: { core.settings.autoRotate },
                    set: { core.settings.autoRotate = $0; core.set("auto_rotate", $0) }
                ))
                LabeledContent("Scroll speed") {
                    HStack {
                        Slider(
                            value: Binding(
                                get: { Double(core.settings.scrollSpeed) },
                                set: { core.settings.scrollSpeed = Int($0) }
                            ),
                            in: 30...200, step: 10,
                            onEditingChanged: { editing in
                                if !editing { core.set("scroll_speed", core.settings.scrollSpeed) }
                            }
                        )
                        Text("\(core.settings.scrollSpeed)%")
                            .monospacedDigit()
                            .frame(width: 44, alignment: .trailing)
                    }
                }
            } header: {
                Text("Picture and input")
            } footer: {
                Text("Click to tap, drag to swipe, scroll with the trackpad or wheel. Type with the Mac keyboard while the picture has focus; Command shortcuts go to the iPhone, except Quit, Close, Hide, Settings and the Device menu (⇧⌘).")
                    .foregroundStyle(.secondary)
            }

            Section("Motion sensors") {
                Picker("Link Motion app", selection: Binding(
                    get: { core.settings.tiltMode },
                    set: { core.settings.tiltMode = $0; core.set("tilt_mode", $0) }
                )) {
                    Text("Off").tag("off")
                    Text("Use the iPhone's sensors").tag("motion")
                }
                if core.settings.tiltMode == "motion", !core.status.motion.isEmpty {
                    Text(core.status.motion)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .formStyle(.grouped)
    }
}

// MARK: - Connection

private struct ConnectionSettings: View {
    @Environment(Core.self) private var core
    @State private var address = ""
    @State private var checks: [JSONObject] = []

    var body: some View {
        Form {
            Section("Connect over") {
                Picker("Connection", selection: Binding(
                    get: { core.state.transport },
                    set: { core.setTransport($0) }
                )) {
                    Text("USB cable").tag("usb")
                    Text("Wi-Fi").tag("wifi")
                }
                .pickerStyle(.inline)
                .labelsHidden()
            }

            Section {
                LabeledContent("iPhone address") {
                    HStack {
                        TextField("", text: $address, prompt: Text("Found automatically"))
                            .onSubmit { core.connect(address: address) }
                        Button("Connect") { core.connect(address: address) }
                    }
                }
                LabeledContent("Status") {
                    Text(core.state.wifiNote.isEmpty ? core.state.wifiText : core.state.wifiNote)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.trailing)
                }
                Button("Set Up Wi-Fi over USB") { core.command("pair_wifi") }
            } header: {
                Text("Wi-Fi")
            } footer: {
                Text("Set up once with the iPhone on the cable and unlocked. Then mirror over the same network, or type the iPhone's Tailscale (100.x.y.z) or VPN address to reach it from anywhere.")
                    .foregroundStyle(.secondary)
            }

            Section {
                ForEach(Array(checks.enumerated()), id: \.offset) { _, c in
                    LabeledContent(c.string("label")) {
                        Label(c.string("status"), systemImage: c.bool("ok") ? "checkmark.circle.fill" : "xmark.circle")
                            .foregroundStyle(c.bool("ok") ? Color.green : Color.secondary)
                    }
                }
            } header: {
                HStack {
                    Text("Checks")
                    Spacer()
                    Button("Refresh", systemImage: "arrow.clockwise") { refresh() }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                }
            }
        }
        .formStyle(.grouped)
        .onAppear {
            address = core.settings.wifiAddress
            refresh()
        }
    }

    private func refresh() {
        let reply = core.send(["cmd": "diagnostics"])
        checks = reply.objects("checks")
    }
}

// MARK: - Sound

private struct SoundSettings: View {
    @Environment(Core.self) private var core

    var body: some View {
        Form {
            Section {
                Toggle("Play the iPhone's sound on this Mac", isOn: Binding(
                    get: { core.settings.audioEnabled },
                    set: { core.settings.audioEnabled = $0; core.set("audio_enabled", $0) }
                ))
                LabeledContent("Now") {
                    Label(core.status.audioText, systemImage: core.status.audioActive ? "waveform" : "speaker.slash")
                        .foregroundStyle(.secondary)
                        .symbolEffect(.variableColor.iterative, isActive: core.status.audioActive)
                }
                if core.status.audioActive {
                    LabeledContent("Stream") {
                        Text("\(core.status.sampleRate) Hz · \(core.status.packets) packets")
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
                }
            } footer: {
                Text("Changing this restarts mirroring: the iPhone is asked for its sound when a session starts.")
                    .foregroundStyle(.secondary)
            }

            Section("On this Mac") {
                Toggle("Mute", isOn: Binding(
                    get: { core.settings.audioMuted },
                    set: { core.settings.audioMuted = $0; core.set("audio_muted", $0) }
                ))
                LabeledContent("Volume") {
                    HStack {
                        Image(systemName: "speaker.fill").foregroundStyle(.secondary)
                        Slider(
                            value: Binding(
                                get: { Double(core.settings.volume) },
                                set: { core.settings.volume = Int($0); core.set("volume", Int($0)) }
                            ),
                            in: 0...100
                        )
                        Image(systemName: "speaker.wave.3.fill").foregroundStyle(.secondary)
                    }
                }
                Picker("Buffer", selection: Binding(
                    get: { core.settings.audioBuffer },
                    set: { core.settings.audioBuffer = $0; core.set("audio_buffer", $0) }
                )) {
                    Text("Low latency").tag("low")
                    Text("Normal").tag("normal")
                    Text("Smooth").tag("high")
                }
                Toggle("Keep sound in sync with the picture", isOn: Binding(
                    get: { core.settings.lipSync },
                    set: { core.settings.lipSync = $0; core.set("lip_sync", $0) }
                ))
            }
        }
        .formStyle(.grouped)
    }
}

// MARK: - About

private struct AboutSettings: View {
    @Environment(Core.self) private var core

    var body: some View {
        VStack(spacing: 14) {
            Image(nsImage: NSApp.applicationIconImage)
                .resizable()
                .frame(width: 96, height: 96)
            Text("iPhone Link")
                .font(.title.weight(.semibold))
            Text("Version \(core.settings.version.isEmpty ? "?" : core.settings.version) · native")
                .foregroundStyle(.secondary)
            Text("Mirror and control your iPhone over USB or Wi-Fi.")
                .foregroundStyle(.secondary)
            HStack {
                Button("Copy Diagnostic Log") {
                    let text = core.send(["cmd": "diag_log"]).string("text")
                    core.copyToClipboard(text, confirmation: "Copied the diagnostic log.")
                }
                .buttonStyle(.glass)
                Link("Source on GitHub", destination: URL(string: "https://github.com/fav-devs/iphone-link")!)
                    .buttonStyle(.glass)
            }
            .padding(.top, 6)
            if let n = core.notice {
                Text(n.text)
                    .font(.caption)
                    .foregroundStyle(n.error ? Color.orange : Color.secondary)
            }
        }
        .padding(30)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
