import React from "react";
import { AnimatePresence, motion } from "motion/react";
import {
  ArrowUpCircle,
  Minus,
  Square,
  X,
  Lock,
  RefreshCw,
  Wifi,
  Sun,
  Moon,
} from "lucide-react";
import { mvApi } from "../../lib/tauriBridge";
import type { NetworkDiagnostics } from "../../types/protocol";
import { BrandMark, MV_SPRING_SNAPPY, StatusDot } from "../ui/Primitives";

interface Props {
  appVersion?: string;
  dhtPublished: boolean;
  diagnostics: NetworkDiagnostics | null;
  pureP2p: boolean;
  theme: "dark" | "light";
  onToggleTheme: () => void;
  updateAvailableVersion?: string | null;
  isDownloadingUpdate?: boolean;
  onOpenUpdateModal?: () => void;
  minimizeToTray?: boolean;
}

export const Titlebar: React.FC<Props> = ({
  appVersion,
  dhtPublished,
  diagnostics,
  pureP2p,
  theme,
  onToggleTheme,
  updateAvailableVersion,
  isDownloadingUpdate,
  onOpenUpdateModal,
  minimizeToTray = true,
}) => {
  const natBadge = (() => {
    if (!diagnostics) {
      return {
        label: "Đang dò mạng P2P...",
        dotColor: "amber" as const,
        pulse: true,
        pill: "bg-mv-elevated/80 border-mv-subtle text-mv-secondary",
      };
    }
    switch (diagnostics.topology) {
      case "OpenDirect":
        return {
          label: "NAT Mở (Trực tiếp)",
          dotColor: "emerald" as const,
          pulse: true,
          pill: "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg",
        };
      case "ConeNatFriendly":
        return {
          label: "NAT Thuận lợi",
          dotColor: "emerald" as const,
          pulse: false,
          pill: "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg",
        };
      case "SymmetricStrict":
        return {
          label: "Symmetric NAT",
          dotColor: "amber" as const,
          pulse: false,
          pill: "bg-mv-amber-soft border-mv-amber-border text-mv-amber-fg",
        };
      default:
        return {
          label: "Mạng Nội bộ LAN",
          dotColor: "accent" as const,
          pulse: false,
          pill: "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg",
        };
    }
  })();

  const isLight = theme === "light";

  return (
    <header
      data-tauri-drag-region
      className="h-11 pl-3.5 pr-0 flex items-center justify-between bg-mv-rail backdrop-blur-2xl border-b border-mv-subtle mv-aurora-divider select-none shrink-0 z-20"
    >
      {/* Cụm nhận diện thương hiệu */}
      <div className="flex items-center gap-2.5">
        <div className="flex items-center gap-2.5 pointer-events-none">
          <BrandMark size="sm" />
          <div className="flex items-center gap-2">
            <span className="font-bold tracking-tight text-[13px] text-mv-fg">
              MinViewer
            </span>
            <span className="font-mono text-[10px] font-medium px-2 py-0.5 rounded-full bg-mv-elevated/80 border border-mv-subtle text-mv-secondary shadow-[inset_0_1px_0_var(--mv-specular-top)]">
              v{appVersion || "0.3.3"} • P2P
            </span>
          </div>
        </div>

        <AnimatePresence>
          {updateAvailableVersion && onOpenUpdateModal && (
            <motion.button
              key="update-pill"
              initial={{ opacity: 0, scale: 0.9, x: -6 }}
              animate={{ opacity: 1, scale: 1, x: 0 }}
              exit={{ opacity: 0, scale: 0.9 }}
              whileHover={{ scale: 1.03 }}
              whileTap={{ scale: 0.97 }}
              transition={MV_SPRING_SNAPPY}
              type="button"
              onClick={onOpenUpdateModal}
              title={`Đã có phiên bản mới v${updateAvailableVersion} — Nhấn để xem chi tiết & cập nhật`}
              className="px-2.5 py-0.5 rounded-full bg-mv-emerald-soft hover:brightness-110 border border-mv-emerald-border text-mv-emerald-fg text-[10.5px] font-semibold flex items-center gap-1.5 shadow-[0_0_14px_-4px_rgba(16,185,129,0.55)] cursor-pointer"
            >
              {isDownloadingUpdate ? (
                <RefreshCw className="w-3 h-3 animate-spin" />
              ) : (
                <ArrowUpCircle className="w-3 h-3" />
              )}
              <span>
                {isDownloadingUpdate
                  ? `Đang tải v${updateAvailableVersion}...`
                  : `Bản mới v${updateAvailableVersion}`}
              </span>
            </motion.button>
          )}
        </AnimatePresence>
      </div>

      {/* Cụm Telemetry Mạng & Bảo mật E2EE */}
      <div
        data-tauri-drag-region
        className="hidden md:flex items-center gap-1.5 text-[11px]"
      >
        <div
          className={`flex items-center gap-1.5 px-2.5 py-0.5 rounded-full border font-medium backdrop-blur-md shadow-[inset_0_1px_0_var(--mv-specular-top)] ${natBadge.pill}`}
        >
          <StatusDot color={natBadge.dotColor} pulse={natBadge.pulse} size="xs" />
          <span>{natBadge.label}</span>
          {diagnostics?.stun_rtt_ms != null && (
            <span className="font-mono tabular-nums opacity-85">
              • {diagnostics.stun_rtt_ms}ms
            </span>
          )}
        </div>

        <div
          className={`flex items-center gap-1.5 px-2.5 py-0.5 rounded-full border font-medium backdrop-blur-md shadow-[inset_0_1px_0_var(--mv-specular-top)] ${
            dhtPublished
              ? "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg"
              : "bg-mv-elevated/80 border-mv-subtle text-mv-secondary"
          }`}
        >
          <Wifi className="w-3 h-3" />
          <span>{dhtPublished ? "DHT + LAN Trực tuyến" : "LAN Sẵn sàng"}</span>
        </div>

        <div
          className="flex items-center gap-1.5 px-2.5 py-0.5 rounded-full border bg-mv-elevated/75 border-mv-subtle text-mv-secondary font-mono text-[10.5px] backdrop-blur-md shadow-[inset_0_1px_0_var(--mv-specular-top)]"
          title="Kết nối trực tiếp QUIC TLS 1.3 + Xác thực mật khẩu hai chiều SPAKE2"
        >
          <Lock className="w-3 h-3 text-mv-emerald-fg" />
          <span>{pureP2p ? "100% P2P E2EE" : "SPAKE2 + E2EE"}</span>
        </div>
      </div>

      {/* Chuyển giao diện & Nút điều khiển cửa sổ chuẩn Windows 11 */}
      <div className="flex items-center h-full">
        <motion.button
          type="button"
          whileHover={{ scale: 1.06 }}
          whileTap={{ scale: 0.92 }}
          transition={MV_SPRING_SNAPPY}
          onClick={onToggleTheme}
          title={
            isLight
              ? "Chuyển sang Aurora Dark (Kính tối)"
              : "Chuyển sang Frosted Light (Kính sáng)"
          }
          className="h-7 w-7 mr-1.5 rounded-lg flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg border border-transparent hover:border-mv-subtle transition-colors cursor-pointer"
        >
          <AnimatePresence mode="wait" initial={false}>
            <motion.span
              key={isLight ? "moon" : "sun"}
              initial={{ rotate: -45, scale: 0.65, opacity: 0 }}
              animate={{ rotate: 0, scale: 1, opacity: 1 }}
              exit={{ rotate: 45, scale: 0.65, opacity: 0 }}
              transition={{ duration: 0.16 }}
              className="flex items-center justify-center"
            >
              {isLight ? (
                <Moon className="w-3.5 h-3.5" />
              ) : (
                <Sun className="w-3.5 h-3.5" />
              )}
            </motion.span>
          </AnimatePresence>
        </motion.button>

        <div className="h-4 w-px bg-mv-subtle mr-0.5" />

        <button
          type="button"
          onClick={() => mvApi.windowMinimize()}
          className="h-full w-11 flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
          title="Thu nhỏ"
        >
          <Minus className="w-3.5 h-3.5" />
        </button>

        <button
          type="button"
          onClick={() => mvApi.windowToggleMaximize()}
          className="h-full w-11 flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
          title="Phóng to / Khôi phục"
        >
          <Square className="w-3 h-3" />
        </button>

        <button
          type="button"
          onClick={() => mvApi.windowClose()}
          className="h-full w-11 flex items-center justify-center text-mv-secondary hover:bg-mv-danger hover:text-white transition-colors cursor-pointer"
          title={
            minimizeToTray
              ? "Thu gọn xuống khay hệ thống (chuột phải biểu tượng khay để thoát hẳn)"
              : "Đóng hoàn toàn"
          }
        >
          <X className="w-4 h-4" />
        </button>
      </div>
    </header>
  );
};
