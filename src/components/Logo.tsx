import { Laptop, Smartphone, Tablet, Monitor } from "lucide-react";
import type { DeviceType } from "../types";

export function TwoArrowLogo({
  size = 28,
  monochrome = false,
  className = "",
}: {
  size?: number;
  monochrome?: boolean;
  className?: string;
}) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 44 44"
      fill="none"
      xmlns="http://www.w3.org/2000/svg"
      className={className}
      aria-label="QuickShare+ two-arrow logo"
    >
      {/* Upper Right-Pointing Arrow */}
      <path
        d="M8.5 16.5 H31.5 L26.2 11.2 C25.2 10.2 25.2 8.6 26.2 7.6 C27.2 6.6 28.8 6.6 29.8 7.6 L37.8 15.6 C38.8 16.6 38.8 18.2 37.8 19.2 C37.3 19.7 36.6 20 35.9 20 H8.5 C7.1 20 6 18.9 6 17.5 C6 16.9 7.1 16.5 8.5 16.5 Z"
        fill={monochrome ? "currentColor" : "var(--accent)"}
      />
      {/* Lower Left-Pointing Arrow */}
      <path
        d="M35.5 27.5 H12.5 L17.8 32.8 C18.8 33.8 18.8 35.4 17.8 36.4 C16.8 37.4 15.2 37.4 14.2 36.4 L6.2 28.4 C5.2 27.4 5.2 25.8 6.2 24.8 C6.7 24.3 7.4 24 8.1 24 H35.5 C36.9 24 38 25.1 38 26.5 C38 27.1 36.9 27.5 35.5 27.5 Z"
        fill="currentColor"
        opacity={monochrome ? 1 : 0.86}
      />
    </svg>
  );
}

export function DeviceTypeIcon({
  type,
  className = "w-5 h-5",
}: {
  type: DeviceType;
  className?: string;
}) {
  switch (type) {
    case "phone":
      return <Smartphone className={className} strokeWidth={1.75} />;
    case "tablet":
      return <Tablet className={className} strokeWidth={1.75} />;
    case "laptop":
      return <Laptop className={className} strokeWidth={1.75} />;
    default:
      return <Monitor className={className} strokeWidth={1.75} />;
  }
}
