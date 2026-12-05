import React, { useId, useRef } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Check } from "lucide-react";

export const MV_SPRING_SNAPPY = {
  type: "spring" as const,
  stiffness: 520,
  damping: 36,
  mass: 0.75,
};

export const MV_SPRING_SMOOTH = {
  type: "spring" as const,
  stiffness: 380,
  damping: 32,
  mass: 0.85,
};

export const MV_EASE_OUT = [0.22, 1, 0.36, 1] as const;

/**
 * Atomically switches root `dark`/`light` classes and optional native DWM `data-backdrop`
 * while flushing Chromium/WebView2 computed custom-property styles cleanly.
 */
export function applyThemeDom(isLight: boolean, backdropMode?: string): void {
  const root = document.documentElement;
  root.classList.add("mv-theme-switching");
  root.classList.toggle("light", isLight);
  root.classList.toggle("dark", !isLight);
  if (backdropMode) {
    root.dataset.backdrop = backdropMode;
  }
  void root.offsetHeight;
  window.requestAnimationFrame(() => {
    window.requestAnimationFrame(() => {
      root.classList.remove("mv-theme-switching");
    });
  });
}

interface AuroraCardProps extends React.HTMLAttributes<HTMLElement> {
  as?: "div" | "section" | "article";
  tone?: "default" | "accent" | "emerald" | "danger";
  spotlight?: boolean;
  children: React.ReactNode;
}

/**
 * Frosted Glassmorphism panel with 1px pointer-reactive Aurora rim and top specular bevel.
 * Updates CSS variables directly via rAF with zero React re-renders.
 */
