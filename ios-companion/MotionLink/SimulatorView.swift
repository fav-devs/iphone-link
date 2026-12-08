import SwiftUI

/// The Simulator tab: pick a Mac running iPhone Link, then use its Simulator
/// with touch.
struct SimulatorView: View {
    @EnvironmentObject private var client: SimClient
    @State private var address = ""
    @State private var typing = false
    @State private var typed = ""
    @FocusState private var keyboardFocused: Bool
    @State private var hud = false
    @State private var hudTask: Task<Void, Never>?

    var body: some View {
        Group {
            if client.connected {
                stream
            } else {
                picker
            }
        }
        .onAppear { client.startBrowsing() }
    }

    // MARK: Picker

    private var picker: some View {
        NavigationStack {
            List {
                Section {
                    Text(client.state)
                        .foregroundStyle(.secondary)
                    ForEach(client.hosts) { host in
                        Button {
                            client.connect(host)
                        } label: {
                            Label(host.name, systemImage: "desktopcomputer")
                        }
                    }
                } footer: {
                    Text("On your Mac, open iPhone Link, then its Simulator tab, and turn on Share the Simulator. Open a Simulator. Both need the same Wi-Fi.")
                }
                Section("Or type the Mac's address") {
                    HStack {
                        TextField("192.168.1.20 or a Tailscale name", text: $address)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .keyboardType(.URL)
                            .onSubmit { client.connect(address: address) }
                        Button("Connect") { client.connect(address: address) }
                            .disabled(address.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                }
            }
            .navigationTitle("Simulator")
        }
    }

    // MARK: Stream

    private var stream: some View {
        let full = client.fullscreen
        return VStack(spacing: 0) {
            if !full {
                HStack(spacing: 12) {
                    Button {
                        client.disconnect()
                    } label: {
                        Image(systemName: "xmark.circle.fill").font(.title2)
                    }
                    Text(client.state).font(.footnote).lineLimit(1)
                    Spacer()
                    Text("\(client.fps) fps").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    Button {
                        client.fullscreen = true
                    } label: {
                        Image(systemName: "arrow.up.left.and.arrow.down.right").font(.title3)
                    }
                }
                .padding(.horizontal)
                .padding(.vertical, 6)
            }

            GeometryReader { geo in
                let fit = fitted(client.videoSize, in: geo.size)
                ZStack(alignment: .topLeading) {
                    SimVideoView(view: client.imageView)
                    Color.clear
                        .contentShape(Rectangle())
                        .gesture(touchGesture(fit))
                    if full { fullscreenControls }
                }
            }
            .background(Color.black)
            .ignoresSafeArea(edges: full ? .all : [])

            if typing && !full {
                TextField("Type into the Simulator", text: $typed)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .focused($keyboardFocused)
                    .onSubmit {
                        client.type("\n")
                        typed = ""
                        keyboardFocused = true
                    }
                    .onChange(of: typed) { old, new in
                        sendDiff(from: old, to: new)
                    }
                    .padding(.horizontal)
                    .padding(.vertical, 6)
            }

            if !full { toolbar }
        }
        .background(Color.black.ignoresSafeArea())
        .preferredColorScheme(.dark)
        .statusBarHidden(full)
        .persistentSystemOverlays(full ? .hidden : .automatic)
        .animation(.easeInOut(duration: 0.2), value: full)
    }

    /// Full screen: nothing but the Simulator's screen. A small handle in the
    /// corner opens the buttons, and closes again after a few seconds.
    private var fullscreenControls: some View {
        VStack(alignment: .trailing, spacing: 8) {
            Button {
                withAnimation { hud.toggle() }
                scheduleHudHide()
            } label: {
                Image(systemName: hud ? "xmark" : "ellipsis")
                    .font(.system(size: 13, weight: .bold))
                    .frame(width: 30, height: 30)
                    .background(.ultraThinMaterial, in: Circle())
                    .opacity(hud ? 1 : 0.35)
            }
            .buttonStyle(.plain)
            .foregroundStyle(.white)
            if hud {
                VStack(spacing: 14) {
                    hudButton("house") { client.button("home") }
                    hudButton("square.stack") { client.button("appSwitcher") }
                    hudButton("lock") { client.button("lock") }
                    hudButton("rotate.left") { client.button("rotateLeft") }
                    hudButton("camera") { client.button("screenshot") }
                    hudButton("keyboard") {
                        typing.toggle()
                        keyboardFocused = typing
                    }
                    hudButton("arrow.down.right.and.arrow.up.left") {
                        hud = false
                        client.fullscreen = false
                    }
                }
                .padding(10)
                .background(.ultraThinMaterial, in: Capsule())
                .transition(.opacity.combined(with: .scale(scale: 0.9, anchor: .top)))
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
        .padding(.top, 54)
        .padding(.trailing, 10)
    }

    private func hudButton(_ icon: String, _ action: @escaping () -> Void) -> some View {
        Button {
            action()
            scheduleHudHide()
        } label: {
            Image(systemName: icon).font(.system(size: 16)).frame(width: 28, height: 28)
        }
        .buttonStyle(.plain)
        .foregroundStyle(.white)
    }

    private func scheduleHudHide() {
        hudTask?.cancel()
        hudTask = Task {
            try? await Task.sleep(for: .seconds(5))
            if !Task.isCancelled { withAnimation { hud = false } }
        }
    }

    private var toolbar: some View {
        HStack(spacing: 0) {
            tool("house", "Home") { client.button("home") }
            tool("square.stack", "Apps") { client.button("appSwitcher") }
            tool("lock", "Lock") { client.button("lock") }
            tool("rotate.left", "Rotate") { client.button("rotateLeft") }
            tool("camera", "Shot") { client.button("screenshot") }
            tool("iphone.radiowaves.left.and.right", "Shake") { client.button("shake") }
            tool("keyboard", "Keys") {
                typing.toggle()
                keyboardFocused = typing
            }
        }
        .padding(.vertical, 6)
    }

    private func tool(_ icon: String, _ label: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 2) {
                Image(systemName: icon).font(.body)
                Text(label).font(.caption2)
            }
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(.plain)
        .foregroundStyle(.white)
    }

    /// Sends what changed in the text field: new characters, or deletes.
    private func sendDiff(from old: String, to new: String) {
        if new.hasPrefix(old) {
            client.type(String(new.dropFirst(old.count)))
        } else if old.hasPrefix(new) {
            client.type(String(repeating: "\u{8}", count: old.count - new.count))
        } else {
            // Autocorrect replaced text: delete the old and type the new.
            client.type(String(repeating: "\u{8}", count: old.count) + new)
        }
    }

    // MARK: Touch

    /// Where an aspect-fit video of `size` sits in `box`.
    private func fitted(_ size: CGSize, in box: CGSize) -> CGRect {
        guard size.width > 0, size.height > 0, box.width > 0, box.height > 0 else { return .zero }
        let k = min(box.width / size.width, box.height / size.height)
        let w = size.width * k
        let h = size.height * k
        return CGRect(x: (box.width - w) / 2, y: (box.height - h) / 2, width: w, height: h)
    }

    @State private var touching = false

    private func touchGesture(_ fit: CGRect) -> some Gesture {
        DragGesture(minimumDistance: 0, coordinateSpace: .local)
            .onChanged { g in
                guard fit.width > 0 else { return }
                let p = normalized(g.location, fit)
                if !touching {
                    // Touches that start outside the video are ignored.
                    guard fit.contains(g.location) else { return }
                    touching = true
                    client.touch("down", p)
                } else {
                    client.touch("move", p)
                }
            }
            .onEnded { g in
                guard touching else { return }
                touching = false
                client.touch("up", normalized(g.location, fit))
            }
    }

    private func normalized(_ p: CGPoint, _ fit: CGRect) -> CGPoint {
        CGPoint(x: min(max((p.x - fit.minX) / fit.width, 0), 1),
                y: min(max((p.y - fit.minY) / fit.height, 0), 1))
    }
}
