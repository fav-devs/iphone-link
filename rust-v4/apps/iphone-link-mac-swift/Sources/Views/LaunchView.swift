import SwiftUI

/// Before mirroring: which iPhone, over what, and the Start button. While a
/// session starts it shows the progress here too.
struct LaunchView: View {
    @Environment(Core.self) private var core
    @State private var address = ""
    @Namespace private var glass

    var body: some View {
        ZStack {
            Backdrop()
            ScrollView {
                VStack(spacing: 22) {
                    Hero()
                        .padding(.top, 18)

                    TransportPicker()

                    DeviceList()

                    if core.state.transport == "wifi" {
                        WifiPanel(address: $address)
                            .transition(.move(edge: .top).combined(with: .opacity))
                    }

                    PrimaryActions(namespace: glass)
                        .padding(.top, 4)
                }
                .padding(.horizontal, 26)
                .padding(.bottom, 28)
                .frame(maxWidth: 460)
                .frame(maxWidth: .infinity)
                .animation(.smooth, value: core.state.transport)
                .animation(.smooth, value: core.state.devices)
            }
            .scrollEdgeEffectStyle(.soft, for: .top)
        }
        .onAppear { address = core.settings.wifiAddress }
        .onChange(of: core.settings.wifiAddress) { _, new in
            if address.isEmpty { address = new }
        }
    }
}

/// A soft colour field behind the glass, so the glass has something to bend.
private struct Backdrop: View {
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        ZStack {
            Color(nsColor: .windowBackgroundColor)
            RadialGradient(
                colors: [Color.blue.opacity(scheme == .dark ? 0.35 : 0.22), .clear],
                center: .topLeading, startRadius: 10, endRadius: 520
            )
            RadialGradient(
                colors: [Color.teal.opacity(scheme == .dark ? 0.28 : 0.18), .clear],
                center: .bottomTrailing, startRadius: 10, endRadius: 560
            )
        }
        .ignoresSafeArea()
    }
}

/// The phone glyph and what is going on.
private struct Hero: View {
    @Environment(Core.self) private var core

    private var title: String {
        let s = core.state
        switch s.phase {
        case .connecting, .error, .stopped:
            return s.title.isEmpty ? s.heroTitle : s.title
        case .streaming:
            return "Waiting for the picture..."
        case .waiting:
            if !s.title.isEmpty, s.devices.isEmpty { return s.title }
            return s.heroTitle.isEmpty ? "Connect your iPhone" : s.heroTitle
        }
    }

    private var detail: String {
        let s = core.state
        if !s.detail.isEmpty { return s.detail }
        if s.devices.isEmpty {
            return "Plug your iPhone in with a cable, or pick Wi-Fi if you set it up before."
        }
        return "Unlock the iPhone, then start mirroring."
    }

    private var symbol: String {
        switch core.state.phase {
        case .error: "exclamationmark.triangle"
        case .stopped: "pause"
        default: core.state.devices.isEmpty ? "iphone.gen3.radiowaves.left.and.right" : "iphone.gen3"
        }
    }

    var body: some View {
        VStack(spacing: 14) {
            Image(systemName: symbol)
                .font(.system(size: 46, weight: .light))
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(core.state.phase == .error ? Color.orange : Color.accentColor)
                .symbolEffect(.variableColor.iterative, isActive: core.state.devices.isEmpty && core.state.phase == .waiting)
                .contentTransition(.symbolEffect(.replace))
                .frame(width: 104, height: 104)
                .glassEffect(.regular.tint(Color.accentColor.opacity(0.12)), in: .circle)

            Text(title)
                .font(.title2.weight(.semibold))
                .multilineTextAlignment(.center)
                .contentTransition(.opacity)

            Text(detail)
                .font(.callout)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)

            if core.state.phase == .connecting {
                if core.state.progress > 0 && core.state.progress < 100 {
                    ProgressView(value: Double(core.state.progress), total: 100)
                        .frame(maxWidth: 220)
                } else {
                    ProgressView()
                        .controlSize(.small)
                }
            }
            if !core.videoError.isEmpty {
                Label(core.videoError, systemImage: "film.stack")
                    .font(.caption)
                    .foregroundStyle(.orange)
            }
        }
        .animation(.smooth, value: core.state.phase)
    }
}

/// USB or Wi-Fi.
private struct TransportPicker: View {
    @Environment(Core.self) private var core

    var body: some View {
        Picker("Connection", selection: Binding(
            get: { core.state.transport },
            set: { core.setTransport($0) }
        )) {
            Label("USB", systemImage: "cable.connector").tag("usb")
            Label("Wi-Fi", systemImage: "wifi").tag("wifi")
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .frame(maxWidth: 260)
        .controlSize(.large)
    }
}

/// The iPhones the Mac knows, as glass cards.
private struct DeviceList: View {
    @Environment(Core.self) private var core

