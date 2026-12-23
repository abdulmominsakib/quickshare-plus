import { useEffect, useState } from "react";
import {
  Battery,
  ChevronRight,
  Download,
  File as FileIcon,
  Folder,
  FolderPlus,
  HardDrive,
  RefreshCw,
  Smartphone,
  Trash2,
  Upload,
} from "lucide-react";
import { formatBytes, formatSpeed } from "../lib/format";
import { adbInstallCommand, deviceNoun, type Platform } from "../lib/platform";
import { api } from "../lib/tauri";
import type { UsbDeviceInfo, UsbEntry } from "../types";
import { CupertinoSegmented } from "./CupertinoControls";
import { UsbPhotos } from "./UsbPhotos";

interface UsbViewProps {
  platform: Platform;
  onScanUpdate: (count: number) => void;
  onNotify: (msg: string, isError?: boolean) => void;
  onRefreshHistory: () => void;
}

const QUICK_JUMPS = [
  { label: "Internal", path: "/sdcard" },
  { label: "DCIM", path: "/sdcard/DCIM" },
  { label: "Download", path: "/sdcard/Download" },
  { label: "Pictures", path: "/sdcard/Pictures" },
  { label: "Documents", path: "/sdcard/Documents" },
];

export function UsbView({ platform, onScanUpdate, onNotify, onRefreshHistory }: UsbViewProps) {
  const [devices, setDevices] = useState<UsbDeviceInfo[]>([]);
  const [adbAvailable, setAdbAvailable] = useState(true);
  const [selectedSerial, setSelectedSerial] = useState<string | null>(null);
  const [currentPath, setCurrentPath] = useState("/sdcard");
  const [entries, setEntries] = useState<UsbEntry[]>([]);
  const [selectedPaths, setSelectedPaths] = useState<Set<string>>(new Set());
  const [mode, setMode] = useState<"files" | "photos">("files");
  const [scanning, setScanning] = useState(false);
  const [loadingDir, setLoadingDir] = useState(false);
  const [busyTransfer, setBusyTransfer] = useState<string | null>(null);
  const [newFolderPrompt, setNewFolderPrompt] = useState(false);
  const [newFolderName, setNewFolderName] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [deleting, setDeleting] = useState(false);

  // A confirmation only ever applies to the selection it was shown for.
  useEffect(() => setConfirmDelete(false), [selectedPaths, currentPath, selectedSerial]);

  const activeDevice = devices.find((d) => d.serial === selectedSerial) ?? devices[0] ?? null;

  const scan = async () => {
    setScanning(true);
    try {
      const res = await api.usbScanDevices();
      setAdbAvailable(res.adbAvailable);
      setDevices(res.devices);
      onScanUpdate(res.devices.length);
      if (res.devices.length > 0 && !res.devices.some((d) => d.serial === selectedSerial)) {
        setSelectedSerial(res.devices[0].serial);
      }
    } catch (err) {
      onNotify(String(err), true);
    } finally {
      setScanning(false);
    }
  };

  const loadDir = async (serial: string, path: string) => {
    setLoadingDir(true);
    setSelectedPaths(new Set());
    try {
      const list = await api.usbListDir(serial, path);
      setEntries(list);
      setCurrentPath(path);
    } catch (err) {
      onNotify(String(err), true);
    } finally {
      setLoadingDir(false);
    }
  };

  useEffect(() => {
    scan();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (activeDevice && activeDevice.state === "device") {
      loadDir(activeDevice.serial, currentPath);
    } else {
      setEntries([]);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeDevice?.serial, activeDevice?.state]);

  const toggleSelect = (path: string) => {
    setSelectedPaths((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  };

  const handlePull = async () => {
    if (!activeDevice || selectedPaths.size === 0) return;
    setBusyTransfer("Pulling from phone...");
    try {
      const res = await api.usbPullFiles(
        activeDevice.serial,
        activeDevice.model,
        Array.from(selectedPaths)
      );
      onNotify(
        `Pulled ${res.filesTransferred} item(s) (${formatBytes(res.totalBytes)}) at ${formatSpeed(
          res.averageBps
        )}`
      );
      onRefreshHistory();
    } catch (err) {
      onNotify(String(err), true);
    } finally {
      setBusyTransfer(null);
    }
  };

  const handlePush = async () => {
    if (!activeDevice) return;
    const files = await api.pickFiles();
    if (!files || files.length === 0) return;
    setBusyTransfer(`Pushing ${files.length} item(s)...`);
    try {
      const res = await api.usbPushFiles(
        activeDevice.serial,
        activeDevice.model,
        files,
        currentPath
      );
      onNotify(
        `Pushed ${res.filesTransferred} item(s) (${formatBytes(res.totalBytes)}) at ${formatSpeed(
          res.averageBps
        )}`
      );
      onRefreshHistory();
      await loadDir(activeDevice.serial, currentPath);
    } catch (err) {
      onNotify(String(err), true);
    } finally {
      setBusyTransfer(null);
    }
  };

  const handleCreateFolder = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!activeDevice || !newFolderName.trim()) return;
    const target = `${currentPath.replace(/\/$/, "")}/${newFolderName.trim()}`;
    try {
      await api.usbMkdir(activeDevice.serial, target);
      setNewFolderName("");
      setNewFolderPrompt(false);
      await loadDir(activeDevice.serial, currentPath);
    } catch (err) {
      onNotify(String(err), true);
    }
  };

  const handleDelete = async () => {
    if (!activeDevice || selectedPaths.size === 0 || deleting) return;
    setConfirmDelete(false);
    setDeleting(true);
    try {
      await api.usbDelete(activeDevice.serial, Array.from(selectedPaths));
      onNotify(`Deleted ${selectedPaths.size} item(s)`);
    } catch (err) {
      onNotify(String(err), true);
    } finally {
      setDeleting(false);
    }
    // Also after a failure: some items may already be gone.
    await loadDir(activeDevice.serial, currentPath);
  };

  const selectedFolderCount = entries.filter((e) => e.isDir && selectedPaths.has(e.path)).length;
  const breadcrumbs = currentPath.split("/").filter(Boolean);

  return (
    <div className="h-full flex flex-col p-6 gap-4 overflow-hidden">
      {/* Header */}
      <div className="flex items-center justify-between gap-4" data-tauri-drag-region>
        <div>
          <h1 className="text-[20px] font-semibold tracking-tight text-[var(--text-primary)]">
            USB Transfer
          </h1>
          <p className="text-[12.5px] text-[var(--text-secondary)]">
            High-speed wired Android storage browser via ADB &amp; USB detection
          </p>
        </div>
        <div className="flex items-center gap-2 shrink-0">
          {activeDevice?.state === "device" && (
            <CupertinoSegmented<"files" | "photos">
              compact
              value={mode}
              onChange={setMode}
              options={[
                { id: "files", label: "Files" },
                { id: "photos", label: "Photos" },
              ]}
            />
          )}
          <button
            onClick={scan}
            className="px-3.5 py-1.5 whitespace-nowrap rounded-full bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] border border-[var(--border-hairline)] text-[12px] font-medium text-[var(--text-primary)] flex items-center gap-1.5 cursor-pointer"
          >
            <RefreshCw className={`w-3.5 h-3.5 ${scanning ? "animate-spin" : ""}`} />
            Scan USB
          </button>
        </div>
      </div>

      {/* Connected Device Strip or Empty State */}
      {devices.length === 0 ? (
        <div className="glass-card rounded-2xl flex-1 flex flex-col items-center justify-center p-8 text-center">
          <div className="w-12 h-12 rounded-2xl bg-[var(--bg-subtle)] flex items-center justify-center text-[var(--text-tertiary)] mb-3">
            <Smartphone className="w-6 h-6" />
          </div>
          <div className="text-[15px] font-semibold text-[var(--text-primary)]">
            No Android USB Device Detected
          </div>
          <p className="text-[12.5px] text-[var(--text-secondary)] max-w-md mt-1.5 leading-relaxed">
            Connect your Android phone with a USB data cable, unlock the screen, and enable{" "}
            <strong className="text-[var(--text-primary)]">USB Debugging</strong> (or{" "}
            <strong className="text-[var(--text-primary)]">File Transfer</strong>).
          </p>
          {!adbAvailable && (
            <div className="mt-3 px-3.5 py-2 rounded-xl bg-[var(--amber)]/10 text-[12px] text-[var(--text-primary)]">
              Tip: Install <code className="font-mono">{adbInstallCommand(platform)}</code> for
              maximum wired transfer speeds.
            </div>
          )}
        </div>
      ) : (
        <>
          {/* Device Summary Card */}
          {activeDevice && (
            <div className="glass-card rounded-2xl p-4 flex flex-wrap items-center justify-between gap-4">
              <div className="flex items-center gap-3">
                <div className="w-10 h-10 rounded-xl bg-[var(--accent-soft)] text-[var(--accent)] flex items-center justify-center">
                  <Smartphone className="w-5 h-5" />
                </div>
                <div>
                  <div className="flex items-center gap-2">
                    <span className="text-[14.5px] font-semibold text-[var(--text-primary)]">
                      {activeDevice.model}
                    </span>
                    <span
                      className={`px-2 py-0.5 rounded-full text-[11px] font-medium ${
                        activeDevice.state === "device"
                          ? "bg-[var(--green)]/15 text-[var(--green)]"
                          : "bg-[var(--amber)]/15 text-[var(--amber)]"
                      }`}
                    >
                      {activeDevice.state === "device"
                        ? `ADB Ready${
                            activeDevice.androidVersion
                              ? ` • Android ${activeDevice.androidVersion}`
                              : ""
                          }`
                        : activeDevice.state === "unauthorized"
                        ? "Tap Allow on Phone"
                        : "MTP Hardware Detected"}
                    </span>
                  </div>
                  <div className="text-[11.5px] text-[var(--text-tertiary)] flex items-center gap-3 mt-0.5 tabular-nums">
                    <span>Serial: {activeDevice.serial}</span>
                    {activeDevice.batteryLevel != null && (
                      <span className="flex items-center gap-1">
                        <Battery className="w-3.5 h-3.5" /> {activeDevice.batteryLevel}%
                      </span>
                    )}
                  </div>
                </div>
              </div>

              {activeDevice.totalBytes != null && activeDevice.freeBytes != null && (
                <div className="w-56">
                  <div className="flex items-center justify-between text-[11px] text-[var(--text-secondary)] mb-1 tabular-nums">
                    <span className="flex items-center gap-1">
                      <HardDrive className="w-3 h-3" /> Storage
                    </span>
                    <span>{formatBytes(activeDevice.freeBytes)} free</span>
                  </div>
                  <div className="h-1.5 rounded-full bg-[var(--bg-subtle)] overflow-hidden">
                    <div
                      className="h-full rounded-full bg-[var(--accent)]"
                      style={{
                        width: `${Math.min(
                          100,
                          Math.round(
                            ((activeDevice.totalBytes - activeDevice.freeBytes) /
                              activeDevice.totalBytes) *
                              100
                          )
                        )}%`,
                      }}
                    />
                  </div>
                </div>
              )}
            </div>
          )}

          {activeDevice && activeDevice.state !== "device" ? (
            <div className="glass-card rounded-2xl flex-1 flex flex-col items-center justify-center p-8 text-center">
              <div className="text-[15px] font-semibold text-[var(--text-primary)]">
                {activeDevice.state === "unauthorized"
                  ? `Authorize This ${deviceNoun(platform)} on Your Phone`
                  : "USB Debugging Required for Direct File Browser"}
              </div>
              <p className="text-[12.5px] text-[var(--text-secondary)] max-w-md mt-1.5">
                {activeDevice.state === "unauthorized"
                  ? "Check your phone screen and tap 'Allow USB debugging', then click Scan USB."
                  : `QuickShare+ detected your Android device over USB. Enable Developer Options → USB Debugging on your phone${adbAvailable ? "" : ` and install ADB on this ${deviceNoun(platform)} (${adbInstallCommand(platform)})`} to browse and transfer at full USB speed.`}
              </p>
            </div>
          ) : activeDevice && mode === "photos" ? (
            <UsbPhotos
              key={activeDevice.serial}
              device={activeDevice}
              onNotify={onNotify}
              onRefreshHistory={onRefreshHistory}
            />
          ) : (
            activeDevice && (
              <div className="glass-card rounded-2xl flex-1 flex flex-col min-h-0 overflow-hidden">
                {/* Toolbar */}
                <div className="px-4 py-2.5 border-b border-[var(--border-hairline)] flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-1 overflow-x-auto">
                    {QUICK_JUMPS.map((q) => (
                      <button
                        key={q.path}
                        onClick={() => loadDir(activeDevice.serial, q.path)}
                        className={`px-2.5 py-1 rounded-lg text-[11.5px] font-medium cursor-pointer transition-colors ${
                          currentPath === q.path
                            ? "bg-[var(--accent-soft)] text-[var(--accent)]"
                            : "text-[var(--text-secondary)] hover:bg-[var(--bg-hover)]"
                        }`}
                      >
                        {q.label}
                      </button>
                    ))}
                  </div>

                  <div className="flex items-center gap-1.5">
                    <button
                      onClick={handlePush}
                      disabled={Boolean(busyTransfer)}
                      className="px-3 py-1.5 rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] disabled:opacity-50 text-white text-[12px] font-medium flex items-center gap-1.5 cursor-pointer"
                    >
                      <Upload className="w-3.5 h-3.5" /> Push to Phone
                    </button>
                    <button
                      onClick={handlePull}
                      disabled={selectedPaths.size === 0 || Boolean(busyTransfer)}
                      className="px-3 py-1.5 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] disabled:opacity-40 text-[var(--text-primary)] text-[12px] font-medium flex items-center gap-1.5 cursor-pointer"
                    >
                      <Download className="w-3.5 h-3.5" /> Pull ({selectedPaths.size})
                    </button>
                    <button
                      onClick={() => setNewFolderPrompt((v) => !v)}
                      className="p-1.5 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] cursor-pointer"
                      title="New Folder"
                    >
                      <FolderPlus className="w-4 h-4" />
                    </button>
                    <button
                      onClick={() => setConfirmDelete(true)}
                      disabled={selectedPaths.size === 0 || Boolean(busyTransfer) || deleting}
                      className="p-1.5 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--red)]/15 disabled:opacity-30 text-[var(--text-secondary)] hover:text-[var(--red)] cursor-pointer"
                      title="Delete selected"
                    >
                      <Trash2 className="w-4 h-4" />
                    </button>
                  </div>
                </div>

                {/* Breadcrumbs & Status */}
                <div className="px-4 py-2 border-b border-[var(--border-hairline)] flex items-center justify-between text-[12px] bg-[var(--bg-subtle)]/50">
                  <div className="flex items-center gap-1 overflow-x-auto text-[var(--text-secondary)]">
                    {breadcrumbs.map((seg, i) => {
                      const target = "/" + breadcrumbs.slice(0, i + 1).join("/");
                      return (
                        <span key={target} className="flex items-center gap-1">
                          {i > 0 && <ChevronRight className="w-3 h-3 text-[var(--text-tertiary)]" />}
                          <button
                            onClick={() => loadDir(activeDevice.serial, target)}
                            className="hover:text-[var(--text-primary)] font-medium cursor-pointer"
                          >
                            {seg}
                          </button>
                        </span>
                      );
                    })}
                  </div>
                  {busyTransfer && (
                    <span className="text-[var(--accent)] font-medium">{busyTransfer}</span>
                  )}
                </div>

                {confirmDelete && selectedPaths.size > 0 && (
                  <div
                    role="alertdialog"
                    aria-label="Confirm delete"
                    className="px-4 py-2 border-b border-[var(--border-hairline)] flex items-center justify-between gap-3 bg-[var(--red)]/10 text-[12.5px]"
                  >
                    <span className="text-[var(--text-primary)]">
                      Delete {selectedPaths.size} item{selectedPaths.size === 1 ? "" : "s"} from the
                      phone{selectedFolderCount > 0 ? ", including everything inside the selected folders" : ""}?
                      This can&apos;t be undone.
                    </span>
                    <span className="flex items-center gap-2 shrink-0">
                      <button
                        type="button"
                        onClick={() => setConfirmDelete(false)}
                        className="px-3 py-1 rounded-lg bg-[var(--bg-surface-elevated)] text-[var(--text-primary)] text-[12px] font-medium cursor-pointer"
                      >
                        Cancel
                      </button>
                      <button
                        type="button"
                        onClick={handleDelete}
                        className="px-3 py-1 rounded-lg bg-[var(--red)] text-white text-[12px] font-medium cursor-pointer"
                      >
                        Delete
                      </button>
                    </span>
                  </div>
                )}

                {newFolderPrompt && (
                  <form
                    onSubmit={handleCreateFolder}
                    className="px-4 py-2 border-b border-[var(--border-hairline)] flex items-center gap-2 bg-[var(--bg-subtle)]"
                  >
                    <input
                      type="text"
                      value={newFolderName}
                      onChange={(e) => setNewFolderName(e.target.value)}
                      placeholder="Folder name..."
                      className="flex-1 px-2.5 py-1 rounded-lg bg-[var(--bg-surface-elevated)] border border-[var(--border-hairline)] text-[12.5px] focus:outline-none focus:border-[var(--accent)]"
                      autoFocus
                    />
                    <button
                      type="submit"
                      className="px-3 py-1 rounded-lg bg-[var(--accent)] text-white text-[12px] font-medium cursor-pointer"
                    >
                      Create
                    </button>
                  </form>
                )}

                {/* Directory Listing */}
                <div className="flex-1 overflow-y-auto divide-y divide-[var(--border-hairline)]">
                  {loadingDir ? (
                    <div className="p-8 text-center text-[12.5px] text-[var(--text-secondary)]">
                      Reading device storage...
                    </div>
                  ) : entries.length === 0 ? (
                    <div className="p-8 text-center text-[12.5px] text-[var(--text-tertiary)]">
                      Empty folder
                    </div>
                  ) : (
                    entries.map((entry) => {
                      const checked = selectedPaths.has(entry.path);
                      return (
                        <div
                          key={entry.path}
                          onClick={() => toggleSelect(entry.path)}
                          onDoubleClick={() => {
                            if (entry.isDir) loadDir(activeDevice.serial, entry.path);
                          }}
                          className={`px-4 py-2.5 flex items-center justify-between gap-3 text-[13px] cursor-pointer transition-colors ${
                            checked
                              ? "bg-[var(--accent-soft)]"
                              : "hover:bg-[var(--bg-hover)]"
                          }`}
                        >
                          <div className="flex items-center gap-2.5 min-w-0">
                            {entry.isDir ? (
                              <Folder className="w-4 h-4 text-[var(--accent)] shrink-0" />
                            ) : (
                              <FileIcon className="w-4 h-4 text-[var(--text-secondary)] shrink-0" />
                            )}
                            <span className="truncate font-medium text-[var(--text-primary)]">
                              {entry.name}
                            </span>
                          </div>

                          <div className="flex items-center gap-5 shrink-0 text-[12px] text-[var(--text-tertiary)] tabular-nums">
                            <span>{entry.isDir ? "Folder" : formatBytes(entry.size)}</span>
                            <span className="hidden sm:inline w-28 text-right">{entry.modified}</span>
                          </div>
                        </div>
                      );
                    })
                  )}
                </div>
              </div>
            )
          )}
        </>
      )}
    </div>
  );
}
