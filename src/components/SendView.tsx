import { useEffect, useMemo, useState } from "react";
import {
  ClipboardPaste,
  FilePlus2,
  FolderPlus,
  Link2,
  QrCode,
  RefreshCw,
  Send,
  Star,
  Trash2,
  Type,
  X,
} from "lucide-react";
import { detectTextKind, formatBytes, formatEta, formatSpeed, stripPort } from "../lib/format";
import { clipboardShortcutLabel, osDisplayName, type Platform } from "../lib/platform";
import { readClipboardText } from "../lib/tauri";
import type {
  RemoteDeviceInfo,
  StagedSelectionInfo,
  TextKind,
  TransferProgress,
} from "../types";
import { DeviceTypeIcon } from "./Logo";

interface SendViewProps {
  platform: Platform;
  devices: RemoteDeviceInfo[];
  favoriteIds: string[];
  onToggleFavorite: (deviceId: string) => void;
  onRefreshDevices: () => void;
  stagedSelection: StagedSelectionInfo | null;
  prefillText: { text: string; nonce: number } | null;
  onPickFiles: () => void;
  onPickFolders: () => void;
  onClearStaged: () => void;
  onSendFiles: (deviceId: string) => void;
  onSendText: (deviceId: string, content: string, kind: TextKind) => void;
  onQuickSendClipboard: (deviceId?: string) => void;
  activeOutbound: {
    transferId: string;
    deviceName: string;
    pinCode?: string;
    progress?: TransferProgress;
    speedHistory: number[];
  } | null;
  onCancelTransfer: (transferId: string) => void;
  onOpenSendQr: () => void;
  isDraggingFiles: boolean;
}

