import SwiftUI

struct SettingsView: View {
    @Environment(TransferModel.self) private var model
    @State private var name = ""

    var body: some View {
        @Bindable var model = model
        NavigationStack {
            Form {
                Section {
                    LabeledContent("Name") {
                        TextField("Name", text: $name).multilineTextAlignment(.trailing).submitLabel(.done)
                            .onSubmit(saveName)
                    }
                    Picker("Receive From", selection: $model.settings.visibility) {
                        Text("Everyone").tag(Settings.Visibility.everyone)
                        Text("Trusted Devices").tag(Settings.Visibility.trustedOnly)
                        Text("Off").tag(Settings.Visibility.paused)
                    }
                    NavigationLink { HealthView() } label: { Label("Connection Health", systemImage: "stethoscope") }
                } header: {
                    Text("This device")
                } footer: {
                    Text("Others on your Wi-Fi see this name.")
                }

                Section {
                    Toggle("Save to Photos", isOn: $model.settings.saveToPhotos)
                    if model.settings.saveToPhotos, model.permissions.photos == .denied { AccessOffRow(what: "Photos") }
                    Toggle("Sort Files by Type", isOn: $model.settings.sortByType)
                    Toggle("Folder per Trusted Device", isOn: $model.settings.trustedDeviceFolders)
                } header: {
                    Text("Received files")
                } footer: {
                    Text("Photos and videos are added to your library. Everything also stays in the Files app, under On My \(UIDevice.current.model) › QuickShare Plus.")
                }

                Section {
                    Toggle("Accept from Trusted Devices", isOn: $model.settings.autoAcceptTrusted)
                    Toggle("Accept After Scanning a Code", isOn: $model.settings.autoAcceptQr)
                    ForEach(model.settings.trustedDevices) { device in
                        Label(device.name, systemImage: "checkmark.shield")
                            .swipeActions {
                                Button("Remove", role: .destructive) {
                                    model.settings.trustedDevices.removeAll { $0.id == device.id }
                                }
                            }
                    }
                } header: {
                    Text("Without asking")
                } footer: {
                    Text(model.settings.trustedDevices.isEmpty
                         ? "To trust a device, choose Accept & Always Trust when it sends you something."
                         : "Swipe a device to stop trusting it. Devices are recognized by name and type, so use this on private Wi-Fi.")
                }

                Section {
                    Picker("Copy Automatically", selection: $model.settings.autoCopy) {
                        Text("Trusted Devices").tag(Settings.AutoCopy.trusted)
                        Text("Always").tag(Settings.AutoCopy.always)
                        Text("Off").tag(Settings.AutoCopy.off)
                    }
                    Toggle("Skip Passwords", isOn: $model.settings.skipSensitiveText)
                } header: {
                    Text("Received text and links")
                } footer: {
                    Text("Text that Android marks as sensitive is never copied by itself while Skip Passwords is on.")
                }

                Section("Alerts") {
                    Toggle("Sounds", isOn: $model.settings.sounds)
                    Toggle("Haptics", isOn: $model.settings.haptics)
                    if model.settings.sounds || model.settings.haptics {
                        Menu("Try One") {
                            ForEach(Feedback.allCases, id: \.self) { feedback in
                                Button(feedback.rawValue.capitalized) { feedback.play(model.settings) }
                            }
                        }
                    }
                    Toggle("Notifications", isOn: $model.settings.notifications)
                    if model.settings.notifications {
                        switch model.permissions.notifications {
                        case .denied: AccessOffRow(what: "Notifications")
                        case .notAsked: Button("Allow Notifications") { Task { await model.permissions.askForNotifications() } }
                        case .allowed: EmptyView()
                        }
                    }
                }

                Section {
                    Picker("Appearance", selection: $model.settings.appearance) {
                        Text("System").tag(Settings.Appearance.system)
                        Text("Light").tag(Settings.Appearance.light)
                        Text("Dark").tag(Settings.Appearance.dark)
                    }
                    Button("Show Introduction Again") { model.settings.didOnboard = false }
                        .disabled(model.isBusy)
                } footer: {
                    Text("Version \(Bundle.main.version)")
                }
            }
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
        }
        .onAppear { name = model.settings.deviceName }
        .onDisappear(perform: saveName)
    }

    private func saveName() {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty { model.settings.deviceName = trimmed }
        name = model.settings.deviceName
    }
}

struct AccessOffRow: View {
    @Environment(\.openURL) private var openURL
    let what: String

    var body: some View {
        LabeledContent {
            Button("Open Settings") { openURL(URL(string: UIApplication.openSettingsURLString)!) }.buttonStyle(.borderless)
        } label: {
            Label("\(what) access is off", systemImage: "exclamationmark.triangle.fill").foregroundStyle(.orange)
        }
    }
}

extension Bundle {
    var version: String {
        let info = infoDictionary ?? [:]
        return "\(info["CFBundleShortVersionString"] ?? "?") (\(info["CFBundleVersion"] ?? "?"))"
    }
}
