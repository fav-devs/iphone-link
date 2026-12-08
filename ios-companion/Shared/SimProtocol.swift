import Foundation
import Network

/// Simulator link: iPhone Link on the Mac streams the Simulator window to the
/// phone as JPEG frames, and the phone sends touches and buttons back.
///
/// Every message is one byte of type, a 4-byte big-endian length, then the payload.
enum SimProtocol {
    static let port: UInt16 = 47_801
    static let bonjourType = "_iplsim._tcp"
    static let headerSize = 5
    /// Messages larger than this are treated as a broken stream.
    static let maxPayload = 16 * 1024 * 1024

    enum Kind: UInt8 {
        // Mac -> phone
        /// JSON `{"w": pixels, "h": pixels, "name": "iPhone 17 Pro"}`.
        case hello = 0x01
        /// One JPEG of the Simulator screen. Frames are independent: the phone
        /// shows the newest it has and skips the rest.
        case jpeg = 0x03
        /// JSON `{"text": "..."}`: a status line to show on the phone.
        case status = 0x04

        // Phone -> Mac
        /// JSON `{"phase": "down" | "move" | "up", "x": 0...1, "y": 0...1}` in the video.
        case touch = 0x10
        /// JSON `{"button": "home" | "lock" | "rotateLeft" | "rotateRight" | "screenshot" | "shake" | "appSwitcher"}`.
        case button = 0x11
        /// JSON `{"text": "..."}`, typed into the Simulator. `"\n"` presses Return, `"\u{8}"` Delete.
        case text = 0x12
        /// No payload: send the current picture again (on connect, or if it looks stale).
        case keyframeRequest = 0x13
    }

    static func encode(_ kind: Kind, _ payload: Data = Data()) -> Data {
        var d = Data(capacity: headerSize + payload.count)
        d.append(kind.rawValue)
        var len = UInt32(payload.count).bigEndian
        withUnsafeBytes(of: &len) { d.append(contentsOf: $0) }
        d.append(payload)
        return d
    }

    static func encodeJSON(_ kind: Kind, _ object: [String: Any]) -> Data {
        let payload = (try? JSONSerialization.data(withJSONObject: object)) ?? Data()
        return encode(kind, payload)
    }

    static func json(_ payload: Data) -> [String: Any] {
        (try? JSONSerialization.jsonObject(with: payload)) as? [String: Any] ?? [:]
    }
}

/// Reads framed messages from a connection, one at a time, on the connection's queue.
final class SimMessageReader {
    private let connection: NWConnection
    private let onMessage: (SimProtocol.Kind, Data) -> Void
    private let onEnd: (String?) -> Void

    init(connection: NWConnection,
         onMessage: @escaping (SimProtocol.Kind, Data) -> Void,
         onEnd: @escaping (String?) -> Void) {
        self.connection = connection
        self.onMessage = onMessage
        self.onEnd = onEnd
    }

    func start() { readHeader() }

    private func readHeader() {
        connection.receive(minimumIncompleteLength: SimProtocol.headerSize,
                           maximumLength: SimProtocol.headerSize) { [weak self] data, _, done, error in
            guard let self else { return }
            if let error { self.onEnd(error.localizedDescription); return }
            guard let data, data.count == SimProtocol.headerSize else {
                self.onEnd(done ? nil : "short header")
                return
            }
            let b = [UInt8](data)
            let len = Int(b[1]) << 24 | Int(b[2]) << 16 | Int(b[3]) << 8 | Int(b[4])
            guard len <= SimProtocol.maxPayload else { self.onEnd("message too large"); return }
            let kind = SimProtocol.Kind(rawValue: b[0])
            if len == 0 {
                if let kind { self.onMessage(kind, Data()) }
                self.readHeader()
            } else {
                self.readPayload(kind, len)
            }
        }
    }

    private func readPayload(_ kind: SimProtocol.Kind?, _ len: Int) {
        connection.receive(minimumIncompleteLength: len, maximumLength: len) { [weak self] data, _, done, error in
            guard let self else { return }
            if let error { self.onEnd(error.localizedDescription); return }
            guard let data, data.count == len else {
                self.onEnd(done ? nil : "short message")
                return
            }
            // Unknown kinds are skipped, so either side can add messages later.
            if let kind { self.onMessage(kind, data) }
            self.readHeader()
        }
    }
}
