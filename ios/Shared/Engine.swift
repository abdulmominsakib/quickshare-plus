import Foundation

/// Events from the Rust engine (`QspEvent` in qsp-core).
struct EngineEvent: Decodable {
    let type: String
    var device: Device?
    var id: String?
    var request: IncomingRequest?
    var transferId: String?
    var direction: Direction?
    var pinCode: String?
    var progress: Progress?
    var completed: Completed?
    var error: String?

    enum CodingKeys: String, CodingKey {
        case type, device, id, request, direction, progress, completed, error
        case transferId = "transfer_id"
        case pinCode = "pin_code"
    }

    enum Direction: String, Decodable { case inbound, outbound }

    struct Progress: Decodable {
        let transferId: String
        let direction: Direction
        let bytesTransferred: UInt64
        let totalBytes: UInt64
        let currentFile: String?
        let totalFiles: Int
    }

    struct Completed: Decodable {
        let transferId: String
        let direction: Direction
        let deviceName: String
        let savedPaths: [String]
        let textContent: String?
        let textIsSensitive: Bool
        let qrVerified: Bool
        let peerFingerprint: String
    }
}

struct Device: Decodable, Identifiable, Equatable {
    let id: String
    let name: String
    let deviceType: String
    let qrPaired: Bool
    let fingerprint: String?

    var symbol: String {
        switch deviceType {
        case "phone": "smartphone"
        case "tablet": "ipad.landscape"
        case "laptop": "laptopcomputer"
        default: "desktopcomputer"
        }
    }
}

struct IncomingRequest: Decodable, Identifiable {
    struct File: Decodable { let name: String; let size: UInt64 }
    struct Text: Decodable { let title: String }

    let transferId: String
    let device: Device
    let pinCode: String
    let files: [File]
    let text: Text?
    let totalBytes: UInt64
    let peerFingerprint: String
    let trusted: Bool

    var id: String { transferId }

    /// Only "dev:" fingerprints stay the same between transfers.
    var trustFingerprint: String? {
        [peerFingerprint, device.fingerprint ?? ""].first { $0.hasPrefix("dev:") }
    }
}

struct Advertisement: Decodable, Equatable {
    let instanceName: String
    let txtN: String
    let port: Int32
}

/// Swift face of the Rust engine. One instance is one listening session.
final class Engine: @unchecked Sendable {
    struct Failure: LocalizedError { let errorDescription: String? }

    private final class Sink {
        let handler: (EngineEvent) -> Void
        init(_ handler: @escaping (EngineEvent) -> Void) { self.handler = handler }
    }

    /// Every call goes through here, so none can reach the engine after `stop`.
    private let queue = DispatchQueue(label: "quickshare.engine", qos: .userInitiated)
    private var handle: OpaquePointer?
    private let sink: Unmanaged<Sink>

    /// `onEvent` is called on a background thread.
    init(settings: Settings, folder: URL, isTablet: Bool, onEvent: @escaping (EngineEvent) -> Void) throws {
        sink = .passRetained(Sink(onEvent))
        var error: UnsafeMutablePointer<CChar>?
        handle = qsp_start(settings.deviceName, folder.path, isTablet, { json, context in
            guard let context else { return }
            let data = Data(bytes: json, count: strlen(json))
            do {
                let event = try JSONDecoder().decode(EngineEvent.self, from: data)
                Unmanaged<Sink>.fromOpaque(context).takeUnretainedValue().handler(event)
            } catch {
                assertionFailure("Unreadable engine event: \(error)")
            }
        }, sink.toOpaque(), &error)
        if handle == nil {
            sink.release()
            throw Failure(errorDescription: Self.take(error) ?? "Couldn’t start.")
        }
        try configure(settings)
    }

    deinit { stop() }

    func stop() {
        queue.sync {
            guard let running = handle else { return }
            handle = nil
            qsp_stop(running)
            sink.release()
        }
    }

    func configure(_ settings: Settings) throws {
        struct Options: Encodable {
            let deviceName: String, visibility: Settings.Visibility, trustedFingerprints: [String]
            let autoAcceptTrusted: Bool, autoAcceptQr: Bool, sortByType: Bool, trustedDeviceFolders: Bool
        }
        let options = try JSONEncoder().encode(Options(
            deviceName: settings.deviceName, visibility: settings.visibility,
            trustedFingerprints: settings.trustedDevices.map(\.fingerprint),
            autoAcceptTrusted: settings.autoAcceptTrusted, autoAcceptQr: settings.autoAcceptQr,
            sortByType: settings.sortByType, trustedDeviceFolders: settings.trustedDeviceFolders))
        if let problem = call({ Self.take(qsp_configure($0, String(decoding: options, as: UTF8.self))) }) ?? nil {
            throw Failure(errorDescription: problem)
        }
    }

    var advertisement: Advertisement? {
        call { Self.take(qsp_advertisement($0)) }?
            .flatMap { try? JSONDecoder().decode(Advertisement.self, from: Data($0.utf8)) }
    }

    func deviceFound(instance: String, txt: String?, addresses: [String]) {
        call { qsp_device_found($0, instance, txt, Self.json(addresses)) }
    }

    func deviceLost(instance: String) {
        call { qsp_device_lost($0, instance) }
    }

    func send(_ payload: Payload, to deviceID: String, transferID: String) async throws {
        try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, Error>) in
            queue.async { [self] in
                guard let handle else {
                    return done.resume(throwing: Failure(errorDescription: "The app was in the background."))
                }
                let problem = switch payload {
                case .files(let files): Self.take(qsp_send_files(handle, transferID, deviceID, Self.json(files.map(\.path))))
                case .text(let text, let isLink): Self.take(qsp_send_text(handle, transferID, deviceID, text, isLink))
                }
                if let problem { done.resume(throwing: Failure(errorDescription: problem)) } else { done.resume() }
            }
        }
    }

    func cancelSend(_ id: String) { call { qsp_cancel_send($0, id) } }
    func respond(to id: String, accept: Bool) { call { qsp_respond($0, id, accept) } }

    func createSendCode() -> String? { call { Self.take(qsp_create_send_qr($0)) } ?? nil }
    func clearSendCode() { call { qsp_clear_send_qr($0) } }

    func useScannedCode(_ url: String) throws {
        if let problem = call({ Self.take(qsp_use_scanned_qr($0, url)) }) ?? nil {
            throw Failure(errorDescription: problem)
        }
    }
    func clearScannedCode() { call { qsp_clear_scanned_qr($0) } }

    @discardableResult
    private func call<T>(_ body: (OpaquePointer) -> T) -> T? {
        queue.sync { handle.map(body) }
    }

    private static func take(_ string: UnsafeMutablePointer<CChar>?) -> String? {
        guard let string else { return nil }
        defer { qsp_string_free(string) }
        return String(cString: string)
    }

    private static func json(_ strings: [String]) -> String {
        (try? JSONEncoder().encode(strings)).map { String(decoding: $0, as: UTF8.self) } ?? "[]"
    }
}
