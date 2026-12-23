export type DeviceType = "unknown" | "phone" | "tablet" | "laptop";
export type VisibilityMode = "everyone" | "trusted_only" | "paused";
export type AppearanceMode = "system" | "light" | "dark";
export type AutoCopyMode = "trusted_only" | "always" | "off";
export type TextKind = "plain" | "url" | "address" | "phone_number";
export type TransferDirection = "inbound" | "outbound";

export type TrayActivityState =
  | { kind: "idle" }
  | { kind: "paused" }
  | { kind: "discovering"; label: string }
  | { kind: "pending_incoming"; count: number }
  | { kind: "transferring"; percent: number; label: string }
  | { kind: "usb_busy"; label: string }
  | { kind: "flash"; label: string };

export interface RemoteDeviceInfo {
  id: string;
  name: string;
  deviceType: DeviceType;
  addresses: string[];
  port: number;
  qrPaired: boolean;
  fingerprint?: string | null;
}

export interface IncomingFileMeta {
  name: string;
  size: number;
  mimeType: string;
  destinationPath?: string | null;
}

export interface IncomingTextMeta {
  kind: TextKind;
  title: string;
  size: number;
  isSensitive?: boolean;
}

export interface TransferRequest {
  transferId: string;
  device: RemoteDeviceInfo;
  pinCode: string;
  files: IncomingFileMeta[];
  text?: IncomingTextMeta | null;
  totalBytes: number;
  peerFingerprint: string;
  qrVerified: boolean;
  trusted: boolean;
}

export interface TransferProgress {
  transferId: string;
  direction: TransferDirection;
  bytesTransferred: number;
  totalBytes: number;
  instantBps: number;
  averageBps: number;
  etaSeconds?: number | null;
  currentFile?: string | null;
  completedFiles: number;
  totalFiles: number;
}

export interface CompletedTransfer {
  transferId: string;
  direction: TransferDirection;
  deviceName: string;
  deviceType: DeviceType;
  savedPaths: string[];
  textContent?: string | null;
  textKind?: TextKind | null;
  textIsSensitive?: boolean;
  qrVerified?: boolean;
  autoCopied?: boolean;
  totalBytes: number;
  averageBps: number;
  durationMs: number;
  peerFingerprint: string;
}

export interface TrustedDevice {
  fingerprint: string;
  name: string;
  deviceType: DeviceType;
  addedAt: string;
}

export interface HistoryEntry {
  id: string;
  direction: "inbound" | "outbound" | "usb";
  deviceName: string;
  deviceType: DeviceType;
  fileNames: string[];
  savedPaths: string[];
  textContent?: string | null;
  textKind?: TextKind | null;
  autoCopied?: boolean;
  totalBytes: number;
  averageBps: number;
  durationMs: number;
  peerFingerprint?: string | null;
  timestamp: string;
  /** Why a send failed; absent when it completed. */
  error?: string | null;
}

export interface ResendResult {
  /** "review": finish it on the Send screen, starting from `paths` or `text`. */
  status: "sent" | "review";
  transferId?: string | null;
  deviceName: string;
  paths: string[];
  text?: string | null;
  message: string;
}

export interface CompletionBanner {
  id: string;
  title: string;
  subtitle: string;
  deviceName: string;
  deviceType: DeviceType;
  savedPaths: string[];
  textContent?: string | null;
  textKind?: TextKind | null;
  textIsSensitive: boolean;
  autoCopied: boolean;
  thumbnailDataUrl?: string | null;
  mediaKind: "photo" | "video" | "audio" | "pdf" | "archive" | "url" | "text" | "file";
  itemCount: number;
}

