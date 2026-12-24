import Observation
import UIKit

@MainActor @Observable
final class ShareModel {
    private(set) var devices: [Device] = []
    private(set) var payload: Payload?
    private(set) var transfer: Transfer?
    private(set) var isBlocked = false
    private(set) var sendCode: String?
    private(set) var problem: String?

    let settings = Settings.load()
    private let providers: [NSItemProvider]
    private let close: () -> Void
    private let bonjour = Bonjour()
    private var engine: Engine?

    init(providers: [NSItemProvider], close: @escaping () -> Void) {
        self.providers = providers
        self.close = close
        bonjour.onFound = { [weak self] in
            guard $0 != Settings.ownInstance else { return }
            self?.engine?.deviceFound(instance: $0, txt: $1, addresses: $2)
        }
        bonjour.onLost = { [weak self] in self?.engine?.deviceLost(instance: $0) }
        bonjour.onBlocked = { [weak self] in self?.isBlocked = $0 }
    }

    func start() {
        guard settings.didOnboard else {
            problem = "Open QuickShare Plus once to set it up, then share again."
            return
        }
        // This only sends, so it never announces itself or accepts anything.
        var settings = settings
        settings.visibility = .paused
        do {
            Staging.clear()
            engine = try Engine(settings: settings, folder: FileManager.default.temporaryDirectory,
                                isTablet: UIDevice.current.userInterfaceIdiom == .pad) { [weak self] event in
                DispatchQueue.main.async { self?.handle(event) }
            }
            bonjour.startBrowsing()
        } catch {
            problem = error.localizedDescription
        }
        Task {
            do {
                payload = try await SharedItems.load(providers)
                sendToScannedPhone()
            } catch { problem = error.localizedDescription }
        }
    }

    func stop() {
        bonjour.stop()
        engine?.stop()
        engine = nil
        Staging.clear()
    }

    func finish() {
        if let transfer, transfer.state.isActive { engine?.cancelSend(transfer.id) }
        stop()
        close()
    }

    func send(to device: Device) {
        guard let engine, let payload, transfer?.state.isActive != true else { return }
        let id = UUID().uuidString
        transfer = Transfer(id: id, isSending: true, title: payload.title, device: device.name)
        Task {
            do { try await engine.send(payload, to: device.id, transferID: id) }
            catch { fail(error.localizedDescription) }
        }
    }

    func showSendCode() { sendCode = engine?.createSendCode() }
    func hideSendCode() {
        guard sendCode != nil else { return }
        sendCode = nil
        engine?.clearSendCode()
    }

    /// The phone that scanned our code: no need to pick it from the list.
    private func sendToScannedPhone() {
        guard sendCode != nil, payload != nil, let device = devices.first(where: \.qrPaired) else { return }
        sendCode = nil // The engine still needs the code's key to prove who we are.
        send(to: device)
    }

    private func fail(_ why: String) {
        transfer?.state = .failed(why)
        Feedback.failed.play(settings)
    }

    private func handle(_ event: EngineEvent) {
        switch event.type {
        case "device_found":
            guard let device = event.device else { return }
            if let i = devices.firstIndex(where: { $0.id == device.id }) { devices[i] = device } else { devices.append(device) }
            sendToScannedPhone()
        case "device_lost":
            devices.removeAll { $0.id == event.id }
        case "outbound_connected" where event.transferId == transfer?.id:
            transfer?.pin = event.pinCode
            transfer?.state = .waiting
        case "transfer_accepted" where event.transferId == transfer?.id:
            transfer?.state = .moving(0)
        case "transfer_progress":
            guard let p = event.progress, p.transferId == transfer?.id else { return }
            transfer?.state = .moving(p.totalBytes == 0 ? 0 : Double(p.bytesTransferred) / Double(p.totalBytes))
        case "transfer_completed" where event.completed?.transferId == transfer?.id:
            transfer?.state = .done
            Feedback.sent.play(settings)
        case "transfer_failed" where event.transferId == transfer?.id:
            fail(event.error ?? "The transfer didn’t finish.")
        default:
            break
        }
    }
}
