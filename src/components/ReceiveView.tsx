import { Check, FolderOpen, QrCode, ShieldCheck, X } from "lucide-react";
import { formatBytes, formatEta, formatSpeed } from "../lib/format";
import { deviceNoun, type Platform } from "../lib/platform";
import type {
  QrPairingResult,
  TransferProgress,
  TransferRequest,
  VisibilityMode,
} from "../types";
import { AttentionCard } from "./CupertinoControls";
import { DeviceTypeIcon, TwoArrowLogo } from "./Logo";

interface ReceiveViewProps {
  platform: Platform;
  deviceName: string;
  listenPort: number;
  downloadDir: string;
  visibility: VisibilityMode;
  onChangeVisibility: (mode: VisibilityMode) => void;
  incomingRequests: TransferRequest[];
  activeInboundProgress: Record<string, TransferProgress>;
  onRespondConsent: (req: TransferRequest, accepted: boolean, alsoTrust: boolean) => void;
  attention?: { transferId: string; nonce: number } | null;
  pairedQr: QrPairingResult | null;
  onOpenReceiveQr: () => void;
  onClearReceiveQr: () => void;
  onOpenDownloads: () => void;
}

export function ReceiveView({
  platform,
  deviceName,
  listenPort,
  downloadDir,
  visibility,
  onChangeVisibility,
  incomingRequests,
  activeInboundProgress,
  onRespondConsent,
  attention = null,
  pairedQr,
  onOpenReceiveQr,
  onClearReceiveQr,
  onOpenDownloads,
}: ReceiveViewProps) {
  const isListening = visibility !== "paused";
  const progressList = Object.values(activeInboundProgress);

  return (
    <div className="h-full flex flex-col justify-between p-6 overflow-y-auto">
      {/* Top Bar */}
      <div className="flex items-center justify-between gap-4" data-tauri-drag-region>
        <div>
          <h1 className="text-[20px] font-semibold tracking-tight text-[var(--text-primary)]">
            Receive
          </h1>
          <p className="text-[12.5px] text-[var(--text-secondary)]">
            {isListening
              ? listenPort > 0
                ? `Visible as "${deviceName}" on port ${listenPort}`
                : `Starting Quick Share as "${deviceName}"…`
              : "Receiving is paused"}
          </p>
        </div>

        <div className="flex items-center gap-2">
          {pairedQr ? (
            <button
              onClick={onClearReceiveQr}
              className="px-3 py-1.5 rounded-full bg-[var(--accent-soft)] text-[var(--accent)] text-[12px] font-medium flex items-center gap-1.5 cursor-pointer"
              title="Click to clear active QR pairing"
            >
              <QrCode className="w-3.5 h-3.5" />
              QR Paired
              <X className="w-3 h-3 opacity-70" />
            </button>
          ) : (
            <button
              onClick={onOpenReceiveQr}
              className="px-3 py-1.5 rounded-full bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] border border-[var(--border-hairline)] text-[12px] font-medium text-[var(--text-primary)] flex items-center gap-1.5 cursor-pointer transition-colors"
            >
              <QrCode className="w-3.5 h-3.5 text-[var(--accent)]" />
              Pair via QR
            </button>
          )}

          <button
            onClick={onOpenDownloads}
            className="px-3 py-1.5 rounded-full bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] border border-[var(--border-hairline)] text-[12px] font-medium text-[var(--text-primary)] flex items-center gap-1.5 cursor-pointer transition-colors"
            title={downloadDir}
          >
            <FolderOpen className="w-3.5 h-3.5 text-[var(--text-secondary)]" />
            Downloads
          </button>
        </div>
      </div>

      {/* Center AirDrop Radar + Active Requests */}
      <div className="my-auto py-4 flex flex-col items-center justify-center">
        {incomingRequests.length === 0 && progressList.length === 0 ? (
          <div className="flex flex-col items-center text-center max-w-md">
            <div className="relative w-44 h-44 flex items-center justify-center mb-5">
              {isListening && (
                <>
                  <span className="animate-radar-1 absolute inset-0 rounded-full border border-[var(--accent)]/35" />
                  <span className="animate-radar-2 absolute inset-0 rounded-full border border-[var(--accent)]/25" />
                </>
              )}
              <div className="absolute inset-6 rounded-full border border-[var(--border-hairline)] bg-[var(--bg-surface)]/60" />
              <div className="relative w-20 h-20 rounded-[22px] glass-elevated flex items-center justify-center">
                <TwoArrowLogo size={42} monochrome={!isListening} />
              </div>
            </div>

            <h2 className="text-[16px] font-semibold text-[var(--text-primary)]">
              {isListening ? "Ready for Quick Share" : "Receiving Paused"}
            </h2>
            <p className="text-[13px] text-[var(--text-secondary)] mt-1.5 leading-relaxed">
              {isListening
                ? `Open Quick Share on your Android phone, Windows PC, or nearby Mac and choose this ${deviceNoun(platform)} to send files, folders, or links.`
                : "Switch visibility back to Everyone or Trusted Only to appear to nearby devices."}
            </p>
          </div>
        ) : (
          <div className="w-full max-w-xl space-y-3">
            {incomingRequests.map((req) => (
              <AttentionCard
                key={req.transferId}
                transferId={req.transferId}
                attention={attention}
                className="cu-group ring-1 ring-[var(--accent)]/45 p-5 space-y-4"
              >
                <div className="flex items-start justify-between gap-3">
                  <div className="flex items-center gap-3">
                    <span className="cu-avatar-ring rounded-[10px]">
                      <span className="cu-tile cu-tile-lg cu-tile-blue !w-10 !h-10 !rounded-[10px]">
                        <DeviceTypeIcon type={req.device.deviceType} className="w-5 h-5" />
                      </span>
                    </span>
                    <div>
                      <div className="flex items-center gap-2">
                        <span className="text-[15px] font-semibold text-[var(--text-primary)]">
                          {req.device.name}
                        </span>
                        {req.trusted && (
                          <span className="px-2 py-0.5 rounded-full text-[11px] font-medium bg-[var(--green)]/15 text-[var(--green)] flex items-center gap-1">
                            <ShieldCheck className="w-3 h-3" /> Trusted
                          </span>
                        )}
                        {req.qrVerified && (
                          <span className="px-2 py-0.5 rounded-full text-[11px] font-medium bg-[var(--accent-soft)] text-[var(--accent)]">
                            QR Verified
                          </span>
                        )}
                      </div>
                      <div className="text-[12.5px] text-[var(--text-secondary)]">
                        {req.text
                          ? `Wants to share a ${req.text.kind === "url" ? "link" : "text note"} (${formatBytes(req.totalBytes)})`
                          : `Wants to send ${req.files.length} file${req.files.length === 1 ? "" : "s"} • ${formatBytes(req.totalBytes)}`}
                      </div>
                    </div>
                  </div>

                  <div className="px-3 py-1 rounded-lg bg-[var(--bg-subtle)] border border-[var(--border-hairline)] text-center">
                    <div className="text-[10px] uppercase tracking-wider text-[var(--text-tertiary)] font-medium">
                      PIN
                    </div>
                    <div className="text-[15px] font-semibold tabular-nums text-[var(--text-primary)]">
                      {req.pinCode}
                    </div>
                  </div>
                </div>

                {req.files.length > 0 && (
                  <div className="max-h-28 overflow-y-auto rounded-xl bg-[var(--bg-subtle)] px-3 py-2 space-y-1">
                    {req.files.slice(0, 6).map((f, idx) => (
                      <div
                        key={idx}
                        className="flex items-center justify-between text-[12px] text-[var(--text-secondary)]"
                      >
                        <span className="truncate pr-3 text-[var(--text-primary)]">{f.name}</span>
                        <span className="shrink-0 tabular-nums">{formatBytes(f.size)}</span>
                      </div>
                    ))}
                    {req.files.length > 6 && (
                      <div className="text-[11px] text-[var(--text-tertiary)] pt-0.5">
                        +{req.files.length - 6} more item(s)
                      </div>
                    )}
                  </div>
                )}

                <div className="flex items-center justify-end gap-2 pt-1">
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
                      <ShieldCheck className="w-3.5 h-3.5 text-[var(--accent)]" />
                      Trust & Accept
                    </button>
                  )}
                  <button
                    data-accept
                    onClick={() => onRespondConsent(req, true, false)}
                    className="cu-btn cu-btn-lg cu-btn-primary"
                  >
                    <Check className="w-4 h-4" />
                    Accept
                  </button>
                </div>
              </AttentionCard>
            ))}

            {progressList.map((prog) => {
              const pct =
                prog.totalBytes > 0
                  ? Math.min(100, Math.round((prog.bytesTransferred / prog.totalBytes) * 100))
                  : 100;
              return (
                <div key={prog.transferId} className="glass-card rounded-2xl p-5 space-y-3">
                  <div className="flex items-center justify-between">
                    <div>
                      <div className="text-[14px] font-semibold text-[var(--text-primary)]">
                        Receiving {prog.currentFile ?? "Files"}
                      </div>
                      <div className="text-[12px] text-[var(--text-secondary)] tabular-nums">
                        {formatBytes(prog.bytesTransferred)} of {formatBytes(prog.totalBytes)} •{" "}
                        {prog.completedFiles}/{prog.totalFiles} files
                      </div>
                    </div>
                    <div className="text-right tabular-nums">
                      <div className="text-[14px] font-semibold text-[var(--accent)]">
                        {formatSpeed(prog.instantBps || prog.averageBps)}
                      </div>
                      <div className="text-[11px] text-[var(--text-tertiary)]">
                        {formatEta(prog.etaSeconds)}
                      </div>
                    </div>
                  </div>
                  <div className="h-2 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                    <div
                      className="h-full rounded-full bg-[var(--accent)] transition-[width] duration-500 ease-[cubic-bezier(0.32,0.72,0,1)]"
                      style={{ width: `${pct}%` }}
                    />
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Bottom Visibility Segmented Control */}
      <div className="flex items-center justify-center">
        <div className="inline-flex p-1 rounded-full bg-[var(--bg-surface)] border border-[var(--border-hairline)] shadow-xs">
          {(
            [
              { id: "everyone", label: "Everyone" },
              { id: "trusted_only", label: "Trusted Only" },
              { id: "paused", label: "Paused" },
            ] as const
          ).map((opt) => {
            const active = visibility === opt.id;
            return (
              <button
                key={opt.id}
                onClick={() => onChangeVisibility(opt.id)}
                className={`px-4 py-1.5 rounded-full text-[12.5px] font-medium transition-all cursor-pointer ${
                  active
                    ? "bg-[var(--bg-surface-elevated)] text-[var(--text-primary)] shadow-xs"
                    : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                }`}
              >
                {opt.label}
              </button>
            );
          })}
        </div>
      </div>
    </div>
  );
}
