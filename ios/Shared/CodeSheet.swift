import CoreImage.CIFilterBuiltins
import SwiftUI

struct CodeSheet: View {
    @Environment(\.dismiss) private var dismiss
    let code: String

    var body: some View {
        NavigationStack {
            VStack(spacing: 20) {
                if let image = Self.image(code) {
                    Image(uiImage: image).interpolation(.none).resizable().scaledToFit()
                        .frame(maxWidth: 260).padding(20)
                        .background(.white, in: .rect(cornerRadius: 20))
                        .accessibilityLabel("Code to scan with an Android phone")
                }
                Text("Scan this with the Android phone’s camera").font(.headline)
                Text("Sending starts by itself once the phone connects.").foregroundStyle(.secondary)
            }
            .multilineTextAlignment(.center)
            .padding()
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } } }
        }
    }

    private static func image(_ text: String) -> UIImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        return filter.outputImage
            .flatMap { CIContext().createCGImage($0, from: $0.extent) }
            .map { UIImage(cgImage: $0) }
    }
}
