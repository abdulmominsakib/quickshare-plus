import { useCallback, useEffect, useRef, useState } from "react";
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
import { useUpdates } from "./lib/useUpdates";
import {
  applyPlatformDataset,
  detectPlatform,
  deviceNoun,
  normalizePlatform,
  type Platform,
} from "./lib/platform";
import {
  api,
  isTauri,
  listenBackendReady,
  listenBackendToast,
  listenAttention,
  listenDragDrop,
  listenEvents,
  listenOutboundStarted,
  listenPopoverShown,
  listenPrefillText,
  listenShareHandoff,
  listenSettingsUpdated,
  listenTrustedUpdated,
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
  durationMs?: number;
}

function isCancelMessage(msg: string): boolean {
  return /cancel|declin|reject/i.test(msg);
}

type PreviewMenuBarMode = "idle" | "scanning" | "transferring" | "incoming";

export function App() {
  const queryParams =
    typeof window !== "undefined" ? new URLSearchParams(window.location.search) : null;
  const queryMode = queryParams?.get("mode") ?? null;
  const queryTab = !isTauri() ? (queryParams?.get("tab") as NavTab | null) : null;
  const queryTheme = !isTauri()
    ? (queryParams?.get("theme") as "light" | "dark" | null)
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

  const [platform, setPlatform] = useState<Platform>(() => detectPlatform());
  const [activeTab, setActiveTab] = useState<NavTab>(queryTab ?? "receive");
  const [settings, setSettings] = useState<AppSettings>({
    deviceName: deviceNoun(detectPlatform()),
    downloadDir: "",
    visibility: "everyone",
    autoAcceptTrusted: true,
    autoAcceptQr: true,
    notificationsEnabled: true,
    soundEnabled: true,
    showInDock: false,
    autoCheckUpdates: true,
    sortByType: false,
    trustedDeviceFolders: false,
    appearance: queryTheme ?? "system",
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
    /** Started from the history, so finishing it says nothing about what is staged. */
    keepStaged?: boolean;
  } | null>(null);

  const [sendQr, setSendQr] = useState<SendQrSession | null>(null);
  const [receiveQrModal, setReceiveQrModal] = useState(false);
  const [pairedQr, setPairedQr] = useState<QrPairingResult | null>(null);
  const [isDraggingFiles, setIsDraggingFiles] = useState(false);
  const [prefillText, setPrefillText] = useState<{ text: string; nonce: number } | null>(null);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const [completedNonce, setCompletedNonce] = useState<number | null>(null);
  const [attention, setAttention] = useState<{ transferId: string; nonce: number } | null>(null);

  // Latest-value refs so async handlers never act on stale snapshots.
  const settingsRef = useRef(settings);
  const pendingSavesRef = useRef(0);
  const pendingPatchRef = useRef<Partial<AppSettings>>({});
  const lastSavedRef = useRef<AppSettings | null>(null);
  const stagedRef = useRef<StagedSelectionInfo | null>(null);
  stagedRef.current = stagedSelection;
  const activeOutboundRef = useRef<{ transferId: string; keepStaged?: boolean } | null>(null);
  activeOutboundRef.current = activeOutbound;
  // Transfer ids that already finished/failed (guards the invoke-vs-event race).
  const finishedIdsRef = useRef<Set<string>>(new Set());
  const markFinished = (id: string) => {
    const set = finishedIdsRef.current;
    set.add(id);
    if (set.size > 64) set.delete(set.values().next().value as string);
  };

  const toastTimersRef = useRef<Map<number, ReturnType<typeof setTimeout>>>(new Map());

  useEffect(() => {
    const timers = toastTimersRef.current;
    return () => {
      timers.forEach((t) => clearTimeout(t));
      timers.clear();
    };
  }, []);

  const dismissToast = useCallback((id: number) => {
    const existing = toastTimersRef.current.get(id);
    if (existing) {
      clearTimeout(existing);
      toastTimersRef.current.delete(id);
    }
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const scheduleToastDismiss = useCallback(
    (id: number, ms: number) => {
      const existing = toastTimersRef.current.get(id);
      if (existing) clearTimeout(existing);
      const timer = setTimeout(() => {
        toastTimersRef.current.delete(id);
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, ms);
      toastTimersRef.current.set(id, timer);
    },
    []
  );

  const notify = useCallback(
    (
      message: string,
      isError = false,
      extra?: { textContent?: string; isUrl?: boolean; autoCopied?: boolean; durationMs?: number }
    ) => {
      const id = Date.now() + Math.random();
      const duration = extra?.durationMs ?? (extra?.textContent ? 9000 : 4200);
      setToasts((prev) => {
        const next = [...prev, { id, message, isError, ...extra }];
        if (next.length > 3) {
          for (const dropped of next.slice(0, next.length - 3)) {
            const t = toastTimersRef.current.get(dropped.id);
            if (t) {
              clearTimeout(t);
              toastTimersRef.current.delete(dropped.id);
            }
          }
          return next.slice(-3);
        }
        return next;
      });
      scheduleToastDismiss(id, duration);
    },
    [scheduleToastDismiss]
  );

  const updates = useUpdates(notify);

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
      try {
        localStorage.setItem("qsp:appearance", settings.appearance);
      } catch {
        /* storage unavailable */
      }
    };
    apply();
    mq.addEventListener("change", apply);
    if (isTauri()) {
      // Keep native vibrancy in step with a forced Light/Dark choice.
      import("@tauri-apps/api/window")
        .then(({ getCurrentWindow }) =>
          getCurrentWindow().setTheme(settings.appearance === "system" ? null : settings.appearance)
        )
        .catch(() => {});
    }
    return () => mq.removeEventListener("change", apply);
  }, [settings.appearance]);

  useEffect(() => {
    applyPlatformDataset(platform);
  }, [platform]);

  const hydratedRef = useRef(false);
  const loadInitial = useCallback(async () => {
    const maxAttempts = isTauri() ? 15 : 1;
    let lastErr: unknown = null;
    for (let attempt = 0; attempt < maxAttempts; attempt++) {
      try {
        const snap = await api.getAppState();
        hydratedRef.current = true;
        if (snap.platform) setPlatform(normalizePlatform(snap.platform));
        settingsRef.current = queryTheme
          ? { ...snap.settings, appearance: queryTheme }
          : snap.settings;
        setSettings(settingsRef.current);
        setListenPort(snap.listenPort);
        setTrustedDevices(snap.trustedDevices);
        setHistory(snap.history);
        const devs = await api.listDiscoveredDevices();
        setDevices(devs);
        const usb = await api.usbScanDevices();
        setUsbCount(usb.devices.length);
        return;
      } catch (err) {
        lastErr = err;
        if (attempt + 1 < maxAttempts) {
          await new Promise((r) => setTimeout(r, 150));
        }
      }
    }
    if (lastErr) {
      notify(String(lastErr), true);
    }
  }, [notify]);

  useEffect(() => {
    void loadInitial();
    let disposed = false;
    let unlistenReady: (() => void) | undefined;
    let unlistenShown: (() => void) | undefined;
    listenBackendReady(() => {
      if (!disposed) void loadInitial();
    }).then((fn) => {
      if (disposed) fn();
      else unlistenReady = fn;
    });
    if (activeShell === "popover") {
      listenPopoverShown(() => {
        if (disposed) return;
        if (!hydratedRef.current) {
          void loadInitial();
        } else {
          api.listDiscoveredDevices().then(setDevices).catch(() => {});
        }
      }).then((fn) => {
        if (disposed) fn();
        else unlistenShown = fn;
      });
    }
    return () => {
      disposed = true;
      unlistenReady?.();
      unlistenShown?.();
    };
  }, [activeShell, loadInitial]);

  useEffect(() => {
    let disposed = false;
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
          setIncomingRequests((prev) =>
            prev.some((r) => r.transferId === ev.request.transferId)
              ? prev
              : [...prev, ev.request]
          );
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
          setCompletedNonce(Date.now());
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
            const doneId = ev.completed.transferId;
            markFinished(doneId);
            if (activeOutboundRef.current?.transferId === doneId) {
              if (!activeOutboundRef.current.keepStaged) setStagedSelection(null);
              activeOutboundRef.current = null;
              setActiveOutbound(null);
            }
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
            markFinished(ev.transfer_id);
            if (activeOutboundRef.current?.transferId === ev.transfer_id) {
              activeOutboundRef.current = null;
            }
            setActiveOutbound((prev) => (prev && prev.transferId === ev.transfer_id ? null : prev));
            api.getHistory().then(setHistory).catch(() => {});
          }
          notify(ev.error, !isCancelMessage(ev.error));
          break;
        case "status_changed":
          setListenPort(ev.listen_port);
          settingsRef.current = { ...settingsRef.current, visibility: ev.visibility };
          setSettings((prev) => ({ ...prev, visibility: ev.visibility }));
          break;
      }
    }).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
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
    reg(
      listenSettingsUpdated((next) => {
        // The backend's copy wins, except for edits made here that are still being saved.
        lastSavedRef.current = next;
        const merged = { ...next, ...pendingPatchRef.current };
        settingsRef.current = merged;
        setSettings(merged);
      })
    );
    reg(
      listenAttention((payload) => {
        if (payload.kind !== "incoming") return;
        setActiveTab("receive");
        setAttention({ transferId: payload.transferId, nonce: Date.now() });
      })
    );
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
        if (finishedIdsRef.current.has(payload.transferId)) return;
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
    reg(
      listenTrustedUpdated((list) => {
        setTrustedDevices(list);
      })
    );
    return () => {
      disposed.current = true;
      cleanups.forEach((fn) => fn());
    };
  }, [notify]);

  const stageChainRef = useRef<Promise<void>>(Promise.resolve());
  const stagePaths = useCallback(
    async (newPaths: string[]) => {
      if (newPaths.length === 0) return;
      // One at a time: overlapping drops would each merge into the same old selection and the
      // last one to finish would discard the others.
      stageChainRef.current = stageChainRef.current.then(async () => {
        try {
          const before = stagedRef.current;
          let info = await api.inspectSelection(
            Array.from(new Set([...(before?.roots ?? []), ...newPaths]))
          );
          if (before && stagedRef.current === null) {
            // Cleared (or sent) while we were reading: keep only what was just added.
            info = await api.inspectSelection(newPaths);
          }
          stagedRef.current = info;
          setStagedSelection(info);
          setActiveTab("send");
        } catch (err) {
          notify(String(err), true);
        }
      });
      return stageChainRef.current;
    },
    [notify]
  );

  const stagePathsRef = useRef(stagePaths);
  stagePathsRef.current = stagePaths;

  useEffect(() => {
    if (activeShell !== "popover") return;
    let disposed = false;
    let unlisten: (() => void) | undefined;

    const applyHandoff = (payload: { files: string[]; text: string | null } | null) => {
      if (!payload || disposed) return;
      if (payload.text) {
        setPrefillText({ text: payload.text, nonce: Date.now() });
        setActiveTab("send");
      }
      if (payload.files.length > 0) {
        void stagePathsRef.current(payload.files);
      }
    };

    const drainPending = () => {
      api
        .takePendingShare()
        .then((payload) => applyHandoff(payload))
        .catch(() => {});
    };

    drainPending();
    listenShareHandoff(() => {
      drainPending();
    }).then((fn) => {
      if (disposed) {
        fn();
        return;
      }
      unlisten = fn;
      // Pick up a share that arrived before the listener was ready.
      drainPending();
    });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [activeShell]);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    listenDragDrop(
      (paths) => stagePathsRef.current(paths),
      (hover) => setIsDraggingFiles(hover)
    ).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  const handleChangeVisibility = async (mode: VisibilityMode) => {
    try {
      await api.setVisibility(mode);
      // The backend also broadcasts the full settings; this covers the browser preview.
      settingsRef.current = { ...settingsRef.current, visibility: mode };
      setSettings((prev) => ({ ...prev, visibility: mode }));
    } catch (err) {
      notify(String(err), true);
    }
  };

  // Saves are patch-based and serialized so quick successive changes never
  // overwrite each other with a stale snapshot.
  const saveChainRef = useRef<Promise<void>>(Promise.resolve());
  const handleSaveSettings = async (next: AppSettings) => {
    const base = settings; // snapshot the caller built `next` from
    const patch: Partial<AppSettings> = {};
    for (const key of Object.keys(next) as Array<keyof AppSettings>) {
      if (JSON.stringify(next[key]) !== JSON.stringify(base[key])) {
        (patch as Record<string, unknown>)[key] = next[key];
      }
    }
    if (Object.keys(patch).length === 0) return;
    if (!lastSavedRef.current) lastSavedRef.current = settingsRef.current;
    pendingPatchRef.current = { ...pendingPatchRef.current, ...patch };
    const optimistic = { ...settingsRef.current, ...patch };
    settingsRef.current = optimistic;
    setSettings(optimistic);
    pendingSavesRef.current += 1;
    saveChainRef.current = saveChainRef.current.then(async () => {
      try {
        const saved = await api.updateSettings(settingsRef.current);
        lastSavedRef.current = saved;
        if (pendingSavesRef.current === 1) {
          settingsRef.current = saved;
          setSettings(saved);
        }
      } catch (err) {
        notify(String(err), true);
        if (pendingSavesRef.current === 1 && lastSavedRef.current) {
          settingsRef.current = lastSavedRef.current;
          setSettings(lastSavedRef.current);
        }
      } finally {
        pendingSavesRef.current -= 1;
        if (pendingSavesRef.current === 0) pendingPatchRef.current = {};
      }
    });
    return saveChainRef.current;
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
    if (!stagedSelection || stagedSelection.roots.length === 0) return;
    const dev = devices.find((d) => d.id === deviceId);
    try {
      const tid = await api.startSendFiles(deviceId, stagedSelection.roots);
      if (finishedIdsRef.current.has(tid)) return;
      setActiveOutbound((prev) =>
        prev && prev.transferId === tid
          ? prev
          : { transferId: tid, deviceName: dev?.name ?? "Device", speedHistory: [] }
      );
    } catch (err) {
      notify(String(err), true);
    }
  };

  const handleSendText = async (deviceId: string, content: string, kind: TextKind) => {
    const dev = devices.find((d) => d.id === deviceId);
    try {
      const tid = await api.startSendText(deviceId, content, kind);
      if (finishedIdsRef.current.has(tid)) return;
      setActiveOutbound((prev) =>
        prev && prev.transferId === tid
          ? prev
          : { transferId: tid, deviceName: dev?.name ?? "Device", speedHistory: [] }
      );
    } catch (err) {
      notify(String(err), true);
    }
  };

  const resendingRef = useRef(false);
  const handleResend = async (entry: HistoryEntry) => {
    if (resendingRef.current || activeOutboundRef.current) {
      notify("Wait for the current transfer to finish first");
      return;
    }
    resendingRef.current = true;
    try {
      const res = await api.resendTransfer(entry.id);
      if (res.status === "sent" && res.transferId) {
        const tid = res.transferId;
        setActiveTab("send");
        if (finishedIdsRef.current.has(tid)) return;
        setActiveOutbound({
          transferId: tid,
          deviceName: res.deviceName,
          speedHistory: [],
          keepStaged: true,
        });
        return;
      }
      if (res.text) setPrefillText({ text: res.text, nonce: Date.now() });
      if (res.paths.length > 0) {
        // Replace the selection: adding to it would send unrelated files along. An older text
        // would otherwise reopen the text composer in front of the files.
        setPrefillText(null);
        const info = await api.inspectSelection(res.paths);
        stagedRef.current = info;
        setStagedSelection(info);
      }
      setActiveTab("send");
      notify(res.message);
    } catch (err) {
      notify(String(err), true);
    } finally {
      resendingRef.current = false;
    }
  };

  const handleQuickSendClipboard = useCallback(
    async (deviceId?: string) => {
      try {
        const res = await api.quickSendClipboard(deviceId);
        if (res.status === "sent" && res.transferId) {
          const tid = res.transferId;
          if (finishedIdsRef.current.has(tid)) return;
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
    try {
      const session = await api.generateSendQr();
      setSendQr(session);
    } catch (err) {
      notify(String(err), true);
    }
  };

  const handleCloseSendQr = async () => {
    setSendQr(null);
    await api.clearSendQr().catch(() => {});
  };

  const handleOpenFullWindow = async () => {
    if (isTauri()) {
      await api.openFullWindow().catch((err) => notify(String(err), true));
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
            peerFingerprint: "dev:preview",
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

  const handleRemoveTrusted = async (fp: string) => {
    try {
      setTrustedDevices(await api.removeTrustedDevice(fp));
    } catch (err) {
      notify(String(err), true);
    }
  };
  const handlePickFiles = async () => {
    try {
      await stagePaths(await api.pickFiles());
    } catch (err) {
      notify(String(err), true);
    }
  };
  const handlePickFolders = async () => {
    try {
      await stagePaths(await api.pickFolders());
    } catch (err) {
      notify(String(err), true);
    }
  };
  const handleClearReceiveQr = async () => {
    try {
      await api.clearReceiveQr();
      setPairedQr(null);
    } catch (err) {
      notify(String(err), true);
    }
  };
  const handleClearHistory = async () => {
    try {
      await api.clearHistory();
      setHistory([]);
    } catch (err) {
      notify(String(err), true);
    }
  };

  const popoverNode = (
    <MenuBarPopover
      platform={platform}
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
      onRemoveTrusted={handleRemoveTrusted}
      onRespondConsent={handleRespondConsent}
      onRefreshDevices={handleRefreshDevices}
      onPickFiles={handlePickFiles}
      onPickFolders={handlePickFolders}
      onClearStaged={() => setStagedSelection(null)}
      onSendFiles={handleSendFiles}
      onSendText={handleSendText}
      onQuickSendClipboard={handleQuickSendClipboard}
      onCancelTransfer={(tid) => api.cancelTransfer(tid).catch(() => {})}
      onToggleFavorite={handleToggleFavorite}
      onOpenSendQr={handleOpenSendQr}
      onOpenReceiveQr={() => setReceiveQrModal(true)}
      onClearReceiveQr={handleClearReceiveQr}
      onClearHistory={handleClearHistory}
      onResend={handleResend}
      onOpenFullWindow={handleOpenFullWindow}
      onHidePopover={() => {
        if (isTauri()) {
          api.hidePopover().catch(() => {});
        }
      }}
      attention={attention}
      completedNonce={completedNonce}
      updates={updates}
      onNotify={notify}
    />
  );

  const windowNode = (
    <div className="cu-window h-full w-full flex overflow-hidden text-[var(--text-primary)]">
      <Sidebar
        platform={platform}
        activeTab={activeTab}
        onSelectTab={setActiveTab}
        visibility={settings.visibility}
        incomingCount={incomingRequests.length}
        activeTransfersCount={activeOutbound ? 1 : 0}
        usbCount={usbCount}
        deviceName={settings.deviceName}
        updates={updates}
      />

      <main key={activeTab} className="cu-tab-view flex-1 min-w-0 h-full overflow-hidden">
        {activeTab === "receive" && (
          <ReceiveView
            platform={platform}
            deviceName={settings.deviceName}
            listenPort={listenPort}
            downloadDir={settings.downloadDir}
            visibility={settings.visibility}
            onChangeVisibility={handleChangeVisibility}
            incomingRequests={incomingRequests}
            activeInboundProgress={inboundProgress}
            onRespondConsent={handleRespondConsent}
            attention={attention}
            pairedQr={pairedQr}
            onOpenReceiveQr={() => setReceiveQrModal(true)}
            onClearReceiveQr={handleClearReceiveQr}
            onOpenDownloads={() =>
              api.openDownloadDir().catch((e) => notify(String(e), true))
            }
          />
        )}

        {activeTab === "send" && (
          <SendView
            platform={platform}
            devices={devices}
            favoriteIds={settings.favoriteDeviceIds}
            onToggleFavorite={handleToggleFavorite}
            onRefreshDevices={handleRefreshDevices}
            stagedSelection={stagedSelection}
            prefillText={prefillText}
            onPickFiles={handlePickFiles}
            onPickFolders={handlePickFolders}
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
            platform={platform}
            onScanUpdate={setUsbCount}
            onNotify={notify}
            onRefreshHistory={() => api.getHistory().then(setHistory).catch(() => {})}
          />
        )}

        {activeTab === "activity" && (
          <ActivityView
            platform={platform}
            history={history}
            onClearHistory={handleClearHistory}
            onResend={handleResend}
            onNotify={notify}
          />
        )}

        {activeTab === "settings" && (
          <DoctorSettingsView
            platform={platform}
            settings={settings}
            trustedDevices={trustedDevices}
            onSaveSettings={handleSaveSettings}
            onRemoveTrusted={handleRemoveTrusted}
            updates={updates}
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
              notify(`QR paired! Choose this ${deviceNoun(platform)} on the sender.`);
            }}
            onClose={() => setReceiveQrModal(false)}
          />
        )}
        <ToastStack
          toasts={toasts}
          onDismiss={dismissToast}
          onExtendToast={scheduleToastDismiss}
          onNotify={notify}
        />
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
            notify(`QR paired! Choose this ${deviceNoun(platform)} on the sender.`);
          }}
          onClose={() => setReceiveQrModal(false)}
        />
      )}
      <ToastStack
        toasts={toasts}
        onDismiss={dismissToast}
        onExtendToast={scheduleToastDismiss}
        onNotify={notify}
      />
    </div>
  );
}

