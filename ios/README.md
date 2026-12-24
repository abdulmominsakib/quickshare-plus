# iOS app

Native SwiftUI app that sends and receives files with Android phones, PCs and Macs over Wi-Fi.
It uses the same Rust engine as the desktop app (`crates/qsp-core`) through a small C interface
(`crates/qsp-ios`).

## Run it

1. Install the Rust targets: `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`
2. For a real iPhone, create `ios/Local.xcconfig` with `DEVELOPMENT_TEAM = <your team ID>`.
3. Open `ios/QuickSharePlus.xcodeproj` and run. Xcode builds the Rust engine itself.

The app name and bundle ID are set once, in `Config.xcconfig`. The share menu extension and the App
Group take their IDs from it: `<bundle ID>.share` and `group.<bundle ID>`.

## Folders

- `App/` is the app: sending, receiving, settings, Connection Health and the introduction.
- `ShareMenu/` is the extension behind Share in other apps. It runs its own engine and sends without
  opening the app.
- `Shared/` is in both. Settings are stored in the App Group so the extension sees them.

## How it differs from the desktop app

- **Discovery** uses Apple's Bonjour API (`Bonjour.swift`). A private mDNS stack would need Apple's
  multicast entitlement on iOS.
- **Receiving** works only while the app is open, because iOS suspends it in the background. The
  engine stops when the app leaves the screen and starts again when it returns.
- **A running transfer** continues when you leave the app, for as long as iOS allows (about 30
  seconds). A notification says whether it finished.
- **Received photos and videos** are also added to the photo library, unless that is turned off.
- **Sounds** are the desktop app's, from `src-tauri/sounds`.
- **Some Android phones** only become visible after a Bluetooth signal iOS apps can't send. The QR
  code is the way to reach those.
