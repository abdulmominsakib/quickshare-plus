import { useEffect, useRef, useState } from "react";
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
  RotateCw,
  Settings,
  ShieldCheck,
  Smartphone,
  Star,
  Trash2,
  Usb,
  Power,
  X,
} from "lucide-react";
import {
  detectTextKind,
  formatBytes,
  formatEta,
  formatRelativeTime,
  formatSpeed,
  stripPort,
} from "../lib/format";
import { api, listenPopoverShown, readClipboardText, writeClipboardText } from "../lib/tauri";
import {
  clipboardShortcutLabel,
  fileManagerName,
  isMac,
  isWindows,
  type Platform,
} from "../lib/platform";
import type { Updates } from "../lib/useUpdates";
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
  AttentionCard,
  CupertinoCheckmark,
  CupertinoProgressRing,
  CupertinoSegmented,
  CupertinoSpinner,
  CupertinoSwitch,
  DirectionArrows,
  SoundPreview,
} from "./CupertinoControls";
import { DeviceTypeIcon, TwoArrowLogo } from "./Logo";
import { UpdateButton, UpdateRow } from "./UpdateControls";

export type PopoverTab = "receive" | "send" | "usb" | "activity";

interface MenuBarPopoverProps {
  platform: Platform;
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
  onResend: (entry: HistoryEntry) => Promise<void>;
  onOpenFullWindow: () => void;
  onHidePopover: () => void;
  onNotify: (msg: string, isError?: boolean, extra?: { durationMs?: number }) => void;
  attention?: { transferId: string; nonce: number } | null;
  completedNonce?: number | null;
  updates: Updates;
}

