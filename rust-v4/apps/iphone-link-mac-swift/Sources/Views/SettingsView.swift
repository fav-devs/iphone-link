import SwiftUI

/// Settings (⌘,): the standard macOS settings window, one tab per area.
struct SettingsView: View {
    var body: some View {
        TabView {
            Tab("General", systemImage: "gearshape") { GeneralSettings() }
            Tab("iPhone", systemImage: "iphone") { PhoneSettings() }
            Tab("Connection", systemImage: "cable.connector") { ConnectionSettings() }
            Tab("Sound", systemImage: "speaker.wave.2") { SoundSettings() }
            Tab("Shortcuts", systemImage: "square.2.layers.3d") { ShortcutsSettings() }
            Tab("Developer", systemImage: "hammer") { DeveloperSettings() }
            Tab("About", systemImage: "info.circle") { AboutSettings() }
        }
        .frame(width: 620)
        .frame(minHeight: 480)
        // Results of the buttons here (the main window shows them too).
        .safeAreaInset(edge: .bottom) { SettingsNotice() }
    }
}

/// The latest result or error, under the settings.
private struct SettingsNotice: View {
    @Environment(Core.self) private var core

    var body: some View {
        if let n = core.notice {
            HStack(spacing: 6) {
                if n.busy {
                    ProgressView().controlSize(.small)
                } else {
                    Image(systemName: n.error ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                        .foregroundStyle(n.error ? Color.orange : Color.green)
                }
                Text(n.text)
                    .font(.callout)
                    .lineLimit(2)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .glassEffect(.regular, in: .capsule)
            .padding(.bottom, 10)
            .transition(.opacity)
        }
    }
}

// MARK: - General

private struct GeneralSettings: View {
    @Environment(Core.self) private var core
    @AppStorage(Pref.windowStyle) private var style = "standard"
    @AppStorage(Pref.fitMode) private var fitMode = "fit"
    @AppStorage(Pref.cropTop) private var cropTop = 0
    @AppStorage(Pref.cropBottom) private var cropBottom = 0
    @AppStorage(Pref.cropLeft) private var cropLeft = 0
    @AppStorage(Pref.cropRight) private var cropRight = 0
    @AppStorage(Pref.tiltAngle) private var tiltAngle = 14.0
    @AppStorage(Pref.controlAsCommand) private var controlAsCommand = false
    @AppStorage(Pref.pasteMacClipboard) private var pasteMacClipboard = true
    @AppStorage(Pref.menuBarExtra) private var menuBarExtra = true

    var body: some View {
        Form {
            Section {
                Picker("Window", selection: Binding(get: { style }, set: { core.setWindowStyle($0) })) {
                    Text("Standard").tag("standard")
                    Text("Immersive (no toolbar)").tag("immersive")
                    Text("Phone on the desktop").tag("phone")
                }
                Picker("Picture", selection: $fitMode) {
                    Text("Show all of it").tag("fit")
                    Text("Zoom to fill the window").tag("fill")
                }
                .disabled(style == "phone")
                Toggle("Turn the picture for landscape apps", isOn: Binding(
                    get: { core.settings.autoRotate },
                    set: { core.settings.autoRotate = $0; core.set("auto_rotate", $0) }
                ))
                Toggle("Show iPhone Link in the menu bar", isOn: $menuBarExtra)
            } header: {
                Text("Window")
            } footer: {
                Text("Immersive (⇧⌘I) and Phone (⇧⌘P) hide the toolbar while mirroring; the dock's … menu and the View menu bring it back. In Phone style, drag the bezel to move the window.")
                    .foregroundStyle(.secondary)
            }

            Section {
                CropRow(label: "Top", value: $cropTop)
                CropRow(label: "Bottom", value: $cropBottom)
                CropRow(label: "Left", value: $cropLeft)
                CropRow(label: "Right", value: $cropRight)
                Button("Reset Edges") {
                    cropTop = 0; cropBottom = 0; cropLeft = 0; cropRight = 0
                    if core.showsMirror { core.fitWindowToVideo() }
                }
                .disabled(cropTop + cropBottom + cropLeft + cropRight == 0)
            } header: {
                Text("Crop the edges")
            } footer: {
                Text("Hides the status bar or a black border. Taps still land where you click.")
                    .foregroundStyle(.secondary)
            }

            Section {
                Picker("Tilt", selection: Binding(
                    get: { core.settings.tiltMode },
                    set: { core.settings.tiltMode = $0; core.set("tilt_mode", $0) }
                )) {
                    Text("Off").tag("off")
                    Text("Follow the mouse").tag("mouse")
                    Text("Follow the iPhone (Link Motion app)").tag("motion")
                }
                if core.settings.tiltMode != "off" {
                    LabeledContent("Angle") {
                        HStack {
                            Slider(value: $tiltAngle, in: 4...24, step: 1)
                            Text("\(Int(tiltAngle))°")
                                .monospacedDigit()
                                .frame(width: 36, alignment: .trailing)
                        }
                    }
                }
                if core.settings.tiltMode == "motion" {
                    LabeledContent("Sensors") {
                        HStack {
                            Text(core.status.motion.isEmpty ? "Waiting for Link Motion" : core.status.motion)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(2)
                            Button("Recenter") { core.recenterTilt() }
                        }
                    }
                }
            } header: {
                Text("3D tilt")
            } footer: {
                Text("Follow the iPhone opens the Link Motion app when mirroring starts and sends it to the background once it connects.")
                    .foregroundStyle(.secondary)
            }

            Section {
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
                Toggle("Command-V pastes the Mac clipboard", isOn: $pasteMacClipboard)
                Toggle("Control works as Command (Windows shortcuts)", isOn: $controlAsCommand)
            } header: {
                Text("Mouse and keyboard")
            } footer: {
                Text("Click to tap, drag to swipe, scroll with the trackpad or wheel. Type with the Mac keyboard while the picture has focus; Command shortcuts go to the iPhone, except Quit, Close, Hide, Settings and the Device and View menus (⇧⌘).")
                    .foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        .onChange(of: [cropTop, cropBottom, cropLeft, cropRight]) {
            if core.showsMirror { core.fitWindowToVideo() }
        }
    }
}

/// One edge's crop, 0 to 20 percent.
private struct CropRow: View {
    let label: String
    @Binding var value: Int

    var body: some View {
        LabeledContent(label) {
            HStack {
                Slider(
                    value: Binding(get: { Double(value) }, set: { value = Int($0) }),
                    in: 0...20, step: 1
                )
                Text("\(value)%")
                    .monospacedDigit()
                    .frame(width: 36, alignment: .trailing)
            }
        }
    }
}

// MARK: - iPhone

private struct PhoneSettings: View {
    @Environment(Core.self) private var core
    @State private var pin = ""
    @State private var hasPin = false
    @State private var confirmWipe = false

    var body: some View {
        Form {
            Section {
                LabeledContent("iPhone screen") {
                    Button(core.status.stealth ? "Restore Brightness" : "Dim Now") { core.toggleStealth() }
                }
                Toggle("Dim it when mirroring starts", isOn: Binding(
                    get: { core.settings.autoDim },
                    set: { core.settings.autoDim = $0; core.set("auto_dim", $0) }
                ))
            } header: {
                Text("Privacy screen")
            } footer: {
                Text("Turns the iPhone's own brightness all the way down with its brightness keys, so people nearby see a dark screen while you keep using it here. Restore it before you unplug.")
                    .foregroundStyle(.secondary)
            }

            Section {
                LabeledContent("Passcode") {
                    HStack {
                        SecureField("", text: $pin, prompt: Text(hasPin ? "Saved in the keychain" : "4 to 8 digits"))
                            .frame(maxWidth: 160)
                            .onSubmit(savePin)
                        Button("Save", action: savePin)
                            .disabled(pin.isEmpty)
                        if hasPin {
                            Button("Forget") {
                                PasscodeStore.save("")
                                hasPin = false
                            }
                        }
                    }
                }
                LabeledContent("Locked iPhone") {
                    HStack {
                        Button("Wake & Unlock") { core.wakeAndUnlock() }
                        Button("Lock") { core.button("lock") }
                        Button("Wake") { core.button("wake") }
                    }
                }
            } header: {
                Text("Wake and unlock")
            } footer: {
                Text("Wake & Unlock (⇧⌘K) wakes the iPhone and types this passcode. It stays in this Mac's keychain and is only sent to the iPhone.")
                    .foregroundStyle(.secondary)
            }

            Section {
                LabeledContent("On-screen keyboard") {
                    Button("Show / Hide") { core.toggleOnscreenKeyboard() }
                }
                LabeledContent("Edge swipes") {
                    HStack {
                        Button("Back", systemImage: "chevron.backward") { core.button("back") }
                        Button("Forward", systemImage: "chevron.forward") { core.button("right") }
                    }
                }
            } header: {
                Text("Controls")
            } footer: {
                Text("With a Mac keyboard connected, iOS hides its own keyboard; Show / Hide brings it back (⇧⌘T).")
                    .foregroundStyle(.secondary)
            }

            Section {
                LabeledContent("Developer Mode") {
                    Button("Unlock Developer Mode") { core.unlockDeveloperMode() }
                }
            } header: {
                Text("Developer Mode")
            } footer: {
                Text("Needs the cable. Shows Developer Mode in the iPhone's Settings › Privacy & Security; turn it on there and restart the iPhone when it asks.")
                    .foregroundStyle(.secondary)
            }

            Section {
                Button("Wipe Privacy Data…", role: .destructive) { confirmWipe = true }
                    .confirmationDialog("Wipe privacy data?", isPresented: $confirmWipe) {
                        Button("Wipe", role: .destructive) {
                            core.wipePrivacyData()
                            hasPin = false
                        }
                    } message: {
                        Text("Forgets the saved passcode, clears the iPhone log collected here and brings the iPhone's brightness back.")
                    }
            } header: {
                Text("Privacy")
            }
        }
        .formStyle(.grouped)
        .onAppear { hasPin = !PasscodeStore.load().isEmpty }
    }

    private func savePin() {
        let digits = pin.filter(\.isASCIIDigit)
        if !digits.isEmpty, PasscodeStore.save(digits) {
            hasPin = !digits.isEmpty
            pin = ""
            core.show(Notice(text: "Saved the passcode in the keychain."))
        } else {
            core.show(Notice(text: "The passcode needs 4 to 8 digits.", error: true))
        }
    }
}

// MARK: - Shortcuts

private struct ShortcutsSettings: View {
    @Environment(Core.self) private var core
    @State private var info = Core.ShortcutInfo()

    var body: some View {
        Form {
            Section {
                Toggle("Take links from iPhone Shortcuts", isOn: Binding(
                    get: { core.settings.shortcutBridge },
                    set: {
                        core.settings.shortcutBridge = $0
                        core.set("shortcut_bridge", $0)
                        info = core.shortcutInfo()
                    }
                ))
                LabeledContent("Address") {
                    Text(info.url)
                        .font(.callout.monospaced())
                        .textSelection(.enabled)
                        .foregroundStyle(core.settings.shortcutBridge ? Color.primary : Color.secondary)
                }
            } header: {
                Text("Siri and Shortcuts")
            } footer: {
                Text("A Shortcut on the iPhone sends a link to this address and the Mac copies it. Run it from the share sheet, or ask Siri by the Shortcut's name. The iPhone and the Mac need the same network; only http and https links are taken.")
                    .foregroundStyle(.secondary)
            }

            Section("Set it up") {
                LabeledContent("1. Get the Shortcut") {
                    Button("Open in iCloud") {
                        if let url = URL(string: info.icloud) { NSWorkspace.shared.open(url) }
                    }
                    .disabled(info.icloud.isEmpty)
                }
                LabeledContent("2. Give it this Mac's address") {
                    Button("Copy Address") {
                        core.copyToClipboard(info.url, confirmation: "Copied the Shortcuts address.")
                    }
                }
                LabeledContent("Or build it yourself") {
                    Button("Copy Instructions") {
                        core.copyToClipboard(info.siriPrompt, confirmation: "Copied the Shortcut's steps.")
                    }
                }
            }
        }
        .formStyle(.grouped)
        .onAppear { info = core.shortcutInfo() }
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
                                set: { core.settings.volume = Int($0) }
                            ),
                            in: 0...100,
                            onEditingChanged: { editing in
                                if !editing { core.set("volume", core.settings.volume) }
                            }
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

            Section {
                LabeledContent("Audio switch") {
                    Button("Try Audio Switch") { core.command("probe_audio") }
                }
            } footer: {
                Text("Asks the iPhone whether it can move its sound to this Mac without AirPlay (startaudiooutput). The answer shows at the bottom of this window and goes in the diagnostic log.")
                    .foregroundStyle(.secondary)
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
        }
        .padding(30)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
