import {
  Bluetooth,
  Cable,
  Headphones,
  Headset,
  Monitor,
  Speaker,
  Usb,
  Volume2,
} from "lucide-react";
import type { DeviceType } from "../types/audio";

export function DeviceIcon({
  type,
  isBluetooth,
  className = "w-4 h-4",
}: {
  type: DeviceType;
  isBluetooth: boolean;
  className?: string;
}) {
  if (isBluetooth && type === "bluetooth") return <Bluetooth className={className} />;
  switch (type) {
    case "headphones":
      return <Headphones className={className} />;
    case "headset":
      return <Headset className={className} />;
    case "bluetooth":
      return <Bluetooth className={className} />;
    case "usb":
      return <Usb className={className} />;
    case "hdmi":
    case "display_port":
      return <Monitor className={className} />;
    case "spdif":
    case "line_out":
      return <Cable className={className} />;
    case "speakers":
      return <Speaker className={className} />;
    default:
      return <Volume2 className={className} />;
  }
}

export function MultiOutLogo({ className = "w-6 h-6" }: { className?: string }) {
  return (
    <svg
      viewBox="0 0 32 32"
      className={className}
      fill="none"
      aria-hidden="true"
    >
      <rect width="32" height="32" rx="8" className="fill-surface stroke-border-strong" strokeWidth="1" />
      <path
        d="M9 16H14.5M14.5 16L22 10.5M14.5 16H22.5M14.5 16L22 21.5"
        stroke="rgb(var(--accent))"
        strokeWidth="2"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <circle cx="8" cy="16" r="2.7" className="fill-fg" />
      <circle cx="23" cy="10.5" r="2.3" className="fill-accent" />
      <circle cx="23.5" cy="16" r="2.3" className="fill-success" />
      <circle cx="23" cy="21.5" r="2.3" className="fill-accent" />
    </svg>
  );
}

export function RangeSlider({
  value,
  min = 0,
  max = 1,
  step = 0.01,
  disabled = false,
  ariaLabel,
  onChange,
  onDoubleClick,
  className = "",
}: {
  value: number;
  min?: number;
  max?: number;
  step?: number;
  disabled?: boolean;
  ariaLabel: string;
  onChange: (value: number) => void;
  onDoubleClick?: () => void;
  className?: string;
}) {
  const pct = max > min ? Math.max(0, Math.min(100, ((value - min) / (max - min)) * 100)) : 0;
  return (
    <input
      type="range"
      min={min}
      max={max}
      step={step}
      value={value}
      disabled={disabled}
      aria-label={ariaLabel}
      onChange={(e) => onChange(Number(e.target.value))}
      onDoubleClick={onDoubleClick}
      className={`mo-slider w-full ${className}`}
      style={{
        background: `linear-gradient(to right, rgb(var(--accent)) 0%, rgb(var(--accent)) ${pct}%, rgb(var(--border-strong)) ${pct}%, rgb(var(--border-strong)) 100%)`,
        height: "4px",
        borderRadius: "9999px",
      }}
    />
  );
}

export function ToggleSwitch({
  checked,
  onChange,
  label,
  description,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label: string;
  description?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      onClick={() => onChange(!checked)}
      className="w-full flex items-center justify-between gap-3 py-2 text-left group"
    >
      <span className="min-w-0">
        <span className="block text-[13px] font-medium text-fg">{label}</span>
        {description && (
          <span className="block text-[11px] text-fg-subtle leading-snug mt-0.5">
            {description}
          </span>
        )}
      </span>
      <span
        className={`relative shrink-0 w-9 h-5 rounded-full transition-colors border ${
          checked
            ? "bg-accent border-accent"
            : "bg-bg border-border-strong group-hover:border-fg-subtle"
        }`}
      >
        <span
          className={`absolute top-0.5 left-0.5 w-3.5 h-3.5 rounded-full transition-transform bg-white shadow-sm ${
            checked ? "translate-x-4" : "translate-x-0"
          }`}
        />
      </span>
    </button>
  );
}