export interface AppSettings {
  deviceName: string;
  downloadDir: string;
  visibility: VisibilityMode;
  /** Mode "Resume" returns to after a pause; maintained by the backend. */
  resumeVisibility?: VisibilityMode;
  autoAcceptTrusted: boolean;
  autoAcceptQr: boolean;
  notificationsEnabled: boolean;
  soundEnabled: boolean;
  showInDock: boolean;
  autoCheckUpdates: boolean;
  sortByType: boolean;
  trustedDeviceFolders: boolean;
  appearance: AppearanceMode;
  favoriteDeviceIds: string[];
  autoCopyClipboard: AutoCopyMode;
  skipSensitiveClipboard: boolean;
  clipboardShortcutEnabled: boolean;
  lastTextTargetId?: string | null;
}

export interface UpdateStatus {
  /** False when something else updates the app (Microsoft Store). */
  supported: boolean;
  currentVersion: string;
  phase:
    | "idle"
    | "checking"
    | "up_to_date"
    | "available"
    | "downloading"
    | "waiting"
    | "installing";
  /** The newer version, once one is known. */
  version: string | null;
  percent: number;
  error: string | null;
}

export interface QuickClipboardResult {
  status: "sent" | "needs_target" | "no_devices" | "empty";
  transferId?: string | null;
  deviceName?: string | null;
  text?: string | null;
  message: string;
}

export interface AppStateSnapshot {
  settings: AppSettings;
  listenPort: number;
  endpointId: string;
  trustedDevices: TrustedDevice[];
  history: HistoryEntry[];
  platform?: string;
}

export interface StagedSelectionInfo {
  /** What the user picked (files and folders). Send these so folders keep their structure. */
  roots: string[];
  /** Every file inside `roots`, for display. */
  paths: string[];
  fileCount: number;
  totalBytes: number;
  skippedSymlinks: number;
  skippedUnreadable: number;
}

export interface SendQrSession {
  qrUrl: string;
  advertisingTokenHex: string;
}

export interface QrPairingResult {
  url: string;
  advertisingTokenHex: string;
  peerFingerprint: string;
}

export interface DoctorCheck {
  id: string;
  label: string;
  status: "ok" | "warn" | "error";
  detail: string;
}

export interface DoctorReport {
  checkedAt: string;
  deviceName: string;
  endpointId: string;
  listenPort: number;
  visibility: VisibilityMode;
  mdnsActive: boolean;
  localIps: string[];
  downloadDir: string;
  freeDiskBytes?: number | null;
  adbAvailable: boolean;
  adbPath?: string | null;
  checks: DoctorCheck[];
}

export interface UsbDeviceInfo {
  serial: string;
  model: string;
  state: string;
  transport: string;
  androidVersion?: string | null;
  batteryLevel?: number | null;
  totalBytes?: number | null;
  freeBytes?: number | null;
}

export interface UsbScanResult {
  adbAvailable: boolean;
  adbPath?: string | null;
  devices: UsbDeviceInfo[];
}

export interface UsbEntry {
  name: string;
  path: string;
  isDir: boolean;
  size: number;
  modified: string;
}

export interface UsbMediaEntry {
  name: string;
  path: string;
  isVideo: boolean;
  size: number;
  /** Seconds since 1970. */
  modified: number;
  imported: boolean;
}

export interface UsbImportResult {
  imported: number;
  failed: number;
  canceled: boolean;
  totalBytes: number;
  folder: string;
}

export interface UsbTransferResult {
  filesTransferred: number;
  totalBytes: number;
  durationMs: number;
  averageBps: number;
  savedPaths: string[];
}

export type QspEvent =
  | { type: "device_found"; device: RemoteDeviceInfo }
  | { type: "device_lost"; id: string }
  | { type: "incoming_request"; request: TransferRequest }
  | { type: "outbound_connected"; transfer_id: string; pin_code: string; peer_fingerprint: string }
  | { type: "transfer_accepted"; transfer_id: string; direction: TransferDirection }
  | { type: "transfer_progress"; progress: TransferProgress }
  | { type: "transfer_completed"; completed: CompletedTransfer }
  | { type: "transfer_failed"; transfer_id: string; direction: TransferDirection; error: string }
  | { type: "status_changed"; visibility: VisibilityMode; mdns_active: boolean; listen_port: number };
