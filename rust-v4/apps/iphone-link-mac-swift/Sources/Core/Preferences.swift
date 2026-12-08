import Foundation
import Security

/// The app's own preferences (the engine keeps the rest). Views read them
/// with `@AppStorage(Pref.x)`.
enum Pref {
    /// "standard", "immersive" (no toolbar) or "phone" (a phone on the desktop).
    static let windowStyle = "windowStyle"
    /// "fit" shows the whole picture; "fill" zooms until the window is full.
    static let fitMode = "fitMode"
    /// Percent of the picture hidden at each edge, 0 to 20.
    static let cropTop = "cropTop"
    static let cropBottom = "cropBottom"
    static let cropLeft = "cropLeft"
    static let cropRight = "cropRight"
    /// Control-C, Control-V, ... act as Command on the iPhone (for Windows habits).
    static let controlAsCommand = "controlAsCommand"
    /// Command-V puts the Mac clipboard on the iPhone's clipboard and pastes.
    static let pasteMacClipboard = "pasteMacClipboard"
    /// The iPhone Link item in the menu bar.
    static let menuBarExtra = "menuBarExtra"
    /// Share the Mac's Simulator with the Link Motion app on the iPhone.
    static let simLink = "simLink"
    /// Hide the Simulator's device frame while streaming it (default on).
    static let simHideFrame = "simHideFrame"
    /// How far the picture tilts, in degrees.
    static let tiltAngle = "tiltAngle"

    static func register() {
        UserDefaults.standard.register(defaults: [
            windowStyle: "standard",
            fitMode: "fit",
            menuBarExtra: true,
            pasteMacClipboard: true,
            tiltAngle: 14.0,
        ])
    }
}

/// The picture's edges as fractions of the shown picture.
struct EdgeCrop: Equatable {
    var top: CGFloat = 0
    var bottom: CGFloat = 0
    var left: CGFloat = 0
    var right: CGFloat = 0

    init() {}

    init(top: Int, bottom: Int, left: Int, right: Int) {
        func f(_ p: Int) -> CGFloat { CGFloat(min(max(p, 0), 20)) / 100 }
        self.top = f(top)
        self.bottom = f(bottom)
        self.left = f(left)
        self.right = f(right)
    }

    static var saved: EdgeCrop {
        let d = UserDefaults.standard
        return EdgeCrop(
            top: d.integer(forKey: Pref.cropTop), bottom: d.integer(forKey: Pref.cropBottom),
            left: d.integer(forKey: Pref.cropLeft), right: d.integer(forKey: Pref.cropRight)
        )
    }

    var isEmpty: Bool { top == 0 && bottom == 0 && left == 0 && right == 0 }

    /// The visible part of a picture of `size`, origin top-left.
    func visible(in size: CGSize) -> CGRect {
        CGRect(
            x: size.width * left, y: size.height * top,
            width: size.width * max(1 - left - right, 0.05),
            height: size.height * max(1 - top - bottom, 0.05)
        )
    }
}

/// The iPhone's passcode for Wake & Unlock, in the login keychain.
enum PasscodeStore {
    private static let service = "io.github.fav-devs.iphone-link"
    private static let account = "unlock-pin"

    private static var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: service,
         kSecAttrAccount as String: account]
    }

    /// Whether a passcode is saved, without reading it (no keychain prompt).
    static func exists() -> Bool {
        var q = query
        q[kSecReturnAttributes as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        return SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess
    }

    static func load() -> String {
        var q = query
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess,
              let data = out as? Data
        else { return "" }
        return String(data: data, encoding: .utf8) ?? ""
    }

    /// Saves 4 to 8 digits; an empty string deletes it. Returns whether it worked.
    @discardableResult
    static func save(_ pin: String) -> Bool {
        // Check first, so a bad entry keeps the saved passcode.
        guard pin.isEmpty || ((4...8).contains(pin.count) && pin.allSatisfy(\.isASCIIDigit)) else { return false }
        SecItemDelete(query as CFDictionary)
        guard !pin.isEmpty else { return true }
        var q = query
        q[kSecValueData as String] = Data(pin.utf8)
        q[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlocked
        return SecItemAdd(q as CFDictionary, nil) == errSecSuccess
    }
}

extension Character {
    var isASCIIDigit: Bool { isASCII && isNumber }
}
