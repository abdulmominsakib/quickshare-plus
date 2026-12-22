import { ArrowDownToLine } from "lucide-react";
import { api } from "../lib/tauri";
import type { Updates } from "../lib/useUpdates";
import type { UpdateStatus } from "../types";
import { CupertinoSpinner } from "./CupertinoControls";

const RELEASES_URL = "https://github.com/abdulmominsakib/quickshare-plus/releases/latest";

function isWorking(status: UpdateStatus): boolean {
  return ["downloading", "waiting", "installing"].includes(status.phase);
}

function workingLabel(status: UpdateStatus): string {
  if (status.phase === "waiting") return "Waiting…";
  if (status.phase === "installing") return "Installing…";
  return `${status.percent}%`;
}

/** Shown only while a newer version is available or being installed. */
export function UpdateButton({ updates, className = "" }: { updates: Updates; className?: string }) {
  const { status, install } = updates;
  if (!status?.version) return null;
  const working = isWorking(status);
  const title = !working
    ? `Install QuickShare+ ${status.version} and restart`
    : status.phase === "waiting"
    ? "The update installs when the current transfer finishes"
    : `Updating to QuickShare+ ${status.version}`;
  return (
    <button
      onClick={install}
      disabled={working}
      title={title}
      className={`cu-btn cu-btn-primary tabular-nums ${className}`}
    >
      {working ? (
        <CupertinoSpinner size={12} />
      ) : (
        <ArrowDownToLine className="w-3.5 h-3.5" strokeWidth={2} />
      )}
      {working ? workingLabel(status) : "Update"}
    </button>
  );
}

function statusText(status: UpdateStatus): string {
  if (status.error) return status.error;
  switch (status.phase) {
    case "checking":
      return "Checking for updates…";
    case "up_to_date":
      return "You're up to date";
    case "available":
      return `Version ${status.version} is available`;
    case "downloading":
      return `Downloading version ${status.version}`;
    case "waiting":
      return "Installs when the current transfer finishes";
    case "installing":
      return `Installing version ${status.version}`;
    default:
      return "Updates come from GitHub Releases";
  }
}

/** Current version, update state and the button that fits it. */
export function UpdateRow({ updates, compact = false }: { updates: Updates; compact?: boolean }) {
  const { status, check } = updates;
  if (!status) return null;
  const checking = status.phase === "checking";
  return (
    <div
      className={`flex items-center justify-between ${
        compact ? "px-3 min-h-[34px] py-1.5 gap-2" : "gap-4"
      }`}
    >
      <div className="min-w-0">
        <div className={compact ? "" : "text-[13.5px] font-medium text-[var(--text-primary)]"}>
          Version {status.currentVersion}
        </div>
        <div
          className={`${compact ? "text-[11px] leading-tight" : "text-[12px]"} ${
            status.error ? "text-[var(--red)]" : "text-[var(--text-secondary)]"
          }`}
        >
          {status.supported ? statusText(status) : "Updated through the Microsoft Store"}
          {status.supported && (status.version || status.error) && (
            <>
              {" · "}
              <button
                onClick={() => api.openExternalUrl(RELEASES_URL).catch(() => {})}
                className="text-[var(--accent)] font-medium cursor-pointer"
              >
                Release page
              </button>
            </>
          )}
        </div>
      </div>
      {status.supported &&
        (status.version ? (
          <UpdateButton updates={updates} className="shrink-0" />
        ) : (
          <button onClick={check} disabled={checking} className="cu-btn shrink-0">
            {checking && <CupertinoSpinner size={12} />}
            Check for Updates
          </button>
        ))}
    </div>
  );
}
