import CoreImage.CIFilterBuiltins
import PhotosUI
import SwiftUI

struct SendView: View {
    @Environment(TransferModel.self) private var model
    @State private var photos: [PhotosPickerItem] = []
    @State private var isPickingFiles = false
    @State private var isPreparing = false

    var body: some View {
        NavigationStack {
            List {
                Section {
                    if isPreparing {
                        HStack { ProgressView(); Text("Getting your files ready…") }
                    } else if model.selection.isEmpty {
                        PhotosPicker(selection: $photos, preferredItemEncoding: .compatible) {
                            Label("Choose Photos & Videos", systemImage: "photo.on.rectangle")
                        }
                        Button("Choose Files", systemImage: "folder") { isPickingFiles = true }
                    } else {
                        HStack {
                            Label(selectionTitle, systemImage: "doc.on.doc").lineLimit(1)
                            Spacer()
                            Button("Remove") { model.clearSelection() }.buttonStyle(.borderless)
                        }
                    }
                } header: {
                    Text("1. Choose what to send")
                }

                Section {
                    if model.isBlocked { LocalNetworkHint() }
                    ForEach(model.devices) { device in
                        Button { model.send(to: device) } label: {
                            Label(device.name, systemImage: device.symbol)
                        }
                        .disabled(model.selection.isEmpty)
                        .opacity(model.selection.isEmpty ? 0.4 : 1)
                    }
                    if model.devices.isEmpty, !model.isBlocked {
                        HStack { ProgressView(); Text("Looking for devices…").foregroundStyle(.secondary) }
                    }
                    Button("Show Code for Android", systemImage: "qrcode") { model.showSendCode() }
                        .disabled(model.selection.isEmpty)
                        .opacity(model.selection.isEmpty ? 0.4 : 1)
                } header: {
                    Text("2. Choose a device")
                } footer: {
                    Text("Both devices need the same Wi-Fi. If an Android phone isn’t listed, show the code and scan it with that phone’s camera. On a PC or Mac, open the QuickShare+ app.")
                }

                TransferList(sending: true)
            }
            .navigationTitle("Send to Android & PC")
            .navigationBarTitleDisplayMode(.inline)
        }
        .onChange(of: photos) { _, items in
            guard !items.isEmpty else { return }
            photos = []
            prepare { try await Staging.photos(items) }
        }
        .fileImporter(isPresented: $isPickingFiles, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls): prepare { try await Staging.files(urls) }
            case .failure(let error): model.problem = error.localizedDescription
            }
        }
        .sheet(isPresented: Binding(get: { model.sendCode != nil }, set: { if !$0 { model.hideSendCode() } })) {
            if let code = model.sendCode { CodeSheet(code: code) }
        }
    }

    private var selectionTitle: String {
        model.selection.count == 1 ? model.selection[0].lastPathComponent : "\(model.selection.count) files"
    }

    private func prepare(_ load: @escaping () async throws -> [URL]) {
        isPreparing = true
        Task {
            do { model.select(try await load()) } catch { model.problem = error.localizedDescription }
            isPreparing = false
        }
    }
}

struct LocalNetworkHint: View {
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Label("Local Network access is off", systemImage: "wifi.exclamationmark").font(.headline)
            Text("Turn it on in Settings to find nearby devices.").font(.subheadline).foregroundStyle(.secondary)
            Button("Open Settings") { openURL(URL(string: UIApplication.openSettingsURLString)!) }
        }
    }
}

struct CodeSheet: View {
    @Environment(\.dismiss) private var dismiss
    let code: String

    var body: some View {
        NavigationStack {
            VStack(spacing: 20) {
                if let image = Self.image(code) {
                    Image(uiImage: image).interpolation(.none).resizable().scaledToFit()
                        .frame(maxWidth: 260).padding(20)
                        .background(.white, in: .rect(cornerRadius: 20))
                        .accessibilityLabel("Code to scan with an Android phone")
                }
                Text("Scan this with the Android phone’s camera").font(.headline)
                Text("Sending starts by itself once the phone connects.").foregroundStyle(.secondary)
            }
            .multilineTextAlignment(.center)
            .padding()
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } } }
        }
    }

    private static func image(_ text: String) -> UIImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        return filter.outputImage
            .flatMap { CIContext().createCGImage($0, from: $0.extent) }
            .map { UIImage(cgImage: $0) }
    }
}
