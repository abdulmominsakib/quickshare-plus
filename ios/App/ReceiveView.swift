import AVFoundation
import QuickLook
import SwiftUI
import VisionKit

struct ReceiveView: View {
    @Environment(TransferModel.self) private var model
    @State private var isScanning = false
    @State private var isRenaming = false
    @State private var newName = ""
    @State private var preview: URL?

    var body: some View {
        NavigationStack {
            List {
                Section {
                    if model.isBlocked {
                        LocalNetworkHint()
                    } else {
                        LabeledContent {
                            Button("Rename") { newName = model.deviceName; isRenaming = true }.buttonStyle(.borderless)
                        } label: {
                            Label {
                                Text(model.isRunning ? "Ready as “\(model.deviceName)”" : "Starting…")
                            } icon: {
                                Image(systemName: "dot.radiowaves.left.and.right").foregroundStyle(.green)
                            }
                        }
                    }
                    if model.isWaitingForScannedPhone {
                        HStack {
                            ProgressView()
                            Text("Waiting for the other phone…")
                            Spacer()
                            Button("Cancel") { model.forgetScannedCode() }.buttonStyle(.borderless)
                        }
                    } else {
                        Button("Scan Android’s Code", systemImage: "qrcode.viewfinder") { isScanning = true }
                    }
                } footer: {
                    Text("Keep this app open while receiving. On the other device, choose this iPhone in Quick Share.")
                }

                TransferList(sending: false)

                Section("Received") {
                    if model.received.isEmpty {
                        Text("Files you receive appear here and in the Files app.").foregroundStyle(.secondary)
                    }
                    ForEach(model.received, id: \.self) { file in
                        HStack {
                            Button { preview = file } label: {
                                Text(file.lastPathComponent).lineLimit(1).truncationMode(.middle).foregroundStyle(.primary)
                            }
                            Spacer()
                            ShareLink(item: file).labelStyle(.iconOnly).buttonStyle(.borderless)
                        }
                        .swipeActions { Button("Delete", role: .destructive) { model.delete(file) } }
                    }
                }
            }
            .navigationTitle("Receive")
            .navigationBarTitleDisplayMode(.inline)
            .refreshable { model.refreshReceived() }
        }
        .quickLookPreview($preview)
        .sheet(isPresented: $isScanning) { ScannerSheet() }
        .alert("Name other devices see", isPresented: $isRenaming) {
            TextField("Name", text: $newName)
            Button("Save") { model.rename(to: newName) }
            Button("Cancel", role: .cancel) {}
        }
    }
}

struct ScannerSheet: View {
    @Environment(TransferModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var isWrongCode = false

    var body: some View {
        NavigationStack {
            Group {
                if DataScannerViewController.isSupported {
                    Scanner { code in
                        if model.useScannedCode(code) { dismiss() } else { isWrongCode = true }
                    }
                    .ignoresSafeArea()
                    .overlay(alignment: .bottom) {
                        Text(isWrongCode ? "That isn’t a Quick Share code" : "Point at the code on the Android phone")
                            .padding().background(.regularMaterial, in: .capsule).padding()
                    }
                } else {
                    ContentUnavailableView("Scanning isn’t available on this device", systemImage: "camera.fill")
                }
            }
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
    }
}

private struct Scanner: UIViewControllerRepresentable {
    let onCode: (String) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(onCode) }

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let scanner = DataScannerViewController(recognizedDataTypes: [.barcode(symbologies: [.qr])], isHighlightingEnabled: true)
        scanner.delegate = context.coordinator
        Task {
            // Scanning can only start once the user allows the camera.
            if await AVCaptureDevice.requestAccess(for: .video) { try? scanner.startScanning() }
        }
        return scanner
    }

    func updateUIViewController(_ scanner: DataScannerViewController, context: Context) {}
    static func dismantleUIViewController(_ scanner: DataScannerViewController, coordinator: Coordinator) { scanner.stopScanning() }

    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        let onCode: (String) -> Void
        init(_ onCode: @escaping (String) -> Void) { self.onCode = onCode }

        func dataScanner(_ scanner: DataScannerViewController, didAdd items: [RecognizedItem], allItems: [RecognizedItem]) {
            for case .barcode(let code) in items { if let text = code.payloadStringValue { return onCode(text) } }
        }
    }
}
