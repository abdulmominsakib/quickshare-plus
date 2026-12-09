import { useEffect, useState } from "react";
import {
  Activity,
  ArrowDownLeft,
  ArrowUpRight,
  Check,
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  ClipboardPaste,
  Copy,
  ExternalLink,
  FilePlus2,
  FolderOpen,
  FolderPlus,
  Maximize2,
  QrCode,
  RefreshCw,
  Settings,
  ShieldCheck,
  Smartphone,
  Star,
  Trash2,
  Usb,
  X,
} from "lucide-react";
import { formatBytes, formatEta, formatRelativeTime, formatSpeed } from "../lib/format";
import { api, readClipboardText, writeClipboardText } from "../lib/tauri";
import type {
  AppearanceMode,
  AppSettings,
  AutoCopyMode,
  DoctorReport,
  HistoryEntry,
  QrPairingResult,
  RemoteDeviceInfo,
  StagedSelectionInfo,
  TextKind,
  TransferProgress,
  TransferRequest,
  TrustedDevice,
  UsbScanResult,
  VisibilityMode,
} from "../types";
import {
  CupertinoProgressRing,
  CupertinoSegmented,
  CupertinoSpinner,
  CupertinoSwitch,
} from "./CupertinoControls";
import { DeviceTypeIcon, TwoArrowLogo } from "./Logo";

export type PopoverTab = "receive" | "send" | "usb" | "activity";

interface MenuBarPopoverProps {
  settings: AppSettings;
  listenPort: number;
  devices: RemoteDeviceInfo[];
  trustedDevices: TrustedDevice[];
  history: HistoryEntry[];
  incomingRequests: TransferRequest[];
  inboundProgress: Record<string, TransferProgress>;
  stagedSelection: StagedSelectionInfo | null;
  prefillText: { text: string; nonce: number } | null;
  activeOutbound: {
    transferId: string;
    deviceName: string;
    pinCode?: string;
    progress?: TransferProgress;
    speedHistory: number[];
  } | null;
  pairedQr: QrPairingResult | null;
  isDraggingFiles: boolean;
  isScanningDevices: boolean;
  onChangeVisibility: (mode: VisibilityMode) => void;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onRemoveTrusted: (fingerprint: string) => Promise<void>;
  onRespondConsent: (req: TransferRequest, accepted: boolean, alsoTrust: boolean) => void;
  onRefreshDevices: () => Promise<void>;
  onPickFiles: () => Promise<void>;
  onPickFolders: () => Promise<void>;
  onClearStaged: () => void;
  onSendFiles: (deviceId: string) => void;
  onSendText: (deviceId: string, content: string, kind: TextKind) => void;
  onQuickSendClipboard: (deviceId?: string) => void;
  onCancelTransfer: (transferId: string) => void;
  onToggleFavorite: (deviceId: string) => void;
  onOpenSendQr: () => void;
  onOpenReceiveQr: () => void;
  onClearReceiveQr: () => void;
  onClearHistory: () => Promise<void>;
  onOpenFullWindow: () => void;
  onNotify: (msg: string, isError?: boolean) => void;
}

