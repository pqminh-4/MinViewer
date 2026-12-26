import React from "react";
import { ArrowUpCircle, ShieldCheck, X } from "lucide-react";
import { APP_TEXT, type AppLang } from "../../lib/i18n";
import type { UpdateAvailableInfo } from "../../types/protocol";
import { StudioBadge, StudioCard } from "../ui/Primitives";

export function formatFileSizeMb(bytes: number): string {
  if (!bytes || bytes <= 0) return "0 MB";
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

interface UpdateBannerProps {
  update: UpdateAvailableInfo;
  language: AppLang;
  downloading: boolean;
  progressPercent?: number;
  onOpenModal: () => void;
  onDismissSession: () => void;
}

export const UpdateBanner: React.FC<UpdateBannerProps> = ({
  update,
  language,
  downloading,
  progressPercent,
  onOpenModal,
  onDismissSession,
}) => {
  const isPortable = update.install_flavor === "Portable";
  const t = APP_TEXT[language].updater;

  return (
    <StudioCard
      tone="emerald"
      className="rounded-xl px-4 py-3 flex flex-wrap items-center justify-between gap-3"
    >
      <div className="flex items-center gap-3 min-w-0">
        <div className="w-8 h-8 rounded-lg bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center shrink-0">
          <ArrowUpCircle className="w-4 h-4 text-mv-emerald-fg" />
        </div>
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-[13px] font-semibold text-mv-fg">
              {t.readyTitle(update.version)}
            </span>
            {update.mandatory && (
              <StudioBadge tone="amber">{t.mandatory}</StudioBadge>
            )}
            <StudioBadge mono>
              {formatFileSizeMb(update.size_bytes)} •{" "}
              {isPortable ? "Portable" : "Setup"}
            </StudioBadge>
            <span className="hidden sm:inline-flex items-center gap-1 font-mono text-[11px] text-mv-emerald-fg">
              <ShieldCheck className="w-3 h-3" />
              Ed25519
            </span>
          </div>
          <div className="text-[12px] text-mv-secondary truncate mt-0.5">
            {downloading
              ? t.downloadingLine((progressPercent ?? 0).toFixed(0))
              : t.bannerHint}
          </div>
        </div>
      </div>

      <div className="flex items-center gap-1.5 shrink-0">
        <button
          type="button"
          onClick={onOpenModal}
          className="px-3.5 py-1.5 rounded-lg mv-btn-primary text-[12px] font-medium cursor-pointer"
        >
          {downloading ? t.viewProgress : t.viewAndUpdate}
        </button>
        {!downloading && !update.mandatory && (
          <button
            type="button"
            onClick={onDismissSession}
            title={t.dismissSession}
            className="p-1.5 rounded-lg text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        )}
      </div>
    </StudioCard>
  );
};
