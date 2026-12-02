import React, { useEffect, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import {
  AlertTriangle,
  ArrowRight,
  ArrowUpCircle,
  Calendar,
  Download,
  HardDrive,
  RefreshCw,
  ShieldCheck,
  X,
} from "lucide-react";
import type {
  UpdateAvailableInfo,
  UpdateDownloadProgress,
} from "../../types/protocol";
import { CheckOption, MV_SPRING_SMOOTH } from "../ui/Primitives";
import { formatFileSizeMb } from "./UpdateBanner";

interface UpdateModalProps {
  open: boolean;
  update: UpdateAvailableInfo | null;
  language?: string;
  activeSessionsCount: number;
  downloading: boolean;
  progress: UpdateDownloadProgress | null;
  errorMsg: string | null;
  onClose: () => void;
  onConfirmUpdate: (forceDisconnect: boolean) => void;
  onCancelDownload: () => void;
  onSkipVersion: (version: string) => void;
}

export const UpdateModal: React.FC<UpdateModalProps> = ({
  open,
  update,
  language = "vi",
  activeSessionsCount,
  downloading,
  progress,
  errorMsg,
  onClose,
  onConfirmUpdate,
  onCancelDownload,
  onSkipVersion,
}) => {
  const [confirmDisconnect, setConfirmDisconnect] = useState(false);

  useEffect(() => {
    if (!open) {
      setConfirmDisconnect(false);
    }
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && progress?.phase !== "applying") {
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, progress?.phase, onClose]);

  const isPortable = update?.install_flavor === "Portable";
  const releaseNotes = update
    ? (language === "en" ? update.notes_en : update.notes_vi).trim() ||
      update.notes_vi ||
      update.notes_en ||
      "Cải thiện hiệu năng truyền hình ảnh P2P và nâng cao độ ổn định hệ thống."
    : "";

  const pubDateFormatted = (() => {
    if (!update) return "";
    const d = new Date(update.pub_date);
    if (Number.isNaN(d.getTime())) return update.pub_date;
    return d.toLocaleDateString("vi-VN", {
      day: "2-digit",
      month: "2-digit",
      year: "numeric",
    });
  })();

  const isApplying = progress?.phase === "applying";
  const isVerifying = progress?.phase === "verifying";
  const pct = Math.min(100, Math.max(0, progress?.percent ?? 0));
  const blockedByActiveSessions =
    activeSessionsCount > 0 && !confirmDisconnect && !downloading;

  return (
    <AnimatePresence>
      {open && update && (
        <motion.div
          key="update-modal-backdrop"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.18 }}
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 backdrop-blur-md p-4"
          onClick={() => {
            if (!isApplying) onClose();
          }}
        >
          <motion.div
            initial={{ opacity: 0, scale: 0.94, y: 12 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.96, y: 8 }}
            transition={MV_SPRING_SMOOTH}
            className="w-full max-w-lg rounded-2xl mv-glass-floating overflow-hidden text-mv-fg"
            onClick={(e) => e.stopPropagation()}
          >
            {/* Header */}
            <div className="px-5 py-4 border-b border-mv-subtle bg-mv-elevated/80 mv-aurora-divider flex items-start justify-between gap-3">
              <div className="flex items-center gap-3">
                <div className="w-9 h-9 rounded-xl bg-mv-accent-soft border border-mv-accent-border flex items-center justify-center shrink-0">
                  <ArrowUpCircle className="w-5 h-5 text-mv-accent-fg" />
                </div>
                <div>
                  <div className="flex items-center gap-2">
                    <h2 className="text-sm font-bold text-mv-fg">
                      Cập nhật MinViewer v{update.version}
                    </h2>
                    <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10px] font-semibold bg-mv-emerald-soft border border-mv-emerald-border text-mv-emerald-fg">
                      <ShieldCheck className="w-3 h-3" />
                      Ed25519 + BLAKE3
                    </span>
                    {update.mandatory && (
                      <span className="px-2 py-0.5 rounded-full text-[10px] font-semibold bg-mv-amber-soft border border-mv-amber-border text-mv-amber-fg">
                        Bắt buộc
                      </span>
                    )}
                  </div>
                  <p className="text-xs text-mv-secondary mt-0.5">
                    {isPortable
                      ? "Tự động tráo tệp thực thi tại chỗ và khởi động lại ngay"
                      : "Tự động nâng cấp hệ thống, giữ nguyên cấu hình & dịch vụ UAC"}
                  </p>
                </div>
              </div>

              {!isApplying && (
                <button
                  type="button"
                  onClick={onClose}
                  className="p-1.5 rounded-lg text-mv-muted hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
                  title="Đóng"
                >
                  <X className="w-4 h-4" />
                </button>
              )}
            </div>

            {/* Body */}
            <div className="p-5 space-y-4">
              {/* Version & Artifact Telemetry Strip */}
              <div className="grid grid-cols-3 gap-2.5 p-3 rounded-xl mv-glass-recessed text-xs">
                <div>
                  <div className="text-[10px] font-bold uppercase tracking-wider text-mv-muted">
                    Phiên bản
                  </div>
                  <div className="font-mono font-bold mt-1 flex items-center gap-1.5 text-mv-fg">
                    <span className="text-mv-secondary">
                      v{update.current_version}
                    </span>
                    <ArrowRight className="w-3 h-3 text-mv-accent-fg shrink-0" />
                    <span className="text-mv-emerald-fg">v{update.version}</span>
                  </div>
                </div>

                <div>
                  <div className="text-[10px] font-bold uppercase tracking-wider text-mv-muted flex items-center gap-1">
                    <HardDrive className="w-3 h-3" />
                    Dung lượng gói
                  </div>
                  <div className="font-mono font-semibold mt-1 text-mv-fg">
                    {formatFileSizeMb(update.size_bytes)}
                  </div>
                </div>

                <div>
                  <div className="text-[10px] font-bold uppercase tracking-wider text-mv-muted flex items-center gap-1">
                    <Calendar className="w-3 h-3" />
                    Phát hành
                  </div>
                  <div className="font-mono font-semibold mt-1 text-mv-fg">
                    {pubDateFormatted}
                  </div>
                </div>
              </div>

              {/* Changelog / Release Notes */}
              <div>
                <div className="text-[10.5px] font-bold uppercase tracking-wider text-mv-secondary mb-1.5">
                  Điểm mới trong phiên bản v{update.version}
                </div>
                <div className="max-h-44 overflow-y-auto rounded-xl mv-glass-recessed p-3.5 text-xs text-mv-fg leading-relaxed whitespace-pre-line">
                  {releaseNotes}
                </div>
              </div>

              {/* Active Remote Session Warning Guard */}
              {activeSessionsCount > 0 && !downloading && (
                <div className="rounded-xl border border-mv-amber-border bg-mv-amber-soft p-3.5 space-y-2">
                  <div className="flex items-start gap-2 text-xs text-mv-amber-fg">
                    <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" />
                    <div>
                      <div className="font-bold">
                        Đang có {activeSessionsCount} phiên điều khiển từ xa hoạt động!
                      </div>
                      <p className="text-[11.5px] opacity-90 mt-0.5">
                        Quá trình cập nhật sẽ đóng các kết nối P2P hiện tại để thay thế tệp chương trình và tự động mở lại MinViewer.
                      </p>
                    </div>
                  </div>
                  <div className="pt-1">
                    <CheckOption
                      checked={confirmDisconnect}
                      onChange={setConfirmDisconnect}
                      label="Tôi đồng ý ngắt các phiên đang kết nối để cập nhật ngay"
                    />
                  </div>
                </div>
              )}

              {/* Live Download & Verification Progress */}
              {downloading && (
                <div className="rounded-xl border border-mv-accent-border bg-mv-accent-soft/45 p-3.5 space-y-2.5">
                  <div className="flex items-center justify-between gap-2 text-xs">
                    <span className="font-semibold text-mv-fg flex items-center gap-2">
                      <RefreshCw className="w-3.5 h-3.5 text-mv-accent-fg animate-spin shrink-0" />
                      <span>
                        {isApplying
                          ? "Đang áp dụng bản cập nhật và khởi động lại..."
                          : isVerifying
                          ? "Đang xác thực mã băm BLAKE3 & chữ ký Ed25519..."
                          : "Đang tải gói cập nhật bảo mật..."}
                      </span>
                    </span>
                    <span className="font-mono font-bold text-mv-accent-fg tabular-nums">
                      {pct.toFixed(0)}%
                    </span>
                  </div>

                  <div className="h-2 w-full rounded-full bg-mv-recessed border border-mv-subtle overflow-hidden">
                    <div
                      className="h-full mv-progress-bar transition-all duration-150 rounded-full"
                      style={{ width: `${pct}%` }}
                    />
                  </div>

                  <div className="flex items-center justify-between text-[11px] font-mono text-mv-secondary tabular-nums">
                    <span>
                      {formatFileSizeMb(progress?.downloaded_bytes ?? 0)} /{" "}
                      {formatFileSizeMb(
                        progress?.total_bytes ?? update.size_bytes
                      )}
                    </span>
                    <span>
                      {progress && progress.speed_mbps > 0
                        ? `${progress.speed_mbps.toFixed(1)} MB/s`
                        : isVerifying || isApplying
                        ? "Verified OK"
                        : "HTTPS TLS 1.3"}
                    </span>
                  </div>
                </div>
              )}

              {/* Error Feedback */}
              {errorMsg && (
                <div className="px-3.5 py-2.5 rounded-xl bg-mv-danger-soft border border-mv-danger-border text-xs text-mv-danger-fg leading-relaxed">
                  {errorMsg}
                </div>
              )}
            </div>

            {/* Footer Actions */}
            <div className="px-5 py-3.5 border-t border-mv-subtle bg-mv-elevated/75 flex flex-wrap items-center justify-between gap-2">
              {downloading ? (
                <div className="w-full flex items-center justify-between gap-2">
                  <span className="text-[11px] text-mv-muted">
                    {isApplying
                      ? "Vui lòng chờ vài giây trong khi MinViewer tự mở lại..."
                      : "Bạn có thể ẩn hộp thoại này, tiến trình tải vẫn tiếp tục chạy ngầm."}
                  </span>
                  {!isApplying && !isVerifying && (
                    <button
                      type="button"
                      onClick={onCancelDownload}
                      className="px-3 py-1.5 rounded-xl bg-mv-danger-soft hover:bg-mv-danger hover:text-white border border-mv-danger-border text-xs font-semibold text-mv-danger-fg transition-colors cursor-pointer shrink-0"
                    >
                      Hủy tải
                    </button>
                  )}
                </div>
              ) : (
                <>
                  {!update.mandatory ? (
                    <button
                      type="button"
                      onClick={() => onSkipVersion(update.version)}
                      className="px-2.5 py-1.5 rounded-xl text-xs font-medium text-mv-muted hover:text-mv-fg hover:bg-mv-hover transition-colors cursor-pointer"
                    >
                      Bỏ qua bản v{update.version}
                    </button>
                  ) : (
                    <span />
                  )}

                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      onClick={onClose}
                      className="px-3.5 py-2 rounded-xl mv-btn-glass text-xs font-semibold text-mv-fg cursor-pointer"
                    >
                      Để sau
                    </button>
                    <button
                      type="button"
                      disabled={blockedByActiveSessions}
                      onClick={() => onConfirmUpdate(confirmDisconnect)}
                      className="px-4 py-2 rounded-xl mv-btn-aurora disabled:opacity-45 disabled:cursor-not-allowed text-xs font-bold flex items-center gap-1.5 cursor-pointer"
                    >
                      <Download className="w-3.5 h-3.5" />
                      <span>Xác nhận & Cập nhật ngay</span>
                    </button>
                  </div>
                </>
              )}
            </div>
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
};
