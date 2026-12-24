import AVFoundation
import Observation
import Photos
import UserNotifications

/// What iOS lets the app do. The user can change these in the Settings app at any time.
@MainActor @Observable
final class Permissions {
    enum Access { case notAsked, allowed, denied }

    private(set) var photos = Access.notAsked
    private(set) var notifications = Access.notAsked
    private(set) var camera = Access.notAsked

    func refresh() async {
        photos = switch PHPhotoLibrary.authorizationStatus(for: .addOnly) {
        case .notDetermined: .notAsked
        case .authorized, .limited: .allowed
        default: .denied
        }
        camera = switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .notDetermined: .notAsked
        case .authorized: .allowed
        default: .denied
        }
        notifications = switch await UNUserNotificationCenter.current().notificationSettings().authorizationStatus {
        case .notDetermined: .notAsked
        case .denied: .denied
        default: .allowed
        }
    }

    func askForPhotos() async {
        _ = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
        await refresh()
    }

    func askForNotifications() async {
        _ = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])
        await refresh()
    }
}
