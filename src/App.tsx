import { useCallback, useEffect, useState } from "react";
import { Check, Copy, ExternalLink, X } from "lucide-react";
import { ActivityView } from "./components/ActivityView";
import { CupertinoProgressRing, CupertinoSpinner } from "./components/CupertinoControls";
import { DoctorSettingsView } from "./components/DoctorSettingsView";
import { TwoArrowLogo } from "./components/Logo";
import { MenuBarPopover } from "./components/MenuBarPopover";
import { QrModal } from "./components/QrModal";
import { ReceiveView } from "./components/ReceiveView";
import { SendView } from "./components/SendView";
import { type NavTab, Sidebar } from "./components/Sidebar";
import { UsbView } from "./components/UsbView";
import { formatBytes, formatSpeed } from "./lib/format";
import {
  api,
  isTauri,
  listenBackendToast,
  listenDragDrop,
  listenEvents,
  listenOutboundStarted,
  listenPrefillText,
  listenSettingsUpdated,
  writeClipboardText,
} from "./lib/tauri";
import type {
  AppSettings,
  HistoryEntry,
  QrPairingResult,
  RemoteDeviceInfo,
  SendQrSession,
  StagedSelectionInfo,
  TextKind,
  TransferProgress,
  TransferRequest,
  TrustedDevice,
  VisibilityMode,
} from "./types";

interface ToastItem {
  id: number;
  message: string;
  isError?: boolean;
  textContent?: string;
  isUrl?: boolean;
  autoCopied?: boolean;
}

type PreviewMenuBarMode = "idle" | "scanning" | "transferring" | "incoming";

