import { useCallback, useEffect, useRef, useState } from "react";
import {
  Check,
  Copy,
  FileArchive,
  FileText,
  Film,
  Image as ImageIcon,
  Link2,
  Music,
  X,
} from "lucide-react";
import {
  applyPlatformDataset,
  detectPlatform,
  normalizePlatform,
  revealInFileManagerLabel,
  type Platform,
} from "../lib/platform";
import {
  api,
  isTauri,
  listenBackendReady,
  listenBannerShow,
  listenSettingsUpdated,
  writeClipboardText,
} from "../lib/tauri";
import type { AppearanceMode, CompletionBanner } from "../types";
import { DeviceTypeIcon, TwoArrowLogo } from "./Logo";

const AUTO_DISMISS_MS = 8000;
const HOVER_LEAVE_DISMISS_MS = 4000;
const COPIED_DISMISS_DELAY_MS = 900;

export function CompletionBannerView() {
  const [platform, setPlatform] = useState<Platform>(() => detectPlatform());
  const [banner, setBanner] = useState<CompletionBanner | null>(null);
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useState(false);
  const [appearance, setAppearance] = useState<AppearanceMode>("system");

  const dismissTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const copyDismissTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const clearTimers = useCallback(() => {
    if (dismissTimerRef.current) {
      clearTimeout(dismissTimerRef.current);
      dismissTimerRef.current = null;
    }
    if (copyDismissTimerRef.current) {
      clearTimeout(copyDismissTimerRef.current);
      copyDismissTimerRef.current = null;
    }
  }, []);

  const dismiss = useCallback(() => {
    clearTimers();
    api.dismissBanner().catch(() => {});
  }, [clearTimers]);

  const scheduleAutoDismiss = useCallback(
    (ms: number) => {
      if (dismissTimerRef.current) clearTimeout(dismissTimerRef.current);
      dismissTimerRef.current = setTimeout(() => {
        dismissTimerRef.current = null;
        api.dismissBanner().catch(() => {});
      }, ms);
    },
    []
  );

  useEffect(() => {
    applyPlatformDataset(platform);
  }, [platform]);

  // Keep light/dark theme in sync with app settings & OS preference
  useEffect(() => {
    let disposed = false;
    const hydrate = () => {
      api
        .getAppState()
        .then((snap) => {
          if (!disposed) {
            setAppearance(snap.settings.appearance);
            if (snap.platform) setPlatform(normalizePlatform(snap.platform));
          }
        })
        .catch(() => {});
    };
    hydrate();

    let unlisten: (() => void) | undefined;
    let unlistenReady: (() => void) | undefined;
    listenSettingsUpdated((next) => {
      if (!disposed) setAppearance(next.appearance);
    }).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    listenBackendReady(() => {
      if (!disposed) hydrate();
    }).then((fn) => {
      if (disposed) fn();
      else unlistenReady = fn;
    });

    return () => {
      disposed = true;
      unlisten?.();
      unlistenReady?.();
    };
  }, []);

  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const resolved =
        appearance === "system" ? (mq.matches ? "dark" : "light") : appearance;
      document.documentElement.dataset.theme = resolved;
      try {
        localStorage.setItem("qsp:appearance", appearance);
      } catch {
        /* storage unavailable */
      }
    };
    apply();
    mq.addEventListener("change", apply);
    if (isTauri()) {
      import("@tauri-apps/api/window")
        .then(({ getCurrentWindow }) =>
          getCurrentWindow().setTheme(appearance === "system" ? null : appearance)
        )
        .catch(() => {});
    }
    return () => mq.removeEventListener("change", apply);
  }, [appearance]);

  // Hydrate current banner and subscribe to updates
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    const applyBanner = (next: CompletionBanner | null) => {
      if (!next || disposed) return;
      clearTimers();
      setBanner(next);
      setCopied(false);
      setBusy(false);
      scheduleAutoDismiss(AUTO_DISMISS_MS);
    };

    api
      .getActiveBanner()
      .then((initial) => applyBanner(initial))
      .catch(() => {});

    listenBannerShow((next) => applyBanner(next)).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });

    return () => {
      disposed = true;
      clearTimers();
      unlisten?.();
    };
  }, [clearTimers, scheduleAutoDismiss]);

  // Dismiss on Escape
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") dismiss();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [dismiss]);

  const handleShowInFinder = async () => {
    if (!banner || banner.savedPaths.length === 0 || busy) return;
    setBusy(true);
    try {
      await api.revealItemsInFinder(banner.savedPaths);
      dismiss();
    } catch {
      setBusy(false);
    }
  };

  const handleOpenFiles = async () => {
    if (!banner || banner.savedPaths.length === 0 || busy) return;
    setBusy(true);
    try {
      await api.openPaths(banner.savedPaths);
      dismiss();
    } catch {
      setBusy(false);
    }
  };

  const handleCopyFiles = async () => {
    if (!banner || banner.savedPaths.length === 0 || busy) return;
    setBusy(true);
    clearTimers();
    try {
      await api.copyFilesToClipboard(banner.savedPaths);
      setCopied(true);
      copyDismissTimerRef.current = setTimeout(() => {
        api.dismissBanner().catch(() => {});
      }, COPIED_DISMISS_DELAY_MS);
    } catch {
      setBusy(false);
      scheduleAutoDismiss(HOVER_LEAVE_DISMISS_MS);
    }
  };

  const handleOpenUrl = async () => {
    if (!banner?.textContent || busy) return;
    setBusy(true);
    try {
      await api.openExternalUrl(banner.textContent);
      dismiss();
    } catch {
      setBusy(false);
    }
  };

  const handleCopyText = async () => {
    if (!banner?.textContent || busy) return;
    setBusy(true);
    clearTimers();
    try {
      await writeClipboardText(banner.textContent);
      setCopied(true);
      copyDismissTimerRef.current = setTimeout(() => {
        api.dismissBanner().catch(() => {});
      }, COPIED_DISMISS_DELAY_MS);
    } catch {
      setBusy(false);
      scheduleAutoDismiss(HOVER_LEAVE_DISMISS_MS);
    }
  };

  if (!banner) {
    return <div className="h-screen w-screen bg-transparent" />;
  }

  const hasFiles = banner.savedPaths.length > 0;
  const isUrl = !hasFiles && Boolean(banner.textContent) && banner.textKind === "url";
  const showCopiedState = copied || banner.autoCopied;
  const showTextPreview =
    !hasFiles && Boolean(banner.textContent) && !banner.textIsSensitive;

  return (
    <div
      className="group relative h-screen w-screen cu-banner p-3.5 pb-3 flex flex-col justify-between select-none"
      onMouseEnter={() => {
        if (dismissTimerRef.current) {
          clearTimeout(dismissTimerRef.current);
          dismissTimerRef.current = null;
        }
      }}
      onMouseLeave={() => {
        if (!copied) scheduleAutoDismiss(HOVER_LEAVE_DISMISS_MS);
      }}
    >
      {/* Subtle hover-only close button */}
      <button
        onClick={dismiss}
        aria-label="Dismiss notification"
        className="absolute top-1.5 left-1.5 z-10 w-5 h-5 rounded-full bg-[var(--bg-surface-elevated)] border border-[var(--border-hairline)] flex items-center justify-center text-[var(--text-secondary)] hover:text-[var(--text-primary)] opacity-0 group-hover:opacity-100 transition-opacity shadow-xs"
      >
        <X className="w-3 h-3" strokeWidth={2.25} />
      </button>

      {/* Top row: Avatar + QuickShare badge, title/subtitle, thumbnail preview */}
      <div className="flex items-center gap-3 min-w-0">
        <div className="relative w-11 h-11 shrink-0">
          <div className="w-11 h-11 rounded-full bg-[var(--bg-subtle)] border border-[var(--border-hairline)] flex items-center justify-center text-[var(--text-primary)]">
            <DeviceTypeIcon type={banner.deviceType} className="w-5 h-5" />
          </div>
          <div className="absolute -bottom-0.5 -right-0.5 w-[18px] h-[18px] rounded-[5px] bg-[var(--accent)] text-white flex items-center justify-center shadow-xs ring-[1.5px] ring-white/40 dark:ring-black/40">
            <TwoArrowLogo size={12} monochrome />
          </div>
        </div>

        <div className="flex-1 min-w-0">
          <div className="text-[14.5px] font-semibold tracking-[-0.01em] text-[var(--text-primary)] truncate">
            {banner.title}
          </div>
          <div className="text-[13px] text-[var(--text-secondary)] truncate mt-0.5">
            {banner.subtitle}
          </div>
          {showTextPreview && (
            <div className="text-[11px] text-[var(--text-tertiary)] truncate mt-0.5">
              {banner.textContent}
            </div>
          )}
        </div>

        {/* Thumbnail or fallback icon tile */}
        {banner.thumbnailDataUrl ? (
          <div className="relative w-[52px] h-[48px] shrink-0 rounded-[10px] overflow-hidden border border-[var(--border-hairline)] bg-[var(--bg-subtle)] shadow-xs">
            <img
              src={banner.thumbnailDataUrl}
              alt=""
              className="w-full h-full object-cover"
              draggable={false}
            />
            {banner.itemCount > 1 && (
              <span className="absolute bottom-0.5 right-0.5 px-1 py-px rounded bg-black/65 text-white text-[9.5px] font-semibold tabular-nums leading-tight">
                +{banner.itemCount - 1}
              </span>
            )}
          </div>
        ) : (
          <MediaFallbackTile kind={banner.mediaKind} itemCount={banner.itemCount} />
        )}
      </div>

      {/* Bottom AirDrop-style action row */}
      {hasFiles ? (
        <div className="flex items-center gap-2">
          <button
            onClick={handleShowInFinder}
            disabled={busy}
            className="cu-banner-btn flex-[1.45]"
          >
            {revealInFileManagerLabel(platform)}
          </button>
          <button
            onClick={handleOpenFiles}
            disabled={busy}
            className="cu-banner-btn flex-1"
          >
            Open
          </button>
          <button
            onClick={handleCopyFiles}
            disabled={busy}
            className={`cu-banner-btn flex-1 ${copied ? "cu-banner-btn-copied" : ""}`}
          >
            {copied ? (
              <Check className="w-3.5 h-3.5" strokeWidth={2.25} />
            ) : (
              <Copy className="w-3.5 h-3.5" strokeWidth={2} />
            )}
            <span>{copied ? "Copied" : "Copy"}</span>
          </button>
        </div>
      ) : isUrl ? (
        <div className="flex items-center gap-2">
          <button
            onClick={handleOpenUrl}
            disabled={busy}
            className="cu-banner-btn flex-1"
          >
            Open
          </button>
          <button
            onClick={handleCopyText}
            disabled={busy}
            className={`cu-banner-btn flex-1 ${showCopiedState ? "cu-banner-btn-copied" : ""}`}
          >
            {showCopiedState ? (
              <Check className="w-3.5 h-3.5" strokeWidth={2.25} />
            ) : (
              <Copy className="w-3.5 h-3.5" strokeWidth={2} />
            )}
            <span>{showCopiedState ? "Copied" : "Copy"}</span>
          </button>
        </div>
      ) : (
        <div className="flex items-center gap-2">
          <button
            onClick={handleCopyText}
            disabled={busy || !banner.textContent}
            className={`cu-banner-btn flex-1 ${showCopiedState ? "cu-banner-btn-copied" : ""}`}
          >
            {showCopiedState ? (
              <Check className="w-3.5 h-3.5" strokeWidth={2.25} />
            ) : (
              <Copy className="w-3.5 h-3.5" strokeWidth={2} />
            )}
            <span>{showCopiedState ? "Copied" : "Copy"}</span>
          </button>
          <button onClick={dismiss} className="cu-banner-btn flex-1">
            Dismiss
          </button>
        </div>
      )}
    </div>
  );
}

function MediaFallbackTile({
  kind,
  itemCount,
}: {
  kind: CompletionBanner["mediaKind"];
  itemCount: number;
}) {
  const tileClass =
    kind === "photo" || kind === "url"
      ? "cu-tile-blue"
      : kind === "video"
      ? "cu-tile-indigo"
      : kind === "audio"
      ? "cu-tile-orange"
      : kind === "pdf"
      ? "cu-tile-red"
      : kind === "archive"
      ? "cu-tile-gray"
      : "cu-tile-green";

  const Icon =
    kind === "photo"
      ? ImageIcon
      : kind === "video"
      ? Film
      : kind === "audio"
      ? Music
      : kind === "archive"
      ? FileArchive
      : kind === "url"
      ? Link2
      : FileText;

  return (
    <div
      className={`relative cu-tile ${tileClass} !w-[46px] !h-[46px] !rounded-[10px] shrink-0 shadow-xs`}
    >
      <Icon className="!w-5 !h-5" strokeWidth={1.85} />
      {itemCount > 1 && (
        <span className="absolute -bottom-1 -right-1 px-1 py-px rounded-full bg-black/75 text-white text-[9.5px] font-semibold tabular-nums leading-tight">
          {itemCount}
        </span>
      )}
    </div>
  );
}
