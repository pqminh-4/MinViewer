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
  size?: "sm" | "md";
}

/**
 * Luminous Aurora Glass squircle mark matching scripts/generate-icons.mjs (screen + P2P signal core).
 */
export const BrandMark: React.FC<BrandMarkProps> = ({
  variant = "default",
  size = "sm",
}) => {
  const box = size === "sm" ? "w-6 h-6 rounded-[8px]" : "w-8 h-8 rounded-[10px]";
  const svgSize = size === "sm" ? "w-3.5 h-3.5" : "w-4.5 h-4.5";
  return (
    <div
      className={`${box} relative flex items-center justify-center shrink-0 border overflow-hidden ${
        variant === "maintenance"
          ? "bg-gradient-to-br from-slate-700/90 to-slate-900/95 border-white/15 text-sky-300 shadow-[inset_0_1px_0_rgba(255,255,255,0.2)]"
          : "bg-gradient-to-br from-indigo-500 via-blue-500 to-cyan-400 border-white/30 text-white shadow-[inset_0_1px_0_rgba(255,255,255,0.45),0_4px_14px_-3px_rgba(79,70,229,0.65)]"
      }`}
    >
      <span className="pointer-events-none absolute inset-x-0 top-0 h-1/2 bg-gradient-to-b from-white/25 to-transparent" />
      <svg
        viewBox="0 0 24 24"
        fill="none"
        className={`relative z-10 ${svgSize}`}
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
