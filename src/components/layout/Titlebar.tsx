import React from "react";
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
import { BrandMark } from "../ui/Primitives";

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
}) => {
  const natBadge = (() => {
    if (!diagnostics) {
      return {
        label: "Đang dò mạng P2P...",
        dot: "bg-amber-400 animate-pulse",
        pill: "bg-mv-elevated border-mv-subtle text-mv-secondary",
      };
    }
    switch (diagnostics.topology) {
      case "OpenDirect":
        return {
          label: "NAT Mở (Trực tiếp)",
          dot: "bg-emerald-400",
          pill: "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg",
        };
      case "ConeNatFriendly":
        return {
          label: "NAT Thuận lợi",
          dot: "bg-emerald-400",
          pill: "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg",
        };
      case "SymmetricStrict":
        return {
          label: "Symmetric NAT",
          dot: "bg-amber-400",
          pill: "bg-mv-amber-soft border-mv-amber-border text-mv-amber-fg",
        };
      default:
        return {
          label: "Mạng Nội bộ LAN",
          dot: "bg-blue-400",
          pill: "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg",
        };
    }
  })();

  const isLight = theme === "light";

  return (
    <header
      data-tauri-drag-region
      className="h-10 pl-3.5 pr-0 flex items-center justify-between bg-mv-panel border-b border-mv-subtle select-none shrink-0"
    >
      {/* Cụm nhận diện thương hiệu */}
      <div className="flex items-center gap-2.5">
        <div className="flex items-center gap-2.5 pointer-events-none">
          <BrandMark size="sm" />
          <div className="flex items-center gap-2">
            <span className="font-bold tracking-tight text-[13px] text-mv-fg">
              MinViewer
            </span>
            <span className="font-mono text-[10px] font-medium px-1.5 py-0.5 rounded bg-mv-elevated border border-mv-subtle text-mv-secondary">
              v{appVersion || "0.2.1"} • P2P
            </span>
          </div>
        </div>

        {updateAvailableVersion && onOpenUpdateModal && (
          <button
            type="button"
            onClick={onOpenUpdateModal}
            title={`Đã có phiên bản mới v${updateAvailableVersion} — Nhấn để xem chi tiết & cập nhật`}
            className="px-2 py-0.5 rounded-full bg-mv-emerald-soft hover:bg-mv-emerald-soft/80 border border-mv-emerald-border text-mv-emerald-fg text-[10.5px] font-semibold flex items-center gap-1 transition-colors cursor-pointer"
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
          </button>
        )}
      </div>

      {/* Cụm Telemetry Mạng & Bảo mật E2EE */}
      <div
        data-tauri-drag-region
        className="hidden md:flex items-center gap-1.5 text-[11px]"
      >
        <div
          className={`flex items-center gap-1.5 px-2.5 py-0.5 rounded-full border font-medium ${natBadge.pill}`}
        >
          <span className={`w-1.5 h-1.5 rounded-full ${natBadge.dot}`} />
          <span>{natBadge.label}</span>
          {diagnostics?.stun_rtt_ms != null && (
            <span className="font-mono tabular-nums opacity-85">
              • {diagnostics.stun_rtt_ms}ms
            </span>
          )}
        </div>

        <div
          className={`flex items-center gap-1.5 px-2.5 py-0.5 rounded-full border font-medium ${
            dhtPublished
              ? "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg"
              : "bg-mv-elevated border-mv-subtle text-mv-secondary"
          }`}
        >
          <Wifi className="w-3 h-3" />
          <span>{dhtPublished ? "DHT + LAN Trực tuyến" : "LAN Sẵn sàng"}</span>
        </div>

        <div
          className="flex items-center gap-1.5 px-2.5 py-0.5 rounded-full border bg-mv-elevated border-mv-subtle text-mv-secondary font-mono text-[10.5px]"
          title="Kết nối trực tiếp QUIC TLS 1.3 + Xác thực mật khẩu hai chiều SPAKE2"
        >
          <Lock className="w-3 h-3 text-mv-emerald-fg" />
          <span>{pureP2p ? "100% P2P E2EE" : "SPAKE2 + E2EE"}</span>
        </div>
      </div>

      {/* Chuyển giao diện & Nút điều khiển cửa sổ chuẩn Windows 11 */}
      <div className="flex items-center h-full">
        <button
          type="button"
          onClick={onToggleTheme}
          title={isLight ? "Chuyển sang Precision Dark" : "Chuyển sang Crisp Light"}
          className="h-7 w-7 mr-1.5 rounded-md flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
        >
          {isLight ? (
            <Moon className="w-3.5 h-3.5" />
          ) : (
            <Sun className="w-3.5 h-3.5" />
          )}
        </button>

        <div className="h-4 w-px bg-mv-subtle mr-0.5" />

        <button
          type="button"
          onClick={() => mvApi.windowMinimize()}
          className="h-full w-11 flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors"
          title="Thu nhỏ"
        >
          <Minus className="w-3.5 h-3.5" />
        </button>

        <button
          type="button"
          onClick={() => mvApi.windowToggleMaximize()}
          className="h-full w-11 flex items-center justify-center text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors"
          title="Phóng to / Khôi phục"
        >
          <Square className="w-3 h-3" />
        </button>

        <button
          type="button"
          onClick={() => mvApi.windowClose()}
          className="h-full w-11 flex items-center justify-center text-mv-secondary hover:bg-mv-danger hover:text-white transition-colors"
          title="Đóng"
        >
          <X className="w-4 h-4" />
        </button>
      </div>
    </header>
  );
};
