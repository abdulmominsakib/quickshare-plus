<div align="center">
  <img src="assets/brand/logo.svg" alt="QuickShare+ Logo" width="96" height="96" />

  <h1>QuickShare+</h1>

  <p>
    <strong>Quick Share for Mac and Windows, plus Android USB file transfer.</strong><br />
    Built from the ground up with Rust, Tauri v2, and React 19.
  </p>

  <p>
    <a href="https://github.com/abdulmominsakib/quickshare-plus/releases/latest">
      <img src="https://img.shields.io/github/v/release/abdulmominsakib/quickshare-plus?label=Download&color=007AFF&style=flat-square" alt="Latest Release" />
    </a>
    <img src="https://img.shields.io/badge/macOS-13.0%2B%20(Apple%20Silicon)-1C1C1E?style=flat-square&logo=apple&logoColor=white" alt="macOS 13.0+ Apple Silicon" />
    <img src="https://img.shields.io/badge/Windows-x64-0078D4?style=flat-square" alt="Windows x64" />
    <img src="https://img.shields.io/badge/Built%20with-Rust%20%2B%20Tauri%20v2-DEA584?style=flat-square&logo=rust&logoColor=black" alt="Rust + Tauri v2" />
    <img src="https://img.shields.io/badge/License-MIT-34C759?style=flat-square" alt="MIT License" />
  </p>

  <p>
    <a href="https://github.com/abdulmominsakib/quickshare-plus/releases/latest"><strong>Download for Mac or Windows</strong></a>
    &nbsp;·&nbsp;
    <a href="#features">Features</a>
    &nbsp;·&nbsp;
    <a href="#screenshots">Screenshots</a>
    &nbsp;·&nbsp;
    <a href="#architecture">Architecture</a>
    &nbsp;·&nbsp;
    <a href="#building-from-source">Build from Source</a>
  </p>
</div>

---

## Overview

**QuickShare+** brings **Google Quick Share** (over local Wi-Fi) and **Android USB** transfers to macOS and Windows. Send and receive unlimited files, nested folders, links, and clipboard text with end-to-end encryption: between a Mac and a PC, or with any Android phone that has Quick Share. It lives in the menu bar on Mac and the taskbar on Windows, and opens into a full window when you need one.

## Features

- **High-Throughput Rust Transfer Pipeline** — Pipelined async `512 KiB` disk I/O, bounded channels, hardware-friendly RustCrypto AES-256-CBC + HMAC-SHA256 encryption, and `2 MiB` tuned TCP buffers (`TCP_NODELAY`) for fast LAN transfers.
- **Unlimited Files & Nested Folders** — Drag and drop any number of files or deeply nested directories while preserving folder hierarchy, with built-in path-traversal protection.
- **Instant Text & URL Payloads** — Send and receive `http`/`https` links and clipboard text directly, with automatic clipboard copy for Trusted & QR-paired devices (skipping sensitive items), one-click copy/open, and a global Send Clipboard shortcut (`⌥⌘C` on Mac, `Win+Alt+C` on Windows).
- **USB Photo Import** *(next release)* — Browse the photos and videos on a connected phone as thumbnails and import only the ones you don't have yet, with their original dates.
- **Receive Rules** *(next release)* — Optionally sort received files into **Photos**, **Videos**, **Audio** and **Documents**, and give each trusted device its own folder.
- **Retry & Send Again** *(next release)* — A send that fails stays in Activity with a **Retry** button, and anything you sent before can be sent again in one click.
- **End-to-End Encryption & Trusted Devices** — UKEY2 P-256 ECDH key exchange with 4-digit PIN verification by default, plus opt-in cryptographic Trusted Device pinning for instant future transfers.
- **Send & Receive QR Pairing** — Full `https://quickshare.google/qrcode#key=...` QR code pairing to connect directly over Wi-Fi without relying on Bluetooth discovery.
- **Android USB Storage Browser** — Built-in ADB file browser (pull, push, create folder, delete, live storage meter) alongside USB hardware detection.
- **Send from Anywhere** — Use the Share menu on Mac, or right-click a file or folder in Explorer and choose **Send with QuickShare+** on Windows.
- **Menu Bar / Taskbar Popover & Full Window** — Lives quietly in the macOS menu bar or Windows taskbar with live transfer progress and expands into a full workspace with Light, Dark, and System themes.
- **Built-in Updates** — An **Update** button appears when a new version is released; one click downloads it, verifies its signature, and restarts. It never interrupts a running transfer.
- **Connection Doctor** — Built-in live diagnostics for local network interfaces, TCP listener status, mDNS service discovery, download storage, and ADB readiness.