export function MenuBarPopover({
  settings,
  listenPort,
  devices,
  trustedDevices,
  history,
  incomingRequests,
  inboundProgress,
  stagedSelection,
  prefillText,
  activeOutbound,
  pairedQr,
  isDraggingFiles,
  isScanningDevices,
  onChangeVisibility,
  onSaveSettings,
  onRemoveTrusted,
  onRespondConsent,
  onRefreshDevices,
  onPickFiles,
  onPickFolders,
  onClearStaged,
  onSendFiles,
  onSendText,
  onQuickSendClipboard,
  onCancelTransfer,
  onToggleFavorite,
  onOpenSendQr,
  onOpenReceiveQr,
  onClearReceiveQr,
  onClearHistory,
  onOpenFullWindow,
  onNotify,
}: MenuBarPopoverProps) {
  const [tab, setTab] = useState<PopoverTab>("receive");
  const [showSettings, setShowSettings] = useState(false);
  const [settingsSub, setSettingsSub] = useState<"prefs" | "doctor">("prefs");
  const [sendMode, setSendMode] = useState<"files" | "text">("files");
  const [textDraft, setTextDraft] = useState("");
  const [usbResult, setUsbResult] = useState<UsbScanResult | null>(null);
  const [usbBusy, setUsbBusy] = useState(false);
  const [doctor, setDoctor] = useState<DoctorReport | null>(null);
  const [nameDraft, setNameDraft] = useState(settings.deviceName);
  const [confirmClear, setConfirmClear] = useState(false);

  useEffect(() => {
    setNameDraft(settings.deviceName);
  }, [settings.deviceName]);

  useEffect(() => {
    if (incomingRequests.length > 0) {
      setShowSettings(false);
      setTab("receive");
    }
  }, [incomingRequests.length]);

  useEffect(() => {
    if (stagedSelection && stagedSelection.fileCount > 0) {
      setShowSettings(false);
      setTab("send");
      setSendMode("files");
    }
  }, [stagedSelection]);

  useEffect(() => {
    if (prefillText) {
      setShowSettings(false);
      setTab("send");
      setSendMode("text");
      setTextDraft(prefillText.text);
    }
  }, [prefillText]);

  const scanUsb = async () => {
    setUsbBusy(true);
    try {
      const res = await api.usbScanDevices();
      setUsbResult(res);
    } finally {
      setUsbBusy(false);
    }
  };

  useEffect(() => {
    if (tab === "usb" && !usbResult) {
      scanUsb();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tab]);

  useEffect(() => {
    if (showSettings && settingsSub === "doctor") {
      api.runConnectionDoctor().then(setDoctor).catch(() => {});
    }
  }, [showSettings, settingsSub]);

  const inboundActive = Object.values(inboundProgress)[0] ?? null;
  const activeProgress = activeOutbound?.progress ?? inboundActive;
  const activePct = activeProgress
    ? activeProgress.totalBytes > 0
      ? Math.min(100, Math.round((activeProgress.bytesTransferred / activeProgress.totalBytes) * 100))
      : 100
    : 0;

  const isListening = settings.visibility !== "paused";
  const detectedKind: TextKind =
    textDraft.trim().startsWith("https://") || textDraft.trim().startsWith("http://")
      ? "url"
      : "plain";

  const canSend =
    !activeOutbound &&
    (sendMode === "files"
      ? Boolean(stagedSelection && stagedSelection.fileCount > 0)
      : textDraft.trim().length > 0);

  const sortedDevices = [...devices].sort((a, b) => {
    const af = settings.favoriteDeviceIds.includes(a.id) ? 0 : 1;
    const bf = settings.favoriteDeviceIds.includes(b.id) ? 0 : 1;
    if (af !== bf) return af - bf;
    return a.name.localeCompare(b.name);
  });

  const handleUsbPush = async () => {
    const dev = usbResult?.devices.find((d) => d.state === "device");
    if (!dev) return;
    const files = await api.pickFiles();
    if (!files || files.length === 0) return;
    setUsbBusy(true);
    try {
      const res = await api.usbPushFiles(dev.serial, dev.model, files, "/sdcard/Download");
      onNotify(`Pushed ${res.filesTransferred} file(s) (${formatSpeed(res.averageBps)})`);
    } catch (err) {
      onNotify(String(err), true);
    } finally {
      setUsbBusy(false);
    }
  };

  return (
    <div className="cu-popover h-full w-full flex flex-col overflow-hidden rounded-[14px] border border-[var(--border-hairline)] relative">
      {isDraggingFiles && (
        <div className="absolute inset-2 z-40 rounded-xl border-2 border-dashed border-[var(--accent)] bg-[var(--accent)]/12 backdrop-blur-xs flex flex-col items-center justify-center pointer-events-none">
          <FilePlus2 className="w-8 h-8 text-[var(--accent)] mb-1.5" />
          <div className="text-[13.5px] font-semibold">Drop to Send</div>
          <div className="text-[11.5px] text-[var(--text-secondary)]">Unlimited files &amp; folders</div>
        </div>
      )}

      {/* Top Native Cupertino Popover Header */}
      <header className="px-3.5 pt-3 pb-2.5 border-b border-[var(--border-hairline)] flex items-center justify-between gap-2 shrink-0">
        {showSettings ? (
          <button
            onClick={() => setShowSettings(false)}
            className="flex items-center gap-0.5 text-[13px] font-medium text-[var(--accent)] hover:opacity-80 cursor-pointer"
          >
            <ChevronLeft className="w-4 h-4" />
            Back
          </button>
        ) : (
          <div className="flex items-center gap-2 min-w-0">
            <div className="w-7 h-7 rounded-[8px] bg-[var(--bg-surface)] border border-[var(--border-hairline)] flex items-center justify-center shadow-2xs shrink-0">
              <TwoArrowLogo size={18} monochrome={!isListening} />
            </div>
            <div className="min-w-0">
              <div className="text-[13.5px] font-semibold tracking-tight leading-tight flex items-center gap-1.5">
                <span>QuickShare+</span>
                {(isScanningDevices || usbBusy) && !activeProgress && (
                  <CupertinoSpinner size={12} className="text-[var(--accent)]" />
                )}
              </div>
              <div className="text-[10.5px] text-[var(--text-secondary)] truncate">
                {settings.deviceName}
              </div>
            </div>
          </div>
        )}

        <div className="flex items-center gap-1 shrink-0">
          {!showSettings && (
            <button
              onClick={onOpenSendQr}
              className="w-7 h-7 rounded-lg hover:bg-[var(--bg-hover)] flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer transition-colors"
              title="Show Quick Share QR"
            >
              <QrCode className="w-3.5 h-3.5" />
            </button>
          )}
          <button
            onClick={() => setShowSettings((v) => !v)}
            className={`w-7 h-7 rounded-lg flex items-center justify-center cursor-pointer transition-colors ${
              showSettings
                ? "bg-[var(--accent-soft)] text-[var(--accent)]"
                : "hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
            }`}
            title="Settings & Connection Doctor"
          >
            <Settings className="w-3.5 h-3.5" />
          </button>
          <button
            onClick={onOpenFullWindow}
            className="w-7 h-7 rounded-lg hover:bg-[var(--bg-hover)] flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--text-primary)] cursor-pointer transition-colors"
            title="Open Full Window"
          >
            <Maximize2 className="w-3.5 h-3.5" />
          </button>
        </div>
      </header>

      {/* Live Menu Bar Loading / Transfer Progress Strip */}
      {(activeOutbound || activeProgress || isScanningDevices || usbBusy) && (
        <div className="px-3.5 py-2 bg-[var(--accent-soft)] border-b border-[var(--border-hairline)] flex items-center justify-between gap-2.5 shrink-0">
          <div className="flex items-center gap-2.5 min-w-0">
            {activeProgress ? (
              <CupertinoProgressRing
                percent={activePct}
                size={20}
                strokeWidth={2.5}
                className="text-[var(--accent)] shrink-0"
              />
            ) : (
              <CupertinoSpinner size={16} className="text-[var(--accent)] shrink-0" />
            )}
            <div className="min-w-0">
              <div className="text-[12px] font-semibold text-[var(--text-primary)] truncate tabular-nums">
                {activeProgress
                  ? `${activeOutbound ? "Sending" : "Receiving"} ${activePct}% · ${formatSpeed(
                      activeProgress.instantBps || activeProgress.averageBps
                    )}`
                  : activeOutbound
                  ? `Connecting to ${activeOutbound.deviceName}…`
                  : usbBusy
                  ? "Syncing Android USB…"
                  : "Searching nearby devices…"}
              </div>
              {activeProgress && (
                <div className="text-[10.5px] text-[var(--text-secondary)] truncate tabular-nums">
                  {activeProgress.currentFile ?? ""} {formatEta(activeProgress.etaSeconds)}
                </div>
              )}
            </div>
          </div>

          {activeOutbound && (
            <button
              onClick={() => onCancelTransfer(activeOutbound.transferId)}
              className="w-6 h-6 rounded-full bg-[var(--bg-surface)] hover:bg-[var(--red)]/15 flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--red)] cursor-pointer shrink-0"
              title="Cancel transfer"
            >
              <X className="w-3.5 h-3.5" />
            </button>
          )}
        </div>
      )}

      {/* Segmented Bar (when not in Settings) */}
      {!showSettings && (
        <div className="px-3.5 pt-2.5 pb-1.5 shrink-0">
          <CupertinoSegmented
            compact
            value={tab}
            onChange={setTab}
            options={[
              {
                id: "receive",
                label: incomingRequests.length > 0 ? `Receive (${incomingRequests.length})` : "Receive",
              },
              { id: "send", label: "Send" },
              {
                id: "usb",
                label: usbResult && usbResult.devices.length > 0 ? `USB (${usbResult.devices.length})` : "USB",
              },
              { id: "activity", label: "History" },
            ]}
          />
        </div>
      )}

      {/* Main Scrollable Body */}
      <div className="flex-1 overflow-y-auto px-3.5 py-2 space-y-3">
        {showSettings ? (
          <div className="space-y-3">
            <CupertinoSegmented
              compact
              value={settingsSub}
              onChange={setSettingsSub}
              options={[
                { id: "prefs", label: "Preferences" },
                { id: "doctor", label: "Connection Doctor" },
              ]}
            />

            {settingsSub === "prefs" ? (
              <div className="space-y-3">
                <div className="cu-group divide-y divide-[var(--border-hairline)] text-[12.5px]">
                  <div className="px-3 py-2.5 flex items-center justify-between gap-2">
                    <span className="font-medium">Device Name</span>
                    <input
                      type="text"
                      value={nameDraft}
                      onChange={(e) => setNameDraft(e.target.value)}
                      onBlur={() => {
                        const t = nameDraft.trim();
                        if (t && t !== settings.deviceName) {
                          onSaveSettings({ ...settings, deviceName: t });
                        }
                      }}
                      className="w-40 px-2 py-1 rounded-md bg-[var(--bg-subtle)] text-right text-[12px] focus:outline-none focus:ring-1 focus:ring-[var(--accent)]"
                    />
                  </div>
                  <button
                    onClick={async () => {
                      const p = await api.pickDownloadDir();
                      if (p) onSaveSettings({ ...settings, downloadDir: p });
                    }}
                    className="w-full px-3 py-2.5 flex items-center justify-between gap-2 hover:bg-[var(--bg-hover)] cursor-pointer text-left"
                  >
                    <span className="font-medium shrink-0">Save Folder</span>
                    <span className="text-[11.5px] text-[var(--text-secondary)] truncate flex items-center gap-1">
                      {settings.downloadDir.split("/").slice(-2).join("/")}
                      <ChevronRight className="w-3.5 h-3.5 text-[var(--text-tertiary)] shrink-0" />
                    </span>
                  </button>
                </div>

                <div className="cu-group divide-y divide-[var(--border-hairline)] text-[12.5px]">
                  <div className="px-3 py-2.5 flex items-center justify-between">
                    <span>Auto-accept Trusted</span>
                    <CupertinoSwitch
                      checked={settings.autoAcceptTrusted}
                      onChange={(v) => onSaveSettings({ ...settings, autoAcceptTrusted: v })}
                    />
                  </div>
                  <div className="px-3 py-2.5 flex items-center justify-between">
                    <span>Auto-accept QR Paired</span>
                    <CupertinoSwitch
                      checked={settings.autoAcceptQr}
                      onChange={(v) => onSaveSettings({ ...settings, autoAcceptQr: v })}
                    />
                  </div>
                  <div className="px-3 py-2.5 flex items-center justify-between">
                    <span>Notifications</span>
                    <CupertinoSwitch
                      checked={settings.notificationsEnabled}
                      onChange={(v) => onSaveSettings({ ...settings, notificationsEnabled: v })}
                    />
                  </div>
                </div>

                <div className="cu-group divide-y divide-[var(--border-hairline)] text-[12.5px]">
                  <div className="px-3 py-2 text-[11px] font-semibold uppercase tracking-wider text-[var(--text-tertiary)]">
                    Instant Clipboard
                  </div>
                  <div className="p-2.5 space-y-1.5">
                    <div className="text-[11.5px] font-medium px-0.5">
                      Auto-copy Received Text
                    </div>
                    <CupertinoSegmented<AutoCopyMode>
                      compact
                      value={settings.autoCopyClipboard}
                      onChange={(autoCopyClipboard) =>
                        onSaveSettings({ ...settings, autoCopyClipboard })
                      }
                      options={[
                        { id: "trusted_only", label: "Trusted" },
                        { id: "always", label: "Always" },
                        { id: "off", label: "Off" },
                      ]}
                    />
                  </div>
                  <div className="px-3 py-2.5 flex items-center justify-between">
                    <span>Skip Sensitive Text</span>
                    <CupertinoSwitch
                      checked={settings.skipSensitiveClipboard}
                      onChange={(v) =>
                        onSaveSettings({ ...settings, skipSensitiveClipboard: v })
                      }
                    />
                  </div>
                  <div className="px-3 py-2.5 flex items-center justify-between">
                    <span>Send Clipboard (⌥⌘C)</span>
                    <CupertinoSwitch
                      checked={settings.clipboardShortcutEnabled}
                      onChange={(v) =>
                        onSaveSettings({ ...settings, clipboardShortcutEnabled: v })
                      }
                    />
                  </div>
                </div>

                <div className="cu-group p-2.5 space-y-2">
                  <div className="text-[11px] font-medium text-[var(--text-secondary)] px-0.5">
                    Appearance
                  </div>
                  <CupertinoSegmented<AppearanceMode>
                    compact
                    value={settings.appearance}
                    onChange={(appearance) => onSaveSettings({ ...settings, appearance })}
                    options={[
                      { id: "system", label: "System" },
                      { id: "light", label: "Light" },
                      { id: "dark", label: "Dark" },
                    ]}
                  />
                </div>

                {trustedDevices.length > 0 && (
                  <div className="cu-group divide-y divide-[var(--border-hairline)]">
                    <div className="px-3 py-2 text-[11px] font-semibold uppercase tracking-wider text-[var(--text-tertiary)]">
                      Trusted Devices
                    </div>
                    {trustedDevices.map((td) => (
                      <div key={td.fingerprint} className="px-3 py-2 flex items-center justify-between text-[12px]">
                        <span className="font-medium truncate">{td.name}</span>
                        <button
                          onClick={() => onRemoveTrusted(td.fingerprint)}
                          className="text-[var(--red)] text-[11.5px] font-medium cursor-pointer"
                        >
                          Remove
                        </button>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            ) : (
              <div className="space-y-2.5">
                <div className="flex items-center justify-between px-0.5 text-[11.5px] text-[var(--text-secondary)]">
                  <span className="tabular-nums">
                    {doctor ? `Port ${doctor.listenPort} · ${doctor.endpointId}` : "Checking…"}
                  </span>
                  <button
                    onClick={() => api.runConnectionDoctor().then(setDoctor).catch(() => {})}
                    className="text-[var(--accent)] font-medium flex items-center gap-1 cursor-pointer"
                  >
                    <RefreshCw className="w-3 h-3" /> Refresh
                  </button>
                </div>
                <div className="cu-group divide-y divide-[var(--border-hairline)]">
                  {doctor?.checks.map((c) => (
                    <div key={c.id} className="px-3 py-2.5 flex items-start gap-2.5">
                      <CheckCircle2
                        className={`w-4 h-4 shrink-0 mt-0.5 ${
                          c.status === "ok"
                            ? "text-[var(--green)]"
                            : c.status === "warn"
                            ? "text-[var(--amber)]"
                            : "text-[var(--red)]"
                        }`}
                      />
                      <div className="min-w-0">
                        <div className="text-[12.5px] font-medium">{c.label}</div>
                        <div className="text-[11px] text-[var(--text-secondary)]">{c.detail}</div>
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>
        ) : tab === "receive" ? (
          <div className="space-y-3">
            {/* Control Center AirDrop Toggle Card */}
            <div className="cu-group p-4 flex flex-col items-center text-center">
              <button
                onClick={() =>
                  onChangeVisibility(isListening ? "paused" : "everyone")
                }
                className="relative w-20 h-20 flex items-center justify-center mb-3 cursor-pointer group"
                title={isListening ? "Click to pause receiving" : "Click to enable receiving"}
              >
                {isListening && (
                  <span className="animate-radar-1 absolute inset-0 rounded-full border border-[var(--accent)]/40" />
                )}
                <div
                  className={`w-16 h-16 rounded-full flex items-center justify-center transition-all shadow-sm ${
                    isListening
                      ? "bg-[var(--accent)] text-white"
                      : "bg-[var(--bg-subtle)] text-[var(--text-tertiary)]"
                  }`}
                >
                  <TwoArrowLogo size={30} monochrome />
                </div>
              </button>

              <div className="text-[14px] font-semibold">
                {settings.visibility === "everyone"
                  ? "Receiving from Everyone"
                  : settings.visibility === "trusted_only"
                  ? "Trusted Devices Only"
                  : "Receiving Off"}
              </div>
              <div className="text-[11.5px] text-[var(--text-secondary)] mt-0.5 tabular-nums">
                {isListening ? `Port ${listenPort} • Ready on local Wi-Fi` : "Hidden from nearby peers"}
              </div>

              <div className="w-full mt-3.5">
                <CupertinoSegmented<VisibilityMode>
                  compact
                  value={settings.visibility}
                  onChange={onChangeVisibility}
                  options={[
                    { id: "everyone", label: "Everyone" },
                    { id: "trusted_only", label: "Trusted" },
                    { id: "paused", label: "Off" },
                  ]}
                />
              </div>
            </div>

            {/* Incoming Consent Cards */}
            {incomingRequests.map((req) => (
              <div key={req.transferId} className="cu-elevated rounded-xl p-3.5 space-y-3">
                <div className="flex items-start justify-between gap-2">
                  <div className="flex items-center gap-2.5 min-w-0">
                    <div className="w-8 h-8 rounded-lg bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center shrink-0">
                      <DeviceTypeIcon type={req.device.deviceType} className="w-4 h-4" />
                    </div>
                    <div className="min-w-0">
                      <div className="text-[13px] font-semibold truncate">{req.device.name}</div>
                      <div className="text-[11.5px] text-[var(--text-secondary)]">
                        {req.text
                          ? `Sharing ${req.text.kind === "url" ? "link" : "text"}`
                          : `${req.files.length} file(s) • ${formatBytes(req.totalBytes)}`}
                      </div>
                    </div>
                  </div>
                  <div className="px-2 py-0.5 rounded-md bg-[var(--bg-subtle)] text-[13px] font-semibold tabular-nums">
                    {req.pinCode}
                  </div>
                </div>

                <div className="flex items-center justify-end gap-1.5">
                  <button
                    onClick={() => onRespondConsent(req, false, false)}
                    className="px-3 py-1.5 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[12px] font-medium cursor-pointer"
                  >
                    Decline
                  </button>
                  {!req.trusted && (
                    <button
                      onClick={() => onRespondConsent(req, true, true)}
                      className="px-2.5 py-1.5 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[12px] font-medium text-[var(--accent)] flex items-center gap-1 cursor-pointer"
                    >
                      <ShieldCheck className="w-3.5 h-3.5" /> Trust
                    </button>
                  )}
                  <button
                    onClick={() => onRespondConsent(req, true, false)}
                    className="px-3.5 py-1.5 rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium flex items-center gap-1 cursor-pointer"
                  >
                    <Check className="w-3.5 h-3.5" /> Accept
                  </button>
                </div>
              </div>
            ))}

            {/* Grouped Action Rows */}
            <div className="cu-group divide-y divide-[var(--border-hairline)] text-[12.5px]">
              <button
                onClick={() => onQuickSendClipboard()}
                className="w-full px-3.5 py-2.5 flex items-center justify-between hover:bg-[var(--bg-hover)] cursor-pointer transition-colors"
              >
                <span className="flex items-center gap-2.5 font-medium">
                  <ClipboardPaste className="w-4 h-4 text-[var(--accent)]" />
                  Send Clipboard
                </span>
                <span className="flex items-center gap-1.5">
                  <kbd className="px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[10.5px] font-medium text-[var(--text-secondary)]">
                    ⌥⌘C
                  </kbd>
                  <ChevronRight className="w-3.5 h-3.5 text-[var(--text-tertiary)]" />
                </span>
              </button>
              <button
                onClick={pairedQr ? onClearReceiveQr : onOpenReceiveQr}
                className="w-full px-3.5 py-2.5 flex items-center justify-between hover:bg-[var(--bg-hover)] cursor-pointer transition-colors"
              >
                <span className="flex items-center gap-2.5 font-medium">
                  <QrCode className="w-4 h-4 text-[var(--accent)]" />
                  {pairedQr ? "QR Paired (Tap to Clear)" : "Pair via Sender QR"}
                </span>
                <ChevronRight className="w-3.5 h-3.5 text-[var(--text-tertiary)]" />
              </button>
              <button
                onClick={() =>
                  api.revealInFinder(settings.downloadDir).catch((e) => onNotify(String(e), true))
                }
                className="w-full px-3.5 py-2.5 flex items-center justify-between hover:bg-[var(--bg-hover)] cursor-pointer transition-colors"
              >
                <span className="flex items-center gap-2.5 font-medium">
                  <FolderOpen className="w-4 h-4 text-[var(--text-secondary)]" />
                  Open Downloads Folder
                </span>
                <ChevronRight className="w-3.5 h-3.5 text-[var(--text-tertiary)]" />
              </button>
            </div>
          </div>
        ) : tab === "send" ? (
          <div className="space-y-3">
            {/* Compact Composer */}
            <div className="cu-group p-3 space-y-2.5">
              <CupertinoSegmented
                compact
                value={sendMode}
                onChange={setSendMode}
                options={[
                  { id: "files", label: "Files & Folders" },
                  { id: "text", label: "Text & Link" },
                ]}
              />

              {sendMode === "files" ? (
                stagedSelection && stagedSelection.fileCount > 0 ? (
                  <div className="flex items-center justify-between gap-2 pt-0.5">
                    <div className="min-w-0">
                      <div className="text-[12.5px] font-semibold tabular-nums">
                        {stagedSelection.fileCount} file{stagedSelection.fileCount === 1 ? "" : "s"} •{" "}
                        {formatBytes(stagedSelection.totalBytes)}
                      </div>
                      <div className="text-[11px] text-[var(--text-secondary)] truncate">
                        {stagedSelection.paths.map((p) => p.split(/[\\/]/).pop()).join(", ")}
                      </div>
                    </div>
                    <div className="flex items-center gap-1 shrink-0">
                      <button
                        onClick={onPickFiles}
                        className="px-2 py-1 rounded-md bg-[var(--bg-subtle)] text-[11px] font-medium cursor-pointer"
                      >
                        + Files
                      </button>
                      <button
                        onClick={onClearStaged}
                        className="p-1 rounded-md hover:bg-[var(--red)]/10 text-[var(--text-tertiary)] hover:text-[var(--red)] cursor-pointer"
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  </div>
                ) : (
                  <div className="flex items-center gap-2 pt-0.5">
                    <button
                      onClick={onPickFiles}
                      className="flex-1 py-2 px-3 rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium flex items-center justify-center gap-1.5 cursor-pointer"
                    >
                      <FilePlus2 className="w-3.5 h-3.5" /> Choose Files
                    </button>
                    <button
                      onClick={onPickFolders}
                      className="flex-1 py-2 px-3 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-primary)] text-[12px] font-medium flex items-center justify-center gap-1.5 cursor-pointer"
                    >
                      <FolderPlus className="w-3.5 h-3.5" /> Folder
                    </button>
                  </div>
                )
              ) : (
                <div className="space-y-1.5">
                  <textarea
                    rows={2}
                    value={textDraft}
                    onChange={(e) => setTextDraft(e.target.value)}
                    placeholder="Paste URL or text to send..."
                    className="w-full rounded-lg bg-[var(--bg-subtle)] px-2.5 py-2 text-[12px] focus:outline-none focus:ring-1 focus:ring-[var(--accent)] resize-none"
                  />
                  <div className="flex items-center justify-between text-[11px] text-[var(--text-secondary)]">
                    <span>{detectedKind === "url" ? "Link detected" : "Plain text"}</span>
                    <div className="flex items-center gap-2">
                      <kbd className="px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[10px] font-medium text-[var(--text-tertiary)]">
                        ⌥⌘C
                      </kbd>
                      <button
                        onClick={async () => {
                          const t = await readClipboardText();
                          if (t) setTextDraft(t);
                        }}
                        className="flex items-center gap-1 text-[var(--accent)] font-medium cursor-pointer"
                      >
                        <ClipboardPaste className="w-3 h-3" /> Paste
                      </button>
                    </div>
                  </div>
                </div>
              )}
            </div>

            {/* Nearby Devices List */}
            <div className="space-y-1.5">
              <div className="flex items-center justify-between px-1">
                <span className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-tertiary)]">
                  Nearby Devices ({sortedDevices.length})
                </span>
                <button
                  onClick={onRefreshDevices}
                  className="text-[11.5px] font-medium text-[var(--accent)] flex items-center gap-1 cursor-pointer"
                >
                  {isScanningDevices ? (
                    <CupertinoSpinner size={11} />
                  ) : (
                    <RefreshCw className="w-3 h-3" />
                  )}
                  Scan
                </button>
              </div>

              {sortedDevices.length === 0 ? (
                <div className="cu-group p-5 text-center text-[12px] text-[var(--text-secondary)]">
                  Looking for nearby Quick Share receivers…
                </div>
              ) : (
                <div className="cu-group divide-y divide-[var(--border-hairline)]">
                  {sortedDevices.map((dev) => {
                    const fav = settings.favoriteDeviceIds.includes(dev.id);
                    return (
                      <div
                        key={dev.id}
                        onClick={() => {
                          if (!canSend) return;
                          if (sendMode === "files") onSendFiles(dev.id);
                          else onSendText(dev.id, textDraft.trim(), detectedKind);
                        }}
                        className={`px-3 py-2.5 flex items-center justify-between gap-2 transition-colors ${
                          canSend ? "hover:bg-[var(--bg-hover)] cursor-pointer" : "opacity-75"
                        }`}
                      >
                        <div className="flex items-center gap-2.5 min-w-0">
                          <div className="w-8 h-8 rounded-lg bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center shrink-0">
                            <DeviceTypeIcon type={dev.deviceType} className="w-4 h-4" />
                          </div>
                          <div className="min-w-0">
                            <div className="text-[13px] font-medium truncate">{dev.name}</div>
                            <div className="text-[11px] text-[var(--text-tertiary)] truncate tabular-nums">
                              {dev.qrPaired ? "QR Paired · " : ""}
                              {dev.addresses[0]?.split(":")[0] ?? "Wi-Fi LAN"}
                            </div>
                          </div>
                        </div>

                        <div className="flex items-center gap-1.5 shrink-0">
                          <button
                            onClick={(e) => {
                              e.stopPropagation();
                              onToggleFavorite(dev.id);
                            }}
                            className="p-1 cursor-pointer"
                          >
                            <Star
                              className={`w-3.5 h-3.5 ${
                                fav
                                  ? "fill-[var(--amber)] text-[var(--amber)]"
                                  : "text-[var(--text-tertiary)]"
                              }`}
                            />
                          </button>
                          <span
                            className={`px-2.5 py-1 rounded-full text-[11px] font-medium ${
                              canSend
                                ? "bg-[var(--accent)] text-white"
                                : "bg-[var(--bg-subtle)] text-[var(--text-tertiary)]"
                            }`}
                          >
                            {canSend ? "Send" : "Stage"}
                          </span>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
        ) : tab === "usb" ? (
          <div className="space-y-3">
            <div className="flex items-center justify-between px-1">
              <span className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-tertiary)]">
                Android USB
              </span>
              <button
                onClick={scanUsb}
                className="text-[11.5px] font-medium text-[var(--accent)] flex items-center gap-1 cursor-pointer"
              >
                {usbBusy ? <CupertinoSpinner size={11} /> : <RefreshCw className="w-3 h-3" />}
                Rescan
              </button>
            </div>

            {!usbResult || usbResult.devices.length === 0 ? (
              <div className="cu-group p-5 text-center space-y-1.5">
                <Usb className="w-6 h-6 text-[var(--text-tertiary)] mx-auto" />
                <div className="text-[13px] font-medium">No USB Phone Connected</div>
                <p className="text-[11.5px] text-[var(--text-secondary)]">
                  Plug in an Android phone with USB Debugging or File Transfer enabled.
                </p>
              </div>
            ) : (
              usbResult.devices.map((d) => (
                <div key={d.serial} className="cu-group p-3.5 space-y-3">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2.5 min-w-0">
                      <div className="w-8 h-8 rounded-lg bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center shrink-0">
                        <Smartphone className="w-4 h-4" />
                      </div>
                      <div className="min-w-0">
                        <div className="text-[13px] font-semibold truncate">{d.model}</div>
                        <div className="text-[11px] text-[var(--text-secondary)]">
                          {d.state === "device"
                            ? `ADB Ready${d.androidVersion ? ` · Android ${d.androidVersion}` : ""}`
                            : d.state === "unauthorized"
                            ? "Tap Allow on phone"
                            : "MTP USB Detected"}
                        </div>
                      </div>
                    </div>
                    {d.freeBytes != null && (
                      <span className="text-[11px] text-[var(--text-tertiary)] tabular-nums">
                        {formatBytes(d.freeBytes)} free
                      </span>
                    )}
                  </div>

                  {d.state === "device" && (
                    <div className="flex items-center gap-2">
                      <button
                        onClick={handleUsbPush}
                        disabled={usbBusy}
                        className="flex-1 py-1.5 px-3 rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium cursor-pointer"
                      >
                        Push Files to Phone
                      </button>
                      <button
                        onClick={onOpenFullWindow}
                        className="py-1.5 px-3 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[12px] font-medium cursor-pointer"
                      >
                        Browse
                      </button>
                    </div>
                  )}
                </div>
              ))
            )}
          </div>
        ) : (
          <div className="space-y-2.5">
            <div className="flex items-center justify-between px-1">
              <span className="text-[11px] font-semibold uppercase tracking-wider text-[var(--text-tertiary)]">
                Recent Transfers ({history.length})
              </span>
              {history.length > 0 &&
                (confirmClear ? (
                  <button
                    onClick={async () => {
                      await onClearHistory();
                      setConfirmClear(false);
                    }}
                    className="text-[11.5px] font-medium text-[var(--red)] cursor-pointer"
                  >
                    Confirm Clear
                  </button>
                ) : (
                  <button
                    onClick={() => setConfirmClear(true)}
                    className="text-[11.5px] text-[var(--text-secondary)] hover:text-[var(--red)] cursor-pointer"
                  >
                    Clear
                  </button>
                ))}
            </div>

            {history.length === 0 ? (
              <div className="cu-group p-5 text-center text-[12px] text-[var(--text-secondary)]">
                No transfers yet
              </div>
            ) : (
              <div className="cu-group divide-y divide-[var(--border-hairline)]">
                {history.slice(0, 12).map((h) => (
                  <div key={h.id} className="px-3 py-2.5 flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2.5 min-w-0">
                      <div
                        className={`w-7 h-7 rounded-lg flex items-center justify-center shrink-0 ${
                          h.direction === "inbound"
                            ? "bg-[var(--green)]/15 text-[var(--green)]"
                            : h.direction === "usb"
                            ? "bg-[var(--amber)]/15 text-[var(--amber)]"
                            : "bg-[var(--accent-soft)] text-[var(--accent)]"
                        }`}
                      >
                        {h.direction === "inbound" ? (
                          <ArrowDownLeft className="w-3.5 h-3.5" />
                        ) : h.direction === "usb" ? (
                          <Usb className="w-3.5 h-3.5" />
                        ) : (
                          <ArrowUpRight className="w-3.5 h-3.5" />
                        )}
                      </div>
                      <div className="min-w-0">
                        <div className="text-[12.5px] font-medium truncate flex items-center gap-1.5">
                          <span className="truncate">
                            {h.textContent ?? (h.fileNames.join(", ") || "Transfer")}
                          </span>
                          {h.autoCopied && (
                            <span className="px-1.5 py-0.5 rounded bg-[var(--green)]/15 text-[var(--green)] text-[9.5px] font-semibold shrink-0">
                              Auto-copied
                            </span>
                          )}
                        </div>
                        <div className="text-[10.5px] text-[var(--text-tertiary)] truncate tabular-nums">
                          {h.deviceName} · {formatBytes(h.totalBytes)} · {formatRelativeTime(h.timestamp)}
                        </div>
                      </div>
                    </div>

                    <div className="flex items-center gap-1 shrink-0">
                      {h.textContent && (
                        <button
                          onClick={() => writeClipboardText(h.textContent!)}
                          className="p-1.5 rounded-md hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] cursor-pointer"
                          title="Copy"
                        >
                          <Copy className="w-3.5 h-3.5" />
                        </button>
                      )}
                      {h.textKind === "url" && h.textContent && (
                        <button
                          onClick={() => api.openExternalUrl(h.textContent!)}
                          className="p-1.5 rounded-md hover:bg-[var(--bg-hover)] text-[var(--accent)] cursor-pointer"
                          title="Open URL"
                        >
                          <ExternalLink className="w-3.5 h-3.5" />
                        </button>
                      )}
                      {h.savedPaths[0] && (
                        <button
                          onClick={() =>
                            api.revealInFinder(h.savedPaths[0]).catch((e) => onNotify(String(e), true))
                          }
                          className="p-1.5 rounded-md hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] cursor-pointer"
                          title="Reveal in Finder"
                        >
                          <FolderOpen className="w-3.5 h-3.5" />
                        </button>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>

      {/* Subtle Popover Footer */}
      <footer className="px-3.5 py-2 border-t border-[var(--border-hairline)] flex items-center justify-between text-[11px] text-[var(--text-tertiary)] shrink-0">
        <span className="flex items-center gap-1.5">
          <Activity className="w-3 h-3 text-[var(--green)]" />
          LAN Port {listenPort || "—"}
        </span>
        <button
          onClick={onOpenFullWindow}
          className="text-[var(--accent)] hover:underline font-medium cursor-pointer"
        >
          Full Window →
        </button>
      </footer>
    </div>
  );
}
