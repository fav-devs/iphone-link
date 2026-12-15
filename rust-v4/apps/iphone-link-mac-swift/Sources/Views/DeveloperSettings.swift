import SwiftUI

/// The agent (MCP) server, Tailscale access, WebDriverAgent and the device
/// tools: rotation, location, apps and the iPhone's live log.
struct DeveloperSettings: View {
    @Environment(Core.self) private var core
    @State private var latitude = ""
    @State private var longitude = ""
    @State private var app = ""
    @State private var logFilter = ""
    @State private var logLines: [String] = []
    @State private var logSeq: UInt64 = 0
    @State private var logsOn = false

    var body: some View {
        Form {
            Section {
                Toggle("MCP server on 127.0.0.1:8765", isOn: Binding(
                    get: { core.settings.agentServer },
                    set: { core.settings.agentServer = $0; core.set("agent_server", $0) }
                ))
                Toggle("Allow agents on my tailnet (with a token)", isOn: Binding(
                    get: { core.settings.agentRemote },
                    set: { core.settings.agentRemote = $0; core.set("agent_remote", $0) }
                ))
                LabeledContent("Setup") {
                    Text(core.settings.mcpSetup)
                        .font(.caption.monospaced())
                        .textSelection(.enabled)
                        .multilineTextAlignment(.trailing)
                        .lineLimit(3)
                }
                HStack {
                    Button("Copy Setup Command", systemImage: "doc.on.doc") { core.copyMCPSetup() }
                    if core.settings.agentRemote {
                        Button("New Token", systemImage: "arrow.triangle.2.circlepath") { core.command("new_token") }
                    }
                    Spacer()
                }
                if !core.agentInfo.isEmpty {
                    Text(core.agentInfo)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
                Button("Start WebDriverAgent", systemImage: "accessibility") { core.command("start_wda") }
                    .help("Gives agents the accessibility tree. Needs WebDriverAgent installed on the iPhone; works over USB, or Wi-Fi while mirroring.")
            } header: {
                Text("AI agents")
            }

            Section {
                HStack {
                    Toggle("Live output for web pages", isOn: Binding(
                        get: { core.settings.liveOutput },
                        set: { core.settings.liveOutput = $0; core.set("live_output", $0) }
                    ))
                    Spacer()
                    Button("Copy Link", systemImage: "link") { core.copyLiveOutputLink() }
                }
            } header: {
                Text("Live output")
            }

            Section("Device") {
                HStack {
                    Text("Rotate the iPhone")
                    Spacer()
                    Button("Left", systemImage: "rotate.left") { core.command("device_rotate", ["direction": "left"]) }
                    Button("Right", systemImage: "rotate.right") { core.command("device_rotate", ["direction": "right"]) }
                }
                LabeledContent("Simulated location") {
                    HStack {
                        TextField("", text: $latitude, prompt: Text("51.5072"))
                            .frame(width: 90)
                        TextField("", text: $longitude, prompt: Text("-0.1276"))
                            .frame(width: 90)
                        Button("Set") { setLocation() }
                        Button("Clear") { core.command("clear_location") }
                    }
                }
                LabeledContent("Open an app") {
                    HStack {
                        TextField("", text: $app, prompt: Text("Safari or com.apple.mobilesafari"))
                            .onSubmit { openApp() }
                        Button("Open") { openApp() }
                    }
                }
                HStack {
                    Button("Show Screenshots", systemImage: "photo.on.rectangle") { core.openMediaFolder("Pictures") }
                    Button("Show Recordings", systemImage: "film") { core.openMediaFolder("Videos") }
                }
            }

            Section {
                HStack {
                    Toggle("Live log", isOn: $logsOn)
                        .toggleStyle(.switch)
                    TextField("", text: $logFilter, prompt: Text("Filter"))
                        .frame(maxWidth: 180)
                    Spacer()
                    Button("Copy", systemImage: "doc.on.doc") {
                        core.copyToClipboard(logLines.joined(separator: "\n"), confirmation: "Copied the log lines.")
                    }
                    .labelStyle(.iconOnly)
                    .disabled(logLines.isEmpty)
                    Button("Clear", systemImage: "trash") {
                        core.command("logs_clear")
                        logLines = []
                        logSeq = 0
                    }
                    .labelStyle(.iconOnly)
                }
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 1) {
                            ForEach(Array(logLines.enumerated()), id: \.offset) { i, line in
                                Text(line)
                                    .font(.caption2.monospaced())
                                    .textSelection(.enabled)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .id(i)
                            }
                        }
                        .padding(6)
                    }
                    .frame(height: 180)
                    .background(.background.secondary, in: .rect(cornerRadius: 8))
                    .onChange(of: logLines.count) { _, n in
                        if n > 0 { proxy.scrollTo(n - 1, anchor: .bottom) }
                    }
                }
            } header: {
                Text("iPhone log")
            }

            if let n = core.notice {
                Section {
                    HStack(spacing: 8) {
                        if n.busy { ProgressView().controlSize(.small) }
                        Text(n.text)
                            .foregroundStyle(n.error ? Color.orange : Color.secondary)
                            .textSelection(.enabled)
                    }
                }
            }
        }
        .formStyle(.grouped)
        .onAppear { core.command("agent_info") }
        .onChange(of: logsOn) { _, on in
            core.command("logs", ["on": on])
            if on {
                logLines = []
                logSeq = 0
            }
        }
        .onChange(of: logFilter) { _, _ in
            logLines = []
            logSeq = 0
        }
        .task(id: logsOn) {
            // Polls the engine's log buffer while the log is on and the tab shows.
            while logsOn, !Task.isCancelled {
                pollLogs()
                try? await Task.sleep(for: .milliseconds(500))
            }
        }
        .onDisappear {
            if logsOn {
                logsOn = false
            }
        }
    }

    private func pollLogs() {
        let reply = core.send(["cmd": "logs_poll", "since": logSeq, "filter": logFilter, "max": 400])
        let lines = reply.strings("lines")
        logSeq = UInt64(max(0, reply.int("latest")))
        guard !lines.isEmpty else { return }
        logLines.append(contentsOf: lines)
        if logLines.count > 400 {
            logLines.removeFirst(logLines.count - 400)
        }
    }

    private func setLocation() {
        guard let lat = Double(latitude.trimmingCharacters(in: .whitespaces)),
              let lon = Double(longitude.trimmingCharacters(in: .whitespaces))
        else {
            core.show(Notice(text: "Type a latitude and longitude in degrees, e.g. 51.5072 and -0.1276.", error: true))
            return
        }
        core.command("set_location", ["lat": lat, "lon": lon])
    }

    private func openApp() {
        let q = app.trimmingCharacters(in: .whitespaces)
        guard !q.isEmpty else { return }
        core.command("open_app", ["query": q])
    }
}
