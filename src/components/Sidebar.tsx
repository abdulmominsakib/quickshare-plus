import {
  ArrowDownToLine,
  ArrowUpFromLine,
  Clock,
  SlidersHorizontal,
  Usb,
} from "lucide-react";
import { isMac, type Platform } from "../lib/platform";
import type { Updates } from "../lib/useUpdates";
import type { VisibilityMode } from "../types";
import { TwoArrowLogo } from "./Logo";
import { UpdateButton } from "./UpdateControls";

export type NavTab = "receive" | "send" | "usb" | "activity" | "settings";

interface SidebarProps {
  platform: Platform;
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
  visibility: VisibilityMode;
  incomingCount: number;
  activeTransfersCount: number;
  usbCount: number;
  deviceName: string;
  updates: Updates;
}

export function Sidebar({
  platform,
  activeTab,
  onSelectTab,
  visibility,
  incomingCount,
  activeTransfersCount,
  usbCount,
  deviceName,
  updates,
}: SidebarProps) {
  const navItems: Array<{
    id: NavTab;
    label: string;
    icon: typeof ArrowDownToLine;
    badge?: number;
  }> = [
    { id: "receive", label: "Receive", icon: ArrowDownToLine, badge: incomingCount },
    { id: "send", label: "Send", icon: ArrowUpFromLine, badge: activeTransfersCount },
    { id: "usb", label: "USB", icon: Usb, badge: usbCount },
    { id: "activity", label: "Activity", icon: Clock },
    { id: "settings", label: "Doctor & Settings", icon: SlidersHorizontal },
  ];

  const statusColor =
    visibility === "everyone"
      ? "bg-[var(--green)]"
      : visibility === "trusted_only"
      ? "bg-[var(--accent)]"
      : "bg-[var(--amber)]";

  const statusText =
    visibility === "everyone"
      ? "Everyone Nearby"
      : visibility === "trusted_only"
      ? "Trusted Only"
      : "Paused";

  return (
    <aside
      className="glass-sidebar w-[224px] shrink-0 flex flex-col justify-between border-r border-[var(--border-hairline)]"
    >
      {/* macOS Traffic Light Safe Drag Region */}
      <div>
        {isMac(platform) ? (
          <div
            data-tauri-drag-region
            className="h-11 w-full flex items-center justify-end px-4"
          />
        ) : (
          <div className="h-4 w-full" />
        )}

        <div
          className="px-4 pb-5 flex items-center gap-2.5"
          {...(isMac(platform) ? { "data-tauri-drag-region": true } : {})}
        >
          <div className="w-8 h-8 rounded-[9px] bg-[var(--bg-surface-elevated)] border border-[var(--border-hairline)] flex items-center justify-center shadow-xs">
            <TwoArrowLogo size={20} />
          </div>
          <div className="min-w-0">
            <div className="text-[14px] font-semibold tracking-tight text-[var(--text-primary)] leading-tight">
              QuickShare+
            </div>
            <div className="text-[11px] text-[var(--text-tertiary)] truncate">
              {deviceName}
            </div>
          </div>
        </div>

        <nav className="px-2.5 space-y-0.5">
          {navItems.map((item) => {
            const Icon = item.icon;
            const active = activeTab === item.id;
            return (
              <button
                key={item.id}
                onClick={() => onSelectTab(item.id)}
                className={`w-full flex items-center justify-between px-2.5 h-[30px] rounded-[7px] text-[13px] font-medium transition-colors duration-150 ${
                  active
                    ? "bg-[var(--accent-soft)] text-[var(--accent)]"
                    : "text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-[var(--text-primary)]"
                }`}
              >
                <span className="flex items-center gap-2.5">
                  <Icon className="w-4 h-4 shrink-0" strokeWidth={active ? 2.1 : 1.75} />
                  <span>{item.label}</span>
                </span>
                {item.badge != null && item.badge > 0 && (
                  <span
                    className={`min-w-[18px] h-[18px] px-1.5 rounded-full text-[11px] font-semibold flex items-center justify-center tabular-nums ${
                      active
                        ? "bg-[var(--accent)] text-white"
                        : "bg-[var(--bg-subtle)] text-[var(--text-secondary)]"
                    }`}
                  >
                    {item.badge}
                  </span>
                )}
              </button>
            );
          })}
        </nav>
      </div>

      <div className="p-3.5 border-t border-[var(--border-hairline)]">
        <UpdateButton updates={updates} className="cu-btn-lg w-full mb-2.5" />
        <div className="flex items-center gap-2 px-2 py-1.5 rounded-lg bg-[var(--bg-subtle)]">
          <span className={`w-2 h-2 rounded-full shrink-0 ${statusColor}`} />
          <div className="min-w-0">
            <div className="text-[11px] font-medium text-[var(--text-primary)] truncate">
              {statusText}
            </div>
            <div className="text-[10px] text-[var(--text-tertiary)]">
              LAN Quick Share Ready
            </div>
          </div>
        </div>
      </div>
    </aside>
  );
}
