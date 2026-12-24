import Foundation

struct Transfer: Identifiable {
    enum State: Equatable {
        case connecting, waiting, moving(Double), done, failed(String)
        var isActive: Bool {
            switch self {
            case .done, .failed: false
            default: true
            }
        }
    }

    let id: String
    let isSending: Bool
    var title: String
    var device: String
    var pin: String?
    var text: String?
    /// What happened to the files afterwards, such as "Saved to Photos".
    var note: String?
    var state = State.connecting

    var isFailed: Bool { if case .failed = state { true } else { false } }

    var status: String {
        switch state {
        case .connecting: "Connecting to \(device)…"
        case .waiting: "Accept on \(device)" + (pin.map { " · PIN \($0)" } ?? "")
        case .moving(let f): "\(device) · \(f.formatted(.percent.precision(.fractionLength(0))))"
        case .done: (isSending ? "Sent to \(device)" : "From \(device)") + (note.map { " · \($0)" } ?? "")
        case .failed(let why): why
        }
    }
}

/// What is being sent.
enum Payload {
    case files([URL])
    case text(String, isLink: Bool)

    var title: String {
        switch self {
        case .files(let files): files.count == 1 ? files[0].lastPathComponent : "\(files.count) files"
        case .text(let text, _): text
        }
    }
}
