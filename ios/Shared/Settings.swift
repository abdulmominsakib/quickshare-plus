import Foundation

struct TrustedDevice: Codable, Identifiable, Equatable {
    /// How the engine recognizes the device: made from its name and type.
    let fingerprint: String
    var name: String
    var id: String { fingerprint }
}

/// Everything the user can change. Stored where the share menu extension can read it too.
struct Settings: Codable, Equatable {
    enum Visibility: String, Codable { case everyone, trustedOnly = "trusted_only", paused }
    enum Appearance: String, Codable { case system, light, dark }
    enum AutoCopy: String, Codable { case trusted, always, off }

    var deviceName = ""
    var visibility = Visibility.everyone
    var trustedDevices: [TrustedDevice] = []
    var autoAcceptTrusted = true
    var autoAcceptQr = true
    var saveToPhotos = true
    var sortByType = false
    var trustedDeviceFolders = false
    var autoCopy = AutoCopy.trusted
    var skipSensitiveText = true
    var notifications = true
    var sounds = true
    var haptics = true
    var appearance = Appearance.system
    var didOnboard = false

    private static let key = "settings"
    private static let store = (Bundle.main.object(forInfoDictionaryKey: "AppGroup") as? String)
        .flatMap(UserDefaults.init(suiteName:)) ?? .standard

    /// What the open app announces, so the share menu doesn't offer to send to this same iPhone.
    static var ownInstance: String? {
        get { store.string(forKey: "ownInstance") }
        set { store.set(newValue, forKey: "ownInstance") }
    }

    static func load() -> Settings { store.data(forKey: key).map(decode) ?? Settings() }
    func save() { Self.store.set(try? JSONEncoder().encode(self), forKey: Self.key) }

    /// Settings added in a later version are missing from older data, and get their default.
    static func decode(_ data: Data) -> Settings {
        func fields(_ data: Data?) -> [String: Any] {
            data.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
        }
        let merged = fields(try? JSONEncoder().encode(Settings())).merging(fields(data)) { $1 }
        return (try? JSONSerialization.data(withJSONObject: merged))
            .flatMap { try? JSONDecoder().decode(Settings.self, from: $0) } ?? Settings()
    }

    /// The same rule as the desktop app.
    func shouldCopyText(isTrusted: Bool, isSensitive: Bool) -> Bool {
        if skipSensitiveText, isSensitive { return false }
        return switch autoCopy {
        case .off: false
        case .trusted: isTrusted
        case .always: true
        }
    }
}