export function App() {
  const queryMode =
    typeof window !== "undefined"
      ? new URLSearchParams(window.location.search).get("mode")
      : null;

  const [previewShell, setPreviewShell] = useState<"popover" | "window">(
    queryMode === "window" ? "window" : "popover"
  );
  const [previewBarState, setPreviewBarState] = useState<PreviewMenuBarMode>("idle");

  const activeShell = isTauri()
    ? queryMode === "window"
      ? "window"
      : "popover"
    : previewShell;

  const [activeTab, setActiveTab] = useState<NavTab>("receive");
  const [settings, setSettings] = useState<AppSettings>({
    deviceName: "Mac",
    downloadDir: "",
    visibility: "everyone",
    autoAcceptTrusted: true,
    autoAcceptQr: true,
    notificationsEnabled: true,
    appearance: "system",
    favoriteDeviceIds: [],
    autoCopyClipboard: "trusted_only",
    skipSensitiveClipboard: true,
    clipboardShortcutEnabled: true,
    lastTextTargetId: null,
  });
  const [listenPort, setListenPort] = useState(0);
  const [trustedDevices, setTrustedDevices] = useState<TrustedDevice[]>([]);
  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [devices, setDevices] = useState<RemoteDeviceInfo[]>([]);
  const [usbCount, setUsbCount] = useState(0);
  const [isScanningDevices, setIsScanningDevices] = useState(false);

  const [incomingRequests, setIncomingRequests] = useState<TransferRequest[]>([]);
  const [inboundProgress, setInboundProgress] = useState<Record<string, TransferProgress>>({});
  const [stagedSelection, setStagedSelection] = useState<StagedSelectionInfo | null>(null);
  const [activeOutbound, setActiveOutbound] = useState<{
    transferId: string;
    deviceName: string;
    pinCode?: string;
    progress?: TransferProgress;
    speedHistory: number[];
  } | null>(null);

  const [sendQr, setSendQr] = useState<SendQrSession | null>(null);
  const [receiveQrModal, setReceiveQrModal] = useState(false);
  const [pairedQr, setPairedQr] = useState<QrPairingResult | null>(null);
  const [isDraggingFiles, setIsDraggingFiles] = useState(false);
  const [prefillText, setPrefillText] = useState<{ text: string; nonce: number } | null>(null);
  const [toasts, setToasts] = useState<ToastItem[]>([]);

  const notify = useCallback(
    (
      message: string,
      isError = false,
      extra?: { textContent?: string; isUrl?: boolean; autoCopied?: boolean }
    ) => {
      const id = Date.now() + Math.random();
      setToasts((prev) => [...prev.slice(-2), { id, message, isError, ...extra }]);
      setTimeout(() => {
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, extra?.textContent ? 9000 : 4200);
    },
    []
  );

  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const resolved =
        settings.appearance === "system"
          ? mq.matches
            ? "dark"
            : "light"
          : settings.appearance;
      document.documentElement.dataset.theme = resolved;
    };
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [settings.appearance]);

  const loadInitial = useCallback(async () => {
    try {
      const snap = await api.getAppState();
      setSettings(snap.settings);
      setListenPort(snap.listenPort);
      setTrustedDevices(snap.trustedDevices);
      setHistory(snap.history);
      const devs = await api.listDiscoveredDevices();
      setDevices(devs);
      const usb = await api.usbScanDevices();
      setUsbCount(usb.devices.length);
    } catch (err) {
      notify(String(err), true);
    }
  }, [notify]);

  useEffect(() => {
    loadInitial();
  }, [loadInitial]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    listenEvents((ev) => {
      switch (ev.type) {
        case "device_found":
          setDevices((prev) => {
            const idx = prev.findIndex((d) => d.id === ev.device.id);
            if (idx >= 0) {
              const next = [...prev];
              next[idx] = ev.device;
              return next;
            }
            return [...prev, ev.device];
          });
          break;
        case "device_lost":
          setDevices((prev) => prev.filter((d) => d.id !== ev.id));
          break;
        case "incoming_request":
          setIncomingRequests((prev) => [...prev, ev.request]);
          setActiveTab("receive");
          break;
        case "outbound_connected":
          setActiveOutbound((prev) =>
            prev && prev.transferId === ev.transfer_id
              ? { ...prev, pinCode: ev.pin_code }
              : prev
          );
          break;
        case "transfer_progress":
          if (ev.progress.direction === "inbound") {
            setInboundProgress((prev) => ({
              ...prev,
              [ev.progress.transferId]: ev.progress,
            }));
          } else {
            setActiveOutbound((prev) => {
              if (!prev || prev.transferId !== ev.progress.transferId) return prev;
              const sample = ev.progress.instantBps || ev.progress.averageBps;
              const speedHistory = [...prev.speedHistory, sample].slice(-24);
              return { ...prev, progress: ev.progress, speedHistory };
            });
          }
          break;
        case "transfer_completed":
          if (ev.completed.direction === "inbound") {
            setIncomingRequests((prev) =>
              prev.filter((r) => r.transferId !== ev.completed.transferId)
            );
            setInboundProgress((prev) => {
              const next = { ...prev };
              delete next[ev.completed.transferId];
              return next;
            });
            if (ev.completed.textContent) {
              const title = ev.completed.autoCopied
                ? `Copied from ${ev.completed.deviceName}`
                : ev.completed.textIsSensitive
                ? `Sensitive text from ${ev.completed.deviceName} (not auto-copied)`
                : `Received from ${ev.completed.deviceName}`;
              notify(title, false, {
                textContent: ev.completed.textContent,
                isUrl: ev.completed.textKind === "url",
                autoCopied: ev.completed.autoCopied,
              });
            } else {
              notify(
                `Saved ${ev.completed.savedPaths.length} item(s) (${formatSpeed(
                  ev.completed.averageBps
                )})`
              );
            }
          } else {
            setActiveOutbound(null);
            setStagedSelection(null);
            notify(
              `Sent ${formatBytes(ev.completed.totalBytes)} (${formatSpeed(
                ev.completed.averageBps
              )})`
            );
          }
          api.getHistory().then(setHistory).catch(() => {});
          break;
        case "transfer_failed":
          if (ev.direction === "inbound") {
            setIncomingRequests((prev) => prev.filter((r) => r.transferId !== ev.transfer_id));
            setInboundProgress((prev) => {
              const next = { ...prev };
              delete next[ev.transfer_id];
              return next;
            });
          } else {
            setActiveOutbound(null);
          }
          notify(ev.error, true);
          break;
        case "status_changed":
          setListenPort(ev.listen_port);
          setSettings((prev) => ({ ...prev, visibility: ev.visibility }));
          break;
      }
    }).then((fn) => {
      unlisten = fn;
    });
    return () => unlisten?.();
  }, [notify]);

  useEffect(() => {
    let disposed = { current: false };
    const cleanups: Array<() => void> = [];
    const reg = (p: Promise<() => void>) => {
      p.then((fn) => {
        if (disposed.current) fn();
        else cleanups.push(fn);
      });
    };
    reg(listenSettingsUpdated((next) => setSettings(next)));
    reg(
      listenPrefillText((payload) => {
        setPrefillText({ text: payload.text, nonce: Date.now() });
        setActiveTab("send");
        notify(
          payload.reason === "no_devices"
            ? "No nearby devices found — open Quick Share on your phone"
            : "Select a device to send your clipboard"
        );
      })
    );
    reg(
      listenOutboundStarted((payload) => {
        setActiveOutbound((prev) =>
          prev && prev.transferId === payload.transferId
            ? prev
            : {
                transferId: payload.transferId,
                deviceName: payload.deviceName,
                speedHistory: [],
              }
        );
      })
    );
    reg(
      listenBackendToast((payload) => {
        notify(payload.message, payload.isError);
      })
    );
    return () => {
      disposed.current = true;
      cleanups.forEach((fn) => fn());
    };
  }, [notify]);

  const stagePaths = useCallback(
    async (newPaths: string[]) => {
      if (newPaths.length === 0) return;
      try {
        const merged = Array.from(new Set([...(stagedSelection?.paths ?? []), ...newPaths]));
        const info = await api.inspectSelection(merged);
        setStagedSelection(info);
        setActiveTab("send");
      } catch (err) {
        notify(String(err), true);
      }
    },
    [stagedSelection, notify]
  );

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    listenDragDrop(
      (paths) => stagePaths(paths),
      (hover) => setIsDraggingFiles(hover)
    ).then((fn) => {
      unlisten = fn;
    });
    return () => unlisten?.();
  }, [stagePaths]);

  const handleChangeVisibility = async (mode: VisibilityMode) => {
    try {
      await api.setVisibility(mode);
      setSettings((prev) => ({ ...prev, visibility: mode }));
    } catch (err) {
      notify(String(err), true);
    }
  };

  const handleSaveSettings = async (next: AppSettings) => {
    try {
      const saved = await api.updateSettings(next);
      setSettings(saved);
    } catch (err) {
      notify(String(err), true);
    }
  };

  const handleRefreshDevices = async () => {
    setIsScanningDevices(true);
    try {
      const devs = await api.refreshDiscovery();
      setDevices(devs);
    } catch (err) {
      notify(String(err), true);
    } finally {
      setTimeout(() => setIsScanningDevices(false), 600);
    }
  };

  const handleRespondConsent = async (
    req: TransferRequest,
    accepted: boolean,
    alsoTrust: boolean
  ) => {
    try {
      await api.respondIncomingTransfer(
        req.transferId,
        accepted,
        accepted && alsoTrust
          ? {
              fingerprint: req.peerFingerprint,
              name: req.device.name,
              deviceType: req.device.deviceType,
            }
          : undefined
      );
      setIncomingRequests((prev) => prev.filter((r) => r.transferId !== req.transferId));
      if (accepted && alsoTrust) {
        const list = await api.listTrustedDevices();
        setTrustedDevices(list);
      }
    } catch (err) {
      notify(String(err), true);
    }
  };

  const handleSendFiles = async (deviceId: string) => {
    if (!stagedSelection || stagedSelection.paths.length === 0) return;
    const dev = devices.find((d) => d.id === deviceId);
    try {
      const tid = await api.startSendFiles(deviceId, stagedSelection.paths);
      setActiveOutbound({
        transferId: tid,
        deviceName: dev?.name ?? "Device",
        speedHistory: [],
      });
    } catch (err) {
      notify(String(err), true);
    }
  };

  const handleSendText = async (deviceId: string, content: string, kind: TextKind) => {
    const dev = devices.find((d) => d.id === deviceId);
    try {
      const tid = await api.startSendText(deviceId, content, kind);
      setActiveOutbound({
        transferId: tid,
        deviceName: dev?.name ?? "Device",
        speedHistory: [],
      });
    } catch (err) {
      notify(String(err), true);
    }
  };

  const handleQuickSendClipboard = useCallback(
    async (deviceId?: string) => {
      try {
        const res = await api.quickSendClipboard(deviceId);
        if (res.status === "sent" && res.transferId) {
          const tid = res.transferId;
          setActiveOutbound((prev) =>
            prev && prev.transferId === tid
              ? prev
              : {
                  transferId: tid,
                  deviceName: res.deviceName ?? "Device",
                  speedHistory: [],
                }
          );
        } else if (res.status === "empty") {
          notify(res.message, true);
        } else if (res.status === "no_devices" || res.status === "needs_target") {
          if (res.text) {
            setPrefillText({ text: res.text, nonce: Date.now() });
            setActiveTab("send");
          }
          notify(res.message);
        }
      } catch (err) {
        notify(String(err), true);
      }
    },
    [notify]
  );

  const handleToggleFavorite = (deviceId: string) => {
    const exists = settings.favoriteDeviceIds.includes(deviceId);
    const favoriteDeviceIds = exists
      ? settings.favoriteDeviceIds.filter((id) => id !== deviceId)
      : [...settings.favoriteDeviceIds, deviceId];
    handleSaveSettings({ ...settings, favoriteDeviceIds });
  };

  const handleOpenSendQr = async () => {
    const session = await api.generateSendQr();
    setSendQr(session);
  };

  const handleCloseSendQr = async () => {
    setSendQr(null);
    await api.clearSendQr().catch(() => {});
  };

  const handleOpenFullWindow = async () => {
    if (isTauri()) {
      await api.openFullWindow();
    } else {
      setPreviewShell("window");
    }
  };

  const effectiveIncomingRequests: TransferRequest[] =
    !isTauri() && previewBarState === "incoming" && incomingRequests.length === 0
      ? [
          {
            transferId: "preview-in-1",
            device: {
              id: "pix9",
              name: "Pixel 9 Pro",
              deviceType: "phone",
              addresses: ["192.168.1.42:51842"],
              port: 51842,
              qrPaired: false,
            },
            pinCode: "4829",
            files: [
              { name: "IMG_2026_48MP.dng", size: 42 * 1024 * 1024, mimeType: "image/x-adobe-dng" },
              { name: "Vacation_Clip.mp4", size: 128 * 1024 * 1024, mimeType: "video/mp4" },
            ],
            totalBytes: 170 * 1024 * 1024,
            peerFingerprint: "ecdh:preview",
            qrVerified: false,
            trusted: false,
          },
        ]
      : incomingRequests;

  const effectiveOutbound =
    !isTauri() && previewBarState === "transferring" && !activeOutbound
      ? {
          transferId: "preview-out-1",
          deviceName: "Pixel 9 Pro",
          pinCode: "7314",
          progress: {
            transferId: "preview-out-1",
            direction: "outbound" as const,
            bytesTransferred: 128 * 1024 * 1024,
            totalBytes: 200 * 1024 * 1024,
            instantBps: 48.2 * 1024 * 1024,
            averageBps: 44.5 * 1024 * 1024,
            etaSeconds: 2,
            currentFile: "Studio_Master_Cut.mov",
            completedFiles: 1,
            totalFiles: 2,
          },
          speedHistory: [24e6, 38e6, 44e6, 49e6, 47e6, 48.2e6],
        }
      : activeOutbound;

  const popoverNode = (
    <MenuBarPopover
      settings={settings}
      listenPort={listenPort}
      devices={devices}
      trustedDevices={trustedDevices}
      history={history}
      incomingRequests={effectiveIncomingRequests}
      inboundProgress={inboundProgress}
      stagedSelection={stagedSelection}
      prefillText={prefillText}
      activeOutbound={effectiveOutbound}
      pairedQr={pairedQr}
      isDraggingFiles={isDraggingFiles}
      isScanningDevices={isScanningDevices || (!isTauri() && previewBarState === "scanning")}
      onChangeVisibility={handleChangeVisibility}
      onSaveSettings={handleSaveSettings}
      onRemoveTrusted={async (fp) => {
        const next = await api.removeTrustedDevice(fp);
        setTrustedDevices(next);
      }}
      onRespondConsent={handleRespondConsent}
      onRefreshDevices={handleRefreshDevices}
      onPickFiles={async () => {
        const p = await api.pickFiles();
        await stagePaths(p);
      }}
      onPickFolders={async () => {
        const p = await api.pickFolders();
        await stagePaths(p);
      }}
      onClearStaged={() => setStagedSelection(null)}
      onSendFiles={handleSendFiles}
      onSendText={handleSendText}
      onQuickSendClipboard={handleQuickSendClipboard}
      onCancelTransfer={(tid) => api.cancelTransfer(tid).catch(() => {})}
      onToggleFavorite={handleToggleFavorite}
      onOpenSendQr={handleOpenSendQr}
      onOpenReceiveQr={() => setReceiveQrModal(true)}
      onClearReceiveQr={async () => {
        await api.clearReceiveQr();
        setPairedQr(null);
      }}
      onClearHistory={async () => {
        await api.clearHistory();
        setHistory([]);
      }}
      onOpenFullWindow={handleOpenFullWindow}
      onNotify={notify}
    />
  );

  const windowNode = (
    <div className="cu-window h-full w-full flex overflow-hidden text-[var(--text-primary)]">
      <Sidebar
        activeTab={activeTab}
        onSelectTab={setActiveTab}
        visibility={settings.visibility}
        incomingCount={incomingRequests.length}
        activeTransfersCount={activeOutbound ? 1 : 0}
        usbCount={usbCount}
        deviceName={settings.deviceName}
      />

      <main className="flex-1 min-w-0 h-full overflow-hidden">
        {activeTab === "receive" && (
          <ReceiveView
            deviceName={settings.deviceName}
            listenPort={listenPort}
            downloadDir={settings.downloadDir}
            visibility={settings.visibility}
            onChangeVisibility={handleChangeVisibility}
            incomingRequests={incomingRequests}
            activeInboundProgress={inboundProgress}
            onRespondConsent={handleRespondConsent}
            pairedQr={pairedQr}
            onOpenReceiveQr={() => setReceiveQrModal(true)}
            onClearReceiveQr={async () => {
              await api.clearReceiveQr();
              setPairedQr(null);
            }}
            onOpenDownloads={() =>
              api.revealInFinder(settings.downloadDir).catch((e) => notify(String(e), true))
            }
          />
        )}

        {activeTab === "send" && (
          <SendView
            devices={devices}
            favoriteIds={settings.favoriteDeviceIds}
            onToggleFavorite={handleToggleFavorite}
            onRefreshDevices={handleRefreshDevices}
            stagedSelection={stagedSelection}
            prefillText={prefillText}
            onPickFiles={async () => {
              const p = await api.pickFiles();
              await stagePaths(p);
            }}
            onPickFolders={async () => {
              const p = await api.pickFolders();
              await stagePaths(p);
            }}
            onClearStaged={() => setStagedSelection(null)}
            onSendFiles={handleSendFiles}
            onSendText={handleSendText}
            onQuickSendClipboard={handleQuickSendClipboard}
            activeOutbound={activeOutbound}
            onCancelTransfer={(tid) => api.cancelTransfer(tid).catch(() => {})}
            onOpenSendQr={handleOpenSendQr}
            isDraggingFiles={isDraggingFiles}
          />
        )}

        {activeTab === "usb" && (
          <UsbView
            onScanUpdate={setUsbCount}
            onNotify={notify}
            onRefreshHistory={() => api.getHistory().then(setHistory).catch(() => {})}
          />
        )}

        {activeTab === "activity" && (
          <ActivityView
            history={history}
            onClearHistory={async () => {
              await api.clearHistory();
              setHistory([]);
            }}
            onNotify={notify}
          />
        )}

        {activeTab === "settings" && (
          <DoctorSettingsView
            settings={settings}
            trustedDevices={trustedDevices}
            onSaveSettings={handleSaveSettings}
            onRemoveTrusted={async (fp) => {
              const next = await api.removeTrustedDevice(fp);
              setTrustedDevices(next);
            }}
            onNotify={notify}
          />
        )}
      </main>
    </div>
  );

  // Inside real Tauri windows, render purely the requested shell
  if (isTauri()) {
    return (
      <div className="h-screen w-screen overflow-hidden">
        {activeShell === "popover" ? popoverNode : windowNode}
        {sendQr && <QrModal mode="send" qrUrl={sendQr.qrUrl} onClose={handleCloseSendQr} />}
        {receiveQrModal && (
          <QrModal
            mode="receive"
            onPairUrl={async (url) => {
              const res = await api.pairReceiveQr(url);
              setPairedQr(res);
              notify("QR paired! Choose this Mac on the sender.");
            }}
            onClose={() => setReceiveQrModal(false)}
          />
        )}
        <ToastStack toasts={toasts} setToasts={setToasts} />
      </div>
    );
  }

  // Browser preview simulator showing the live macOS Menu Bar Item + Loading Indicator + Popover
  return (
    <div className="h-screen w-screen flex flex-col overflow-hidden bg-[var(--bg-window)] text-[var(--text-primary)]">
      {/* Simulated macOS Top Menu Bar */}
      <div className="h-8 px-4 border-b border-[var(--border-hairline)] bg-[var(--bg-sidebar)] backdrop-blur-xl flex items-center justify-between text-[12px] shrink-0">
        <div className="flex items-center gap-3">
          <span className="font-semibold">QuickShare+ Preview</span>
          <div className="flex items-center gap-1 bg-[var(--bg-subtle)] rounded-md p-0.5 text-[11px]">
            <button
              onClick={() => setPreviewShell("popover")}
              className={`px-2 py-0.5 rounded cursor-pointer ${
                previewShell === "popover" ? "bg-[var(--bg-segment-active)] shadow-2xs font-medium" : "text-[var(--text-secondary)]"
              }`}
            >
              Menu Bar Popover
            </button>
            <button
              onClick={() => setPreviewShell("window")}
              className={`px-2 py-0.5 rounded cursor-pointer ${
                previewShell === "window" ? "bg-[var(--bg-segment-active)] shadow-2xs font-medium" : "text-[var(--text-secondary)]"
              }`}
            >
              Full Window
            </button>
          </div>
          <div className="flex items-center gap-1 bg-[var(--bg-subtle)] rounded-md p-0.5 text-[11px]">
            {(["idle", "scanning", "transferring", "incoming"] as PreviewMenuBarMode[]).map((st) => (
              <button
                key={st}
                onClick={() => setPreviewBarState(st)}
                className={`px-2 py-0.5 rounded capitalize cursor-pointer ${
                  previewBarState === st ? "bg-[var(--bg-segment-active)] shadow-2xs font-medium" : "text-[var(--text-secondary)]"
                }`}
              >
                {st}
              </button>
            ))}
          </div>
        </div>

        {/* Live Menu Bar Tray Item Preview */}
        <div className="flex items-center gap-3">
          <button
            onClick={() => setPreviewShell("popover")}
            className="px-2.5 py-0.5 rounded-md bg-[var(--bg-hover)] flex items-center gap-1.5 text-[12px] font-medium cursor-pointer"
            title="QuickShare+ Menu Bar Status Item"
          >
            {previewBarState === "scanning" ? (
              <>
                <CupertinoSpinner size={14} />
                <span className="text-[11.5px]">Scanning…</span>
              </>
            ) : previewBarState === "transferring" ? (
              <>
                <CupertinoProgressRing percent={64} size={15} strokeWidth={2.2} />
                <span className="text-[11.5px] tabular-nums">64% · 48.2 MB/s</span>
              </>
            ) : previewBarState === "incoming" ? (
              <>
                <span className="relative flex items-center">
                  <TwoArrowLogo size={15} monochrome />
                  <span className="w-1.5 h-1.5 rounded-full bg-[var(--accent)] -mt-2 -ml-0.5" />
                </span>
                <span className="text-[11.5px]">Incoming</span>
              </>
            ) : (
              <TwoArrowLogo size={16} monochrome />
            )}
          </button>
          <span className="text-[11.5px] text-[var(--text-secondary)] tabular-nums">Tue 10:49 PM</span>
        </div>
      </div>

      {activeShell === "popover" ? (
        <div className="flex-1 flex items-start justify-end p-5 pr-8 overflow-auto">
          <div className="w-[392px] h-[580px] shrink-0">{popoverNode}</div>
        </div>
      ) : (
        <div className="flex-1 min-h-0 overflow-hidden">{windowNode}</div>
      )}

      {sendQr && <QrModal mode="send" qrUrl={sendQr.qrUrl} onClose={handleCloseSendQr} />}
      {receiveQrModal && (
        <QrModal
          mode="receive"
          onPairUrl={async (url) => {
            const res = await api.pairReceiveQr(url);
            setPairedQr(res);
            notify("QR paired! Choose this Mac on the sender.");
          }}
          onClose={() => setReceiveQrModal(false)}
        />
      )}
      <ToastStack toasts={toasts} setToasts={setToasts} />
    </div>
  );
}

