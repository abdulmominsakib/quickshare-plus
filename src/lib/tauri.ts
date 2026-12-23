import { detectPlatform } from "./platform";
import type {
  AppSettings,
  AppStateSnapshot,
  CompletionBanner,
  DeviceType,
  DoctorReport,
  HistoryEntry,
  QrPairingResult,
  QspEvent,
  QuickClipboardResult,
  RemoteDeviceInfo,
  ResendResult,
  SendQrSession,
  StagedSelectionInfo,
  TextKind,
  TrayActivityState,
  TrustedDevice,
  UpdateStatus,
  UsbEntry,
  UsbImportResult,
  UsbMediaEntry,
  UsbScanResult,
  UsbTransferResult,
  VisibilityMode,
} from "../types";

export const isTauri = (): boolean =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauri()) {
    return mockInvoke<T>(cmd, args);
  }
  const { invoke: tauriInvoke } = await import("@tauri-apps/api/core");
  return tauriInvoke<T>(cmd, args);
}

export async function listenEvents(cb: (ev: QspEvent) => void): Promise<() => void> {
  if (!isTauri()) {
    return () => {};
  }
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<QspEvent>("qsp:event", (event) => {
    cb(event.payload);
  });
  return unlisten;
}

export async function listenSettingsUpdated(cb: (settings: AppSettings) => void): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<AppSettings>("qsp:settings-updated", (event) => cb(event.payload));
}

export interface ShareHandoff {
  files: string[];
  text: string | null;
}

export async function listenShareHandoff(
  cb: (payload: ShareHandoff) => void
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<ShareHandoff>("qsp:share-handoff", (event) => cb(event.payload));
}

export async function listenPrefillText(
  cb: (payload: { text: string; reason: string }) => void
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<{ text: string; reason: string }>("qsp:prefill-text", (event) =>
    cb(event.payload)
  );
}

export async function listenOutboundStarted(
  cb: (payload: { transferId: string; deviceName: string }) => void
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<{ transferId: string; deviceName: string }>("qsp:outbound-started", (event) =>
    cb(event.payload)
  );
}

export async function listenBackendToast(
  cb: (payload: { message: string; isError: boolean }) => void
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<{ message: string; isError: boolean }>("qsp:toast", (event) => cb(event.payload));
}

export async function listenDragDrop(
  onDrop: (paths: string[]) => void,
  onHover: (hovering: boolean) => void
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { getCurrentWebview } = await import("@tauri-apps/api/webview");
  const unlisten = await getCurrentWebview().onDragDropEvent((event) => {
    if (event.payload.type === "over" || event.payload.type === "enter") {
      onHover(true);
    } else if (event.payload.type === "leave") {
      onHover(false);
    } else if (event.payload.type === "drop") {
      onHover(false);
      onDrop(event.payload.paths);
    }
  });
  return unlisten;
}

export async function readClipboardText(): Promise<string> {
  if (!isTauri()) {
    try {
      return await navigator.clipboard.readText();
    } catch {
      return "";
    }
  }
  const { readText } = await import("@tauri-apps/plugin-clipboard-manager");
  return (await readText()) ?? "";
}

export async function writeClipboardText(text: string): Promise<void> {
  if (!isTauri()) {
    if (!navigator.clipboard?.writeText) {
      throw new Error("Clipboard is unavailable in this browser");
    }
    await navigator.clipboard.writeText(text);
    api.playSound("copied").catch(() => {});
    return;
  }
  const { writeText } = await import("@tauri-apps/plugin-clipboard-manager");
  await writeText(text);
  api.playSound("copied").catch(() => {});
}

export type SoundName = "incoming" | "sent" | "received" | "failed" | "copied";

export async function listenTrustedUpdated(
  cb: (devices: TrustedDevice[]) => void
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<TrustedDevice[]>("qsp:trusted-updated", (event) => cb(event.payload));
}

export async function listenAttention(
  cb: (payload: { kind: string; transferId: string }) => void
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<{ kind: string; transferId: string }>("qsp:attention", (event) =>
    cb(event.payload)
  );
}

