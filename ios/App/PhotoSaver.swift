import Photos
import UniformTypeIdentifiers

enum PhotoSaver {
    struct Failure: LocalizedError { let errorDescription: String? }

    static func isMedia(_ file: URL) -> Bool { resourceType(of: file) != nil }

    private static func resourceType(of file: URL) -> PHAssetResourceType? {
        guard let type = UTType(filenameExtension: file.pathExtension) else { return nil }
        if type.conforms(to: .image) { return .photo }
        return type.conforms(to: .movie) ? .video : nil
    }

    /// Copies photos and videos into the library and returns the ones that were saved. One file
    /// that Photos can't read doesn't stop the rest. Asks for access the first time.
    static func save(_ files: [URL]) async throws -> [URL] {
        let access = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
        guard access == .authorized || access == .limited else {
            throw Failure(errorDescription: "Photos access is off")
        }
        var saved: [URL] = []
        for file in files {
            guard let type = resourceType(of: file) else { continue }
            do {
                try await PHPhotoLibrary.shared().performChanges {
                    PHAssetCreationRequest.forAsset().addResource(with: type, fileURL: file, options: nil)
                }
                saved.append(file)
            } catch {
                print("Photos refused \(file.lastPathComponent): \(error)")
            }
        }
        return saved
    }
}
