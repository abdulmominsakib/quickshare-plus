import { useEffect, useRef, useState } from "react";
import {
  Activity,
  AlertTriangle,
  Check,
  CheckCircle2,
  Copy,
  FolderOpen,
  RefreshCw,
  ShieldCheck,
  Trash2,
  XCircle,
} from "lucide-react";
import {
  clipboardShortcutLabel,
  isMac,
  osDisplayName,
  type Platform,
} from "../lib/platform";
import { api, writeClipboardText } from "../lib/tauri";
import type { Updates } from "../lib/useUpdates";
import { CupertinoSegmented, CupertinoSwitch, SoundPreview } from "./CupertinoControls";
import { UpdateRow } from "./UpdateControls";
import type {
  AppearanceMode,
  AppSettings,
  AutoCopyMode,
  DoctorReport,
  TrustedDevice,
} from "../types";

interface DoctorSettingsViewProps {
  platform: Platform;
  settings: AppSettings;
  trustedDevices: TrustedDevice[];
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onRemoveTrusted: (fingerprint: string) => Promise<void>;
  updates: Updates;
  onNotify: (msg: string, isError?: boolean, extra?: { durationMs?: number }) => void;
}

export function DoctorSettingsView({
  platform,
  settings,
  trustedDevices,
  onSaveSettings,
  onRemoveTrusted,
  updates,
  onNotify,
}: DoctorSettingsViewProps) {
  const [subTab, setSubTab] = useState<"settings" | "doctor">("settings");
  const [nameDraft, setNameDraft] = useState(settings.deviceName);
  const [doctor, setDoctor] = useState<DoctorReport | null>(null);
  const [copiedReport, setCopiedReport] = useState(false);
  const [launchAtLogin, setLaunchAtLogin] = useState<boolean | null>(null);
  const copiedTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    api.getLaunchAtLogin().then(setLaunchAtLogin).catch(() => setLaunchAtLogin(false));
  }, []);

  const toggleLaunchAtLogin = async (next: boolean) => {
    setLaunchAtLogin(next);
    try {
      setLaunchAtLogin(await api.setLaunchAtLogin(next));
    } catch (err) {
      setLaunchAtLogin(!next);
      onNotify(String(err), true);
    }
  };

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current) clearTimeout(copiedTimerRef.current);
    };
  }, []);

  useEffect(() => {
    setNameDraft(settings.deviceName);
  }, [settings.deviceName]);

  const refreshDoctor = async () => {
    try {
      const rep = await api.runConnectionDoctor();
      setDoctor(rep);
    } catch (err) {
      onNotify(String(err), true);
    }
  };

  useEffect(() => {
    if (subTab === "doctor") {
      refreshDoctor();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [subTab]);

  const handleSaveName = async () => {
    const trimmed = nameDraft.trim();
    if (!trimmed || trimmed === settings.deviceName) return;
    await onSaveSettings({ ...settings, deviceName: trimmed });
    onNotify("Updated device name");
  };

  const handlePickDownloadDir = async () => {
    const picked = await api.pickDownloadDir();
    if (picked) {
      await onSaveSettings({ ...settings, downloadDir: picked });
      onNotify("Updated downloads folder");
    }
  };

  const copyDoctorReport = async () => {
    if (!doctor) return;
    try {
      await writeClipboardText(JSON.stringify(doctor, null, 2));
      setCopiedReport(true);
      if (copiedTimerRef.current) clearTimeout(copiedTimerRef.current);
      copiedTimerRef.current = setTimeout(() => setCopiedReport(false), 1600);
      onNotify("Copied diagnostics report", false, { durationMs: 1800 });
    } catch (err) {
      onNotify(String(err), true);
    }
  };

  return (
    <div className="h-full flex flex-col p-6 gap-5 overflow-y-auto">
      <div className="flex items-center justify-between gap-4" data-tauri-drag-region>
        <div>
          <h1 className="text-[20px] font-semibold tracking-tight text-[var(--text-primary)]">
            {subTab === "settings" ? "Settings" : "Connection Doctor"}
          </h1>
          <p className="text-[12.5px] text-[var(--text-secondary)]">
            {subTab === "settings"
              ? "Device identity, security trust, storage, and appearance"
              : "Live diagnostics for mDNS, TCP listener, storage, and USB"}
          </p>
        </div>

        <div className="inline-flex p-0.5 rounded-full bg-[var(--bg-surface)] border border-[var(--border-hairline)]">
          <button
            onClick={() => setSubTab("settings")}
            className={`px-3.5 py-1.5 rounded-full text-[12px] font-medium cursor-pointer transition-colors ${
              subTab === "settings"
                ? "bg-[var(--bg-surface-elevated)] text-[var(--text-primary)] shadow-xs"
                : "text-[var(--text-secondary)]"
            }`}
          >
            Preferences
          </button>
          <button
            onClick={() => setSubTab("doctor")}
            className={`px-3.5 py-1.5 rounded-full text-[12px] font-medium flex items-center gap-1.5 cursor-pointer transition-colors ${
              subTab === "doctor"
                ? "bg-[var(--bg-surface-elevated)] text-[var(--text-primary)] shadow-xs"
                : "text-[var(--text-secondary)]"
            }`}
          >
            <Activity className="w-3.5 h-3.5" /> Connection Doctor
          </button>
        </div>
      </div>

      {subTab === "settings" ? (
        <div className="space-y-4 max-w-2xl">
          {/* Identity & Storage */}
          <div className="glass-card rounded-2xl p-4 space-y-4">
            <div className="flex items-center justify-between gap-4">
              <div className="min-w-0">
                <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                  Device Name
                </div>
                <div className="text-[12px] text-[var(--text-secondary)]">
                  Shown to nearby Quick Share peers
                </div>
              </div>
              <div className="flex items-center gap-2">
                <input
                  type="text"
                  value={nameDraft}
                  onChange={(e) => setNameDraft(e.target.value)}
                  onBlur={handleSaveName}
                  onKeyDown={(e) => e.key === "Enter" && handleSaveName()}
                  className="w-52 px-3 py-1.5 rounded-lg bg-[var(--bg-subtle)] border border-[var(--border-hairline)] focus:outline-none focus:border-[var(--accent)] text-[13px]"
                />
              </div>
            </div>

            <div className="border-t border-[var(--border-hairline)] pt-4 flex items-center justify-between gap-4">
              <div className="min-w-0">
                <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                  Save Received Files To
                </div>
                <div className="text-[12px] text-[var(--text-secondary)] truncate max-w-md">
                  {settings.downloadDir}
                </div>
              </div>
              <button
                onClick={handlePickDownloadDir}
                className="px-3 py-1.5 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[12px] font-medium text-[var(--text-primary)] flex items-center gap-1.5 cursor-pointer shrink-0"
              >
                <FolderOpen className="w-3.5 h-3.5" /> Choose...
              </button>
            </div>

            <div className="border-t border-[var(--border-hairline)] pt-4">
              <ToggleRow
                title="Sort Files by Type"
                subtitle="Put photos, videos, audio and documents in their own folders. Folders you receive stay together."
                checked={settings.sortByType}
                onChange={(v) => onSaveSettings({ ...settings, sortByType: v })}
              />
            </div>
            <div className="border-t border-[var(--border-hairline)] pt-4">
              <ToggleRow
                title="Folder per Trusted Device"
                subtitle="Save files from each trusted device in a folder with its name"
                checked={settings.trustedDeviceFolders}
                onChange={(v) => onSaveSettings({ ...settings, trustedDeviceFolders: v })}
              />
            </div>
          </div>

          {/* Appearance */}
          <div className="glass-card rounded-2xl p-4 flex items-center justify-between gap-4">
            <div>
              <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                Appearance
              </div>
              <div className="text-[12px] text-[var(--text-secondary)]">
                Match {osDisplayName(platform)} system appearance or force Light / Dark
              </div>
            </div>
            <CupertinoSegmented<AppearanceMode>
              value={settings.appearance}
              onChange={(mode) => onSaveSettings({ ...settings, appearance: mode })}
              options={[
                { id: "system", label: "System" },
                { id: "light", label: "Light" },
                { id: "dark", label: "Dark" },
              ]}
            />
          </div>

          {/* Security & Trust Toggles */}
          <div className="glass-card rounded-2xl p-4 space-y-3.5">
            <ToggleRow
              title="Start at Login"
              subtitle={`Launch QuickShare+ quietly in the background when you sign in to ${osDisplayName(platform)}`}
              checked={launchAtLogin ?? false}
              onChange={toggleLaunchAtLogin}
            />
            <div className="border-t border-[var(--border-hairline)] pt-3.5">
              <ToggleRow
                title="Auto-accept from Trusted Devices"
                subtitle="Skip approval prompt for devices you explicitly marked as trusted"
                checked={settings.autoAcceptTrusted}
                onChange={(v) => onSaveSettings({ ...settings, autoAcceptTrusted: v })}
              />
            </div>
            <div className="border-t border-[var(--border-hairline)] pt-3.5">
              <ToggleRow
                title="Auto-accept QR-paired sessions"
                subtitle="Automatically accept transfers verified by a scanned Quick Share QR code"
                checked={settings.autoAcceptQr}
                onChange={(v) => onSaveSettings({ ...settings, autoAcceptQr: v })}
              />
            </div>
            {isMac(platform) && (
              <div className="border-t border-[var(--border-hairline)] pt-3.5">
                <ToggleRow
                  title="Always Show in Dock"
                  subtitle="Keep QuickShare+ in the macOS Dock even when the full window is closed"
                  checked={settings.showInDock}
                  onChange={(v) => onSaveSettings({ ...settings, showInDock: v })}
                />
              </div>
            )}
            <div className="border-t border-[var(--border-hairline)] pt-3.5">
              <ToggleRow
                title={`${osDisplayName(platform)} Notifications`}
                subtitle="Show native notifications on incoming requests and completed transfers"
                checked={settings.notificationsEnabled}
                onChange={(v) => onSaveSettings({ ...settings, notificationsEnabled: v })}
              />
            </div>
            <div className="border-t border-[var(--border-hairline)] pt-3.5 space-y-2.5">
              <ToggleRow
                title="Play Sounds"
                subtitle="Play a sound for incoming requests, completed transfers, failures and copied text"
                checked={settings.soundEnabled}
                onChange={(v) => onSaveSettings({ ...settings, soundEnabled: v })}
              />
              <div className="flex items-center gap-2.5 flex-wrap">
                <span className="text-[12px] text-[var(--text-secondary)]">Preview</span>
                <SoundPreview onError={(m) => onNotify(m, true)} />
              </div>
            </div>
          </div>

          {/* Instant Clipboard */}
          <div className="glass-card rounded-2xl p-4 space-y-3.5">
            <div className="flex items-center justify-between gap-4">
              <div>
                <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                  Auto-copy Received Text
                </div>
                <div className="text-[12px] text-[var(--text-secondary)]">
                  Automatically copy incoming Quick Share text &amp; links to {osDisplayName(platform)} clipboard
                </div>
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
            <div className="border-t border-[var(--border-hairline)] pt-3.5">
              <ToggleRow
                title="Skip Sensitive Text"
                subtitle="Do not auto-copy items Android flags as passwords or sensitive"
                checked={settings.skipSensitiveClipboard}
                onChange={(v) => onSaveSettings({ ...settings, skipSensitiveClipboard: v })}
              />
            </div>
            <div className="border-t border-[var(--border-hairline)] pt-3.5">
              <ToggleRow
                title={`Global Send Clipboard Shortcut (${clipboardShortcutLabel(platform)})`}
                subtitle={`Press ${clipboardShortcutLabel(platform)} anywhere on ${osDisplayName(platform)} to send your current clipboard to your active Android device`}
                checked={settings.clipboardShortcutEnabled}
                onChange={(v) => onSaveSettings({ ...settings, clipboardShortcutEnabled: v })}
              />
            </div>
          </div>

          {/* Updates */}
          <div className="glass-card rounded-2xl p-4 space-y-3.5">
            <UpdateRow updates={updates} />
            {updates.status?.supported && (
              <div className="border-t border-[var(--border-hairline)] pt-3.5">
                <ToggleRow
                  title="Check for Updates Automatically"
                  subtitle="Look for a new version on GitHub a few times a day. Nothing is installed until you choose to"
                  checked={settings.autoCheckUpdates}
                  onChange={(v) => onSaveSettings({ ...settings, autoCheckUpdates: v })}
                />
              </div>
            )}
          </div>

          {/* Trusted Devices */}
          <div className="glass-card rounded-2xl p-4 space-y-3">
            <div className="flex items-center gap-2">
              <ShieldCheck className="w-4 h-4 text-[var(--accent)]" />
              <h3 className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                Trusted Devices ({trustedDevices.length})
              </h3>
            </div>
            <p className="text-[11.5px] text-[var(--text-secondary)]">
              Local Wi-Fi trust matches peers by device name and type — best used on private networks.
            </p>
            {trustedDevices.length === 0 ? (
              <p className="text-[12px] text-[var(--text-secondary)]">
                No trusted devices yet. Click "Trust &amp; Accept" on an incoming transfer to pin a peer.
              </p>
            ) : (
              <div className="divide-y divide-[var(--border-hairline)]">
                {trustedDevices.map((td) => (
                  <div key={td.fingerprint} className="py-2.5 flex items-center justify-between">
                    <div>
                      <div className="text-[13px] font-medium text-[var(--text-primary)]">
                        {td.name}
                      </div>
                      <div className="text-[11px] text-[var(--text-tertiary)]">
                        {formatTrustedMeta(td)}
                      </div>
                    </div>
                    <button
                      onClick={() => onRemoveTrusted(td.fingerprint)}
                      className="p-1.5 rounded-lg hover:bg-[var(--red)]/10 text-[var(--text-tertiary)] hover:text-[var(--red)] cursor-pointer"
                      title="Remove trust"
                    >
                      <Trash2 className="w-4 h-4" />
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      ) : (
        <div className="space-y-4 max-w-2xl">
          <div className="flex items-center justify-between">
            <div className="text-[12px] text-[var(--text-secondary)] tabular-nums">
              {doctor ? `Endpoint ID: ${doctor.endpointId} • Port ${doctor.listenPort}` : "Checking..."}
            </div>
            <div className="flex items-center gap-2">
              <button
                onClick={copyDoctorReport}
                disabled={!doctor}
                className={`px-3 py-1.5 rounded-lg border text-[12px] font-medium flex items-center gap-1.5 cursor-pointer transition-colors ${
                  copiedReport
                    ? "bg-[var(--green)]/15 border-[var(--green)]/30 text-[var(--green)]"
                    : "bg-[var(--bg-surface)] hover:bg-[var(--bg-hover)] border-[var(--border-hairline)]"
                }`}
              >
                {copiedReport ? <Check className="w-3.5 h-3.5" /> : <Copy className="w-3.5 h-3.5" />}
                {copiedReport ? "Copied" : "Copy Report"}
              </button>
              <button
                onClick={refreshDoctor}
                className="px-3 py-1.5 rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] text-white text-[12px] font-medium flex items-center gap-1.5 cursor-pointer"
              >
                <RefreshCw className="w-3.5 h-3.5" /> Re-check
              </button>
            </div>
          </div>

          <div className="glass-card rounded-2xl divide-y divide-[var(--border-hairline)]">
            {doctor?.checks.map((c) => (
              <div key={c.id} className="p-4 flex items-start gap-3">
                {c.status === "ok" ? (
                  <CheckCircle2 className="w-5 h-5 text-[var(--green)] shrink-0 mt-0.5" />
                ) : c.status === "warn" ? (
                  <AlertTriangle className="w-5 h-5 text-[var(--amber)] shrink-0 mt-0.5" />
                ) : (
                  <XCircle className="w-5 h-5 text-[var(--red)] shrink-0 mt-0.5" />
                )}
                <div>
                  <div className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                    {c.label}
                  </div>
                  <div className="text-[12.5px] text-[var(--text-secondary)] mt-0.5">
                    {c.detail}
                  </div>
                </div>
              </div>
            ))}
          </div>

          {doctor && doctor.localIps.length > 0 && (
            <div className="glass-card rounded-2xl p-4">
              <div className="text-[12px] font-semibold uppercase tracking-wider text-[var(--text-tertiary)] mb-2">
                Active Local Interfaces
              </div>
              <div className="flex flex-wrap gap-2">
                {doctor.localIps.map((ip) => (
                  <span
                    key={ip}
                    className="px-2.5 py-1 rounded-lg bg-[var(--bg-subtle)] text-[12px] font-mono text-[var(--text-primary)]"
                  >
                    {ip}
                  </span>
                ))}
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function formatTrustedMeta(td: TrustedDevice): string {
  const kind =
    td.deviceType === "phone"
      ? "Phone"
      : td.deviceType === "tablet"
      ? "Tablet"
      : td.deviceType === "laptop"
      ? "Laptop"
      : "Device";
  const source = td.fingerprint.startsWith("qr:")
    ? "QR Key"
    : td.fingerprint.startsWith("dev:")
    ? "Local Wi-Fi"
    : "Verified Peer";
  return `${kind} · ${source}`;
}

function ToggleRow({
  title,
  subtitle,
  checked,
  onChange,
}: {
  title: string;
  subtitle: string;
  checked: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <div className="flex items-center justify-between gap-4">
      <div>
        <div className="text-[13.5px] font-medium text-[var(--text-primary)]">{title}</div>
        <div className="text-[12px] text-[var(--text-secondary)]">{subtitle}</div>
      </div>
      <CupertinoSwitch checked={checked} onChange={onChange} label={title} />
    </div>
  );
}
