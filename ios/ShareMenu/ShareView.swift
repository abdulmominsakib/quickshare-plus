import SwiftUI

struct ShareView: View {
    @Environment(ShareModel.self) private var model

    var body: some View {
        NavigationStack {
            List {
                if let problem = model.problem {
                    Label(problem, systemImage: "exclamationmark.triangle.fill")
                } else {
                    Section { item }
                    if let transfer = model.transfer { Section { TransferStatus(transfer: transfer) } }
                    if !isSending, !isDone { devices }
                }
            }
            .navigationTitle("QuickShare Plus")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if isDone {
                    ToolbarItem(placement: .confirmationAction) { Button("Done") { model.finish() } }
                } else {
                    ToolbarItem(placement: .cancellationAction) { Button("Cancel") { model.finish() } }
                }
            }
        }
        .preferredColorScheme(colorScheme)
        .sheet(isPresented: Binding(get: { model.sendCode != nil }, set: { if !$0 { model.hideSendCode() } })) {
            if let code = model.sendCode { CodeSheet(code: code) }
        }
    }

    private var isSending: Bool { model.transfer?.state.isActive == true }
    private var isDone: Bool { model.transfer?.state == .done }

    private var colorScheme: ColorScheme? {
        switch model.settings.appearance {
        case .system: nil
        case .light: .light
        case .dark: .dark
        }
    }

    @ViewBuilder private var item: some View {
        switch model.payload {
        case nil: HStack { ProgressView(); Text("Getting it ready…") }
        case .files: Label(model.payload?.title ?? "", systemImage: "doc.on.doc").lineLimit(1).truncationMode(.middle)
        case .text(_, let isLink): Label(model.payload?.title ?? "", systemImage: isLink ? "link" : "text.alignleft").lineLimit(2)
        }
    }

    private var devices: some View {
        Section {
            if model.isBlocked {
                Label("Local Network access is off. Turn it on for QuickShare Plus in Settings.", systemImage: "wifi.exclamationmark")
            }
            if !model.devices.isEmpty { DeviceGrid(devices: model.devices) { model.send(to: $0) } }
            if model.devices.isEmpty, !model.isBlocked {
                HStack { ProgressView(); Text("Looking for devices…").foregroundStyle(.secondary) }
            }
            Button("Show Code for Android", systemImage: "qrcode") { model.showSendCode() }
        } header: {
            Text("Send to")
        } footer: {
            Text("Keep this open until it’s sent. If an Android phone isn’t listed, show the code and scan it with that phone’s camera.")
        }
        .disabled(model.payload == nil)
    }
}

private struct TransferStatus: View {
    let transfer: Transfer

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                switch transfer.state {
                case .done: Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).accessibilityHidden(true)
                case .failed: Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.red).accessibilityHidden(true)
                default: ProgressView()
                }
                Text(transfer.status)
            }
            if case .moving(let fraction) = transfer.state { ProgressView(value: min(fraction, 1)) }
        }
    }
}
