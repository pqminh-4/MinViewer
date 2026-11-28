import React from "react";
import { Check } from "lucide-react";

/**
 * Atomically switches root `dark`/`light` classes while flushing Chromium/WebView2
 * computed custom-property styles so `<button>`/`<input>` transitions never stall.
 */
export function applyThemeDom(isLight: boolean): void {
  const root = document.documentElement;
  root.classList.add("mv-theme-switching");
  root.classList.toggle("light", isLight);
  root.classList.toggle("dark", !isLight);
  void root.offsetHeight;
  window.requestAnimationFrame(() => {
    window.requestAnimationFrame(() => {
      root.classList.remove("mv-theme-switching");
    });
  });
}

interface ToggleSwitchProps {
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
  label?: string;
  size?: "sm" | "md";
}

/**
 * Windows 11 Fluent / Linear-grade tactile switch replacing raw browser checkboxes.
 */
export const ToggleSwitch: React.FC<ToggleSwitchProps> = ({
  checked,
  onChange,
  disabled = false,
  label,
  size = "md",
}) => {
  const isSm = size === "sm";
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={(e) => {
        e.stopPropagation();
        if (!disabled) onChange(!checked);
      }}
      className={`relative inline-flex shrink-0 items-center rounded-full border transition-colors duration-150 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-mv-accent/50 disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer ${
        isSm ? "h-4 w-7" : "h-5 w-9"
      } ${
        checked
          ? "bg-mv-accent border-mv-accent"
          : "bg-mv-recessed border-mv-strong hover:border-mv-muted"
      }`}
    >
      <span
        className={`pointer-events-none inline-block rounded-full bg-white shadow-xs transition-transform duration-150 ${
          isSm ? "h-2.5 w-2.5" : "h-3.5 w-3.5"
        } ${
          checked
            ? isSm
              ? "translate-x-3.5"
              : "translate-x-4.5"
            : "translate-x-0.5"
        }`}
      />
    </button>
  );
};

interface CheckTileProps {
  checked: boolean;
  onChange: (next: boolean) => void;
  label: string;
  disabled?: boolean;
}

export const CheckOption: React.FC<CheckTileProps> = ({
  checked,
  onChange,
  label,
  disabled = false,
}) => (
  <button
    type="button"
    disabled={disabled}
    onClick={() => onChange(!checked)}
    className="inline-flex items-center gap-2 text-xs text-mv-fg hover:text-mv-accent-fg disabled:opacity-40 transition-colors cursor-pointer"
  >
    <span
      className={`w-4 h-4 rounded-[5px] border flex items-center justify-center transition-colors shrink-0 ${
        checked
          ? "bg-mv-accent border-mv-accent text-white"
          : "bg-mv-input border-mv-strong"
      }`}
    >
      {checked && <Check className="w-3 h-3 stroke-[2.5]" />}
    </span>
    <span>{label}</span>
  </button>
);

export interface SegmentedOption<T extends string> {
  value: T;
  label: React.ReactNode;
  badge?: React.ReactNode;
}

interface SegmentedControlProps<T extends string> {
  value: T;
  options: Array<SegmentedOption<T>>;
  onChange: (next: T) => void;
  size?: "xs" | "sm";
  fullWidth?: boolean;
}

export function SegmentedControl<T extends string>({
  value,
  options,
  onChange,
  size = "sm",
  fullWidth = false,
}: SegmentedControlProps<T>) {
  return (
    <div
      className={`inline-flex items-center p-0.5 rounded-lg bg-mv-recessed border border-mv-subtle ${
        fullWidth ? "w-full" : ""
      }`}
    >
      {options.map((opt) => {
        const active = opt.value === value;
        return (
          <button
            key={opt.value}
            type="button"
            onClick={() => onChange(opt.value)}
            className={`${fullWidth ? "flex-1" : ""} ${
              size === "xs"
                ? "px-2 py-0.5 text-[11px]"
                : "px-3 py-1.5 text-xs"
            } rounded-[6px] font-semibold flex items-center justify-center gap-1.5 transition-all cursor-pointer ${
              active
                ? "bg-mv-accent text-white shadow-xs"
                : "text-mv-secondary hover:text-mv-fg hover:bg-mv-hover/60"
            }`}
          >
            <span>{opt.label}</span>
            {opt.badge}
          </button>
        );
      })}
    </div>
  );
}

interface BrandMarkProps {
  variant?: "default" | "maintenance";
  size?: "sm" | "md";
}

/**
 * Crisp Precision Cobalt squircle mark matching scripts/generate-icons.mjs (screen + P2P signal core).
 */
export const BrandMark: React.FC<BrandMarkProps> = ({
  variant = "default",
  size = "sm",
}) => {
  const box = size === "sm" ? "w-6 h-6 rounded-[7px]" : "w-8 h-8 rounded-[9px]";
  const svgSize = size === "sm" ? "w-3.5 h-3.5" : "w-4.5 h-4.5";
  return (
    <div
      className={`${box} flex items-center justify-center shrink-0 border ${
        variant === "maintenance"
          ? "bg-slate-800 border-slate-700 text-blue-400"
          : "bg-mv-accent border-blue-400/30 text-white"
      }`}
    >
      <svg
        viewBox="0 0 24 24"
        fill="none"
        className={svgSize}
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
        strokeLinejoin="round"
      >
        <rect x="3" y="4" width="18" height="13" rx="3" />
        <line x1="9" y1="20" x2="15" y2="20" />
        <circle cx="12" cy="10.5" r="1.4" fill="currentColor" stroke="none" />
        <path d="M8.8 8.3a4 4 0 0 0 0 4.4" />
        <path d="M15.2 8.3a4 4 0 0 1 0 4.4" />
      </svg>
    </div>
  );
};
