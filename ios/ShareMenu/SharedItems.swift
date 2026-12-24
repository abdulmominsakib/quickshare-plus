import Foundation
import UniformTypeIdentifiers

/// Reads what another app shared: files if there are any, else a link, else text.
enum SharedItems {
    struct Failure: LocalizedError { let errorDescription: String? }

    static func load(_ providers: [NSItemProvider]) async throws -> Payload {
        var files: [URL] = []
        for provider in providers {
            if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                files.append(try await fileFromURL(provider))
            } else if let type = dataType(provider) {
                files.append(try await copyOfFile(provider, type: type))
            }
        }
        if !files.isEmpty { return .files(files) }
        for provider in providers where provider.canLoadObject(ofClass: URL.self) {
            if let url = try await object(provider, URL.self) { return .text(url.absoluteString, isLink: true) }
        }
        for provider in providers where provider.canLoadObject(ofClass: String.self) {
            if let text = try await object(provider, String.self), !text.isEmpty { return .text(text, isLink: false) }
        }
        throw Failure(errorDescription: "QuickShare Plus can’t send this kind of item.")
    }

    /// The type to ask for, or `nil` for links and text. JPEG wins over HEIC, which many PCs can't open.
    private static func dataType(_ provider: NSItemProvider) -> UTType? {
        let types = provider.registeredTypeIdentifiers.compactMap { UTType($0) }
            .filter { $0.conforms(to: .data) && !$0.conforms(to: .url) && !$0.conforms(to: .text) }
        guard let first = types.first else { return nil }
        return first.conforms(to: .heic) || first.conforms(to: .heif) ? types.first { $0.conforms(to: .jpeg) } ?? first : first
    }

    /// Copies the file while the system still keeps it. It is never read into memory, which is scarce here.
    private static func copyOfFile(_ provider: NSItemProvider, type: UTType) async throws -> URL {
        try await withCheckedThrowingContinuation { done in
            provider.loadFileRepresentation(forTypeIdentifier: type.identifier) { url, error in
                done.resume(with: Result {
                    guard let url else { throw error ?? Failure(errorDescription: "Couldn’t open the file.") }
                    return try Staging.copy(url)
                })
            }
        }
    }

    private static func fileFromURL(_ provider: NSItemProvider) async throws -> URL {
        guard let url = try await object(provider, URL.self) else { throw Failure(errorDescription: "Couldn’t open the file.") }
        return try await Staging.files([url])[0]
    }

    private static func object<T: _ObjectiveCBridgeable>(_ provider: NSItemProvider, _ type: T.Type) async throws -> T?
    where T._ObjectiveCType: NSItemProviderReading {
        try await withCheckedThrowingContinuation { done in
            _ = provider.loadObject(ofClass: type) { value, error in
                if let error { done.resume(throwing: error) } else { done.resume(returning: value) }
            }
        }
    }
}
