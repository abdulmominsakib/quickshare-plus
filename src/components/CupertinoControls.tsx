import { type ReactNode, useEffect, useRef } from "react";
import { ArrowDown, ArrowUp, Play } from "lucide-react";
import { api, type SoundName } from "../lib/tauri";

/** Authentic 12-blade Cupertino NSProgressIndicator (spinning activity indicator) */
export function CupertinoSpinner({
  size = 16,
  className = "",
}: {
  size?: number;
  className?: string;
}) {
  const blades = Array.from({ length: 12 }, (_, i) => i);
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      className={className}
      aria-label="Loading"
    >
      {blades.map((i) => {
        const angle = i * 30;
        const delay = -((11 - i) * 0.08);
        return (
          <rect
            key={i}
            x="11"
            y="2.2"
            width="2"
            height="5.4"
            rx="1"
            fill="currentColor"
            className="cu-spinner-blade"
            style={{
              transformOrigin: "12px 12px",
              transform: `rotate(${angle}deg)`,
              animationDelay: `${delay}s`,
            }}
          />
        );
      })}
    </svg>
  );
}

/** Determinate Cupertino circular progress ring */
export function CupertinoProgressRing({
  percent,
  size = 18,
  strokeWidth = 2.4,
  className = "",
}: {
  percent: number;
  size?: number;
  strokeWidth?: number;
  className?: string;
}) {
  const r = (size - strokeWidth) / 2;
  const c = 2 * Math.PI * r;
  const clamped = Math.max(0, Math.min(100, percent));
  const offset = c - (clamped / 100) * c;

  return (
    <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`} className={className}>
      <circle
        cx={size / 2}
        cy={size / 2}
        r={r}
        fill="none"
        stroke="currentColor"
        strokeOpacity="0.2"
        strokeWidth={strokeWidth}
      />
      <circle
        cx={size / 2}
        cy={size / 2}
        r={r}
        fill="none"
        stroke="currentColor"
        strokeWidth={strokeWidth}
        strokeLinecap="round"
        strokeDasharray={c}
        strokeDashoffset={offset}
        transform={`rotate(-90 ${size / 2} ${size / 2})`}
        style={{ transition: "stroke-dashoffset 0.45s var(--ease-spring)" }}
      />
    </svg>
  );
}

/** Authentic macOS / iOS Cupertino green toggle switch */
export function CupertinoSwitch({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      onClick={() => onChange(!checked)}
      className={`relative inline-flex h-[22px] w-[38px] shrink-0 cursor-pointer items-center rounded-full p-[2px] transition-colors duration-300 ${
        checked ? "bg-[var(--green)]" : "bg-[var(--bg-hover)]"
      }`}
    >
      <span
        className={`pointer-events-none block h-[18px] w-[18px] rounded-full bg-white shadow-sm transition-transform duration-300 ease-[cubic-bezier(0.32,0.72,0,1)] ${
          checked ? "translate-x-[16px]" : "translate-x-0"
        }`}
      />
    </button>
  );
}

/** Native Cupertino segmented control with a sliding thumb */
export function CupertinoSegmented<T extends string>({
  options,
  value,
  onChange,
  compact = false,
}: {
  options: Array<{ id: T; label: string }>;
  value: T;
  onChange: (next: T) => void;
  compact?: boolean;
}) {
  const n = options.length;
  const idx = Math.max(0, options.findIndex((o) => o.id === value));
  return (
    <div
      role="tablist"
      className={`cu-seg ${compact ? "w-full" : ""}`}
      style={{ display: compact ? "grid" : "inline-grid", gridAutoFlow: "column", gridAutoColumns: "1fr" }}
    >
      <span
        className="cu-seg-thumb"
        style={{
          width: `calc((100% - 4px) / ${n})`,
          transform: `translateX(${idx * 100}%)`,
        }}
      />
      {options.map((opt) => {
        const active = value === opt.id;
        return (
          <button
            key={opt.id}
            type="button"
            role="tab"
            aria-selected={active}
            onClick={() => onChange(opt.id)}
            className={`relative z-[1] h-[22px] px-3 rounded-[6px] text-[12px] font-medium whitespace-nowrap transition-colors duration-200 ${
              active ? "text-[var(--text-primary)]" : "text-[var(--text-secondary)]"
            }`}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}

/** Completion checkmark that draws on, then fades out */
export function CupertinoCheckmark({ size = 20, className = "" }: { size?: number; className?: string }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      className={`cu-done ${className}`}
      aria-label="Done"
    >
      <circle
        className="cu-check-circle"
        cx="12"
        cy="12"
        r="10"
        stroke="var(--green)"
        strokeWidth="2"
        transform="rotate(-90 12 12)"
      />
      <path
        className="cu-check-tick"
        d="M7.5 12.5l3 3 6-6.5"
        stroke="var(--green)"
        strokeWidth="2.2"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

/** Direction arrows gliding in the direction of travel */
export function DirectionArrows({
  direction,
  className = "",
}: {
  direction: "out" | "in";
  className?: string;
}) {
  const Icon = direction === "out" ? ArrowUp : ArrowDown;
  return (
    <span className={`inline-flex ${className}`} aria-hidden>
      <Icon
        className={`w-3 h-3 ${direction === "out" ? "cu-glide-up" : "cu-glide-down"}`}
        strokeWidth={2}
      />
      <Icon
        className={`w-3 h-3 -ml-1 ${direction === "out" ? "cu-glide-up" : "cu-glide-down"}`}
        strokeWidth={2}
        style={{ animationDelay: "0.4s" }}
      />
    </span>
  );
}

/**
 * Wraps an incoming-request card: springs in on mount, and on a matching
 * `qsp:attention` bounces and focuses the Accept button.
 */
export function AttentionCard({
  transferId,
  attention,
  className = "",
  children,
}: {
  transferId: string;
  attention: { transferId: string; nonce: number } | null;
  className?: string;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const nonce = attention && attention.transferId === transferId ? attention.nonce : null;
  useEffect(() => {
    if (nonce == null) return;
    const el = ref.current;
    if (!el) return;
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (!reduce) {
      el.animate(
        [
          { transform: "none" },
          { transform: "translateY(-5px) scale(1.015)", offset: 0.3 },
          { transform: "translateY(1px)", offset: 0.55 },
          { transform: "translateY(-2px)", offset: 0.75 },
          { transform: "none" },
        ],
        { duration: 650, easing: "cubic-bezier(0.32, 0.72, 0, 1)" }
      );
    }
    const raf = requestAnimationFrame(() => {
      el.querySelector<HTMLButtonElement>("[data-accept]")?.focus({ preventScroll: false });
    });
    return () => cancelAnimationFrame(raf);
  }, [nonce]);
  return (
    <div ref={ref} className={`cu-card-in ${className}`}>
      {children}
    </div>
  );
}

const SOUND_LABELS: Array<{ id: SoundName; label: string }> = [
  { id: "incoming", label: "Incoming" },
  { id: "sent", label: "Sent" },
  { id: "received", label: "Received" },
  { id: "failed", label: "Failed" },
  { id: "copied", label: "Copied" },
];

/** Small per-sound preview buttons (plays regardless of the Play Sounds setting) */
export function SoundPreview({ onError }: { onError?: (msg: string) => void }) {
  return (
    <div className="flex flex-wrap items-center gap-1">
      {SOUND_LABELS.map((s) => (
        <button
          key={s.id}
          type="button"
          onClick={() => api.previewSound(s.id).catch((e) => onError?.(String(e)))}
          className="cu-btn gap-1 !px-2 !text-[11px]"
          title={`Preview the ${s.label.toLowerCase()} sound`}
        >
          <Play className="w-2.5 h-2.5" fill="currentColor" strokeWidth={1.75} />
          {s.label}
        </button>
      ))}
    </div>
  );
}