function ToastStack({
  toasts,
  onDismiss,
  onExtendToast,
  onNotify,
}: {
  toasts: ToastItem[];
  onDismiss: (id: number) => void;
  onExtendToast: (id: number, ms: number) => void;
  onNotify: (message: string, isError?: boolean, extra?: { durationMs?: number }) => void;
}) {
  const [copiedToastId, setCopiedToastId] = useState<number | null>(null);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
    };
  }, []);

  const handleCopyToastText = async (id: number, text: string) => {
    try {
      await writeClipboardText(text);
      setCopiedToastId(id);
      onExtendToast(id, 2500);
      if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
      copyTimerRef.current = setTimeout(() => setCopiedToastId(null), 1500);
    } catch (err) {
      onNotify(String(err), true, { durationMs: 2500 });
    }
  };

  return (
    <div className="fixed bottom-3 right-3 z-50 space-y-2 max-w-xs cu-stagger">
      {toasts.map((t) => {
        const isCopied = copiedToastId === t.id;
        return (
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
                      onClick={() => handleCopyToastText(t.id, t.textContent!)}
                      className={`px-2 py-0.5 rounded text-[11px] font-medium flex items-center gap-1 cursor-pointer transition-colors ${
                        isCopied
                          ? "bg-[var(--green)]/15 text-[var(--green)]"
                          : "bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-primary)]"
                      }`}
                    >
                      {isCopied ? <Check className="w-3 h-3" /> : <Copy className="w-3 h-3" />}
                      {isCopied ? "Copied" : "Copy"}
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
              onClick={() => onDismiss(t.id)}
              className="text-[var(--text-tertiary)] hover:text-[var(--text-primary)] cursor-pointer shrink-0"
            >
              {t.isError ? <X className="w-3.5 h-3.5" /> : <Check className="w-3.5 h-3.5 text-[var(--green)]" />}
            </button>
          </div>
        );
      })}
    </div>
  );
}

export default App;
