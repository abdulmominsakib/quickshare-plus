import AppKit
import Foundation
import UniformTypeIdentifiers

private struct ShareHandoffPayload: Encodable {
    let files: [String]
    let text: String?
}

@objc(ShareViewController)
final class ShareViewController: NSViewController {
    private var didStart = false

    override func loadView() {
        // Minimal empty view; the extension hands off immediately to QuickShare+.
        self.view = NSView(frame: NSRect(x: 0, y: 0, width: 1, height: 1))
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        guard !didStart else { return }
        didStart = true
        processShareItems()
    }

    private func processShareItems() {
        guard let context = self.extensionContext,
              let inputItems = context.inputItems as? [NSExtensionItem] else {
            finish()
            return
        }

        let providers = inputItems.flatMap { $0.attachments ?? [] }
        guard !providers.isEmpty else {
            finish()
            return
        }

        let handoffDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("QuickSharePlusHandoff", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)

        let lock = NSLock()
        var filePaths: [String] = []
        var textPieces: [String] = []
        let group = DispatchGroup()

        for provider in providers {
            if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                group.enter()
                provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier, options: nil) { item, _ in
                    defer { group.leave() }
                    if let url = Self.extractURL(from: item), url.isFileURL {
                        let resolved = Self.resolveFilePath(url: url, handoffDir: handoffDir)
                        lock.lock()
                        filePaths.append(resolved)
                        lock.unlock()
                    }
                }
            } else if provider.hasItemConformingToTypeIdentifier(UTType.url.identifier) {
                group.enter()
                provider.loadItem(forTypeIdentifier: UTType.url.identifier, options: nil) { item, _ in
                    defer { group.leave() }
                    if let url = Self.extractURL(from: item) {
                        lock.lock()
                        if url.isFileURL {
                            filePaths.append(Self.resolveFilePath(url: url, handoffDir: handoffDir))
                        } else {
                            textPieces.append(url.absoluteString)
                        }
                        lock.unlock()
                    }
                }
            } else if provider.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) {
                group.enter()
                provider.loadItem(forTypeIdentifier: UTType.plainText.identifier, options: nil) { item, _ in
                    defer { group.leave() }
                    if let str = Self.extractText(from: item), !str.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        lock.lock()
                        textPieces.append(str)
                        lock.unlock()
                    }
                }
            } else if provider.hasItemConformingToTypeIdentifier(UTType.image.identifier) {
                group.enter()
                provider.loadItem(forTypeIdentifier: UTType.image.identifier, options: nil) { item, _ in
                    defer { group.leave() }
                    if let saved = Self.saveImageItem(item, handoffDir: handoffDir) {
                        lock.lock()
                        filePaths.append(saved)
                        lock.unlock()
                    }
                }
            }
        }

        group.notify(queue: .main) { [weak self] in
            guard let self else { return }
            let uniqueFiles = Self.deduplicate(filePaths)
            let combinedText = textPieces.isEmpty ? nil : textPieces.joined(separator: "\n")

            if !uniqueFiles.isEmpty || combinedText != nil {
                self.dispatchToMainApp(files: uniqueFiles, text: combinedText)
            }
            self.finish()
        }
    }

    private func dispatchToMainApp(files: [String], text: String?) {
        let payload = ShareHandoffPayload(files: files, text: text)
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("QuickSharePlusHandoff", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)

        let payloadFile = dir.appendingPathComponent("handoff-\(UUID().uuidString).json")
        if let data = try? JSONEncoder().encode(payload) {
            try? data.write(to: payloadFile, options: .atomic)
        }

        var components = URLComponents()
        components.scheme = "quickshareplus"
        components.host = "share"
        components.queryItems = [
            URLQueryItem(name: "handoff", value: payloadFile.path)
        ]

        if let url = components.url {
            if !NSWorkspace.shared.open(url) {
                self.extensionContext?.open(url, completionHandler: nil)
            }
        }
    }

    private func finish() {
        self.extensionContext?.completeRequest(returningItems: nil, completionHandler: nil)
    }

    private static func extractURL(from item: NSSecureCoding?) -> URL? {
        if let url = item as? URL {
            return url
        }
        if let data = item as? Data {
            return URL(dataRepresentation: data, relativeTo: nil)
        }
        if let str = item as? String {
            return URL(string: str)
        }
        return nil
    }

    private static func extractText(from item: NSSecureCoding?) -> String? {
        if let str = item as? String {
            return str
        }
        if let data = item as? Data {
            return String(data: data, encoding: .utf8)
        }
        return nil
    }

    /// Finder file URLs live at their real path on disk, which the unsandboxed host app
    /// can read directly. If an app hands us a temporary/ephemeral file inside the
    /// sandbox temp directory, copy it into our handoff folder so it survives `completeRequest`.
    private static func resolveFilePath(url: URL, handoffDir: URL) -> String {
        let path = url.path
        let tempRoot = FileManager.default.temporaryDirectory.path
        if path.hasPrefix(tempRoot) || path.contains("/T/com.apple.") {
            do {
                try FileManager.default.createDirectory(at: handoffDir, withIntermediateDirectories: true)
                let dest = handoffDir.appendingPathComponent(url.lastPathComponent)
                if FileManager.default.fileExists(atPath: dest.path) {
                    try FileManager.default.removeItem(at: dest)
                }
                try FileManager.default.copyItem(at: url, to: dest)
                return dest.path
            } catch {
                return path
            }
        }
        return path
    }

    private static func saveImageItem(_ item: NSSecureCoding?, handoffDir: URL) -> String? {
        if let url = item as? URL, url.isFileURL {
            return resolveFilePath(url: url, handoffDir: handoffDir)
        }
        var pngData: Data?
        if let image = item as? NSImage,
           let tiff = image.tiffRepresentation,
           let rep = NSBitmapImageRep(data: tiff) {
            pngData = rep.representation(using: .png, properties: [:])
        } else if let data = item as? Data {
            pngData = data
        }
        guard let bytes = pngData else { return nil }
        do {
            try FileManager.default.createDirectory(at: handoffDir, withIntermediateDirectories: true)
            let dest = handoffDir.appendingPathComponent("Shared-Image-\(UUID().uuidString.prefix(6)).png")
            try bytes.write(to: dest, options: .atomic)
            return dest.path
        } catch {
            return nil
        }
    }

    private static func deduplicate(_ items: [String]) -> [String] {
        var seen = Set<String>()
        var result: [String] = []
        for item in items where seen.insert(item).inserted {
            result.append(item)
        }
        return result
    }
}