export function SendView({
  platform,
  devices,
  favoriteIds,
  onToggleFavorite,
  onRefreshDevices,
  stagedSelection,
  prefillText,
  onPickFiles,
  onPickFolders,
  onClearStaged,
  onSendFiles,
  onSendText,
  onQuickSendClipboard,
  activeOutbound,
  onCancelTransfer,
  onOpenSendQr,
  isDraggingFiles,
}: SendViewProps) {
  const [composerMode, setComposerMode] = useState<"files" | "text">("files");
  const [textDraft, setTextDraft] = useState("");
  const [refreshing, setRefreshing] = useState(false);

  useEffect(() => {
    if (prefillText) {
      setComposerMode("text");
      setTextDraft(prefillText.text);
    }
  }, [prefillText]);

  const detectedTextKind: TextKind = useMemo(() => detectTextKind(textDraft), [textDraft]);

  const sortedDevices = useMemo(() => {
    return [...devices].sort((a, b) => {
      const af = favoriteIds.includes(a.id) ? 0 : 1;
      const bf = favoriteIds.includes(b.id) ? 0 : 1;
      if (af !== bf) return af - bf;
      if (a.qrPaired !== b.qrPaired) return a.qrPaired ? -1 : 1;
      return a.name.localeCompare(b.name);
    });
  }, [devices, favoriteIds]);

  const canSend =
    !activeOutbound &&
    (composerMode === "files"
      ? Boolean(stagedSelection && stagedSelection.paths.length > 0)
      : textDraft.trim().length > 0);

  const handlePaste = async () => {
    const txt = await readClipboardText();
    if (txt) {
      setTextDraft(txt);
      setComposerMode("text");
    }
  };

  const handleRefresh = () => {
    setRefreshing(true);
    onRefreshDevices();
    setTimeout(() => setRefreshing(false), 600);
  };

  const handleSendTo = (deviceId: string) => {
    if (!canSend) return;
    if (composerMode === "files") {
      onSendFiles(deviceId);
    } else {
      onSendText(deviceId, textDraft.trim(), detectedTextKind);
    }
  };

  return (
    <div className="h-full flex flex-col p-6 gap-5 overflow-y-auto relative">
      {isDraggingFiles && (
        <div className="absolute inset-3 z-40 rounded-2xl border-2 border-dashed border-[var(--accent)] bg-[var(--accent)]/10 backdrop-blur-xs flex flex-col items-center justify-center pointer-events-none">
          <FilePlus2 className="w-10 h-10 text-[var(--accent)] mb-2" />
          <div className="text-[16px] font-semibold text-[var(--text-primary)]">
            Drop Files or Folders to Stage
          </div>
          <div className="text-[12.5px] text-[var(--text-secondary)]">
            Unlimited files supported
          </div>
        </div>
      )}

      {/* Header */}
      <div data-tauri-drag-region>
        <h1 className="text-[20px] font-semibold tracking-tight text-[var(--text-primary)]">
          Send
        </h1>
        <p className="text-[12.5px] text-[var(--text-secondary)]">
          Drop files, folders, or send instant links &amp; clipboard text
        </p>
      </div>

      {/* What to send on the left, shortcuts on the right */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="inline-flex h-8 p-0.5 rounded-full bg-[var(--bg-surface)] border border-[var(--border-hairline)]">
          <button
            onClick={() => setComposerMode("files")}
            className={`px-3 rounded-full whitespace-nowrap text-[12px] font-medium flex items-center gap-1.5 cursor-pointer transition-colors ${
              composerMode === "files"
                ? "bg-[var(--bg-surface-elevated)] text-[var(--text-primary)] shadow-xs"
                : "text-[var(--text-secondary)]"
            }`}
          >
            <FilePlus2 className="w-3.5 h-3.5 shrink-0" /> Files
          </button>
          <button
            onClick={() => setComposerMode("text")}
            className={`px-3 rounded-full whitespace-nowrap text-[12px] font-medium flex items-center gap-1.5 cursor-pointer transition-colors ${
              composerMode === "text"
                ? "bg-[var(--bg-surface-elevated)] text-[var(--text-primary)] shadow-xs"
                : "text-[var(--text-secondary)]"
            }`}
          >
            <Type className="w-3.5 h-3.5 shrink-0" /> Text &amp; Link
          </button>
        </div>

        <div className="flex items-center gap-2">
          <button
            onClick={() => onQuickSendClipboard()}
            className="px-3 h-8 rounded-full whitespace-nowrap bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] border border-[var(--border-hairline)] text-[12px] font-medium text-[var(--text-primary)] flex items-center gap-1.5 cursor-pointer"
            title={`Send current ${osDisplayName(platform)} clipboard (${clipboardShortcutLabel(platform)})`}
          >
            <ClipboardPaste className="w-3.5 h-3.5 shrink-0 text-[var(--accent)]" />
            Send Clipboard
            <kbd className="px-1 rounded leading-4 bg-[var(--bg-subtle)] text-[10px] text-[var(--text-secondary)]">
              {clipboardShortcutLabel(platform)}
            </kbd>
          </button>

          <button
            onClick={onOpenSendQr}
            className="px-3 h-8 rounded-full whitespace-nowrap bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] border border-[var(--border-hairline)] text-[12px] font-medium text-[var(--text-primary)] flex items-center gap-1.5 cursor-pointer"
          >
            <QrCode className="w-3.5 h-3.5 shrink-0 text-[var(--accent)]" />
            Show Send QR
          </button>
        </div>
      </div>

      {/* Payload Composer Card */}
      {composerMode === "files" ? (
        <div className="glass-card rounded-2xl p-4">
          {stagedSelection && stagedSelection.fileCount > 0 ? (
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="flex items-center gap-3 min-w-0">
                <div className="w-10 h-10 rounded-xl bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center shrink-0">
                  <FilePlus2 className="w-5 h-5" />
                </div>
                <div className="min-w-0">
                  <div className="text-[14px] font-semibold text-[var(--text-primary)] tabular-nums">
                    {stagedSelection.fileCount} file{stagedSelection.fileCount === 1 ? "" : "s"} staged •{" "}
                    {formatBytes(stagedSelection.totalBytes)}
                  </div>
                  <div className="text-[12px] text-[var(--text-secondary)] truncate max-w-md">
                    {stagedSelection.paths.map((p) => p.split(/[\\/]/).pop()).join(", ")}
                  </div>
                </div>
              </div>

              <div className="flex items-center gap-2">
                <button
                  onClick={onPickFiles}
                  className="px-3 py-1.5 rounded-xl bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[12px] font-medium text-[var(--text-primary)] cursor-pointer"
                >
                  + Files
                </button>
                <button
                  onClick={onPickFolders}
                  className="px-3 py-1.5 rounded-xl bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[12px] font-medium text-[var(--text-primary)] cursor-pointer"
                >
                  + Folder
                </button>
                <button
                  onClick={onClearStaged}
                  className="p-1.5 rounded-xl hover:bg-[var(--red)]/10 text-[var(--text-tertiary)] hover:text-[var(--red)] cursor-pointer"
                  title="Clear staged items"
                >
                  <Trash2 className="w-4 h-4" />
                </button>
              </div>
            </div>
          ) : (
            <div className="flex flex-col sm:flex-row items-center justify-between gap-4 py-2 px-1">
              <div className="text-center sm:text-left">
                <div className="text-[14px] font-medium text-[var(--text-primary)]">
                  Drag &amp; drop files or folders anywhere
                </div>
                <div className="text-[12px] text-[var(--text-secondary)]">
                  No 128-file limit • Preserves folder hierarchy • Pipelined Rust AES encryption
                </div>
              </div>
              <div className="flex items-center gap-2 shrink-0">
                <button
                  onClick={onPickFiles}
                  className="px-3.5 py-2 rounded-xl bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer transition-colors"
                >
                  <FilePlus2 className="w-4 h-4" /> Choose Files
                </button>
                <button
                  onClick={onPickFolders}
                  className="px-3.5 py-2 rounded-xl bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-primary)] text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer transition-colors"
                >
                  <FolderPlus className="w-4 h-4" /> Choose Folder
                </button>
              </div>
            </div>
          )}
        </div>
      ) : (
        <div className="glass-card rounded-2xl p-4 space-y-2.5">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2 text-[12px] font-medium text-[var(--text-secondary)]">
              {detectedTextKind === "url" ? (
                <>
                  <Link2 className="w-3.5 h-3.5 text-[var(--accent)]" />
                  <span>Detected HTTP/HTTPS Link (opens natively on peer)</span>
                </>
              ) : (
                <>
                  <Type className="w-3.5 h-3.5" />
                  <span>Plain Text / Clipboard Note</span>
                </>
              )}
            </div>
            <button
              onClick={handlePaste}
              className="px-2.5 py-1 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[11.5px] font-medium text-[var(--text-primary)] flex items-center gap-1 cursor-pointer"
            >
              <ClipboardPaste className="w-3.5 h-3.5" /> Paste Clipboard
            </button>
          </div>
          <textarea
            rows={3}
            value={textDraft}
            onChange={(e) => setTextDraft(e.target.value)}
            placeholder="Paste a URL, command snippet, or message to beam..."
            className="w-full rounded-xl bg-[var(--bg-subtle)] border border-[var(--border-hairline)] focus:outline-none focus:border-[var(--accent)] px-3.5 py-2.5 text-[13px] text-[var(--text-primary)] resize-none"
          />
        </div>
      )}

      {/* Active Outbound Transfer Telemetry */}
      {activeOutbound && (
        <div className="glass-elevated rounded-2xl p-4 space-y-3">
          <div className="flex items-center justify-between gap-3">
            <div>
              <div className="flex items-center gap-2">
                <span className="text-[14px] font-semibold text-[var(--text-primary)]">
                  Sending to {activeOutbound.deviceName}
                </span>
                {activeOutbound.pinCode && (
                  <span className="px-2 py-0.5 rounded-md bg-[var(--bg-subtle)] border border-[var(--border-hairline)] text-[11.5px] font-semibold tabular-nums text-[var(--text-primary)]">
                    PIN {activeOutbound.pinCode}
                  </span>
                )}
              </div>
              <div className="text-[12px] text-[var(--text-secondary)] tabular-nums mt-0.5">
                {activeOutbound.progress
                  ? `${formatBytes(activeOutbound.progress.bytesTransferred)} / ${formatBytes(
                      activeOutbound.progress.totalBytes
                    )} • ${activeOutbound.progress.currentFile ?? ""}`
                  : "Waiting for recipient approval..."}
              </div>
            </div>

            <div className="flex items-center gap-3">
              {activeOutbound.progress && (
                <div className="text-right tabular-nums">
                  <div className="text-[14px] font-semibold text-[var(--accent)]">
                    {formatSpeed(
                      activeOutbound.progress.instantBps || activeOutbound.progress.averageBps
                    )}
                  </div>
                  <div className="text-[11px] text-[var(--text-tertiary)]">
                    {formatEta(activeOutbound.progress.etaSeconds)}
                  </div>
                </div>
              )}
              <button
                onClick={() => onCancelTransfer(activeOutbound.transferId)}
                className="p-2 rounded-xl bg-[var(--bg-subtle)] hover:bg-[var(--red)]/15 text-[var(--text-secondary)] hover:text-[var(--red)] cursor-pointer"
                title="Cancel transfer"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
          </div>

          {activeOutbound.progress && (
            <div className="space-y-2">
              <div className="h-2 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                <div
                  className="h-full rounded-full bg-[var(--accent)] transition-[width] duration-500 ease-[cubic-bezier(0.32,0.72,0,1)]"
                  style={{
                    width: `${
                      activeOutbound.progress.totalBytes > 0
                        ? Math.min(
                            100,
                            Math.round(
                              (activeOutbound.progress.bytesTransferred /
                                activeOutbound.progress.totalBytes) *
                                100
                            )
                          )
                        : 100
                    }%`,
                  }}
                />
              </div>
              {activeOutbound.speedHistory.length > 1 && (
                <SpeedSparkline samples={activeOutbound.speedHistory} />
              )}
            </div>
          )}
        </div>
      )}

      {/* Nearby Receivers */}
      <div className="flex-1 flex flex-col min-h-0">
        <div className="flex items-center justify-between mb-2.5">
          <h2 className="text-[13px] font-semibold text-[var(--text-secondary)] uppercase tracking-wider">
            Nearby Devices ({sortedDevices.length})
          </h2>
          <button
            onClick={handleRefresh}
            className="text-[12px] text-[var(--accent)] hover:underline flex items-center gap-1 cursor-pointer"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${refreshing ? "animate-spin" : ""}`} />
            Refresh
          </button>
        </div>

        {sortedDevices.length === 0 ? (
          <div className="glass-card rounded-2xl flex-1 flex flex-col items-center justify-center p-8 text-center">
            <div className="w-11 h-11 rounded-2xl bg-[var(--bg-subtle)] flex items-center justify-center text-[var(--text-tertiary)] mb-3">
              <Send className="w-5 h-5" />
            </div>
            <div className="text-[14px] font-medium text-[var(--text-primary)]">
              Searching local network...
            </div>
            <p className="text-[12.5px] text-[var(--text-secondary)] max-w-sm mt-1">
              Make sure your phone or PC is on the same Wi-Fi with Quick Share open, or click{" "}
              <button onClick={onOpenSendQr} className="text-[var(--accent)] hover:underline cursor-pointer">
                Show Send QR
              </button>{" "}
              to pair directly.
            </p>
          </div>
        ) : (
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
            {sortedDevices.map((dev) => {
              const isFav = favoriteIds.includes(dev.id);
              return (
                <div
                  key={dev.id}
                  onClick={() => handleSendTo(dev.id)}
                  className={`glass-card rounded-2xl p-4 flex flex-col justify-between gap-3 transition-all ${
                    canSend
                      ? "hover:border-[var(--accent)]/50 hover:shadow-md cursor-pointer"
                      : "opacity-80"
                  }`}
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="flex items-center gap-3 min-w-0">
                      <div className="w-10 h-10 rounded-xl bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center shrink-0">
                        <DeviceTypeIcon type={dev.deviceType} className="w-5 h-5" />
                      </div>
                      <div className="min-w-0">
                        <div className="text-[14px] font-semibold text-[var(--text-primary)] truncate">
                          {dev.name}
                        </div>
                        <div className="text-[11.5px] text-[var(--text-tertiary)] truncate">
                          {dev.qrPaired ? "QR Paired • Wi-Fi LAN" : "Wi-Fi LAN"}
                        </div>
                      </div>
                    </div>

                    <button
                      onClick={(e) => {
                        e.stopPropagation();
                        onToggleFavorite(dev.id);
                      }}
                      className="p-1 rounded-lg hover:bg-[var(--bg-hover)] cursor-pointer"
                      title={isFav ? "Unpin favorite" : "Pin favorite"}
                    >
                      <Star
                        className={`w-4 h-4 ${
                          isFav
                            ? "fill-[var(--amber)] text-[var(--amber)]"
                            : "text-[var(--text-tertiary)]"
                        }`}
                      />
                    </button>
                  </div>

                  <div className="flex items-center justify-between pt-1">
                    <span className="text-[11px] text-[var(--text-tertiary)] tabular-nums">
                      {stripPort(dev.addresses[0]) ?? "Local"}
                    </span>
                    <span
                      className={`px-2.5 py-1 rounded-lg text-[11.5px] font-medium ${
                        canSend
                          ? "bg-[var(--accent)] text-white"
                          : "bg-[var(--bg-subtle)] text-[var(--text-tertiary)]"
                      }`}
                    >
                      {canSend ? "Click to Send" : "Stage items first"}
                    </span>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}

function SpeedSparkline({ samples }: { samples: number[] }) {
  const max = Math.max(...samples, 1);
  const w = 320;
  const h = 28;
  const points = samples
    .map((val, idx) => {
      const x = (idx / Math.max(samples.length - 1, 1)) * w;
      const y = h - (val / max) * (h - 4) - 2;
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(" ");

  return (
    <svg viewBox={`0 0 ${w} ${h}`} className="w-full h-7 overflow-visible">
      <polyline
        fill="none"
        stroke="var(--accent)"
        strokeWidth="2"
        strokeLinecap="round"
        strokeLinejoin="round"
        points={points}
      />
    </svg>
  );
}
