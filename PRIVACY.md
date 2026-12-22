# Privacy Policy — QuickShare+

**Effective Date:** December 21, 2026

QuickShare+ is a local-network and wired-USB file transfer utility built for Windows and macOS. Your privacy is fundamental to how QuickShare+ is designed.

## Data Collection

QuickShare+ **does not collect, store, sell, or transmit** any personal data, telemetry, analytics, crash reports, advertising identifiers, or usage tracking to external servers or third parties. The only request the app makes to the internet on its own is the update check described below.

## How QuickShare+ Operates

- **Local Network (LAN / Wi-Fi) Transfers:** QuickShare+ discovers nearby Quick Share devices using local mDNS (`_FC9F5ED42C8A._tcp.local.`) and transfers files, folders, links, and clipboard text directly peer-to-peer over your local network using end-to-end encryption (UKEY2 P-256 ECDH + AES-256-CBC + HMAC-SHA256). No transfer data leaves your local network.
- **Wired USB Transfers:** When you use the optional USB browser, QuickShare+ communicates directly with your locally connected Android device via ADB.
- **Local Storage:** Application preferences, trusted device fingerprints, and local transfer history are stored strictly on your device inside your user profile directory (`%APPDATA%` / local app data) and can be cleared at any time from within the app.
- **Update Checks:** The version downloaded from GitHub asks GitHub Releases (`github.com`) whether a newer version exists, shortly after launch and a few times a day. As with any web request, GitHub sees your IP address; no identifiers, device details, or transfer data are sent. You can turn this off in Settings with **Check for Updates Automatically**. The Microsoft Store version is updated by the Store and does not make these checks.
- **Clipboard Access:** Clipboard contents are read or written only when you explicitly send clipboard text, click Copy, or enable Auto-copy Received Text in Settings.

## Contact

If you have any questions about this Privacy Policy, please open an issue at:
https://github.com/abdulmominsakib/quickshare-plus/issues
