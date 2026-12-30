import React from "react";
import {
  ArrowUpCircle,
  Minus,
  Moon,
  RefreshCw,
  Square,
  Sun,
  X,
  Zap,
} from "lucide-react";
import { APP_TEXT, type AppLang } from "../../lib/i18n";
import { mvApi } from "../../lib/tauriBridge";
import type { PerformanceMode } from "../../types/protocol";
import { BrandMark } from "../ui/Primitives";

interface Props {
  appVersion?: string;
  language: AppLang;
  onChangeLanguage: (next: AppLang) => void;
  theme: "dark" | "light";
  onToggleTheme: () => void;
  performanceMode: PerformanceMode;
  onToggleLowSpec: () => void;
  updateAvailableVersion?: string | null;
  isDownloadingUpdate?: boolean;
  onOpenUpdateModal?: () => void;
  minimizeToTray?: boolean;
}

export const Titlebar: React.FC<Props> = ({
  appVersion,
  language,
  onChangeLanguage,
  theme,
  onToggleTheme,
  performanceMode,
  onToggleLowSpec,
  updateAvailableVersion,
  isDownloadingUpdate,
  onOpenUpdateModal,
  minimizeToTray = true,
}) => {
  const isLight = theme === "light";
  const isLowSpec = performanceMode === "low_spec";
  const t = APP_TEXT[language].titlebar;

  return (
    <header
      data-tauri-drag-region
      className="h-10 pl-3.5 pr-0 flex items-center justify-between bg-mv-rail border-b border-mv-subtle select-none shrink-0 z-20"
    >
      {/* Left: Clean Brand Identity + Optional Update Action */}
      <div className="flex items-center gap-2.5 min-w-0">
        <div
          data-tauri-drag-region
          className="flex items-center gap-2 pointer-events-none"
        >
          <BrandMark size="sm" />
          <span className="font-semibold tracking-tight text-[13px] text-mv-fg">
            MinViewer
          </span>
          <span className="font-mono text-[11px] text-mv-muted">
            v{appVersion || (typeof __APP_VERSION__ !== "undefined" ? __APP_VERSION__ : "0.6.1")}
          </span>
        </div>

        {updateAvailableVersion && onOpenUpdateModal && (
          <button
            type="button"
            onClick={onOpenUpdateModal}
            title={t.updateTooltip(updateAvailableVersion)}
            className="px-2 py-0.5 rounded-md bg-mv-emerald-soft hover:brightness-105 border border-mv-emerald-border text-mv-emerald-fg text-[11px] font-medium flex items-center gap-1.5 cursor-pointer transition-colors"
          >
            {isDownloadingUpdate ? (
              <RefreshCw className="w-3 h-3 animate-spin mv-spin-essential" />
            ) : (
              <ArrowUpCircle className="w-3 h-3" />
            )}
            <span>
              {isDownloadingUpdate
                ? t.downloadingUpdate(updateAvailableVersion)
                : t.newVersion(updateAvailableVersion)}
            </span>
          </button>
        )}
      </div>

      {/* Center Drag Spacer */}
      <div data-tauri-drag-region className="flex-1 h-full" />

      {/* Right: Quick Low-Spec Mode Toggle + Language + Theme + Native Window Captions */}
      <div className="flex items-center h-full">
        <button
          type="button"
          onClick={onToggleLowSpec}
          title={isLowSpec ? t.lowSpecOnTooltip : t.lowSpecOffTooltip}
          className={`h-7 px-2.5 mr-1 rounded-md border text-[11.5px] font-medium flex items-center gap-1.5 transition-colors cursor-pointer ${
            isLowSpec
              ? "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg"
              : "border-transparent text-mv-secondary hover:bg-mv-hover hover:text-mv-fg"
          }`}
        >
          <Zap className="w-3.5 h-3.5 shrink-0" />
          <span className="hidden sm:inline">
            {isLowSpec ? t.lowSpecOn : t.lowSpecOff}
          </span>
        </button>

        <button
          type="button"
          onClick={() => onChangeLanguage(language === "vi" ? "en" : "vi")}
          aria-label="Toggle language"
          title={t.switchLangTooltip}
          className="h-7 px-2 mr-1 rounded-md border border-mv-subtle bg-mv-elevated hover:border-mv-strong text-[11px] font-mono font-semibold text-mv-fg cursor-pointer"
        >
          {language.toUpperCase()}
        </button>

        <button
          type="button"
          onClick={onToggleTheme}
          aria-label="Toggle theme"
          title={isLight ? t.switchDarkTooltip : t.switchLightTooltip}
          className="h-7 w-7 mr-1.5 rounded-md flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg cursor-pointer"
        >
          {isLight ? (
            <Moon className="w-3.5 h-3.5 text-slate-600" />
          ) : (
            <Sun className="w-3.5 h-3.5 text-amber-400" />
          )}
        </button>

        <div className="h-3.5 w-px bg-mv-subtle mr-0.5" />

        <button
          type="button"
          onClick={() => mvApi.windowMinimize()}
          className="h-full w-11 flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
          title={t.minimize}
        >
          <Minus className="w-3.5 h-3.5" />
        </button>

        <button
          type="button"
          onClick={() => mvApi.windowToggleMaximize()}
          className="h-full w-11 flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
          title={t.maximize}
        >
          <Square className="w-3 h-3" />
        </button>

        <button
          type="button"
          onClick={() => mvApi.windowClose()}
          className="h-full w-11 flex items-center justify-center text-mv-secondary hover:bg-mv-danger hover:text-white transition-colors cursor-pointer"
          title={minimizeToTray ? t.closeToTray : t.closeFully}
        >
          <X className="w-4 h-4" />
        </button>
      </div>
    </header>
  );
};
