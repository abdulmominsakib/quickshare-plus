import AudioToolbox
import UIKit

/// The desktop app's sounds, each with a matching vibration.
@MainActor
enum Feedback: String, CaseIterable {
    case incoming, sent, received, failed, copied

    private static var loaded: [Feedback: SystemSoundID] = [:]

    func play(_ settings: Settings) {
        if settings.sounds { playSound() }
        if settings.haptics { vibrate() }
    }

    /// A system sound, so it follows the ringer volume and the silent switch.
    private func playSound() {
        if Self.loaded[self] == nil, let url = Bundle.main.url(forResource: rawValue, withExtension: "wav") {
            var id: SystemSoundID = 0
            if AudioServicesCreateSystemSoundID(url as CFURL, &id) == kAudioServicesNoError { Self.loaded[self] = id }
        }
        if let id = Self.loaded[self] { AudioServicesPlaySystemSound(id) }
    }

    private func vibrate() {
        switch self {
        case .incoming: UINotificationFeedbackGenerator().notificationOccurred(.warning)
        case .sent, .received: UINotificationFeedbackGenerator().notificationOccurred(.success)
        case .failed: UINotificationFeedbackGenerator().notificationOccurred(.error)
        case .copied: UIImpactFeedbackGenerator(style: .light).impactOccurred()
        }
    }
}