## Screenshots

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshots/01-popover-receive-dark.png" alt="Menu Bar Popover - Receive (Dark)" />
      <br /><sub><strong>Menu Bar Popover</strong> — Quick visibility controls &amp; QR pairing</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshots/02-popover-transferring.png" alt="Live Transfer Progress" />
      <br /><sub><strong>Live Transfer</strong> — Real-time throughput &amp; menu bar progress</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshots/03-popover-incoming-pin.png" alt="Incoming Transfer PIN Verification" />
      <br /><sub><strong>PIN Verification</strong> — 4-digit UKEY2 PIN with one-click Trust</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshots/04-popover-send-qr.png" alt="QR Code Pairing" />
      <br /><sub><strong>QR Pairing</strong> — Direct Wi-Fi pairing via Quick Share QR</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshots/06-full-window-send-light.png" alt="Full Window Send (Light)" />
      <br /><sub><strong>Full Window (Light)</strong> — Drag &amp; drop files, folders, or text</sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshots/07-full-window-doctor-dark.png" alt="Connection Doctor (Dark)" />
      <br /><sub><strong>Connection Doctor</strong> — Live mDNS, TCP, storage, and USB diagnostics</sub>
    </td>
  </tr>
</table>

## Installation

Both downloads are on the [**Latest Release**](https://github.com/abdulmominsakib/quickshare-plus/releases/latest) page.

### macOS

1. Download the signed and Apple-notarized DMG (`QuickShare+_<version>_aarch64.dmg`).
2. Open the `.dmg` and drag **QuickShare+** into your **Applications** folder.
3. Launch **QuickShare+** and allow **Local Network** access when prompted so mDNS discovery and LAN transfers can operate.

### Windows

1. Download and run the installer (`QuickShare+_<version>_x64-setup.exe`).
2. Launch **QuickShare+** and find it in the taskbar tray. If devices don't show up, make sure Windows Firewall allows it on your network.

### Requirements

- **Mac:** macOS 13.0 (Ventura) or later on **Apple Silicon** (`aarch64`). Intel Macs can [build from source](#creating-a-macos-release-build).
- **Windows:** a 64-bit (x64) PC
- Both devices on the same local network
- *(Optional)* `adb` for the Android USB storage browser:
  ```bash
  brew install android-platform-tools         # macOS
  winget install Google.PlatformTools         # Windows
  ```

## Architecture

QuickShare+ is organized as a Cargo workspace paired with a React + TypeScript frontend:

| Path | Description |
| :--- | :--- |
| [`crates/qsp-core`](crates/qsp-core) | Pure-Rust Quick Share LAN protocol engine: mDNS discovery (`mdns-sd`), Protobuf framing (`prost`), UKEY2 P-256 ECDH, SecureMessage AES-256-CBC + HMAC-SHA256, QR pairing, path-traversal safety, and ADB/USB bridge. |
| [`src-tauri`](src-tauri) | Tauri v2 desktop host for macOS and Windows, menu-bar / taskbar tray & native window effects, persistent settings/history/trusted-device stores, and IPC commands. |
| [`src`](src) | React 19 + TypeScript + Tailwind CSS v4 interface for both the popover and full desktop window. |

## Building from Source

### Prerequisites

- [Rust](https://rustup.rs/) (stable toolchain)
- [Node.js](https://nodejs.org/) (v20+) & [pnpm](https://pnpm.io/)
- Xcode Command Line Tools (`xcode-select --install`)

### Development & Testing

```bash
# Install frontend dependencies
pnpm install

# Run the app in development mode
pnpm tauri dev

# Run unit & end-to-end loopback protocol tests
cargo test --workspace --release -- --nocapture

# Lint the Rust workspace
cargo clippy --workspace --all-targets -- -D warnings

# Typecheck and build the frontend
pnpm build
```

### Creating a macOS Release Build

```bash
# Build local .app and .dmg bundles
pnpm tauri build --bundles app,dmg
```

To build the app together with its Share Extension for a specific processor:

```bash
pnpm build:mac arm64       # Apple Silicon
pnpm build:mac intel       # Intel
pnpm build:mac universal   # both in one app
```

## License

QuickShare+ is released under the **MIT License**.
