import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowDownLeft,
  ArrowUpRight,
  Check,
  Copy,
  ExternalLink,
  FolderOpen,
  RotateCw,
  Trash2,
  Usb,
} from "lucide-react";
import { formatBytes, formatRelativeTime, formatSpeed } from "../lib/format";
import { fileManagerName, type Platform } from "../lib/platform";
import { api, writeClipboardText } from "../lib/tauri";
import type { HistoryEntry } from "../types";

interface ActivityViewProps {
  platform: Platform;
  history: HistoryEntry[];
  onClearHistory: () => Promise<void>;
  onResend: (entry: HistoryEntry) => Promise<void>;
  onNotify: (msg: string, isError?: boolean, extra?: { durationMs?: number }) => void;
}

export function ActivityView({
  platform,
  history,
  onClearHistory,
  onResend,
  onNotify,
}: ActivityViewProps) {
  const [filter, setFilter] = useState<"all" | "inbound" | "outbound" | "usb">("all");
  const [confirmClear, setConfirmClear] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const copiedTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current) clearTimeout(copiedTimerRef.current);
    };
  }, []);

  const filtered = useMemo(() => {
    if (filter === "all") return history;
    return history.filter((h) => h.direction === filter);
  }, [history, filter]);

  const totalBytes = useMemo(
    () => history.reduce((acc, h) => acc + (h.totalBytes || 0), 0),
    [history]
  );

  const handleCopy = async (id: string, text: string) => {
    try {
      await writeClipboardText(text);
      setCopiedId(id);
      if (copiedTimerRef.current) clearTimeout(copiedTimerRef.current);
      copiedTimerRef.current = setTimeout(() => setCopiedId(null), 1500);
      onNotify("Copied to clipboard", false, { durationMs: 1800 });
    } catch (err) {
      onNotify(String(err), true);
    }
  };

  return (
    <div className="h-full flex flex-col p-6 gap-4 overflow-hidden">
      <div className="flex items-center justify-between gap-4" data-tauri-drag-region>
        <div>
          <h1 className="text-[20px] font-semibold tracking-tight text-[var(--text-primary)]">
            Activity
          </h1>
          <p className="text-[12.5px] text-[var(--text-secondary)] tabular-nums">
            {history.length} transfer{history.length === 1 ? "" : "s"} • {formatBytes(totalBytes)} moved
          </p>
        </div>

        <div className="flex items-center gap-2">
          <div className="inline-flex p-0.5 rounded-full bg-[var(--bg-surface)] border border-[var(--border-hairline)]">
            {(
              [
                { id: "all", label: "All" },
                { id: "inbound", label: "Received" },
                { id: "outbound", label: "Sent" },
                { id: "usb", label: "USB" },
              ] as const
            ).map((f) => (
              <button
                key={f.id}
                onClick={() => setFilter(f.id)}
                className={`px-3 py-1 rounded-full text-[12px] font-medium cursor-pointer transition-colors ${
                  filter === f.id
                    ? "bg-[var(--bg-surface-elevated)] text-[var(--text-primary)] shadow-xs"
                    : "text-[var(--text-secondary)]"
                }`}
              >
                {f.label}
              </button>
            ))}
          </div>

          {history.length > 0 &&
            (confirmClear ? (
              <div className="flex items-center gap-1.5">
                <button
                  onClick={async () => {
                    await onClearHistory();
                    setConfirmClear(false);
                  }}
                  className="px-3 py-1.5 rounded-full bg-[var(--red)] text-white text-[12px] font-medium cursor-pointer"
                >
                  Confirm Clear
                </button>
                <button
                  onClick={() => setConfirmClear(false)}
                  className="px-2.5 py-1.5 rounded-full bg-[var(--bg-subtle)] text-[var(--text-secondary)] text-[12px] cursor-pointer"
                >
                  Cancel
                </button>
              </div>
            ) : (
              <button
                onClick={() => setConfirmClear(true)}
                className="p-2 rounded-full bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] border border-[var(--border-hairline)] text-[var(--text-secondary)] cursor-pointer"
                title="Clear history"
              >
                <Trash2 className="w-3.5 h-3.5" />
              </button>
            ))}
        </div>
      </div>

      {filtered.length === 0 ? (
        <div className="glass-card rounded-2xl flex-1 flex flex-col items-center justify-center p-8 text-center">
          <div className="text-[14px] font-medium text-[var(--text-primary)]">
            No Transfers Recorded Yet
          </div>
          <p className="text-[12.5px] text-[var(--text-secondary)] mt-1">
            Completed Quick Share and USB transfers appear here with speed metrics and quick {fileManagerName(platform)} access.
          </p>
        </div>
      ) : (
        <div className="flex-1 overflow-y-auto space-y-2.5 pr-1">
          {filtered.map((item) => {
            const firstPath = item.savedPaths[0];
            return (
              <div
                key={item.id}
                className="glass-card rounded-2xl p-4 flex items-center justify-between gap-4"
              >
                <div className="flex items-center gap-3.5 min-w-0">
                  <div
                    className={`w-9 h-9 rounded-xl flex items-center justify-center shrink-0 ${
                      item.direction === "inbound"
                        ? "bg-[var(--green)]/15 text-[var(--green)]"
                        : item.direction === "usb"
                        ? "bg-[var(--amber)]/15 text-[var(--amber)]"
                        : "bg-[var(--accent-soft)] text-[var(--accent)]"
                    }`}
                  >
                    {item.direction === "inbound" ? (
                      <ArrowDownLeft className="w-4 h-4" />
                    ) : item.direction === "usb" ? (
                      <Usb className="w-4 h-4" />
                    ) : (
                      <ArrowUpRight className="w-4 h-4" />
                    )}
                  </div>

                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <span className="text-[13.5px] font-semibold text-[var(--text-primary)] truncate">
                        {item.textContent
                          ? item.textContent
                          : item.fileNames.length > 0
                          ? item.fileNames.join(", ")
                          : "Transfer"}
                      </span>
                      {item.autoCopied && (
                        <span className="px-1.5 py-0.5 rounded bg-[var(--green)]/15 text-[var(--green)] text-[10px] font-semibold shrink-0">
                          Auto-copied
                        </span>
                      )}
                      {item.error && (
                        <span className="px-1.5 py-0.5 rounded bg-[var(--red)]/15 text-[var(--red)] text-[10px] font-semibold shrink-0">
                          Not sent
                        </span>
                      )}
                    </div>
                    <div className="text-[12px] text-[var(--text-secondary)] tabular-nums mt-0.5">
                      {item.direction === "inbound"
                        ? "From"
                        : item.direction === "usb"
                        ? "USB •"
                        : "To"}{" "}
                      {item.deviceName} •{" "}
                      {item.error ??
                        `${formatBytes(item.totalBytes)} • ${formatSpeed(item.averageBps)}`}{" "}
                      • {formatRelativeTime(item.timestamp)}
                    </div>
                  </div>
                </div>

                <div className="flex items-center gap-1.5 shrink-0">
                  {item.direction === "outbound" && (
                    <button
                      onClick={() => onResend(item)}
                      className={`px-2.5 py-1.5 rounded-lg text-[12px] font-medium flex items-center gap-1 cursor-pointer ${
                        item.error
                          ? "bg-[var(--accent-soft)] text-[var(--accent)]"
                          : "bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-primary)]"
                      }`}
                    >
                      <RotateCw className="w-3.5 h-3.5" /> {item.error ? "Retry" : "Send Again"}
                    </button>
                  )}
                  {item.textContent && (
                    <>
                      <button
                        onClick={() => handleCopy(item.id, item.textContent!)}
                        className={`px-2.5 py-1.5 rounded-lg text-[12px] font-medium flex items-center gap-1 cursor-pointer transition-colors ${
                          copiedId === item.id
                            ? "bg-[var(--green)]/15 text-[var(--green)]"
                            : "bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-primary)]"
                        }`}
                      >
                        {copiedId === item.id ? (
                          <Check className="w-3.5 h-3.5" />
                        ) : (
                          <Copy className="w-3.5 h-3.5" />
                        )}
                        {copiedId === item.id ? "Copied" : "Copy"}
                      </button>
                      {item.textKind === "url" && (
                        <button
                          onClick={() =>
                            api.openExternalUrl(item.textContent!).catch((e) => onNotify(String(e), true))
                          }
                          className="px-2.5 py-1.5 rounded-lg bg-[var(--accent-soft)] text-[var(--accent)] text-[12px] font-medium flex items-center gap-1 cursor-pointer"
                        >
                          <ExternalLink className="w-3.5 h-3.5" /> Open
                        </button>
                      )}
                    </>
                  )}
                  {firstPath && (
                    <button
                      onClick={() =>
                        api.revealInFinder(firstPath).catch((e) => onNotify(String(e), true))
                      }
                      className="px-2.5 py-1.5 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[12px] font-medium text-[var(--text-primary)] flex items-center gap-1 cursor-pointer"
                    >
                      <FolderOpen className="w-3.5 h-3.5" /> {fileManagerName(platform)}
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