export const AuroraCard: React.FC<AuroraCardProps> = ({
  as = "div",
  tone = "default",
  spotlight = true,
  className = "",
  children,
  onPointerMove,
  ...rest
}) => {
  const cardRef = useRef<HTMLElement | null>(null);
  const rafRef = useRef<number | null>(null);

  const handlePointerMove = (e: React.PointerEvent<HTMLElement>) => {
    onPointerMove?.(e);
    if (!spotlight || !cardRef.current) return;
    const clientX = e.clientX;
    const clientY = e.clientY;
    if (rafRef.current !== null) return;
    rafRef.current = window.requestAnimationFrame(() => {
      rafRef.current = null;
      const el = cardRef.current;
      if (!el) return;
      const rect = el.getBoundingClientRect();
      el.style.setProperty("--mx", `${(clientX - rect.left).toFixed(1)}px`);
      el.style.setProperty("--my", `${(clientY - rect.top).toFixed(1)}px`);
    });
  };

  const Tag = as as React.ElementType;

  return (
    <Tag
      ref={cardRef}
      data-tone={tone}
      data-spotlight={spotlight ? "true" : "false"}
      onPointerMove={handlePointerMove}
      className={`mv-aurora-card ${className}`}
      {...rest}
    >
      {children}
    </Tag>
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
    emerald: {
      core: "bg-emerald-400 shadow-[0_0_8px_rgba(52,211,153,0.75)]",
      ring: "bg-emerald-400/60",
    },
    amber: {
      core: "bg-amber-400 shadow-[0_0_8px_rgba(251,191,36,0.75)]",
      ring: "bg-amber-400/60",
    },
    accent: {
      core: "bg-sky-400 shadow-[0_0_8px_rgba(56,189,248,0.8)]",
      ring: "bg-sky-400/60",
    },
    danger: {
      core: "bg-rose-400 shadow-[0_0_8px_rgba(251,113,133,0.75)]",
      ring: "bg-rose-400/60",
    },
    muted: {
      core: "bg-slate-400",
      ring: "bg-slate-400/40",
    },
  }[color];

  const dim = size === "xs" ? "w-1.5 h-1.5" : "w-2 h-2";

  return (
    <span className={`relative inline-flex items-center justify-center shrink-0 ${dim}`}>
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
 * Tactile Raycast / Linear glass switch with spring-physics thumb and subtle Aurora glow.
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
    <motion.button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      whileTap={disabled ? undefined : { scale: 0.94 }}
      onClick={(e) => {
        e.stopPropagation();
        if (!disabled) onChange(!checked);
      }}
      className={`relative inline-flex shrink-0 items-center rounded-full border p-0.5 transition-all duration-200 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-400/60 disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer ${
        isSm ? "h-[18px] w-8" : "h-[22px] w-10"
      } ${
        checked
          ? "justify-end bg-gradient-to-r from-indigo-500 via-blue-500 to-sky-500 border-indigo-300/40 shadow-[0_0_14px_-2px_rgba(99,102,241,0.65),inset_0_1px_0_rgba(255,255,255,0.3)]"
          : "justify-start bg-mv-recessed border-mv-strong hover:border-indigo-400/40"
      }`}
    >
      <motion.span
        layout
        transition={MV_SPRING_SNAPPY}
        className={`pointer-events-none block rounded-full bg-white shadow-[0_1px_3px_rgba(0,0,0,0.45)] ${
          isSm ? "h-3 w-3" : "h-4 w-4"
        }`}
      />
    </motion.button>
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
      className={`w-4 h-4 rounded-[5px] border flex items-center justify-center transition-all duration-150 shrink-0 ${
        checked
          ? "bg-gradient-to-br from-indigo-500 to-sky-500 border-indigo-300/50 text-white shadow-[0_0_10px_-2px_rgba(99,102,241,0.6)]"
          : "bg-mv-input border-mv-strong group-hover:border-indigo-400/50"
      }`}
    >
      <AnimatePresence initial={false}>
        {checked && (
          <motion.span
            key="chk"
            initial={{ scale: 0.4, opacity: 0 }}
            animate={{ scale: 1, opacity: 1 }}
            exit={{ scale: 0.4, opacity: 0 }}
            transition={MV_SPRING_SNAPPY}
            className="flex items-center justify-center"
          >
            <Check className="w-3 h-3 stroke-[2.75]" />
          </motion.span>
        )}
      </AnimatePresence>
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
  const pillId = useId();

  return (
    <div
      className={`relative inline-flex items-center p-0.5 rounded-[10px] mv-glass-recessed ${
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
            className={`relative ${fullWidth ? "flex-1" : ""} ${
              size === "xs"
                ? "px-2.5 py-0.5 text-[11px]"
                : "px-3 py-1.5 text-xs"
            } rounded-[8px] font-semibold flex items-center justify-center gap-1.5 transition-colors duration-150 cursor-pointer select-none ${
              active ? "text-white" : "text-mv-secondary hover:text-mv-fg"
            }`}
          >
            {active && (
              <motion.span
                layoutId={`seg-pill-${pillId}`}
                transition={MV_SPRING_SNAPPY}
                className="absolute inset-0 rounded-[8px] bg-gradient-to-r from-indigo-500 via-blue-500 to-sky-500 border border-white/25 shadow-[inset_0_1px_0_rgba(255,255,255,0.32),0_4px_14px_-4px_rgba(79,70,229,0.65)]"
              />
            )}
            <span className="relative z-10 flex items-center gap-1.5">
              <span>{opt.label}</span>
              {opt.badge}
            </span>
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
 * Concept A — Obsidian Glass Portal emblem synced pixel-for-pixel with assets/brand/icon-app.svg
 * (overlapping 2.5D frosted glass screens + luminous cyan P2P cursor).
 */
export const BrandMark: React.FC<BrandMarkProps> = ({
  variant = "default",
  size = "sm",
}) => {
  const uid = useId().replace(/:/g, "");
  const isMaint = variant === "maintenance";
  const box =
    size === "lg"
      ? "w-11 h-11 rounded-[12px]"
      : size === "md"
      ? "w-8 h-8 rounded-[10px]"
      : "w-6 h-6 rounded-[8px]";

  return (
    <div
      className={`${box} relative flex items-center justify-center shrink-0 overflow-hidden ${
        isMaint
          ? "shadow-[0_4px_12px_-3px_rgba(15,23,42,0.55)]"
          : "shadow-[0_4px_16px_-3px_rgba(79,70,229,0.55)]"
      }`}
    >
      <svg
        viewBox="0 0 64 64"
        fill="none"
        className="w-full h-full block"
        aria-hidden="true"
      >
        <defs>
          <clipPath id={`bm-clip-${uid}`}>
            <rect x="0" y="0" width="64" height="64" rx="16" />
          </clipPath>
          <linearGradient
            id={`bm-base-${uid}`}
            x1="0"
            y1="0"
            x2="64"
            y2="64"
            gradientUnits="userSpaceOnUse"
          >
            <stop offset="0%" stopColor={isMaint ? "#1e293b" : "#121b38"} />
            <stop offset="52%" stopColor={isMaint ? "#0f172a" : "#080e22"} />
            <stop offset="100%" stopColor="#040712" />
          </linearGradient>
          <radialGradient id={`bm-ind-${uid}`} cx="0.24" cy="0.2" r="0.62">
            <stop
              offset="0%"
              stopColor={isMaint ? "#64748b" : "#818cf8"}
              stopOpacity={isMaint ? "0.48" : "0.95"}
            />
            <stop
              offset="48%"
              stopColor={isMaint ? "#334155" : "#4f46e5"}
              stopOpacity={isMaint ? "0.18" : "0.48"}
            />
            <stop offset="100%" stopColor="#040712" stopOpacity="0" />
          </radialGradient>
          <radialGradient id={`bm-cyn-${uid}`} cx="0.82" cy="0.24" r="0.58">
            <stop
              offset="0%"
              stopColor={isMaint ? "#94a3b8" : "#38bdf8"}
              stopOpacity={isMaint ? "0.26" : "0.92"}
            />
            <stop offset="100%" stopColor="#040712" stopOpacity="0" />
          </radialGradient>
          <linearGradient
            id={`bm-pane-${uid}`}
            x1="-16"
            y1="-12"
            x2="16"
            y2="12"
            gradientUnits="userSpaceOnUse"
          >
            <stop
              offset="0%"
              stopColor={isMaint ? "#334155" : "#1e3a8a"}
              stopOpacity="0.45"
            />
            <stop
              offset="52%"
              stopColor={isMaint ? "#64748b" : "#38bdf8"}
              stopOpacity="0.34"
            />
            <stop
              offset="100%"
              stopColor={isMaint ? "#e2e8f0" : "#e0f2fe"}
              stopOpacity="0.72"
            />
          </linearGradient>
          <linearGradient
            id={`bm-rim-${uid}`}
            x1="32"
            y1="0"
            x2="32"
            y2="64"
            gradientUnits="userSpaceOnUse"
          >
            <stop offset="0%" stopColor="#ffffff" stopOpacity="0.78" />
            <stop
              offset="35%"
              stopColor={isMaint ? "#cbd5e1" : "#bae6fd"}
              stopOpacity="0.38"
            />
            <stop
              offset="100%"
              stopColor={isMaint ? "#94a3b8" : "#818cf8"}
              stopOpacity="0.25"
            />
          </linearGradient>
        </defs>

        <g clipPath={`url(#bm-clip-${uid})`}>
          <rect x="0" y="0" width="64" height="64" fill={`url(#bm-base-${uid})`} />
          <rect x="0" y="0" width="64" height="64" fill={`url(#bm-ind-${uid})`} />
          <rect x="0" y="0" width="64" height="64" fill={`url(#bm-cyn-${uid})`} />

          {/* Back Remote Glass Pane */}
          <g transform="translate(26 28) skewY(-10)">
            <rect
              x="-15"
              y="-11"
              width="30"
              height="22"
              rx="4"
              fill={isMaint ? "#1e293b" : "#312e81"}
              fillOpacity="0.68"
              stroke={isMaint ? "#94a3b8" : "#c7d2fe"}
              strokeOpacity="0.58"
              strokeWidth="1.7"
            />
          </g>

          {/* Front Crystal Glass Portal Pane + Luminous P2P Cursor */}
          <g transform="translate(36 35.5) skewY(-10)">
            <rect
              x="-15.5"
              y="-11.5"
              width="31"
              height="23"
              rx="4.2"
              fill={`url(#bm-pane-${uid})`}
              stroke="#ffffff"
              strokeOpacity="0.94"
              strokeWidth="1.9"
            />
            <path
              d="M-3 -3.5 L7.2 1.6 C8.3 2.1 8 3.6 6.8 3.9 L2.6 4.9 L1.1 9.1 C0.7 10.2 -0.9 10.3 -1.4 9.2 L-4.3 -2 C-4.7 -3.1 -4 -4 -3 -3.5 Z"
              fill={isMaint ? "#e2e8f0" : "#67e8f9"}
              stroke="#ffffff"
              strokeWidth="0.9"
              strokeLinejoin="round"
            />
          </g>
        </g>

        <rect
          x="1"
          y="1"
          width="62"
          height="62"
          rx="15"
          stroke={`url(#bm-rim-${uid})`}
          strokeWidth="2"
        />
      </svg>
    </div>
  );
};
