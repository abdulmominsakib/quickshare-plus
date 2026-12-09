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
        className="transition-[stroke-dashoffset] duration-150 ease-out"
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
      className={`relative inline-flex h-[22px] w-[38px] shrink-0 cursor-pointer items-center rounded-full p-[2px] transition-colors duration-200 ${
        checked ? "bg-[var(--green)]" : "bg-[var(--bg-hover)]"
      }`}
    >
      <span
        className={`pointer-events-none block h-[18px] w-[18px] rounded-full bg-white shadow-sm transition-transform duration-200 ${
          checked ? "translate-x-[16px]" : "translate-x-0"
        }`}
      />
    </button>
  );
}

/** Native Cupertino segmented control */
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
  return (
    <div
      className={`inline-flex rounded-[9px] bg-[var(--bg-segment)] p-[2px] ${
        compact ? "w-full" : ""
      }`}
    >
      {options.map((opt) => {
        const active = value === opt.id;
        return (
          <button
            key={opt.id}
            type="button"
            onClick={() => onChange(opt.id)}
            className={`${compact ? "flex-1" : ""} px-3 py-[5px] rounded-[7px] text-[12px] font-medium transition-all cursor-pointer ${
              active
                ? "bg-[var(--bg-segment-active)] text-[var(--text-primary)] shadow-[var(--shadow-thumb)]"
                : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
            }`}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}
