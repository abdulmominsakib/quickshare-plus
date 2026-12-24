import Observation
import UIKit
import UserNotifications

@MainActor @Observable
final class TransferModel {
    private(set) var devices: [Device] = []
    private(set) var requests: [IncomingRequest] = []
    private(set) var transfers: [Transfer] = []
    private(set) var received: [URL] = []
    private(set) var selection: [URL] = []
    /// Files in `received` that are also in the photo library.
    private(set) var inPhotos: Set<String>
    /// The port the engine listens on, or `nil` while it is stopped or hidden.
    private(set) var port: Int32?
    private(set) var isRunning = false
    private(set) var isBlocked = false
    /// iOS found this device's own announcement, so Local Network access works.
    private(set) var isSeenOnNetwork = false
    /// The code another phone scans to get the selected files.
    private(set) var sendCode: String?
    private(set) var isWaitingForScannedPhone = false
    var problem: String?

    var settings: Settings {
        didSet {
            guard settings != oldValue else { return }
            settings.save()
            do { try engine?.configure(settings) } catch { problem = error.localizedDescription }
        }
    }
    let permissions = Permissions()

    private static let unnamed = "Incoming files"
    static let folder = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]

    private var engine: Engine?
    private let bonjour = Bonjour()
    private var backgroundTask = UIBackgroundTaskIdentifier.invalid
    private var isInBackground = false
    /// Set once `start` has run, which in the introduction is before `didOnboard`.
    private var hasStarted = false

    private var isSavingToPhotos = false
    private var canceled: Set<String> = []

    var isBusy: Bool { isSavingToPhotos || transfers.contains { $0.state.isActive } }

    init() {
        settings = Settings.load()
        inPhotos = Set(UserDefaults.standard.stringArray(forKey: "inPhotos") ?? [])
        if settings.deviceName.isEmpty {
            // Version 0.1.0 kept the name on its own.
            settings.deviceName = UserDefaults.standard.string(forKey: "deviceName") ?? UIDevice.current.name
            settings.save()
        }
        Staging.clear()
        bonjour.onFound = { [weak self] in self?.engine?.deviceFound(instance: $0, txt: $1, addresses: $2) }
        bonjour.onLost = { [weak self] in self?.engine?.deviceLost(instance: $0) }
        bonjour.onBlocked = { [weak self] in self?.isBlocked = $0 }
        bonjour.onSeesItself = { [weak self] in self?.isSeenOnNetwork = true }
        refreshReceived()
    }

    // MARK: Lifecycle

    func enterForeground() {
        isInBackground = false
        endBackgroundTask()
        refreshReceived()
        Task { await permissions.refresh() }
        // The first start makes iOS ask for Local Network access. The introduction explains why first.
        if settings.didOnboard || hasStarted { start() }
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

    /// Starts over, to check the connection again.
    func restart() {
        guard !isBusy, requests.isEmpty else { return }
        stop()
        start()
    }

    func start() {
        guard engine == nil else { return }
        hasStarted = true
        do {
            let engine = try Engine(settings: settings, folder: Self.folder,
                                    isTablet: UIDevice.current.userInterfaceIdiom == .pad) { [weak self] event in
                DispatchQueue.main.async { self?.handle(event) }
            }
            self.engine = engine
            isRunning = true
            announce()
            bonjour.startBrowsing()
        } catch {
            problem = error.localizedDescription
        }
    }

    private func announce() {
        let ad = engine?.advertisement
        port = ad?.port
        if ad == nil { isSeenOnNetwork = false }
        bonjour.announce(ad)
        Settings.ownInstance = ad?.instanceName
    }

    private func stop() {
        bonjour.stop()
        engine?.stop()
        engine = nil
        isRunning = false
        isSeenOnNetwork = false
        port = nil
        devices = []
        requests = []
        sendCode = nil
        isWaitingForScannedPhone = false
        for transfer in transfers where transfer.state.isActive {
            fail(transfer.id, "Stopped because the app was closed. Keep it open during a transfer.")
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
        transfers.insert(Transfer(id: id, isSending: true, title: Payload.files(files).title, device: device.name), at: 0)
        selection = []
        updateIdleTimer()
        Task {
            do { try await engine.send(.files(files), to: device.id, transferID: id) }
            catch { fail(id, error.localizedDescription) }
        }
    }

    func cancel(_ transfer: Transfer) {
        canceled.insert(transfer.id)
        engine?.cancelSend(transfer.id)
    }
    func clearFinished() { transfers.removeAll { !$0.state.isActive } }

    func showSendCode() { sendCode = engine?.createSendCode() }
    func hideSendCode() {
        guard sendCode != nil else { return }
        sendCode = nil
        engine?.clearSendCode()
    }

    // MARK: Receiving

    func respond(to request: IncomingRequest, accept: Bool, trust: Bool = false) {
        if trust, let fingerprint = request.trustFingerprint {
            settings.trustedDevices.removeAll { $0.fingerprint == fingerprint }
            settings.trustedDevices.append(TrustedDevice(fingerprint: fingerprint, name: request.device.name))
        }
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
        inPhotos.remove(Self.key(file))
        rememberPhotos()
        refreshReceived()
    }

    func isInPhotos(_ file: URL) -> Bool { inPhotos.contains(Self.key(file)) }

    /// For files that were received while saving to Photos was off.
    func saveToPhotos(_ file: URL) {
        Task {
            do {
                if try await addToPhotos([file]).isEmpty { problem = "Photos can’t open “\(file.lastPathComponent)”." }
                else { Feedback.copied.play(settings) }
            } catch {
                problem = "Photos access is off. Turn it on in Settings › Apps › QuickShare Plus."
            }
            await permissions.refresh()
        }
    }

    private func addToPhotos(_ files: [URL]) async throws -> [URL] {
        let saved = try await PhotoSaver.save(files)
        inPhotos.formUnion(saved.map(Self.key))
        rememberPhotos()
        return saved
    }

    /// Runs after a transfer. The files stay in the app's folder too.
    private func keepInPhotos(_ files: [URL], transfer id: String) {
        let media = files.filter(PhotoSaver.isMedia)
        guard settings.saveToPhotos, !media.isEmpty else { return }
        isSavingToPhotos = true
        update(id) { $0.note = "Saving to Photos…" }
        Task {
            do {
                let saved = try await addToPhotos(media).count
                update(id) {
                    $0.note = saved == media.count ? "Saved to Photos" : "\(media.count - saved) of \(media.count) couldn’t be added to Photos"
                }
            } catch {
                update(id) { $0.note = "Not in Photos: access is off" }
            }
            isSavingToPhotos = false
            settle()
        }
    }

    private func rememberPhotos() { UserDefaults.standard.set(Array(inPhotos), forKey: "inPhotos") }

    /// The path below the received files folder. The folder itself moves with app updates.
    private static func key(_ file: URL) -> String {
        let root = folder.resolvingSymlinksInPath().path, path = file.resolvingSymlinksInPath().path
        return path.hasPrefix(root) ? String(path.dropFirst(root.count)) : path
    }

    func refreshReceived() {
        let keys: Set<URLResourceKey> = [.addedToDirectoryDateKey, .isDirectoryKey]
        // Files can be in folders: the sorting settings and sent folders make them.
        let files = FileManager.default.enumerator(
            at: Self.folder, includingPropertiesForKeys: Array(keys), options: .skipsHiddenFiles)
        received = (files?.compactMap { item -> (URL, Date)? in
            guard let url = item as? URL, let values = try? url.resourceValues(forKeys: keys),
                  values.isDirectory != true else { return nil }
            return (url, values.addedToDirectoryDate ?? .distantPast)
        } ?? []).sorted { $0.1 > $1.1 }.map(\.0)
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
            announce()
        case "incoming_request":
            guard let request = event.request else { return }
            requests.append(request)
            tell(.incoming, "\(request.device.name) wants to share", request.summary)
        case "outbound_connected":
            event.transferId.map { id in update(id) { $0.pin = event.pinCode; $0.state = .waiting } }
        case "transfer_accepted":
            guard let id = event.transferId else { return }
            if event.direction == .inbound { addIncoming(id, title: Self.unnamed, device: "Nearby device") }
            update(id) { $0.state = .moving(0) }
        case "transfer_progress":
            guard let p = event.progress else { return }
            // A request accepted without asking doesn't say what is coming.
            if let transfer = transfers.first(where: { $0.id == p.transferId }), transfer.title == Self.unnamed, let file = p.currentFile {
                update(p.transferId) { $0.title = p.totalFiles == 1 ? file : "\(p.totalFiles) files" }
            }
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
                copyIfWanted(done)
                keepInPhotos(done.savedPaths.map { URL(filePath: $0) }, transfer: done.transferId)
            }
            update(done.transferId) { $0.state = .done }
            if let transfer = transfers.first(where: { $0.id == done.transferId }) {
                tell(transfer.isSending ? .sent : .received, transfer.isSending ? "Sent to \(transfer.device)" : "Received from \(transfer.device)", transfer.title)
            }
        case "transfer_failed":
            guard let id = event.transferId else { return }
            requests.removeAll { $0.id == id }
            fail(id, event.error ?? "The transfer didn’t finish.")
        default:
            break
        }
        settle()
    }

    /// Once nothing is running: lets the screen lock again, and stops if the app is off screen.
    private func settle() {
        updateIdleTimer()
        if isInBackground, !isBusy {
            stop()
            endBackgroundTask()
        }
    }

    private func fail(_ id: String, _ why: String) {
        // Nothing to report for a request the user declined or a send they canceled.
        let wasCanceled = canceled.remove(id) != nil
        guard let transfer = transfers.first(where: { $0.id == id }) else { return }
        update(id) { $0.state = .failed(wasCanceled ? "Canceled" : why) }
        if !wasCanceled { tell(.failed, "Transfer didn’t finish", "\(transfer.title): \(why)") }
    }

    private func copyIfWanted(_ done: EngineEvent.Completed) {
        guard let text = done.textContent else { return }
        let isTrusted = done.qrVerified || settings.trustedDevices.contains { $0.fingerprint == done.peerFingerprint }
        guard settings.shouldCopyText(isTrusted: isTrusted, isSensitive: done.textIsSensitive) else { return }
        UIPasteboard.general.string = text
        update(done.transferId) { $0.note = "Copied" }
    }

    /// Sound and vibration on screen, a notification off screen.
    private func tell(_ feedback: Feedback, _ title: String, _ body: String) {
        guard isInBackground else { return feedback.play(settings) }
        guard settings.notifications else { return }
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        if settings.sounds { content.sound = UNNotificationSound(named: .init("\(feedback.rawValue).wav")) }
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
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
