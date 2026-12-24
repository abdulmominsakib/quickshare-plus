import SwiftUI

/// Nearby devices as tiles, in the app and in the share menu.
struct DeviceGrid: View {
    let devices: [Device]
    let send: (Device) -> Void

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 88), spacing: 12, alignment: .top)], spacing: 20) {
            ForEach(devices) { device in
                Button { send(device) } label: {
                    VStack(spacing: 8) {
                        Image(systemName: device.symbol)
                            .font(.title)
                            .foregroundStyle(.tint)
                            .frame(width: 68, height: 68)
                            .background(.tint.opacity(0.12), in: .circle)
                        Text(device.name)
                            .font(.footnote)
                            .foregroundStyle(Color.primary)
                            .lineLimit(2)
                            .multilineTextAlignment(.center)
                    }
                    .frame(maxWidth: .infinity)
                    .contentShape(.rect)
                }
                .accessibilityLabel(device.name)
            }
        }
        // Without this, a tap anywhere in the list row presses every tile.
        .buttonStyle(.borderless)
        .padding(.vertical, 8)
    }
}
