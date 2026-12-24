import SwiftUI

struct OnboardingView: View {
    private enum Page { case welcome, access, shareMenu }

    @Environment(TransferModel.self) private var model
    @State private var page = Page.welcome
    @State private var name = ""

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(spacing: 28) {
                    switch page {
                    case .welcome: welcome
                    case .access: access
                    case .shareMenu: shareMenu
                    }
                }
                .frame(maxWidth: 480)
                .frame(maxWidth: .infinity)
                .padding(.horizontal, 24)
                .padding(.top, 48)
            }
            .scrollBounceBehavior(.basedOnSize)
            Button(action: next) {
                Text(page == .shareMenu ? "Start Sharing" : "Continue").frame(maxWidth: 432)
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
            .padding(24)
        }
        .animation(.default, value: page)
        .onAppear { name = model.settings.deviceName }
    }

    @ViewBuilder private var welcome: some View {
        Header(symbol: "arrow.left.arrow.right", title: "Share with Android & PC",
               text: "Send photos, videos and files over Wi-Fi. No account, no cable, no cloud.")
        VStack(alignment: .leading, spacing: 20) {
            Point(symbol: "smartphone", title: "Android phones", text: "Use the Quick Share they already have.")
            Point(symbol: "laptopcomputer", title: "PC and Mac", text: "Open the QuickShare+ app on the computer.")
        }
        VStack(alignment: .leading, spacing: 6) {
            Text("Name other devices see").font(.footnote).foregroundStyle(.secondary)
            TextField("Name", text: $name).submitLabel(.done)
                .padding(12).background(.quaternary.opacity(0.5), in: .rect(cornerRadius: 12))
        }
    }

    @ViewBuilder private var access: some View {
        Header(symbol: "checkmark.shield", title: "Allow what it needs",
               text: "You can change these later in Settings.")
        VStack(spacing: 20) {
            AccessRow(symbol: "wifi", title: "Local Network", text: "Finds devices on your Wi-Fi. Required.",
                      access: localNetwork) { model.start() }
            AccessRow(symbol: "photo.on.rectangle", title: "Photos", text: "Adds received photos to your library. It can’t see your other photos.",
                      access: model.permissions.photos) { Task { await model.permissions.askForPhotos() } }
            AccessRow(symbol: "bell", title: "Notifications", text: "Tells you when a transfer ends while you’re in another app.",
                      access: model.permissions.notifications) { Task { await model.permissions.askForNotifications() } }
        }
    }

    @ViewBuilder private var shareMenu: some View {
        Header(symbol: "square.and.arrow.up", title: "Send from any app",
               text: "Send straight from Photos, Files or Safari, without opening this app.")
        VStack(alignment: .leading, spacing: 20) {
            Point(symbol: "1.circle.fill", title: "Open the share menu", text: "Use the button below, or Share in any app.")
            Point(symbol: "2.circle.fill", title: "Choose QuickShare Plus", text: "It’s in the row of apps. If not, tap More at the end.")
            Point(symbol: "3.circle.fill", title: "Keep it in front", text: "Tap More, then Edit, then the plus next to QuickShare Plus.")
        }
        ShareLink(item: "Sent with QuickShare Plus") { Label("Open Share Menu", systemImage: "square.and.arrow.up") }
            .buttonStyle(.bordered)
    }

    private var localNetwork: Permissions.Access {
        if model.isBlocked { return .denied }
        return model.isSeenOnNetwork ? .allowed : .notAsked
    }

    private func next() {
        switch page {
        case .welcome:
            let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty { model.settings.deviceName = trimmed }
            page = .access
        case .access:
            page = .shareMenu
        case .shareMenu:
            model.settings.didOnboard = true
            model.start()
        }
    }
}

private struct Header: View {
    let symbol: String, title: String, text: String

    var body: some View {
        VStack(spacing: 12) {
            Image(systemName: symbol).font(.system(size: 52)).foregroundStyle(.tint).accessibilityHidden(true)
            Text(title).font(.largeTitle.bold())
            Text(text).foregroundStyle(.secondary)
        }
        .multilineTextAlignment(.center)
    }
}

private struct Point: View {
    let symbol: String, title: String, text: String

    var body: some View {
        HStack(spacing: 16) {
            Image(systemName: symbol).font(.title2).foregroundStyle(.tint).frame(width: 36).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.headline)
                Text(text).font(.subheadline).foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
        }
        .accessibilityElement(children: .combine)
    }
}

private struct AccessRow: View {
    @Environment(\.openURL) private var openURL
    let symbol: String, title: String, text: String
    let access: Permissions.Access
    let ask: () -> Void

    var body: some View {
        HStack {
            Point(symbol: symbol, title: title, text: text)
            switch access {
            case .notAsked: Button("Allow", action: ask).buttonStyle(.bordered).accessibilityLabel("Allow \(title)")
            case .allowed: Image(systemName: "checkmark.circle.fill").font(.title2).foregroundStyle(.green).accessibilityLabel("Allowed")
            case .denied: Button("Settings") { openURL(URL(string: UIApplication.openSettingsURLString)!) }.buttonStyle(.bordered)
            }
        }
    }
}