/** Fired by the backend once `AppState` is managed and ready for IPC commands. */
export async function listenBackendReady(cb: () => void): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen("qsp:backend-ready", () => cb());
}

/** Fired by the backend right before the popover window is revealed. */
export async function listenPopoverShown(cb: () => void): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen("qsp:popover-shown", () => cb());
}

/** Fired by the backend when an inbound transfer completes and the banner updates. */
export async function listenBannerShow(
  cb: (banner: CompletionBanner) => void
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<CompletionBanner>("qsp:banner-show", (event) => cb(event.payload));
}

/** Fired by the backend whenever the update state changes. */
export async function listenUpdateStatus(cb: (status: UpdateStatus) => void): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<UpdateStatus>("qsp:update-status", (event) => cb(event.payload));
}

/** How far a USB photo import is; null once it is over. */
export async function listenUsbImportProgress(
  cb: (progress: { done: number; total: number } | null) => void
): Promise<() => void> {
  if (!isTauri()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  return listen<{ done: number; total: number } | null>("qsp:usb-import-progress", (event) =>
    cb(event.payload)
  );
}

export const api = {
  getUpdateStatus: () => invoke<UpdateStatus>("get_update_status"),
  checkForUpdates: () => invoke<UpdateStatus>("check_for_updates"),
  installUpdate: () => invoke<void>("install_update"),
  getLaunchAtLogin: () => invoke<boolean>("get_launch_at_login"),
  setLaunchAtLogin: (enabled: boolean) => invoke<boolean>("set_launch_at_login", { enabled }),
  takePendingShare: () => invoke<ShareHandoff | null>("take_pending_share"),
  quitApp: () => invoke<void>("quit_app"),
  getAppState: () => invoke<AppStateSnapshot>("get_app_state"),
  setTrayActivity: (activity: TrayActivityState) =>
    invoke<void>("set_tray_activity", { activity }),
  openFullWindow: () => invoke<void>("open_full_window"),
  hidePopover: () => invoke<void>("hide_popover"),
  updateSettings: (settings: AppSettings) =>
    invoke<AppSettings>("update_settings", { settings }),
  setVisibility: (visibility: VisibilityMode) =>
    invoke<void>("set_visibility", { visibility }),
  listDiscoveredDevices: () => invoke<RemoteDeviceInfo[]>("list_discovered_devices"),
  refreshDiscovery: () => invoke<RemoteDeviceInfo[]>("refresh_discovery"),
  inspectSelection: (paths: string[]) =>
    invoke<StagedSelectionInfo>("inspect_selection", { paths }),
  startSendFiles: (deviceId: string, paths: string[]) =>
    invoke<string>("start_send_files", { deviceId, paths }),
  resendTransfer: (historyId: string) =>
    invoke<ResendResult>("resend_transfer", { historyId }),
  startSendText: (deviceId: string, content: string, kind: TextKind) =>
    invoke<string>("start_send_text", { deviceId, content, kind }),
  quickSendClipboard: (deviceId?: string) =>
    invoke<QuickClipboardResult>("quick_send_clipboard", { deviceId }),
  cancelTransfer: (transferId: string) =>
    invoke<void>("cancel_transfer", { transferId }),
  respondIncomingTransfer: (
    transferId: string,
    accepted: boolean,
    trustPeer?: { fingerprint: string; name: string; deviceType: DeviceType }
  ) => invoke<void>("respond_incoming_transfer", { transferId, accepted, trustPeer }),
  generateSendQr: () => invoke<SendQrSession>("generate_send_qr"),
  clearSendQr: () => invoke<void>("clear_send_qr"),
  pairReceiveQr: (url: string) => invoke<QrPairingResult>("pair_receive_qr", { url }),
  clearReceiveQr: () => invoke<void>("clear_receive_qr"),
  listTrustedDevices: () => invoke<TrustedDevice[]>("list_trusted_devices"),
  removeTrustedDevice: (fingerprint: string) =>
    invoke<TrustedDevice[]>("remove_trusted_device", { fingerprint }),
  getHistory: () => invoke<HistoryEntry[]>("get_history"),
  clearHistory: () => invoke<void>("clear_history"),
  revealInFinder: (path: string) => invoke<void>("reveal_in_finder", { path }),
  revealItemsInFinder: (paths: string[]) => invoke<void>("reveal_items_in_finder", { paths }),
  openDownloadDir: () => invoke<void>("open_download_dir"),
  openPaths: (paths: string[]) => invoke<void>("open_paths", { paths }),
  copyFilesToClipboard: (paths: string[]) => invoke<void>("copy_files_to_clipboard", { paths }),
  getActiveBanner: () => invoke<CompletionBanner | null>("get_active_banner"),
  dismissBanner: () => invoke<void>("dismiss_banner"),
  openExternalUrl: (url: string) => invoke<void>("open_external_url", { url }),
  runConnectionDoctor: () => invoke<DoctorReport>("run_connection_doctor"),
  usbScanDevices: () => invoke<UsbScanResult>("usb_scan_devices"),
  usbListDir: (serial: string, path: string) =>
    invoke<UsbEntry[]>("usb_list_dir", { serial, path }),
  usbPullFiles: (serial: string, deviceName: string, remotePaths: string[]) =>
    invoke<UsbTransferResult>("usb_pull_files", { serial, deviceName, remotePaths }),
  usbPushFiles: (
    serial: string,
    deviceName: string,
    localPaths: string[],
    remoteDir: string
  ) => invoke<UsbTransferResult>("usb_push_files", { serial, deviceName, localPaths, remoteDir }),
  usbListMedia: (serial: string) => invoke<UsbMediaEntry[]>("usb_list_media", { serial }),
  usbImportMedia: (serial: string, deviceName: string, items: UsbMediaEntry[]) =>
    invoke<UsbImportResult>("usb_import_media", { serial, deviceName, items }),
  usbCancelImport: () => invoke<void>("usb_cancel_import"),
  usbMediaThumbnail: (serial: string, item: UsbMediaEntry) =>
    invoke<string | null>("usb_media_thumbnail", { serial, item }),
  usbMkdir: (serial: string, path: string) => invoke<void>("usb_mkdir", { serial, path }),
  usbDelete: (serial: string, paths: string[]) => invoke<void>("usb_delete", { serial, paths }),
  previewSound: (name: SoundName) => invoke<void>("preview_sound", { name }),
  playSound: (name: SoundName) => invoke<void>("play_sound", { name }),
  pickFiles: () => invoke<string[]>("pick_files"),
  pickFolders: () => invoke<string[]>("pick_folders"),
  pickDownloadDir: () => invoke<string | null>("pick_download_dir"),
};

// Browser preview fallback (OS-aware)
const previewIsWin = detectPlatform() === "windows";
const mockSettings: AppSettings = {
  deviceName: previewIsWin ? "Windows PC" : "Sakib's MacBook Pro",
  downloadDir: previewIsWin
    ? "C:\\Users\\Demo\\Downloads\\QuickShare+"
    : "/Users/sakib/Downloads/QuickShare+",
  visibility: "everyone",
  autoAcceptTrusted: true,
  autoAcceptQr: true,
  notificationsEnabled: true,
  soundEnabled: true,
  showInDock: false,
  autoCheckUpdates: true,
  sortByType: false,
  trustedDeviceFolders: false,
  appearance: "system",
  favoriteDeviceIds: ["pix9"],
  autoCopyClipboard: "trusted_only",
  skipSensitiveClipboard: true,
  clipboardShortcutEnabled: true,
  lastTextTargetId: "pix9",
};

const mockDevices: RemoteDeviceInfo[] = [
  {
    id: "pix9",
    name: "Pixel 9 Pro",
    deviceType: "phone",
    addresses: ["192.168.1.42:51842"],
    port: 51842,
    qrPaired: false,
  },
  {
    id: "tab9",
    name: "Galaxy Tab S9",
    deviceType: "tablet",
    addresses: ["192.168.1.78:49210"],
    port: 49210,
    qrPaired: true,
  },
];

const mockHistory: HistoryEntry[] = [
  {
    id: "h0",
    direction: "outbound",
    deviceName: "Pixel 9 Pro",
    deviceType: "phone",
    fileNames: ["Holiday Photos"],
    savedPaths: [],
    totalBytes: 0,
    averageBps: 0,
    durationMs: 0,
    timestamp: new Date(Date.now() - 90_000).toISOString(),
    error: "The other device closed the connection.",
  },
  {
    id: "h1",
    direction: "inbound",
    deviceName: "Pixel 9 Pro",
    deviceType: "phone",
    fileNames: ["IMG_2026_48MP.dng", "PXL_20261208.mp4"],
    savedPaths: ["/Users/sakib/Downloads/QuickShare+/IMG_2026_48MP.dng"],
    totalBytes: 184 * 1024 * 1024,
    averageBps: 74 * 1024 * 1024,
    durationMs: 2480,
    timestamp: new Date(Date.now() - 420_000).toISOString(),
  },
  {
    id: "h2",
    direction: "outbound",
    deviceName: "Galaxy Tab S9",
    deviceType: "tablet",
    fileNames: ["Design_Specs_v4.pdf"],
    savedPaths: ["/Users/sakib/Documents/Design_Specs_v4.pdf"],
    totalBytes: 28 * 1024 * 1024,
    averageBps: 62 * 1024 * 1024,
    durationMs: 450,
    timestamp: new Date(Date.now() - 3_600_000).toISOString(),
  },
];

function mockInvoke<T>(cmd: string, args?: Record<string, unknown>): T {
  switch (cmd) {
    case "get_update_status":
    case "check_for_updates": {
      // `?update=1` previews the "update available" state.
      const available = new URLSearchParams(window.location.search).has("update");
      return {
        supported: true,
        currentVersion: "1.6.0",
        phase: available ? "available" : cmd === "check_for_updates" ? "up_to_date" : "idle",
        version: available ? "1.7.0" : null,
        percent: 0,
        error: null,
      } satisfies UpdateStatus as T;
    }
    case "get_launch_at_login":
      return false as T;
    case "set_launch_at_login":
      return Boolean(args?.enabled) as T;
    case "get_app_state":
      return {
        settings: mockSettings,
        listenPort: 54321,
        endpointId: "Q7xP",
        trustedDevices: [
          {
            fingerprint: "qr:a1b2c3d4e5f67890",
            name: "Pixel 9 Pro",
            deviceType: "phone",
            addedAt: new Date(Date.now() - 86_400_000).toISOString(),
          },
        ],
        history: mockHistory,
        platform: detectPlatform(),
      } as T;
    case "list_discovered_devices":
    case "refresh_discovery":
      return mockDevices as T;
    case "generate_send_qr":
      return {
        qrUrl: "https://quickshare.google/qrcode#key=AAB4K9fP1s2L3m4N5o6P7q8R9s0T1u2V3w4X5y6Z7a8B9c0",
        advertisingTokenHex: "0f1e2d3c4b5a6978",
      } as T;
    case "run_connection_doctor": {
      const adbPath = previewIsWin ? "C:\\platform-tools\\adb.exe" : "/opt/homebrew/bin/adb";
      const ifaceIp = previewIsWin ? "Wi-Fi: 192.168.1.15" : "en0: 192.168.1.15";
      return {
        checkedAt: new Date().toISOString(),
        deviceName: mockSettings.deviceName,
        endpointId: "Q7xP",
        listenPort: 54321,
        visibility: "everyone",
        mdnsActive: true,
        localIps: [ifaceIp],
        downloadDir: mockSettings.downloadDir,
        freeDiskBytes: 420 * 1024 * 1024 * 1024,
        adbAvailable: true,
        adbPath,
        checks: [
          { id: "network", label: "Local Network Interfaces", status: "ok", detail: "1 active interface(s) ready" },
          { id: "tcp", label: "Quick Share TCP Listener", status: "ok", detail: "Listening on 0.0.0.0:54321" },
          { id: "mdns", label: "mDNS Service Discovery", status: "ok", detail: "Advertising _FC9F5ED42C8A._tcp.local." },
          { id: "storage", label: "Download Folder & Disk Space", status: "ok", detail: "420.00 GB free" },
          { id: "usb", label: "Android USB / ADB Bridge", status: "ok", detail: `ADB ready at ${adbPath}` },
        ],
      } as T;
    }
    case "usb_scan_devices":
      return {
        adbAvailable: true,
        adbPath: previewIsWin ? "C:\\platform-tools\\adb.exe" : "/opt/homebrew/bin/adb",
        devices: [
          {
            serial: "38121FDH3000AB",
            model: "Pixel 9 Pro",
            state: "device",
            transport: "adb",
            androidVersion: "16",
            batteryLevel: 88,
            totalBytes: 256 * 1024 * 1024 * 1024,
            freeBytes: 142 * 1024 * 1024 * 1024,
          },
        ],
      } as T;
    case "usb_list_dir":
      return [
        { name: "DCIM", path: "/sdcard/DCIM", isDir: true, size: 4096, modified: "2026-12-08 18:20" },
        { name: "Download", path: "/sdcard/Download", isDir: true, size: 4096, modified: "2026-12-08 21:05" },
        { name: "Documents", path: "/sdcard/Documents", isDir: true, size: 4096, modified: "2026-12-07 11:40" },
        { name: "Notes.pdf", path: "/sdcard/Notes.pdf", isDir: false, size: 4_820_110, modified: "2026-12-08 14:10" },
      ] as T;
    case "usb_list_media":
      return Array.from({ length: 14 }, (_, i) => ({
        name: i % 5 === 3 ? `PXL_202612${10 + i}.mp4` : `PXL_202612${10 + i}.jpg`,
        path: `/sdcard/DCIM/Camera/PXL_202612${10 + i}`,
        isVideo: i % 5 === 3,
        size: 3_400_000 + i * 210_000,
        modified: Math.floor(Date.now() / 1000) - i * 7200,
        imported: i > 8,
      })) as T;
    case "usb_import_media": {
      const items = (args?.items ?? []) as UsbMediaEntry[];
      return {
        imported: items.length,
        failed: 0,
        canceled: false,
        totalBytes: items.reduce((sum, i) => sum + i.size, 0),
        folder: "/Users/sakib/Downloads/QuickShare+/Pixel 9 Pro Photos",
      } as T;
    }
    case "usb_media_thumbnail": {
      const hue = ((args?.item as UsbMediaEntry).size / 10_000) % 360;
      const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="160" height="120"><rect width="160" height="120" fill="hsl(${hue} 55% 60%)"/></svg>`;
      return `data:image/svg+xml,${encodeURIComponent(svg)}` as T;
    }
    case "update_settings":
      return (args?.settings ?? mockSettings) as T;
    case "resend_transfer":
      return {
        status: "review",
        deviceName: "Pixel 9 Pro",
        paths: [],
        text: null,
        message: "Pixel 9 Pro isn't nearby. Open Quick Share on it, or choose another device.",
      } satisfies ResendResult as T;
    case "quick_send_clipboard":
      return {
        status: "sent",
        transferId: "mock-clip-1",
        deviceName: "Pixel 9 Pro",
        text: "https://quickshare.google",
        message: "Sending clipboard to Pixel 9 Pro",
      } as T;
    case "take_pending_share":
      return null as T;
    case "get_active_banner":
      return {
        id: "mock-banner-1",
        title: "QuickShare+ Complete",
        subtitle: "Received a photo from Pixel 9 Pro",
        deviceName: "Pixel 9 Pro",
        deviceType: "phone",
        savedPaths: ["/Users/sakib/Downloads/QuickShare+/IMG_2026_48MP.jpg"],
        textContent: null,
        textKind: null,
        textIsSensitive: false,
        autoCopied: false,
        thumbnailDataUrl: null,
        mediaKind: "photo",
        itemCount: 1,
      } as T;
    case "dismiss_banner":
    case "reveal_items_in_finder":
    case "open_download_dir":
    case "open_paths":
    case "copy_files_to_clipboard":
      return undefined as T;
    case "get_history":
      return mockHistory as T;
    default:
      return undefined as T;
  }
}
