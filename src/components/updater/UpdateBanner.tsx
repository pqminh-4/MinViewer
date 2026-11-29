import React from "react";
import { ArrowUpCircle, ShieldCheck, X } from "lucide-react";
import type { UpdateAvailableInfo } from "../../types/protocol";

export function formatFileSizeMb(bytes: number): string {
  if (!bytes || bytes <= 0) return "0 MB";
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

interface UpdateBannerProps {
  update: UpdateAvailableInfo;
  downloading: boolean;
  progressPercent?: number;
  onOpenModal: () => void;
  onDismissSession: () => void;
}

export const UpdateBanner: React.FC<UpdateBannerProps> = ({
  update,
  downloading,
  progressPercent,
  onOpenModal,
  onDismissSession,
}) => {
  const isPortable = update.install_flavor === "Portable";

  return (
    <div className="rounded-xl border border-mv-emerald-border bg-mv-emerald-soft/50 px-3.5 py-2.5 flex flex-wrap items-center justify-between gap-3">
      <div className="flex items-center gap-2.5 min-w-0">
        <div className="w-7 h-7 rounded-lg bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center shrink-0">
          <ArrowUpCircle className="w-4 h-4 text-mv-emerald-fg" />
        </div>
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-xs font-bold text-mv-fg">
              Phiên bản mới MinViewer v{update.version} đã sẵn sàng!
            </span>
            {update.mandatory && (
              <span className="font-mono text-[10px] font-bold px-1.5 py-0.5 rounded bg-mv-amber-soft border border-mv-amber-border text-mv-amber-fg">
                Bản cập nhật bắt buộc
              </span>
            )}
            <span className="font-mono text-[10px] font-semibold px-1.5 py-0.5 rounded bg-mv-panel border border-mv-subtle text-mv-secondary">
              {formatFileSizeMb(update.size_bytes)} •{" "}
              {isPortable ? "Portable tự động" : "Setup tự động"}
            </span>
            <span className="hidden sm:inline-flex items-center gap-1 font-mono text-[10px] font-semibold text-mv-emerald-fg">
              <ShieldCheck className="w-3 h-3" />
              Ed25519 Signed
            </span>
          </div>
          <div className="text-[11px] text-mv-secondary truncate mt-0.5">
            {downloading
              ? `Đang tải gói cập nhật an toàn (${(progressPercent ?? 0).toFixed(0)}%)... Nhấn để xem chi tiết.`
              : "Tự động bảo toàn 100% ID 9 số, cấu hình cá nhân và khởi động lại ngay sau khi xác nhận."}
          </div>
        </div>
      </div>

      <div className="flex items-center gap-1.5 shrink-0">
        <button
          type="button"
          onClick={onOpenModal}
          className="px-3 py-1.5 rounded-lg bg-mv-accent hover:bg-mv-accent-hover text-xs font-semibold text-white transition-colors cursor-pointer"
        >
          {downloading ? "Xem tiến trình" : "Xem & Cập nhật"}
        </button>
        {!downloading && !update.mandatory && (
          <button
            type="button"
            onClick={onDismissSession}
            title="Ẩn thông báo trong phiên mở ứng dụng này"
            className="p-1.5 rounded-lg text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
          >
            <X className="w-3.5 h-3.5" />
          </button>
        )}
      </div>
    </div>
  );
};
