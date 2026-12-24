import Network
import SwiftUI

/// The desktop app's Connection Doctor, for what can go wrong on an iPhone.
struct HealthView: View {
    struct Check: Identifiable {
        enum Status { case good, warning, bad, waiting }
        let title: String
        let status: Status
        let detail: String
        var id: String { title }
    }

    @Environment(TransferModel.self) private var model
    @Environment(\.openURL) private var openURL
    @State private var path: NWPath?
    @State private var isSettled = false
    @State private var attempt = 0
    @State private var didCopy = false

    var body: some View {
        List {
            Section {
                ForEach(checks) { CheckRow(check: $0) }
            } footer: {
                Text("Devices still missing? Guest and public Wi-Fi often block devices from each other, and so can a VPN. Try your home Wi-Fi, or send with a code.")
            }
            Section {
                Button("Check Again", systemImage: "arrow.clockwise") {
                    model.restart()
                    attempt += 1
                }
                .disabled(model.isBusy)
                Button("Open iPhone Settings", systemImage: "gear") { openURL(URL(string: UIApplication.openSettingsURLString)!) }
                Button(didCopy ? "Copied" : "Copy Report", systemImage: didCopy ? "checkmark" : "doc.on.doc") {
                    UIPasteboard.general.string = report
                    Feedback.copied.play(model.settings)
                    didCopy = true
                }
            }
        }
        .navigationTitle("Connection Health")
        .task { for await path in NWPathMonitor() { self.path = path } }
        .task(id: attempt) {
            isSettled = false
            didCopy = false
            await model.permissions.refresh()
            // Finding devices takes a few seconds. Until then, a missing one isn't a problem yet.
            if (try? await Task.sleep(for: .seconds(6))) != nil { isSettled = true }
        }
    }

    private var checks: [Check] { [wifi, localNetwork, visible, nearby, storage, photos, notifications, camera] }

    private var wifi: Check {
        guard let path else { return Check(title: "Wi-Fi", status: .waiting, detail: "Checking…") }
        let isConnected = path.usesInterfaceType(.wifi) || path.usesInterfaceType(.wiredEthernet)
        return Check(title: "Wi-Fi", status: isConnected ? .good : .warning,
                     detail: isConnected ? "Connected." : "Not connected. Both devices need the same Wi-Fi, or one can use the other’s hotspot.")
    }

    private var localNetwork: Check {
        let title = "Local Network access"
        if model.isBlocked { return Check(title: title, status: .bad, detail: "Off. Turn on Local Network for QuickShare Plus in Settings.") }
        if model.isSeenOnNetwork || !model.devices.isEmpty { return Check(title: title, status: .good, detail: "On.") }
        if !isSettled { return Check(title: title, status: .waiting, detail: "Checking…") }
        return Check(title: title, status: .warning, detail: "Couldn’t confirm it. Check that Local Network is on for QuickShare Plus in Settings.")
    }

    private var visible: Check {
        let title = "Ready to receive"
        if model.settings.visibility == .paused { return Check(title: title, status: .warning, detail: "Receiving is off in this app’s settings.") }
        guard let port = model.port else { return Check(title: title, status: .bad, detail: "Not running. Try Check Again.") }
        if model.isSeenOnNetwork {
            let who = model.settings.visibility == .trustedOnly ? "Only trusted devices can send." : "Keep the app open while receiving."
            return Check(title: title, status: .good, detail: "Visible as “\(model.settings.deviceName)” on port \(port). \(who)")
        }
        return Check(title: title, status: isSettled ? .bad : .waiting, detail: isSettled ? "Running, but not visible on the network." : "Checking…")
    }

    private var nearby: Check {
        let names = model.devices.map(\.name)
        if names.isEmpty {
            return Check(title: "Nearby devices", status: isSettled ? .warning : .waiting,
                         detail: isSettled ? "None found. Open Quick Share on the other device, or use a code." : "Looking…")
        }
        return Check(title: "Nearby devices", status: .good, detail: names.formatted() + ".")
    }

    private var storage: Check {
        let free = (try? TransferModel.folder.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey]))?
            .volumeAvailableCapacityForImportantUsage
        guard let free else { return Check(title: "Storage", status: .warning, detail: "Couldn’t read the free space.") }
        return Check(title: "Storage", status: free > 1_000_000_000 ? .good : .warning,
                     detail: "\(free.formatted(.byteCount(style: .file))) free.")
    }

    private var photos: Check {
        guard model.settings.saveToPhotos else { return Check(title: "Photos", status: .good, detail: "Saving to Photos is off in this app’s settings.") }
        return access("Photos", model.permissions.photos, on: "Received photos and videos are added to your library.",
                      off: "Off, so received photos only go to the Files app.")
    }

    private var notifications: Check {
        guard model.settings.notifications else { return Check(title: "Notifications", status: .good, detail: "Off in this app’s settings.") }
        return access("Notifications", model.permissions.notifications, on: "On.", off: "Off, so you won’t hear when a transfer ends in the background.")
    }

    private var camera: Check {
        access("Camera", model.permissions.camera, on: "On.", off: "Off, so you can’t scan another phone’s code.")
    }

    private func access(_ title: String, _ access: Permissions.Access, on: String, off: String) -> Check {
        switch access {
        case .allowed: Check(title: title, status: .good, detail: on)
        case .denied: Check(title: title, status: .warning, detail: off)
        case .notAsked: Check(title: title, status: .good, detail: "iOS asks the first time it’s needed.")
        }
    }

    private var report: String {
        let device = UIDevice.current
        return (["QuickShare Plus \(Bundle.main.version), \(device.model), \(device.systemName) \(device.systemVersion)"]
            + checks.map { "[\($0.status)] \($0.title): \($0.detail)" }).joined(separator: "\n")
    }
}

private struct CheckRow: View {
    let check: HealthView.Check

    var body: some View {
        Label {
            VStack(alignment: .leading, spacing: 2) {
                Text(check.title)
                Text(check.detail).font(.footnote).foregroundStyle(.secondary)
            }
        } icon: {
            switch check.status {
            case .good: Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).accessibilityLabel("OK")
            case .warning: Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange).accessibilityLabel("Warning")
            case .bad: Image(systemName: "xmark.octagon.fill").foregroundStyle(.red).accessibilityLabel("Problem")
            case .waiting: ProgressView()
            }
        }
    }
}
