import React from "react";
import { Check } from "lucide-react";
import type { PerformanceMode } from "../../types/protocol";

export const MV_EASE_OUT = [0.22, 1, 0.36, 1] as const;

export const MV_TRANSITION_FAST = {
  duration: 0.14,
  ease: MV_EASE_OUT,
};

export const MV_TRANSITION_MODAL = {
  duration: 0.16,
  ease: MV_EASE_OUT,
};

/**
 * Atomically switches root `dark`/`light`, native DWM `data-backdrop`,
 * and `data-perf` ("full" | "balanced" | "low_spec") without transition flicker.
 */
export function applyThemeDom(
  isLight: boolean,
  backdropMode?: string,
  performanceMode?: PerformanceMode
): void {
  const root = document.documentElement;
  root.classList.add("mv-theme-switching");
  root.classList.toggle("light", isLight);
  root.classList.toggle("dark", !isLight);
  if (backdropMode) {
    root.dataset.backdrop = backdropMode;
  }
  if (performanceMode) {
    root.dataset.perf = performanceMode;
  }
  void root.offsetHeight;
  window.requestAnimationFrame(() => {
    window.requestAnimationFrame(() => {
      root.classList.remove("mv-theme-switching");
    });
  });
}

interface StudioCardProps extends React.HTMLAttributes<HTMLElement> {
  as?: "div" | "section" | "article";
  tone?: "default" | "accent" | "emerald" | "amber" | "danger";
  interactive?: boolean;
  children: React.ReactNode;
}

/**
 * Clean Minimalist Studio card with crisp 1px border and zero JS pointer-tracking overhead.
 */
export const StudioCard: React.FC<StudioCardProps> = ({
  as = "div",
  tone = "default",
  interactive = false,
  className = "",
  children,
  ...rest
}) => {
  const Tag = as as React.ElementType;
  return (
    <Tag
      data-tone={tone}
      data-interactive={interactive ? "true" : "false"}
      className={`mv-surface-card ${className}`}
      {...rest}
    >
      {children}
    </Tag>
  );
};

interface StudioBadgeProps {
  tone?: "neutral" | "accent" | "emerald" | "amber" | "danger";
  mono?: boolean;
  className?: string;
  children: React.ReactNode;
}

export const StudioBadge: React.FC<StudioBadgeProps> = ({
  tone = "neutral",
  mono = false,
  className = "",
  children,
}) => {
  const toneCls = {
    neutral: "bg-mv-elevated border-mv-subtle text-mv-secondary",
    accent: "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg",
    emerald: "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg",
    amber: "bg-mv-amber-soft border-mv-amber-border text-mv-amber-fg",
    danger: "bg-mv-danger-soft border-mv-danger-border text-mv-danger-fg",
  }[tone];

  return (
    <span
      className={`inline-flex items-center gap-1.5 px-2 py-0.5 rounded-md border text-[11px] font-medium whitespace-nowrap ${
        mono ? "font-mono tabular-nums" : ""
      } ${toneCls} ${className}`}
    >
      {children}
    </span>
  );
};

interface StatusDotProps {
  color?: "emerald" | "amber" | "accent" | "danger" | "muted";
  pulse?: boolean;
  size?: "xs" | "sm";
}

export const StatusDot: React.FC<StatusDotProps> = ({
  color = "emerald",
  pulse = false,
  size = "sm",
}) => {
  const colorMap = {
    emerald: { core: "bg-emerald-500", ring: "bg-emerald-500/45" },
    amber: { core: "bg-amber-500", ring: "bg-amber-500/45" },
    accent: { core: "bg-mv-accent", ring: "bg-mv-accent/45" },
    danger: { core: "bg-rose-500", ring: "bg-rose-500/45" },
    muted: { core: "bg-slate-400", ring: "bg-slate-400/35" },
  }[color];

  const dim = size === "xs" ? "w-1.5 h-1.5" : "w-2 h-2";

  return (
    <span
      className={`relative inline-flex items-center justify-center shrink-0 ${dim}`}
    >
      {pulse && (
        <span
          className={`absolute inset-0 rounded-full mv-pulse-ring ${colorMap.ring}`}
        />
      )}
      <span className={`relative rounded-full ${dim} ${colorMap.core}`} />
    </span>
  );
};

interface ToggleSwitchProps {
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
  label?: string;
  size?: "sm" | "md";
}

/**
 * Pure-CSS Studio toggle switch (zero Framer Motion FLIP/layout overhead).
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
      className={`relative inline-flex shrink-0 items-center rounded-full border transition-colors duration-150 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-mv-accent disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer ${
        isSm ? "h-[18px] w-8 p-[2px]" : "h-[22px] w-10 p-[2px]"
      } ${
        checked
          ? "bg-mv-accent border-mv-accent"
          : "bg-mv-recessed border-mv-strong hover:border-mv-fg-muted"
      }`}
    >
      <span
        className={`pointer-events-none block rounded-full bg-white transition-transform duration-150 ${
          isSm ? "h-3 w-3" : "h-4 w-4"
        } ${
          checked
            ? isSm
              ? "translate-x-[14px]"
              : "translate-x-[18px]"
            : "translate-x-0"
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
    className="group inline-flex items-center gap-2 text-xs text-mv-fg hover:text-mv-accent-fg disabled:opacity-40 transition-colors cursor-pointer"
  >
    <span
      className={`w-4 h-4 rounded-[4px] border flex items-center justify-center transition-colors duration-100 shrink-0 ${
        checked
          ? "bg-mv-accent border-mv-accent text-white"
          : "bg-mv-input border-mv-strong group-hover:border-mv-accent"
      }`}
    >
      {checked && <Check className="w-3 h-3 stroke-[2.75]" />}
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

/**
 * Instant, crisp segmented control rendered purely in CSS (no spring FLIP reflow).
 */
export function SegmentedControl<T extends string>({
  value,
  options,
  onChange,
  size = "sm",
  fullWidth = false,
}: SegmentedControlProps<T>) {
  return (
    <div
      className={`inline-flex items-center p-1 rounded-[10px] mv-surface-recessed ${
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
                ? "px-2.5 py-1 text-[11.5px]"
                : "px-3 py-1.5 text-xs"
            } rounded-[7px] font-medium flex items-center justify-center gap-1.5 transition-colors duration-100 cursor-pointer select-none ${
              active
                ? "bg-mv-panel text-mv-fg border border-mv-strong shadow-[0_1px_2px_rgba(0,0,0,0.08)] font-semibold"
                : "border border-transparent text-mv-secondary hover:text-mv-fg"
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
  size?: "sm" | "md" | "lg";
}

/**
 * MinViewer MinLogo v2.0 Brand Mark — crisp emblem without neon glow.
 */
export const BrandMark: React.FC<BrandMarkProps> = ({
  variant = "default",
  size = "sm",
}) => {
  const isMaint = variant === "maintenance";
  const box =
    size === "lg"
      ? "w-10 h-10 rounded-[11px]"
      : size === "md"
      ? "w-8 h-8 rounded-[9px]"
      : "w-6 h-6 rounded-[7px]";

  return (
    <div
      className={`${box} relative flex items-center justify-center shrink-0 overflow-hidden border border-mv-subtle shadow-sm ${
        isMaint ? "grayscale opacity-85" : ""
      }`}
    >
      <img
        src="/minviewer-logo.png"
        alt="MinViewer"
        draggable={false}
        className="w-full h-full object-cover block"
      />
    </div>
  );
};
