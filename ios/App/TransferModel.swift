import Observation
import UIKit

struct Transfer: Identifiable {
    enum State: Equatable {
        case connecting, waiting, moving(Double), done, failed(String)
        var isActive: Bool {
            switch self {
            case .done, .failed: false
            default: true
            }
        }
    }

    let id: String
    let isSending: Bool
    var title: String
    var device: String
    var pin: String?
    var text: String?
    var state = State.connecting
}

@MainActor @Observable
final class TransferModel {
    private(set) var devices: [Device] = []
    private(set) var requests: [IncomingRequest] = []
    private(set) var transfers: [Transfer] = []
    private(set) var received: [URL] = []
    private(set) var selection: [URL] = []
    private(set) var isRunning = false
    private(set) var isBlocked = false
    /// The code another phone scans to get the selected files.
    private(set) var sendCode: String?
    private(set) var isWaitingForScannedPhone = false
    var problem: String?

    var deviceName: String {
        didSet { UserDefaults.standard.set(deviceName, forKey: "deviceName") }
    }

    static let folder = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
    nonisolated static let staging = FileManager.default.temporaryDirectory.appending(path: "Outgoing")

    private var engine: Engine?
    private let bonjour = Bonjour()
    private var backgroundTask = UIBackgroundTaskIdentifier.invalid
    private var isInBackground = false

    private var isBusy: Bool { transfers.contains { $0.state.isActive } }

    init() {
        deviceName = UserDefaults.standard.string(forKey: "deviceName") ?? UIDevice.current.name
        try? FileManager.default.removeItem(at: Self.staging)
        bonjour.onFound = { [weak self] in self?.engine?.deviceFound(instance: $0, txt: $1, addresses: $2) }
        bonjour.onLost = { [weak self] in self?.engine?.deviceLost(instance: $0) }
        bonjour.onBlocked = { [weak self] in self?.isBlocked = $0 }
        refreshReceived()
    }

    // MARK: Lifecycle

    func enterForeground() {
        isInBackground = false
        endBackgroundTask()
        refreshReceived()
        start()
    }

    /// iOS suspends the app soon after it leaves the screen, which would leave a dead listener
    /// that other phones still see. So stop, but let a running transfer use the time iOS allows.
    func enterBackground() {
        isInBackground = true
        guard isBusy else { return stop() }
        guard backgroundTask == .invalid else { return }
        backgroundTask = UIApplication.shared.beginBackgroundTask { [weak self] in
            MainActor.assumeIsolated {
                self?.stop()
                self?.endBackgroundTask()
            }
        }
    }

    func rename(to name: String) {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name != deviceName else { return }
        deviceName = name
        if !isBusy { stop(); start() }
    }

    private func start() {
        guard engine == nil else { return }
        do {
            let engine = try Engine(deviceName: deviceName, folder: Self.folder,
                                    isTablet: UIDevice.current.userInterfaceIdiom == .pad) { [weak self] event in
                DispatchQueue.main.async { self?.handle(event) }
            }
            self.engine = engine
            isRunning = true
            bonjour.announce(engine.advertisement)
            bonjour.startBrowsing()
        } catch {
            problem = error.localizedDescription
        }
    }

    private func stop() {
        bonjour.stop()
        engine?.stop()
        engine = nil
        isRunning = false
        devices = []
        requests = []
        sendCode = nil
        isWaitingForScannedPhone = false
        for i in transfers.indices where transfers[i].state.isActive {
            transfers[i].state = .failed("Stopped because the app was closed. Keep it open during a transfer.")
        }
        updateIdleTimer()
    }

    private func endBackgroundTask() {
        guard backgroundTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(backgroundTask)
        backgroundTask = .invalid
    }

    // MARK: Sending

    func select(_ files: [URL]) { if !files.isEmpty { selection = files } }
    func clearSelection() { selection = [] }

    func send(to device: Device) {
        guard let engine, !selection.isEmpty else { return }
        let files = selection, id = UUID().uuidString
        let title = files.count == 1 ? files[0].lastPathComponent : "\(files.count) files"
        transfers.insert(Transfer(id: id, isSending: true, title: title, device: device.name), at: 0)
        selection = []
        updateIdleTimer()
        Task {
            do { try await engine.send(files, to: device.id, transferID: id) }
            catch { update(id) { $0.state = .failed(error.localizedDescription) } }
        }
    }

    func cancel(_ transfer: Transfer) { engine?.cancelSend(transfer.id) }
    func clearFinished() { transfers.removeAll { !$0.state.isActive } }

