import { useEffect, useRef, useState } from "react";
import { Check, Download, Image as ImageIcon, RefreshCw, Video, X } from "lucide-react";
import { formatBytes } from "../lib/format";
import { api, listenUsbImportProgress } from "../lib/tauri";
import type { UsbDeviceInfo, UsbMediaEntry } from "../types";
import { CupertinoSegmented } from "./CupertinoControls";

interface UsbPhotosProps {
  device: UsbDeviceInfo;
  onNotify: (msg: string, isError?: boolean) => void;
  onRefreshHistory: () => void;
}

/** A phone can hold tens of thousands of photos; only draw this many more at a time. */
const PAGE_SIZE = 240;

/** Previews are copied from the phone, so keep them while the window is open. */
const thumbnails = new Map<string, string | null>();
const MAX_THUMBNAILS = 1500;

export function UsbPhotos({ device, onNotify, onRefreshHistory }: UsbPhotosProps) {
  const [items, setItems] = useState<UsbMediaEntry[] | null>(null);
  const [filter, setFilter] = useState<"new" | "all">("new");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [shown, setShown] = useState(PAGE_SIZE);
  const [loading, setLoading] = useState(false);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [stopping, setStopping] = useState(false);

  const startedHereRef = useRef(false);

  const load = async () => {
    setLoading(true);
    try {
      setItems(await api.usbListMedia(device.serial));
      setSelected(new Set());
    } catch (err) {
      setItems((prev) => prev ?? []);
      onNotify(String(err), true);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    let stop: (() => void) | undefined;
    let gone = false;
    listenUsbImportProgress((next) => {
      setProgress(next);
      // This view was opened while an import was running, so nobody else reloads it.
      if (next === null && !startedHereRef.current) load();
    }).then((unlisten) => {
      if (gone) unlisten();
      else stop = unlisten;
    });
    return () => {
      gone = true;
      stop?.();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const all = items ?? [];
  const fresh = all.filter((i) => !i.imported);
  const visible = filter === "new" ? fresh : all;
  const chosen = selected.size > 0 ? all.filter((i) => selected.has(i.path)) : fresh;
  const chosenBytes = chosen.reduce((sum, i) => sum + i.size, 0);
  const importing = progress !== null;

  const toggle = (path: string) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (!next.delete(path)) next.add(path);
      return next;
    });

  const handleImport = async () => {
    if (chosen.length === 0 || importing) return;
    startedHereRef.current = true;
    setStopping(false);
    setProgress({ done: 0, total: chosen.length });
    try {
      const res = await api.usbImportMedia(device.serial, device.model, chosen);
      const summary = `${res.canceled ? "Stopped. " : ""}Imported ${res.imported} item(s) (${formatBytes(
        res.totalBytes
      )})`;
      onNotify(
        res.failed > 0 ? `${summary}. ${res.failed} could not be copied. Check that the phone is still connected, then import again.` : summary,
        res.failed > 0
      );
      onRefreshHistory();
    } catch (err) {
      onNotify(String(err), true);
    } finally {
      setProgress(null);
    }
    await load();
    startedHereRef.current = false;
  };

  return (
    <div className="glass-card rounded-2xl flex-1 flex flex-col min-h-0 overflow-hidden">
      <div className="px-4 py-2.5 border-b border-[var(--border-hairline)] flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-3">
          <CupertinoSegmented<"new" | "all">
            compact
            value={filter}
            onChange={(next) => {
              setFilter(next);
              setSelected(new Set());
              setShown(PAGE_SIZE);
            }}
            options={[
              { id: "new", label: `New (${fresh.length})` },
              { id: "all", label: `All (${all.length})` },
            ]}
          />
          {selected.size > 0 && (
            <button
              onClick={() => setSelected(new Set())}
              className="text-[12px] text-[var(--accent)] whitespace-nowrap cursor-pointer"
            >
              Clear selection
            </button>
          )}
        </div>

        <div className="flex items-center gap-1.5">
          {importing ? (
            <>
              <span className="text-[12px] text-[var(--text-secondary)] tabular-nums">
                {progress.done} of {progress.total}
              </span>
              <button
                onClick={() => {
                  setStopping(true);
                  api.usbCancelImport().catch((e) => onNotify(String(e), true));
                }}
                disabled={stopping}
                className="px-3 py-1.5 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] disabled:opacity-50 text-[var(--text-primary)] text-[12px] font-medium flex items-center gap-1.5 cursor-pointer"
              >
                <X className="w-3.5 h-3.5" /> {stopping ? "Stopping…" : "Stop"}
              </button>
            </>
          ) : (
            <>
              <button
                onClick={load}
                disabled={loading}
                className="p-1.5 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] cursor-pointer"
                title="Look for new photos"
                aria-label="Look for new photos"
              >
                <RefreshCw className={`w-4 h-4 ${loading ? "animate-spin" : ""}`} />
              </button>
              <button
                onClick={handleImport}
                disabled={chosen.length === 0 || loading}
                className="px-3 py-1.5 rounded-lg bg-[var(--accent)] hover:bg-[var(--accent-hover)] disabled:opacity-50 text-white text-[12px] font-medium flex items-center gap-1.5 cursor-pointer"
              >
                <Download className="w-3.5 h-3.5" />
                {selected.size > 0 ? "Import Selected" : "Import New"} ({chosen.length}
                {chosen.length > 0 ? ` • ${formatBytes(chosenBytes)}` : ""})
              </button>
            </>
          )}
        </div>
      </div>

      {importing && (
        <div className="h-1 bg-[var(--bg-subtle)]">
          <div
            className="h-full bg-[var(--accent)] transition-[width]"
            style={{ width: `${(progress.done / Math.max(1, progress.total)) * 100}%` }}
          />
        </div>
      )}

      <div className="flex-1 overflow-y-auto p-3">
        {items === null || (loading && all.length === 0) ? (
          <Message>Looking for photos on the phone...</Message>
        ) : visible.length === 0 ? (
          <Message>
            {all.length === 0
              ? "No photos or videos in the phone's camera and picture folders"
              : "Everything has been imported"}
          </Message>
        ) : (
          <>
            <div className="grid grid-cols-[repeat(auto-fill,minmax(104px,1fr))] gap-2">
              {visible.slice(0, shown).map((item) => (
                <PhotoTile
                  key={`${item.path}|${item.modified}`}
                  serial={device.serial}
                  item={item}
                  selected={selected.has(item.path)}
                  disabled={importing}
                  onToggle={() => toggle(item.path)}
                />
              ))}
            </div>
            {visible.length > shown && (
              <button
                onClick={() => setShown((n) => n + PAGE_SIZE)}
                className="mt-3 w-full py-2 rounded-lg bg-[var(--bg-subtle)] hover:bg-[var(--bg-hover)] text-[12px] font-medium text-[var(--text-primary)] cursor-pointer"
              >
                Show more ({visible.length - shown} left)
              </button>
            )}
          </>
        )}
      </div>
    </div>
  );
}

function Message({ children }: { children: React.ReactNode }) {
  return (
    <div className="p-8 text-center text-[12.5px] text-[var(--text-secondary)]">{children}</div>
  );
}

function PhotoTile({
  serial,
  item,
  selected,
  disabled,
  onToggle,
}: {
  serial: string;
  item: UsbMediaEntry;
  selected: boolean;
  disabled: boolean;
  onToggle: () => void;
}) {
  const ref = useRef<HTMLButtonElement>(null);
  const key = `${serial}|${item.path}|${item.modified}`;
  const [thumb, setThumb] = useState<string | null>(thumbnails.get(key) ?? null);

  // Load the preview once the tile has been on screen for a moment, so scrolling past
  // hundreds of photos does not copy them all.
  useEffect(() => {
    const el = ref.current;
    if (thumbnails.has(key)) {
      // It may have arrived while this effect was being restarted.
      setThumb(thumbnails.get(key) ?? null);
      return;
    }
    if (!el || disabled) return;
    let gone = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const observer = new IntersectionObserver(([entry]) => {
      clearTimeout(timer);
      if (!entry.isIntersecting) return;
      timer = setTimeout(async () => {
        observer.disconnect();
        const url = await api.usbMediaThumbnail(serial, item).catch(() => undefined);
        if (url === undefined) return;
        if (thumbnails.size >= MAX_THUMBNAILS) {
          thumbnails.delete(thumbnails.keys().next().value as string);
        }
        thumbnails.set(key, url);
        if (!gone) setThumb(url);
      }, 250);
    });
    observer.observe(el);
    return () => {
      gone = true;
      clearTimeout(timer);
      observer.disconnect();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, disabled]);

  const Icon = item.isVideo ? Video : ImageIcon;
  return (
    <button
      ref={ref}
      type="button"
      onClick={onToggle}
      disabled={disabled}
      aria-pressed={selected}
      title={`${item.name}\n${formatBytes(item.size)} • ${new Date(
        item.modified * 1000
      ).toLocaleString()}`}
      className={`relative aspect-square rounded-lg overflow-hidden bg-[var(--bg-subtle)] flex items-center justify-center cursor-pointer ${
        selected ? "ring-2 ring-[var(--accent)]" : ""
      }`}
    >
      {thumb ? (
        <img src={thumb} alt={item.name} className="w-full h-full object-cover" />
      ) : (
        <Icon className="w-6 h-6 text-[var(--text-tertiary)]" />
      )}
      {item.isVideo && thumb && (
        <Video className="absolute left-1.5 bottom-1.5 w-4 h-4 text-white drop-shadow" />
      )}
      {selected ? (
        <span className="absolute right-1.5 top-1.5 w-5 h-5 rounded-full bg-[var(--accent)] text-white flex items-center justify-center">
          <Check className="w-3.5 h-3.5" strokeWidth={2.5} />
        </span>
      ) : (
        item.imported && (
          <span className="absolute left-0 right-0 bottom-0 py-0.5 bg-black/55 text-white text-[10px] font-medium text-center">
            Imported
          </span>
        )
      )}
    </button>
  );
}