    var body: some View {
        if core.state.devices.isEmpty {
            HStack(spacing: 10) {
                ProgressView().controlSize(.small)
                Text(core.state.received ? "Looking for iPhones on USB and Wi-Fi..." : "Starting...")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
            .padding(.vertical, 14)
            .frame(maxWidth: .infinity)
            .glassEffect(.regular, in: .rect(cornerRadius: 18))
        } else {
            GlassEffectContainer(spacing: 10) {
                VStack(spacing: 10) {
                    ForEach(core.state.devices) { device in
                        DeviceCard(device: device)
                    }
                }
            }
        }
    }
}

private struct DeviceCard: View {
    @Environment(Core.self) private var core
    let device: Device

    private var cardGlass: Glass {
        device.selected
            ? Glass.regular.tint(Color.accentColor.opacity(0.22)).interactive()
            : Glass.regular.interactive()
    }

    var body: some View {
        Button {
            core.selectDevice(device.udid)
        } label: {
            HStack(spacing: 14) {
                Image(systemName: "iphone.gen3")
                    .font(.system(size: 26, weight: .light))
                    .foregroundStyle(device.online ? Color.accentColor : Color.secondary)
                    .frame(width: 34)
                VStack(alignment: .leading, spacing: 3) {
                    Text(device.title)
                        .font(.headline)
                        .lineLimit(1)
                    HStack(spacing: 6) {
                        Text(device.line)
                        if !device.ios.isEmpty {
                            Text("·")
                            Text("iOS \(device.ios)")
                        }
                    }
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                }
                Spacer(minLength: 8)
                Image(systemName: device.symbol)
                    .font(.callout)
                    .foregroundStyle(device.online ? Color.green : Color.secondary)
                    .help(device.badge)
                if device.selected {
                    Image(systemName: "checkmark.circle.fill")
                        .font(.title3)
                        .foregroundStyle(Color.accentColor)
                        .transition(.scale.combined(with: .opacity))
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 12)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .glassEffect(cardGlass, in: .rect(cornerRadius: 18))
        .animation(.smooth, value: device.selected)
        .disabled(core.state.isRunning)
    }
}

/// A typed address (LAN, Tailscale or VPN) and the one-time setup over USB.
private struct WifiPanel: View {
    @Environment(Core.self) private var core
    @Binding var address: String

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Label(core.state.wifiNote.isEmpty ? core.state.wifiText : core.state.wifiNote, systemImage: "wifi")
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: 8) {
                TextField("iPhone address (optional): 192.168.1.20 or 100.x.y.z", text: $address)
                    .textFieldStyle(.roundedBorder)
                    .onSubmit { core.connect(address: address) }
                Button("Connect") { core.connect(address: address) }
                    .buttonStyle(.glass)
            }
            Text("Leave it empty to find the iPhone on this network. A Tailscale address works from anywhere.")
                .font(.caption)
                .foregroundStyle(.tertiary)
                .fixedSize(horizontal: false, vertical: true)

            Button {
                core.command("pair_wifi")
            } label: {
                Label("Set Up Wi-Fi over USB", systemImage: "cable.connector.horizontal")
            }
            .buttonStyle(.glass)
            .help("Plug the iPhone in once, unlocked. After that, Wi-Fi works without the cable.")
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .glassEffect(.regular, in: .rect(cornerRadius: 18))
    }
}

/// Start, Stop and Try Again.
private struct PrimaryActions: View {
    @Environment(Core.self) private var core
    let namespace: Namespace.ID

    var body: some View {
        GlassEffectContainer(spacing: 12) {
            HStack(spacing: 12) {
                switch core.state.phase {
                case .connecting, .streaming:
                    Button(role: .cancel) {
                        core.stopMirroring()
                    } label: {
                        Label("Cancel", systemImage: "xmark")
                            .frame(minWidth: 140)
                    }
                    .buttonStyle(.glass)
                    .glassEffectID("primary", in: namespace)
                case .error:
                    Button {
                        core.command("restart")
                    } label: {
                        Label("Try Again", systemImage: "arrow.clockwise")
                            .frame(minWidth: 140)
                    }
                    .buttonStyle(.glassProminent)
                    .glassEffectID("primary", in: namespace)
                    Button("Stop") { core.stopMirroring() }
                        .buttonStyle(.glass)
                        .glassEffectID("secondary", in: namespace)
                case .waiting, .stopped:
                    Button {
                        core.startMirroring()
                    } label: {
                        Label("Start Mirroring", systemImage: "play.fill")
                            .frame(minWidth: 180)
                    }
                    .buttonStyle(.glassProminent)
                    .keyboardShortcut(.defaultAction)
                    .glassEffectID("primary", in: namespace)
                }
            }
            .controlSize(.extraLarge)
        }
        .animation(.spring(duration: 0.4), value: core.state.phase)
    }
}