    func showSendCode() { sendCode = engine?.createSendCode() }
    func hideSendCode() {
        guard sendCode != nil else { return }
        sendCode = nil
        engine?.clearSendCode()
    }

    // MARK: Receiving

    func respond(to request: IncomingRequest, accept: Bool) {
        requests.removeAll { $0.id == request.id }
        if accept {
            addIncoming(request.id, title: request.summary, device: request.device.name)
        }
        engine?.respond(to: request.id, accept: accept)
    }

    /// Returns `false` for a code that isn't from a sharing phone.
    func useScannedCode(_ url: String) -> Bool {
        do {
            try engine?.useScannedCode(url)
            isWaitingForScannedPhone = engine != nil
            return true
        } catch {
            return false
        }
    }

    func forgetScannedCode() {
        guard isWaitingForScannedPhone else { return }
        isWaitingForScannedPhone = false
        engine?.clearScannedCode()
    }

    func delete(_ file: URL) {
        do { try FileManager.default.removeItem(at: file) } catch { problem = error.localizedDescription }
        refreshReceived()
    }

    func refreshReceived() {
        let keys: Set<URLResourceKey> = [.addedToDirectoryDateKey]
        let files = (try? FileManager.default.contentsOfDirectory(
            at: Self.folder, includingPropertiesForKeys: Array(keys), options: .skipsHiddenFiles)) ?? []
        func added(_ url: URL) -> Date { (try? url.resourceValues(forKeys: keys))?.addedToDirectoryDate ?? .distantPast }
        received = files.map { ($0, added($0)) }.sorted { $0.1 > $1.1 }.map(\.0)
    }

    // MARK: Engine events

    private func handle(_ event: EngineEvent) {
        guard engine != nil else { return }
        switch event.type {
        case "device_found":
            guard let device = event.device else { return }
            if let i = devices.firstIndex(where: { $0.id == device.id }) { devices[i] = device } else { devices.append(device) }
            // The phone that scanned our code: no need to pick it from the list.
            if device.qrPaired, sendCode != nil, !selection.isEmpty {
                sendCode = nil // The engine still needs the code's key to prove who we are.
                send(to: device)
            }
        case "device_lost":
            devices.removeAll { $0.id == event.id }
        case "status_changed":
            bonjour.announce(engine?.advertisement)
        case "incoming_request":
            event.request.map { requests.append($0) }
        case "outbound_connected":
            event.transferId.map { id in update(id) { $0.pin = event.pinCode; $0.state = .waiting } }
        case "transfer_accepted":
            guard let id = event.transferId else { return }
            if event.direction == .inbound { addIncoming(id, title: "Incoming files", device: "Nearby device") }
            update(id) { $0.state = .moving(0) }
        case "transfer_progress":
            guard let p = event.progress else { return }
            update(p.transferId) { $0.state = .moving(p.totalBytes == 0 ? 0 : Double(p.bytesTransferred) / Double(p.totalBytes)) }
        case "transfer_completed":
            guard let done = event.completed else { return }
            if done.direction == .inbound {
                let files = done.savedPaths.map { URL(filePath: $0).lastPathComponent }
                let title = files.count == 1 ? files[0] : files.isEmpty ? "Text" : "\(files.count) files"
                addIncoming(done.transferId, title: title, device: done.deviceName)
                update(done.transferId) { $0.title = title; $0.device = done.deviceName; $0.text = done.textContent }
                forgetScannedCode()
                refreshReceived()
            }
            update(done.transferId) { $0.state = .done }
        case "transfer_failed":
            guard let id = event.transferId else { return }
            requests.removeAll { $0.id == id }
            update(id) { $0.state = .failed(event.error ?? "The transfer didn’t finish.") }
        default:
            break
        }
        updateIdleTimer()
        if isInBackground, !isBusy {
            stop()
            endBackgroundTask()
        }
    }

    private func addIncoming(_ id: String, title: String, device: String) {
        guard !transfers.contains(where: { $0.id == id }) else { return }
        transfers.insert(Transfer(id: id, isSending: false, title: title, device: device), at: 0)
    }

    private func update(_ id: String, _ change: (inout Transfer) -> Void) {
        guard let i = transfers.firstIndex(where: { $0.id == id }) else { return }
        change(&transfers[i])
    }

    /// Auto-lock would suspend the app in the middle of a transfer.
    private func updateIdleTimer() { UIApplication.shared.isIdleTimerDisabled = isBusy }
}

extension IncomingRequest {
    var summary: String {
        if files.count == 1 { return files[0].name }
        return files.isEmpty ? (text?.title ?? "Text") : "\(files.count) files"
    }
}