export function MenuBarPopover({
  platform,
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
  onResend,
  onOpenFullWindow,
  onHidePopover,
  onNotify,
  attention = null,
  completedNonce = null,
  updates,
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
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const copiedTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const rootRef = useRef<HTMLDivElement>(null);
  const [showDone, setShowDone] = useState(false);

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current) clearTimeout(copiedTimerRef.current);
    };
  }, []);

  const handleCopyText = async (id: string, text: string) => {
    try {
      await writeClipboardText(text);
      setCopiedId(id);
      if (copiedTimerRef.current) clearTimeout(copiedTimerRef.current);
      copiedTimerRef.current = setTimeout(() => setCopiedId(null), 1500);
    } catch (err) {
      onNotify(String(err), true);
    }
  };

  useEffect(() => {
    setNameDraft(settings.deviceName);
  }, [settings.deviceName]);

  // Commit the device name on Enter/blur, and shortly after typing stops so
  // closing the popover never loses the edit.
  const commitName = () => {
    const t = nameDraft.trim();
    if (t && t !== settings.deviceName) {
      onSaveSettings({ ...settings, deviceName: t });
    }
  };
  useEffect(() => {
    const t = nameDraft.trim();
    if (!t || t === settings.deviceName) return;
    const id = setTimeout(() => onSaveSettings({ ...settings, deviceName: t }), 700);
    return () => clearTimeout(id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [nameDraft]);

  // Entrance: slide down from macOS top menu bar, or slide up from Windows bottom taskbar.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    listenPopoverShown(() => {
      const el = rootRef.current;
      if (!el || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
      el.getAnimations().forEach((a) => a.cancel());
      const startY = isWindows(platform) ? "8px" : "-5px";
      el.animate(
        [{ transform: `translateY(${startY}) scale(0.985)` }, { transform: "none" }],
        { duration: 190, easing: "cubic-bezier(0.2, 0.9, 0.3, 1)" }
      );
    }).then((u) => {
      if (cancelled) u();
      else unlisten = u;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [platform]);

  // Dismiss popover (or exit Settings) with Escape.
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA") return;
      if (showSettings) {
        setShowSettings(false);
      } else if (incomingRequests.length === 0) {
        onHidePopover();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [showSettings, incomingRequests.length, onHidePopover]);

  const [launchAtLogin, setLaunchAtLogin] = useState<boolean | null>(null);
  useEffect(() => {
    if (!showSettings || launchAtLogin !== null) return;
    api.getLaunchAtLogin().then(setLaunchAtLogin).catch(() => setLaunchAtLogin(false));
  }, [showSettings, launchAtLogin]);
  const toggleLaunchAtLogin = async (next: boolean) => {
    setLaunchAtLogin(next);
    try {
      setLaunchAtLogin(await api.setLaunchAtLogin(next));
    } catch (err) {
      setLaunchAtLogin(!next);
      onNotify(String(err), true);
    }
  };

  // Completion checkmark: draw on, then fade out.
  useEffect(() => {
    if (completedNonce == null) return;
    setShowDone(true);
    const id = setTimeout(() => setShowDone(false), 2200);
    return () => clearTimeout(id);
  }, [completedNonce]);

  // Attention: jump to Receive.
  useEffect(() => {
    if (!attention) return;
    setShowSettings(false);
    setTab("receive");
  }, [attention]);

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
  const detectedKind: TextKind = detectTextKind(textDraft);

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

  const triggerSend = (deviceId: string) => {
    if (!canSend) return;
    if (sendMode === "files") onSendFiles(deviceId);
    else onSendText(deviceId, textDraft.trim(), detectedKind);
  };

  return (
    <div
      ref={rootRef}
      className="cu-popover h-full w-full flex flex-col relative text-[var(--text-primary)]"
    >
      {isDraggingFiles && (
        <div className="absolute inset-2 z-40 rounded-[10px] border-2 border-dashed border-[var(--accent)] bg-[var(--accent)]/12 backdrop-blur-xs flex flex-col items-center justify-center pointer-events-none cu-tab-view">
          <FilePlus2 className="w-8 h-8 text-[var(--accent)] mb-1.5" strokeWidth={1.75} />
          <div className="text-[13px] font-semibold">Drop to Send</div>
          <div className="text-[11px] text-[var(--text-secondary)]">Files &amp; folders</div>
        </div>
      )}

      {/* Header */}
      <header className="px-3 pt-2.5 pb-2 flex items-center justify-between gap-2 shrink-0">
        {showSettings ? (
          <button
            onClick={() => setShowSettings(false)}
            className="flex items-center gap-0.5 h-6 pr-2 text-[13px] font-medium text-[var(--accent)] rounded-md hover:bg-[var(--accent-soft)]"
          >
            <ChevronLeft className="w-4 h-4" strokeWidth={1.75} />
            Back
          </button>
        ) : (
          <div className="flex items-center gap-2 min-w-0">
            <span className="cu-tile cu-tile-lg cu-tile-blue">
              <TwoArrowLogo size={18} monochrome />
            </span>
            <div className="min-w-0">
              <div className="text-[13px] font-semibold leading-tight flex items-center gap-1.5">
                <span>QuickShare+</span>
                {(isScanningDevices || usbBusy) && !activeProgress && (
                  <CupertinoSpinner size={12} className="text-[var(--accent)]" />
                )}
              </div>
              <div className="text-[11px] text-[var(--text-secondary)] truncate leading-tight">
                {settings.deviceName}
              </div>
            </div>
          </div>
        )}

        <div className="flex items-center gap-0.5 shrink-0">
          {showSettings && (
            <button
              onClick={() => api.quitApp()}
              className="flex items-center gap-1 h-6 px-2 mr-1 text-[12px] font-medium text-[var(--red)] rounded-md hover:bg-[var(--red)]/12"
              title="Quit QuickShare+"
            >
              <Power className="w-3.5 h-3.5" strokeWidth={2} />
              Quit
            </button>
          )}
          {!showSettings && <UpdateButton updates={updates} className="!px-2.5 mr-1" />}
          {!showSettings && (
            <button onClick={onOpenSendQr} className="cu-icon-btn" title="Show Quick Share QR">
              <QrCode className="w-4 h-4" strokeWidth={1.75} />
            </button>
          )}
          <button
            onClick={() => setShowSettings((v) => !v)}
            className="cu-icon-btn"
            data-active={showSettings}
            title="Settings & Connection Doctor"
          >
            <Settings className="w-4 h-4" strokeWidth={1.75} />
          </button>
          <button onClick={onOpenFullWindow} className="cu-icon-btn" title="Open Full Window">
            <Maximize2 className="w-4 h-4" strokeWidth={1.75} />
          </button>
          {!isMac(platform) && (
            <>
              <span className="w-px h-3.5 bg-[var(--border-hairline)] mx-0.5" aria-hidden="true" />
              <button
                onClick={onHidePopover}
                className="cu-icon-btn cu-close-btn"
                title="Close (Esc)"
                aria-label="Close popover"
              >
                <X className="w-4 h-4" strokeWidth={1.85} />
              </button>
            </>
          )}
        </div>
      </header>

      {/* Live transfer / activity strip */}
      {(activeOutbound || activeProgress || isScanningDevices || usbBusy || showDone) && (
        <div className="mx-3 mb-2 px-2.5 py-2 rounded-[10px] bg-[var(--accent-soft)] flex items-center justify-between gap-2.5 shrink-0 cu-card-in">
          <div className="flex items-center gap-2.5 min-w-0 flex-1">
            {activeProgress ? (
              <CupertinoProgressRing
                percent={activePct}
                size={22}
                strokeWidth={2.5}
                className="text-[var(--accent)] shrink-0"
              />
            ) : activeOutbound || isScanningDevices || usbBusy ? (
              <CupertinoSpinner size={16} className="text-[var(--accent)] shrink-0" />
            ) : (
              <CupertinoCheckmark size={22} className="shrink-0" />
            )}
            <div className="min-w-0 flex-1">
              <div className="text-[12px] font-semibold truncate tabular-nums flex items-center gap-1.5">
                {activeProgress && (
                  <DirectionArrows
                    direction={activeOutbound ? "out" : "in"}
                    className="text-[var(--accent)]"
                  />
                )}
                <span className="truncate">
                  {activeProgress
                    ? `${activeOutbound ? "Sending" : "Receiving"} ${activePct}% · ${formatSpeed(
                        activeProgress.instantBps || activeProgress.averageBps
                      )}`
                    : activeOutbound
                    ? `Connecting to ${activeOutbound.deviceName}…`
                    : usbBusy
                    ? "Syncing Android USB…"
                    : isScanningDevices
                    ? "Searching nearby devices…"
                    : "Transfer complete"}
                </span>
              </div>
              {activeProgress && (
                <>
                  <div className="cu-bar mt-1">
                    <i style={{ width: `${activePct}%` }} />
                  </div>
                  <div className="text-[11px] text-[var(--text-secondary)] truncate tabular-nums mt-0.5">
                    {activeProgress.currentFile ?? ""} {formatEta(activeProgress.etaSeconds)}
                  </div>
                </>
              )}
            </div>
          </div>

          {activeOutbound && (
            <button
              onClick={() => onCancelTransfer(activeOutbound.transferId)}
              className="cu-icon-btn !rounded-full !w-[22px] !h-[22px] bg-[var(--bg-surface)] hover:!bg-[var(--red)]/15 hover:!text-[var(--red)] shrink-0"
              title="Cancel transfer"
            >
              <X className="w-3.5 h-3.5" strokeWidth={1.75} />
            </button>
          )}
        </div>
      )}

      {/* Segmented tabs */}
      {!showSettings && (
        <div className="px-3 pb-2 shrink-0">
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

      {/* Scrollable body (cross-fades between views) */}
      <div className="flex-1 overflow-y-auto px-3 pb-3 pt-0.5">
        <div
          key={showSettings ? `settings-${settingsSub}` : tab}
          className="cu-tab-view space-y-3"
        >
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
                  <div className="cu-group cu-list overflow-hidden">
                    <div className="px-3 min-h-[34px] flex items-center justify-between gap-2">
                      <span>Device Name</span>
                      <input
                        type="text"
                        value={nameDraft}
                        onChange={(e) => setNameDraft(e.target.value)}
                        onBlur={commitName}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") {
                            commitName();
                            e.currentTarget.blur();
                          } else if (e.key === "Escape") {
                            setNameDraft(settings.deviceName);
                            e.currentTarget.blur();
                          }
                        }}
                        className="w-40 h-[22px] px-2 rounded-[5px] bg-[var(--bg-subtle)] text-right text-[12px]"
                      />
                    </div>
                    <button
                      onClick={async () => {
                        try {
                          const p = await api.pickDownloadDir();
                          if (p) onSaveSettings({ ...settings, downloadDir: p });
                        } catch (err) {
                          onNotify(String(err), true);
                        }
                      }}
                      className="cu-row min-h-[34px]"
                    >
                      <span className="shrink-0">Save Folder</span>
                      <span className="ml-auto text-[12px] text-[var(--text-secondary)] truncate flex items-center gap-1">
                        {settings.downloadDir
                          .split(/[\\/]/)
                          .filter(Boolean)
                          .slice(-2)
                          .join(isWindows(platform) ? "\\" : "/")}
                        <ChevronRight className="w-3.5 h-3.5 text-[var(--text-tertiary)] shrink-0" strokeWidth={1.75} />
                      </span>
                    </button>
                  </div>

                  <div className="cu-group cu-list overflow-hidden">
                    <SettingToggle
                      label="Start at Login"
                      checked={launchAtLogin ?? false}
                      onChange={toggleLaunchAtLogin}
                    />
                    {isMac(platform) && (
                      <SettingToggle
                        label="Always Show in Dock"
                        subtitle="When full window is closed"
                        checked={settings.showInDock}
                        onChange={(v) => onSaveSettings({ ...settings, showInDock: v })}
                      />
                    )}
                    <SettingToggle
                      label="Auto-accept Trusted"
                      checked={settings.autoAcceptTrusted}
                      onChange={(v) => onSaveSettings({ ...settings, autoAcceptTrusted: v })}
                    />
                    <SettingToggle
                      label="Auto-accept QR Paired"
                      checked={settings.autoAcceptQr}
                      onChange={(v) => onSaveSettings({ ...settings, autoAcceptQr: v })}
                    />
                    <SettingToggle
                      label="Notifications"
                      checked={settings.notificationsEnabled}
                      onChange={(v) => onSaveSettings({ ...settings, notificationsEnabled: v })}
                    />
                    <SettingToggle
                      label="Play Sounds"
                      checked={settings.soundEnabled}
                      onChange={(v) => onSaveSettings({ ...settings, soundEnabled: v })}
                    />
                    <div className="px-3 py-2 space-y-1.5">
                      <div className="text-[11px] text-[var(--text-secondary)]">Preview</div>
                      <SoundPreview onError={(m) => onNotify(m, true)} />
                    </div>
                  </div>

                  <div className="space-y-1">
                    <div className="cu-section-title px-1">Instant Clipboard</div>
                    <div className="cu-group cu-list overflow-hidden">
                      <div className="px-3 py-2 space-y-1.5">
                        <div className="text-[12px]">Auto-copy Received Text</div>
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
                      <SettingToggle
                        label="Skip Sensitive Text"
                        checked={settings.skipSensitiveClipboard}
                        onChange={(v) => onSaveSettings({ ...settings, skipSensitiveClipboard: v })}
                      />
                      <SettingToggle
                        label={`Send Clipboard (${clipboardShortcutLabel(platform)})`}
                        checked={settings.clipboardShortcutEnabled}
                        onChange={(v) => onSaveSettings({ ...settings, clipboardShortcutEnabled: v })}
                      />
                    </div>
                  </div>

                  <div className="space-y-1">
                    <div className="cu-section-title px-1">Appearance</div>
                    <div className="cu-group p-2">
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
                  </div>

                  <div className="space-y-1">
                    <div className="cu-section-title px-1">Updates</div>
                    <div className="cu-group cu-list overflow-hidden">
                      <UpdateRow updates={updates} compact />
                      {updates.status?.supported && (
                        <SettingToggle
                          label="Check Automatically"
                          checked={settings.autoCheckUpdates}
                          onChange={(v) => onSaveSettings({ ...settings, autoCheckUpdates: v })}
                        />
                      )}
                    </div>
                  </div>

                  {trustedDevices.length > 0 && (
                    <div className="space-y-1">
                      <div className="cu-section-title px-1">Trusted Devices</div>
                      <div className="cu-group cu-list overflow-hidden">
                        {trustedDevices.map((td) => (
                          <div
                            key={td.fingerprint}
                            className="px-3 min-h-[32px] flex items-center justify-between gap-2"
                          >
                            <span className="truncate">{td.name}</span>
                            <button
                              onClick={() => onRemoveTrusted(td.fingerprint)}
                              className="text-[var(--red)] text-[12px] font-medium"
                            >
                              Remove
                            </button>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}
                </div>
              ) : (
                <div className="space-y-2">
                  <div className="flex items-center justify-between px-1 text-[11px] text-[var(--text-secondary)]">
                    <span className="tabular-nums">
                      {doctor ? `Port ${doctor.listenPort} · ${doctor.endpointId}` : "Checking…"}
                    </span>
                    <button
                      onClick={() => api.runConnectionDoctor().then(setDoctor).catch(() => {})}
                      className="text-[var(--accent)] font-medium flex items-center gap-1"
                    >
                      <RefreshCw className="w-3 h-3" strokeWidth={1.75} /> Refresh
                    </button>
                  </div>
                  <div className="cu-group cu-list cu-list-icons overflow-hidden cu-stagger">
                    {doctor?.checks.map((c, i) => (
                      <div
                        key={c.id}
                        style={{ ["--i" as string]: i }}
                        className="px-3 py-2 flex items-start gap-2.5"
                      >
                        <span
                          className={`cu-tile ${
                            c.status === "ok"
                              ? "cu-tile-green"
                              : c.status === "warn"
                              ? "cu-tile-orange"
                              : "cu-tile-red"
                          }`}
                        >
                          <CheckCircle2 strokeWidth={1.75} />
                        </span>
                        <div className="min-w-0">
                          <div className="text-[13px] font-medium">{c.label}</div>
                          <div className="text-[11px] text-[var(--text-secondary)] selectable">
                            {c.detail}
                          </div>
                        </div>
                      </div>
                    ))}
                  </div>
                </div>
              )}
            </div>
          ) : tab === "receive" ? (
            <div className="space-y-3">
              {/* Control-Center style receive toggle */}
              <div className="cu-group p-3.5 flex flex-col items-center text-center">
                <button
                  onClick={() => onChangeVisibility(isListening ? "paused" : settings.resumeVisibility ?? "everyone")}
                  className="relative w-[72px] h-[72px] flex items-center justify-center mb-2.5 rounded-full"
                  title={isListening ? "Click to pause receiving" : "Click to enable receiving"}
                >
                  {isListening && (
                    <span className="animate-radar-1 absolute inset-0 rounded-full border border-[var(--accent)]/40" />
                  )}
                  <div
                    className={`w-14 h-14 rounded-full flex items-center justify-center transition-all duration-300 ease-[cubic-bezier(0.32,0.72,0,1)] ${
                      isListening
                        ? "bg-[var(--accent)] text-white"
                        : "bg-[var(--bg-subtle)] text-[var(--text-tertiary)]"
                    }`}
                  >
                    <TwoArrowLogo size={28} monochrome />
                  </div>
                </button>

                <div className="text-[13px] font-semibold">
                  {settings.visibility === "everyone"
                    ? "Receiving from Everyone"
                    : settings.visibility === "trusted_only"
                    ? "Trusted Devices Only"
                    : "Receiving Off"}
                </div>
                <div className="text-[11px] text-[var(--text-secondary)] mt-0.5 tabular-nums">
                  {isListening
                    ? listenPort > 0
                      ? `Port ${listenPort} • Ready on local Wi-Fi`
                      : "Starting local Wi-Fi…"
                    : "Hidden from nearby peers"}
                </div>

                <div className="w-full mt-3">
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

              {/* Incoming consent cards */}
              {incomingRequests.map((req) => (
                <AttentionCard
                  key={req.transferId}
                  transferId={req.transferId}
                  attention={attention}
                  className="cu-group p-3 space-y-3 ring-1 ring-[var(--accent)]/45"
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="flex items-center gap-2.5 min-w-0">
                      <span className="cu-avatar-ring rounded-[8px] shrink-0">
                        <span className="cu-tile cu-tile-lg cu-tile-blue">
                          <DeviceTypeIcon
                            type={req.device.deviceType}
                            className="w-[18px] h-[18px]" />
                        </span>
                      </span>
                      <div className="min-w-0">
                        <div className="flex items-center gap-1.5 flex-wrap">
                          <span className="text-[13px] font-semibold truncate">{req.device.name}</span>
                          {req.trusted && (
                            <span className="px-1.5 py-0.5 rounded-full text-[10px] font-medium bg-[var(--green)]/15 text-[var(--green)] inline-flex items-center gap-0.5 shrink-0">
                              <ShieldCheck className="w-2.5 h-2.5" strokeWidth={2} /> Trusted
                            </span>
                          )}
                          {req.qrVerified && (
                            <span className="px-1.5 py-0.5 rounded-full text-[10px] font-medium bg-[var(--accent-soft)] text-[var(--accent)] shrink-0">
                              QR Verified
                            </span>
                          )}
                        </div>
                        <div className="text-[11px] text-[var(--text-secondary)]">
                          {req.text
                            ? `Sharing ${req.text.kind === "url" ? "link" : "text"}`
                            : `${req.files.length} file(s) • ${formatBytes(req.totalBytes)}`}
                        </div>
                      </div>
                    </div>
                    <div className="px-2 h-6 inline-flex items-center rounded-md bg-[var(--bg-subtle)] text-[13px] font-semibold tabular-nums selectable">
                      {req.pinCode}
                    </div>
                  </div>

                  <div className="flex items-center justify-end gap-1.5">
                    <button
                      onClick={() => onRespondConsent(req, false, false)}
                      className="cu-btn cu-btn-lg"
                    >
                      Decline
                    </button>
                    {!req.trusted && req.peerFingerprint.startsWith("dev:") && (
                      <button
                        onClick={() => onRespondConsent(req, true, true)}
                        className="cu-btn cu-btn-lg cu-btn-tint"
                      >
                        <ShieldCheck className="w-3.5 h-3.5" strokeWidth={1.75} /> Trust
                      </button>
                    )}
                    <button
                      onClick={() => onRespondConsent(req, true, false)}
                      className="cu-btn cu-btn-lg cu-btn-primary"
                    >
                      <Check className="w-3.5 h-3.5" strokeWidth={2} /> Accept
                    </button>
                  </div>
                </AttentionCard>
              ))}

              {/* Action rows */}
              <div className="cu-group cu-list cu-list-icons overflow-hidden">
                <button onClick={() => onQuickSendClipboard()} className="cu-row">
                  <span className="cu-tile cu-tile-blue">
                    <ClipboardPaste strokeWidth={1.75} />
                  </span>
                  <span className="flex-1 font-medium">Send Clipboard</span>
                  <kbd className="px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[11px] font-medium text-[var(--text-secondary)] font-sans">
                    {clipboardShortcutLabel(platform)}
                  </kbd>
                  <ChevronRight className="w-3.5 h-3.5 text-[var(--text-tertiary)]" strokeWidth={1.75} />
                </button>
                <button onClick={pairedQr ? onClearReceiveQr : onOpenReceiveQr} className="cu-row">
                  <span className="cu-tile cu-tile-indigo">
                    <QrCode strokeWidth={1.75} />
                  </span>
                  <span className="flex-1 font-medium">
                    {pairedQr ? "QR Paired (Tap to Clear)" : "Pair via Sender QR"}
                  </span>
                  <ChevronRight className="w-3.5 h-3.5 text-[var(--text-tertiary)]" strokeWidth={1.75} />
                </button>
                <button
                  onClick={() =>
                    api.openDownloadDir().catch((e) => onNotify(String(e), true))
                  }
                  className="cu-row"
                >
                  <span className="cu-tile cu-tile-gray">
                    <FolderOpen strokeWidth={1.75} />
                  </span>
                  <span className="flex-1 font-medium">Open Downloads Folder</span>
                  <ChevronRight className="w-3.5 h-3.5 text-[var(--text-tertiary)]" strokeWidth={1.75} />
                </button>
              </div>

              {incomingRequests.length === 0 && (
                sortedDevices.length > 0 ? (
                  <button
                    onClick={() => setTab("send")}
                    className="cu-group cu-row !rounded-[10px] !py-2 !px-3"
                  >
                    <span className="w-2 h-2 rounded-full bg-[var(--green)] shrink-0" />
                    <span className="flex-1 text-[12px] text-[var(--text-secondary)] truncate">
                      <strong className="font-medium text-[var(--text-primary)]">
                        {sortedDevices.length} nearby device{sortedDevices.length === 1 ? "" : "s"}
                      </strong>{" "}
                      ready to receive
                    </span>
                    <span className="text-[11.5px] font-medium text-[var(--accent)] shrink-0">
                      Send →
                    </span>
                  </button>
                ) : (
                  <div className="rounded-[10px] border border-dashed border-[var(--border-hairline)] bg-[var(--bg-surface)]/45 px-3 py-2.5 text-center space-y-0.5">
                    <div className="text-[11.5px] font-medium text-[var(--text-secondary)]">
                      Drop files or folders here to send
                    </div>
                    {isWindows(platform) && (
                      <div className="text-[10.5px] text-[var(--text-tertiary)]">
                        Or right-click any file in Explorer → Send with QuickShare+
                      </div>
                    )}
                  </div>
                )
              )}
            </div>
          ) : tab === "send" ? (
            <div className="space-y-3">
              {/* Composer */}
              <div className="cu-group p-2.5 space-y-2.5">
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
                    <div className="flex items-center justify-between gap-2">
                      <div className="min-w-0">
                        <div className="text-[13px] font-semibold tabular-nums">
                          {stagedSelection.fileCount} file{stagedSelection.fileCount === 1 ? "" : "s"} •{" "}
                          {formatBytes(stagedSelection.totalBytes)}
                        </div>
                        <div className="text-[11px] text-[var(--text-secondary)] truncate">
                          {stagedSelection.paths.map((p) => p.split(/[\\/]/).pop()).join(", ")}
                        </div>
                      </div>
                      <div className="flex items-center gap-1 shrink-0">
                        <button onClick={onPickFiles} className="cu-btn">
                          + Files
                        </button>
                        <button
                          onClick={onClearStaged}
                          className="cu-icon-btn hover:!text-[var(--red)]"
                          title="Clear selection"
                        >
                          <Trash2 className="w-3.5 h-3.5" strokeWidth={1.75} />
                        </button>
                      </div>
                    </div>
                  ) : (
                    <div className="flex items-center gap-2">
                      <button onClick={onPickFiles} className="cu-btn cu-btn-lg cu-btn-primary flex-1">
                        <FilePlus2 className="w-3.5 h-3.5" strokeWidth={1.75} /> Choose Files
                      </button>
                      <button onClick={onPickFolders} className="cu-btn cu-btn-lg flex-1">
                        <FolderPlus className="w-3.5 h-3.5" strokeWidth={1.75} /> Folder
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
                      className="w-full rounded-[6px] bg-[var(--bg-subtle)] px-2.5 py-1.5 text-[12px] resize-none"
                    />
                    <div className="flex items-center justify-between text-[11px] text-[var(--text-secondary)]">
                      <span>{detectedKind === "url" ? "Link detected" : "Plain text"}</span>
                      <div className="flex items-center gap-2">
                        <kbd className="px-1.5 py-0.5 rounded bg-[var(--bg-subtle)] text-[10px] font-medium text-[var(--text-tertiary)] font-sans">
                          {clipboardShortcutLabel(platform)}
                        </kbd>
                        <button
                          onClick={async () => {
                            const t = await readClipboardText();
                            if (t) setTextDraft(t);
                          }}
                          className="flex items-center gap-1 text-[var(--accent)] font-medium"
                        >
                          <ClipboardPaste className="w-3 h-3" strokeWidth={1.75} /> Paste
                        </button>
                      </div>
                    </div>
                  </div>
                )}
              </div>

              {/* Nearby devices */}
              <div className="space-y-1">
                <div className="flex items-center justify-between px-1">
                  <span className="cu-section-title">Nearby Devices ({sortedDevices.length})</span>
                  <button
                    onClick={onRefreshDevices}
                    className="text-[11px] font-medium text-[var(--accent)] flex items-center gap-1"
                  >
                    {isScanningDevices ? (
                      <CupertinoSpinner size={11} />
                    ) : (
                      <RefreshCw className="w-3 h-3" strokeWidth={1.75} />
                    )}
                    Scan
                  </button>
                </div>

                {sortedDevices.length === 0 ? (
                  <div className="cu-group p-5 text-center text-[12px] text-[var(--text-secondary)]">
                    Looking for nearby Quick Share receivers…
                  </div>
                ) : (
                  <div className="cu-group cu-list cu-list-icons overflow-hidden cu-stagger">
                    {sortedDevices.map((dev, i) => {
                      const fav = settings.favoriteDeviceIds.includes(dev.id);
                      return (
                        <div
                          key={dev.id}
                          role="button"
                          tabIndex={0}
                          style={{ ["--i" as string]: i }}
                          onClick={() => triggerSend(dev.id)}
                          onKeyDown={(e) => {
                            if (e.key === "Enter" || e.key === " ") {
                              e.preventDefault();
                              triggerSend(dev.id);
                            }
                          }}
                          aria-disabled={!canSend}
                          className={`cu-row !py-1.5 ${canSend ? "" : "!opacity-80"}`}
                        >
                          <span className="cu-tile cu-tile-blue">
                            <DeviceTypeIcon
                              type={dev.deviceType}
                              className="w-[15px] h-[15px]" />
                          </span>
                          <div className="min-w-0 flex-1">
                            <div className="text-[13px] font-medium truncate">{dev.name}</div>
                            <div className="text-[11px] text-[var(--text-tertiary)] truncate tabular-nums">
                              {dev.qrPaired ? "QR Paired · " : ""}
                              {stripPort(dev.addresses[0]) ?? "Wi-Fi LAN"}
                            </div>
                          </div>

                          <button
                            onClick={(e) => {
                              e.stopPropagation();
                              onToggleFavorite(dev.id);
                            }}
                            className="p-1 rounded-md"
                            title={fav ? "Remove favorite" : "Favorite"}
                          >
                            <Star
                              strokeWidth={1.75}
                              className={`w-3.5 h-3.5 ${
                                fav
                                  ? "fill-[var(--amber)] text-[var(--amber)]"
                                  : "text-[var(--text-tertiary)]"
                              }`}
                            />
                          </button>
                          <span
                            className={`cu-btn !h-[20px] !px-2.5 !text-[11px] ${
                              canSend ? "cu-btn-primary" : "!text-[var(--text-tertiary)]"
                            }`}
                          >
                            {canSend ? "Send" : "Stage"}
                          </span>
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
                <span className="cu-section-title">Android USB</span>
                <button
                  onClick={scanUsb}
                  className="text-[11px] font-medium text-[var(--accent)] flex items-center gap-1"
                >
                  {usbBusy ? <CupertinoSpinner size={11} /> : <RefreshCw className="w-3 h-3" strokeWidth={1.75} />}
                  Rescan
                </button>
              </div>

              {!usbResult || usbResult.devices.length === 0 ? (
                <div className="cu-group p-5 text-center space-y-1.5">
                  <Usb className="w-6 h-6 text-[var(--text-tertiary)] mx-auto" strokeWidth={1.75} />
                  <div className="text-[13px] font-medium">No USB Phone Connected</div>
                  <p className="text-[11px] text-[var(--text-secondary)]">
                    Plug in an Android phone with USB Debugging or File Transfer enabled.
                  </p>
                </div>
              ) : (
                usbResult.devices.map((d) => (
                  <div key={d.serial} className="cu-group p-3 space-y-2.5">
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-2.5 min-w-0">
                        <span className="cu-tile cu-tile-lg cu-tile-green">
                          <Smartphone strokeWidth={1.75} />
                        </span>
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
                          className="cu-btn cu-btn-lg cu-btn-primary flex-1"
                        >
                          Push Files to Phone
                        </button>
                        <button onClick={onOpenFullWindow} className="cu-btn cu-btn-lg">
                          Browse
                        </button>
                      </div>
                    )}
                  </div>
                ))
              )}
            </div>
          ) : (
            <div className="space-y-1">
              <div className="flex items-center justify-between px-1">
                <span className="cu-section-title">Recent Transfers ({history.length})</span>
                {history.length > 0 &&
                  (confirmClear ? (
                    <button
                      onClick={async () => {
                        await onClearHistory();
                        setConfirmClear(false);
                      }}
                      className="text-[11px] font-medium text-[var(--red)]"
                    >
                      Confirm Clear
                    </button>
                  ) : (
                    <button
                      onClick={() => setConfirmClear(true)}
                      className="text-[11px] text-[var(--text-secondary)] hover:text-[var(--red)]"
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
                <div className="cu-group cu-list cu-list-icons overflow-hidden cu-stagger">
                  {history.slice(0, 12).map((h, i) => (
                    <div
                      key={h.id}
                      style={{ ["--i" as string]: Math.min(i, 8) }}
                      className="px-2.5 py-1.5 min-h-[40px] flex items-center justify-between gap-2"
                    >
                      <div className="flex items-center gap-2.5 min-w-0">
                        <span
                          className={`cu-tile ${
                            h.direction === "inbound"
                              ? "cu-tile-green"
                              : h.direction === "usb"
                              ? "cu-tile-orange"
                              : "cu-tile-blue"
                          }`}
                        >
                          {h.direction === "inbound" ? (
                            <ArrowDownLeft strokeWidth={1.75} />
                          ) : h.direction === "usb" ? (
                            <Usb strokeWidth={1.75} />
                          ) : (
                            <ArrowUpRight strokeWidth={1.75} />
                          )}
                        </span>
                        <div className="min-w-0">
                          <div className="text-[13px] font-medium truncate flex items-center gap-1.5">
                            <span className="truncate">
                              {h.textContent ?? (h.fileNames.join(", ") || "Transfer")}
                            </span>
                            {copiedId === h.id ? (
                              <span className="px-1.5 py-0.5 rounded bg-[var(--green)]/15 text-[var(--green)] text-[10px] font-semibold shrink-0">
                                Copied
                              </span>
                            ) : (
                              h.autoCopied && (
                                <span className="px-1.5 py-0.5 rounded bg-[var(--green)]/15 text-[var(--green)] text-[10px] font-semibold shrink-0">
                                  Auto-copied
                                </span>
                              )
                            )}
                          </div>
                          <div className="text-[11px] text-[var(--text-tertiary)] truncate tabular-nums">
                            {h.error ? (
                              <span className="text-[var(--red)]" title={h.error}>
                                Not sent
                              </span>
                            ) : (
                              formatBytes(h.totalBytes)
                            )}{" "}
                            · {h.deviceName} · {formatRelativeTime(h.timestamp)}
                          </div>
                        </div>
                      </div>

                      <div className="flex items-center gap-0.5 shrink-0">
                        {h.direction === "outbound" && (
                          <button
                            onClick={() => onResend(h)}
                            className={`cu-icon-btn ${h.error ? "!text-[var(--accent)]" : ""}`}
                            title={h.error ? "Retry" : "Send again"}
                            aria-label={h.error ? "Retry" : "Send again"}
                          >
                            <RotateCw className="w-3.5 h-3.5" strokeWidth={1.75} />
                          </button>
                        )}
                        {h.textContent && (
                          <button
                            onClick={() => handleCopyText(h.id, h.textContent!)}
                            className={`cu-icon-btn ${
                              copiedId === h.id ? "!bg-[var(--green)]/15 !text-[var(--green)]" : ""
                            }`}
                            title={copiedId === h.id ? "Copied" : "Copy text"}
                          >
                            {copiedId === h.id ? (
                              <Check className="w-3.5 h-3.5" strokeWidth={2.25} />
                            ) : (
                              <Copy className="w-3.5 h-3.5" strokeWidth={1.75} />
                            )}
                          </button>
                        )}
                        {h.textKind === "url" && h.textContent && (
                          <button
                            onClick={() => api.openExternalUrl(h.textContent!)}
                            className="cu-icon-btn !text-[var(--accent)]"
                            title="Open URL"
                          >
                            <ExternalLink className="w-3.5 h-3.5" strokeWidth={1.75} />
                          </button>
                        )}
                        {h.savedPaths[0] && (
                          <button
                            onClick={() =>
                              api.revealInFinder(h.savedPaths[0]).catch((e) => onNotify(String(e), true))
                            }
                            className="cu-icon-btn"
                            title={`Reveal in ${fileManagerName(platform)}`}
                          >
                            <FolderOpen className="w-3.5 h-3.5" strokeWidth={1.75} />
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
      </div>

      {/* Footer */}
      <footer className="px-3 h-8 border-t border-[var(--border-hairline)] flex items-center justify-between text-[11px] text-[var(--text-secondary)] shrink-0">
        <span className="flex items-center gap-1.5">
          <Activity className="w-3 h-3 text-[var(--green)]" strokeWidth={1.75} />
          LAN Port {listenPort || "—"}
        </span>
        <button
          onClick={onOpenFullWindow}
          className="text-[var(--accent)] font-medium px-1 rounded"
        >
          Full Window →
        </button>
      </footer>
    </div>
  );
}

function SettingToggle({
  label,
  subtitle,
  checked,
  onChange,
}: {
  label: string;
  subtitle?: string;
  checked: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <div className="px-3 min-h-[34px] py-1 flex items-center justify-between gap-2">
      <div className="min-w-0">
        <div>{label}</div>
        {subtitle && (
          <div className="text-[11px] text-[var(--text-secondary)] leading-tight">{subtitle}</div>
        )}
      </div>
      <CupertinoSwitch checked={checked} onChange={onChange} label={label} />
    </div>
  );
}