function ToastStack({
  toasts,
  setToasts,
}: {
  toasts: ToastItem[];
  setToasts: React.Dispatch<React.SetStateAction<ToastItem[]>>;
}) {
  return (
    <div className="fixed bottom-3 right-3 z-50 space-y-2 max-w-xs">
      {toasts.map((t) => (
        <div
          key={t.id}
          className="cu-elevated rounded-xl px-3.5 py-2.5 flex items-start justify-between gap-2.5 text-[12px]"
        >
          <div className="min-w-0 space-y-1">
            <div className="flex items-center gap-1.5 flex-wrap">
              <span className={t.isError ? "text-[var(--red)] font-medium" : "text-[var(--text-primary)] font-medium"}>
                {t.message}
              </span>
              {t.autoCopied && (
                <span className="px-1.5 py-0.5 rounded bg-[var(--green)]/15 text-[var(--green)] text-[10px] font-semibold">
                  Copied
                </span>
              )}
            </div>
            {t.textContent && (
              <div className="space-y-1">
                <div className="text-[11.5px] text-[var(--text-secondary)] bg-[var(--bg-subtle)] px-2 py-1 rounded-md break-all max-h-16 overflow-y-auto">
                  {t.textContent}
                </div>
                <div className="flex items-center gap-1.5">
                  <button
                    onClick={() => writeClipboardText(t.textContent!)}
                    className="px-2 py-0.5 rounded bg-[var(--bg-subtle)] text-[11px] font-medium flex items-center gap-1 cursor-pointer"
                  >
                    <Copy className="w-3 h-3" /> Copy
                  </button>
                  {t.isUrl && (
                    <button
                      onClick={() => api.openExternalUrl(t.textContent!).catch(() => {})}
                      className="px-2 py-0.5 rounded bg-[var(--accent)] text-white text-[11px] font-medium flex items-center gap-1 cursor-pointer"
                    >
                      <ExternalLink className="w-3 h-3" /> Open
                    </button>
                  )}
                </div>
              </div>
            )}
          </div>
          <button
            onClick={() => setToasts((prev) => prev.filter((x) => x.id !== t.id))}
            className="text-[var(--text-tertiary)] hover:text-[var(--text-primary)] cursor-pointer shrink-0"
          >
            {t.isError ? <X className="w-3.5 h-3.5" /> : <Check className="w-3.5 h-3.5 text-[var(--green)]" />}
          </button>
        </div>
      ))}
    </div>
  );
}

export default App;
