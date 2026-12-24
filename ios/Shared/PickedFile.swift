import CoreTransferable
import PhotosUI
import SwiftUI

/// A photo or video copied out of the library, because the library's own copy is temporary.
struct PickedFile: Transferable {
    let url: URL

    static var transferRepresentation: some TransferRepresentation {
        FileRepresentation(importedContentType: .item) { PickedFile(url: try Staging.copy($0.file)) }
    }
}

enum Staging {
    static let root = FileManager.default.temporaryDirectory.appending(path: "Outgoing")

    static func clear() { try? FileManager.default.removeItem(at: root) }

    /// Each file gets its own folder, so two files with the same name can be sent together.
    static func copy(_ source: URL) throws -> URL {
        let folder = root.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let copy = folder.appending(path: source.lastPathComponent)
        try FileManager.default.copyItem(at: source, to: copy)
        return copy
    }

    static func photos(_ items: [PhotosPickerItem]) async throws -> [URL] {
        var urls: [URL] = []
        for item in items {
            if let file = try await item.loadTransferable(type: PickedFile.self) { urls.append(file.url) }
        }
        return urls
    }

    static func files(_ sources: [URL]) async throws -> [URL] {
        try await Task.detached {
            try sources.map { source in
                let scoped = source.startAccessingSecurityScopedResource()
                defer { if scoped { source.stopAccessingSecurityScopedResource() } }
                return try copy(source)
            }
        }.value
    }
}
