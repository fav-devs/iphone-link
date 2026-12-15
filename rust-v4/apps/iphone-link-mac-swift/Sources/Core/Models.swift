import Foundation

/// A JSON object from the engine, read leniently: a missing or mistyped
/// field gives the default instead of failing the whole event.
struct JSONObject {
    let raw: [String: Any]

    init(_ raw: [String: Any]) { self.raw = raw }

    init?(data: Data) {
        guard let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
        raw = obj
    }

    func string(_ key: String, _ fallback: String = "") -> String { raw[key] as? String ?? fallback }
    func bool(_ key: String, _ fallback: Bool = false) -> Bool { raw[key] as? Bool ?? fallback }
    func int(_ key: String, _ fallback: Int = 0) -> Int { (raw[key] as? NSNumber)?.intValue ?? fallback }
    func double(_ key: String, _ fallback: Double = 0) -> Double { (raw[key] as? NSNumber)?.doubleValue ?? fallback }
    func object(_ key: String) -> JSONObject { JSONObject(raw[key] as? [String: Any] ?? [:]) }
    func objects(_ key: String) -> [JSONObject] { (raw[key] as? [[String: Any]] ?? []).map(JSONObject.init) }
    func strings(_ key: String) -> [String] { raw[key] as? [String] ?? [] }
}

/// The supervisor's phase.
enum Phase: String {
    case stopped, waiting, connecting, streaming, error
}

/// One iPhone, as a device card.
struct Device: Identifiable, Equatable {
    var id: String { udid }
    var udid = ""
    /// "iPhone 16 Pro · Favour's iPhone".
    var title = ""
    /// "Wi-Fi · 192.168.1.20", "USB", "Offline (...)".
    var line = ""
    /// "USB", "Wi-Fi", "USB + Wi-Fi" or "Offline".
    var badge = ""
    var online = false
    var selected = false
    var model = ""
    var ios = ""
    var usb = false
    var wifiPaired = false
    var wifiOnline = false
    var ip = ""

    init(_ j: JSONObject) {
        udid = j.string("udid")
        title = j.string("title")
        line = j.string("line")
        badge = j.string("badge")
        online = j.bool("online")
        selected = j.bool("selected")
        model = j.string("model")
        ios = j.string("ios")
        usb = j.bool("usb")
        wifiPaired = j.bool("wifi_paired")
        wifiOnline = j.bool("wifi_online")
        ip = j.string("ip")
    }

    var symbol: String {
        switch badge {
        case "USB": "cable.connector"
        case "Wi-Fi": "wifi"
        case "USB + Wi-Fi": "point.3.connected.trianglepath.dotted"
        default: "iphone.slash"
        }
    }
}

/// What the supervisor reports (the `state` event).
struct EngineState: Equatable {
    var phase: Phase = .waiting
    var title = ""
    var detail = ""
    var stage = ""
    var progress = 0
    var transport = "usb"
    var activeUdid = ""
    var wifiAddress = ""
    var wifiNote = ""
    var selectedUdid = ""
    var modelName = "iPhone"
    var heroTitle = "Connect your iPhone"
    var pillTitle = "Looking for iPhones..."
    var pillDetail = ""
    var statusPill = ""
    var ready = false
    var wifiText = ""
    var devices: [Device] = []
    /// False until the first `state` event arrives.
    var received = false

    init() {}

    init(_ j: JSONObject) {
        phase = Phase(rawValue: j.string("phase")) ?? .waiting
        title = j.string("title")
        detail = j.string("detail")
        stage = j.string("stage")
        progress = j.int("progress")
        transport = j.string("transport", "usb")
        activeUdid = j.string("active_udid")
        wifiAddress = j.string("wifi_address")
        wifiNote = j.string("wifi_note")
        selectedUdid = j.string("selected_udid")
        modelName = j.string("model_name", "iPhone")
        heroTitle = j.string("hero_title")
        pillTitle = j.string("pill_title")
        pillDetail = j.string("pill_detail")
        statusPill = j.string("status_pill")
        ready = j.bool("ready")
        wifiText = j.string("wifi_text")
        devices = j.objects("devices").map(Device.init)
        received = true
    }

    var isRunning: Bool { phase == .connecting || phase == .streaming }
    var selectedDevice: Device? { devices.first(where: \.selected) }
}

/// The engine's saved preferences (the `settings` event).
struct EngineSettings: Equatable {
    var transport = "usb"
    var wifiAddress = ""
    var selectedUdid = ""
    var audioEnabled = true
    var audioMuted = false
    var volume = 100
    var audioBuffer = "normal"
    var lipSync = true
    var autoRotate = true
    var scrollSpeed = 100
    var agentServer = true
    var agentRemote = false
    var tiltMode = "off"
    var autoDim = false
    var shortcutBridge = false
    var liveOutput = false
    var version = ""
    var mcpSetup = ""

    init() {}

    init(_ j: JSONObject) {
        transport = j.string("transport", "usb")
        wifiAddress = j.string("wifi_address")
        selectedUdid = j.string("selected_udid")
        audioEnabled = j.bool("audio_enabled", true)
        audioMuted = j.bool("audio_muted")
        volume = j.int("volume", 100)
        audioBuffer = j.string("audio_buffer", "normal")
        lipSync = j.bool("lip_sync", true)
        autoRotate = j.bool("auto_rotate", true)
        scrollSpeed = j.int("scroll_speed", 100)
        agentServer = j.bool("agent_server", true)
        agentRemote = j.bool("agent_remote")
        tiltMode = j.string("tilt_mode", "off")
        autoDim = j.bool("auto_dim")
        shortcutBridge = j.bool("shortcut_bridge")
        liveOutput = j.bool("live_output")
        version = j.string("version")
        mcpSetup = j.string("mcp_setup")
    }
}

/// Sound, recording and motion (the `status` event, every second).
struct EngineStatus: Equatable {
    /// "device", "muted", "active", "connecting" or "ready".
    var audioState = "ready"
    var audioActive = false
    var sampleRate = 0
    var packets = 0
    var recording = false
    var recordingLabel = ""
    var recordingError = ""
    var motion = ""
    var logsOn = false
    /// The iPhone's own screen is darkened.
    var stealth = false

    init() {}

    init(_ j: JSONObject) {
        let a = j.object("audio")
        audioState = a.string("state", "ready")
        audioActive = a.bool("active")
        sampleRate = a.int("sample_rate")
        packets = a.int("packets")
        let r = j.object("recording")
        recording = r.bool("active")
        recordingLabel = r.string("label")
        recordingError = r.string("error")
        motion = j.string("motion")
        logsOn = j.bool("logs_on")
        stealth = j.bool("stealth")
    }

    var audioText: String {
        switch audioState {
        case "device": "Sound plays on the iPhone"
        case "muted": "Muted on this Mac"
        case "active": "iPhone sound is playing on this Mac"
        case "connecting": "Waiting for the iPhone's sound"
        default: "Ready (turns on when mirroring)"
        }
    }
}

/// A message to show for a few seconds.
struct Notice: Identifiable, Equatable {
    let id = UUID()
    var text: String
    var error = false
    var busy = false
}
