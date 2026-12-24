import SwiftUI

@main
struct QuickShareApp: App {
    @State private var model = TransferModel()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(model)
                .onChange(of: phase, initial: true) { _, phase in
                    if phase == .active { model.enterForeground() }
                    if phase == .background { model.enterBackground() }
                }
        }
    }
}

struct RootView: View {
    @Environment(TransferModel.self) private var model

    var body: some View {
        @Bindable var model = model
        TabView {
            SendView().tabItem { Label("Send", systemImage: "arrow.up.circle.fill") }
            ReceiveView().tabItem { Label("Receive", systemImage: "arrow.down.circle.fill") }
            SettingsView().tabItem { Label("Settings", systemImage: "gearshape.fill") }
        }
        .preferredColorScheme(model.settings.appearance.colorScheme)
        .fullScreenCover(isPresented: Binding(get: { !model.settings.didOnboard }, set: { _ in })) { OnboardingView() }
        .sheet(item: Binding(get: { model.requests.first }, set: { _ in })) { IncomingSheet(request: $0) }
        .alert("Something went wrong", isPresented: Binding(get: { model.problem != nil }, set: { if !$0 { model.problem = nil } })) {
            Button("OK") {}
        } message: {
            Text(model.problem ?? "")
        }
    }
}

extension Settings.Appearance {
    var colorScheme: ColorScheme? {
        switch self {
        case .system: nil
        case .light: .light
        case .dark: .dark
        }
    }
}

struct IncomingSheet: View {
    @Environment(TransferModel.self) private var model
    let request: IncomingRequest

    var body: some View {
        VStack(spacing: 16) {
            Image(systemName: request.device.symbol).font(.system(size: 44)).foregroundStyle(.tint)
            Text("\(request.device.name) wants to share").font(.title2.bold()).multilineTextAlignment(.center)
            VStack(spacing: 2) {
                Text(request.summary).lineLimit(2)
                Text(Int64(clamping: request.totalBytes), format: .byteCount(style: .file)).foregroundStyle(.secondary)
            }
            VStack(spacing: 2) {
                Text(request.pinCode).font(.system(.largeTitle, design: .monospaced).bold())
                Text("Check that the other device shows this PIN").font(.footnote).foregroundStyle(.secondary)
            }
            HStack {
                Button("Decline", role: .cancel) { model.respond(to: request, accept: false) }.buttonStyle(.bordered)
                Button("Accept") { model.respond(to: request, accept: true) }.buttonStyle(.borderedProminent)
            }
            .controlSize(.large)
            if request.trustFingerprint != nil, !request.trusted {
                VStack(spacing: 2) {
                    Button("Accept & Always Trust") { model.respond(to: request, accept: true, trust: true) }
                    Text("Trusted devices can send without asking. Best on private Wi-Fi.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
                .multilineTextAlignment(.center)
            }
        }
        .padding(24)
        .presentationDetents([.medium, .large])
        .interactiveDismissDisabled()
    }
}

struct TransferList: View {
    @Environment(TransferModel.self) private var model
    let sending: Bool

    var body: some View {
        let shown = model.transfers.filter { $0.isSending == sending }
        if !shown.isEmpty {
            Section {
                ForEach(shown) { TransferRow(transfer: $0) }
            } header: {
                HStack {
                    Text("Activity")
                    Spacer()
                    if shown.contains(where: { !$0.state.isActive }) {
                        Button("Clear") { model.clearFinished() }.font(.footnote)
                    }
                }
            }
        }
    }
}

struct TransferRow: View {
    @Environment(TransferModel.self) private var model
    let transfer: Transfer

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                VStack(alignment: .leading) {
                    Text(transfer.title).lineLimit(1).truncationMode(.middle)
                    Text(transfer.status).font(.footnote).foregroundStyle(transfer.isFailed ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
                }
                Spacer()
                if transfer.isSending, transfer.state.isActive {
                    Button("Cancel", systemImage: "xmark.circle.fill") { model.cancel(transfer) }
                        .labelStyle(.iconOnly).foregroundStyle(.secondary).buttonStyle(.borderless)
                } else if transfer.state == .done {
                    if let text = transfer.text {
                        Button("Copy") {
                            UIPasteboard.general.string = text
                            Feedback.copied.play(model.settings)
                        }.buttonStyle(.borderless)
                    } else {
                        Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).accessibilityHidden(true)
                    }
                }
            }
            if case .moving(let fraction) = transfer.state { ProgressView(value: min(fraction, 1)) }
        }
    }
}
