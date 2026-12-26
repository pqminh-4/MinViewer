import React, { useState } from "react";
import {
  ChevronDown,
  ClipboardCheck,
  Expand,
  FolderSync,
  Lock,
  Maximize2,
  MessageSquare,
  Minimize2,
  MousePointerClick,
  PhoneOff,
  Pin,
  PinOff,
  ShieldCheck,
  Volume2,
  VolumeX,
  Zap,
} from "lucide-react";
import type {
  MonitorDescriptor,
  PerformanceMode,
  QualityPreset,
  SessionTelemetry,
  SpecialSystemAction,
} from "../../types/protocol";
import { StatusDot } from "../ui/Primitives";

interface Props {
  hostname: string;
  fingerprint: string;
  performanceMode?: PerformanceMode;
  monitors: MonitorDescriptor[];
  selectedMonitor: number | null;
  onSelectMonitor: (idx: number | null) => void;
  quality: QualityPreset;
  onChangeQuality: (q: QualityPreset) => void;
  scaleMode: "fit" | "original";
  onToggleScaleMode: () => void;
  isFullscreen: boolean;
  onToggleFullscreen: () => void;
  viewOnly: boolean;
  canControlInput: boolean;
  canSystemActions: boolean;
  canAudio?: boolean;
  canClipboard?: boolean;
  canFileTransfer?: boolean;
  onToggleViewOnly: () => void;
  audioMuted: boolean;
  onToggleAudio: () => void;
  clipboardEnabled: boolean;
  onToggleClipboard: () => void;
  fileDrawerOpen?: boolean;
  unreadChatCount: number;
  onOpenChat: () => void;
  onOpenFileTransfer: () => void;
  onSpecialAction: (act: SpecialSystemAction) => void;
  telemetry: SessionTelemetry | null;
  onDisconnect: () => void;
}

export const FloatingToolbar: React.FC<Props> = ({
  hostname,
  fingerprint,
  performanceMode = "balanced",
  monitors,
  selectedMonitor,
  onSelectMonitor,
  quality,
  onChangeQuality,
  scaleMode,
  onToggleScaleMode,
  isFullscreen,
  onToggleFullscreen,
  viewOnly,
  canControlInput,
  canSystemActions,
  canAudio = true,
  canClipboard = true,
  canFileTransfer = true,
  onToggleViewOnly,
  audioMuted,
  onToggleAudio,
  clipboardEnabled,
  onToggleClipboard,
  fileDrawerOpen = false,
  unreadChatCount,
  onOpenChat,
  onOpenFileTransfer,
  onSpecialAction,
  telemetry,
  onDisconnect,
}) => {
  const [pinned, setPinned] = useState(true);
  const [hovered, setHovered] = useState(false);
  const [openMenu, setOpenMenu] = useState<
    "monitor" | "quality" | "actions" | null
  >(null);

  const visible = pinned || hovered || openMenu !== null;

  const formatBandwidth = (kbps: number): string => {
    if (kbps >= 1000) return `${(kbps / 1000).toFixed(1)} Mbps`;
    return `${kbps} Kbps`;
  };

  const actionsAvailable = canControlInput && canSystemActions && !viewOnly;

  return (
    <div
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => {
        setHovered(false);
        setOpenMenu(null);
      }}
      className="fixed top-0 left-1/2 -translate-x-1/2 z-30 flex flex-col items-center text-slate-100"
    >
      {!visible ? (
        <div className="px-3.5 py-1 rounded-b-lg mv-toolbar-canvas border-t-0 text-[11px] text-slate-300 cursor-pointer flex items-center gap-2">
          <StatusDot color="emerald" size="xs" />
          <span className="font-semibold text-slate-100">{hostname}</span>
          <span className="text-slate-400">• Di chuột lên để mở thanh công cụ</span>
        </div>
      ) : (
        <div className="mt-2 px-2.5 py-1.5 rounded-xl mv-toolbar-canvas flex items-center gap-1.5 text-[12px]">
          {/* Group 1: Host Identity & Live Telemetry */}
          <div
            data-tauri-drag-region
            className="flex items-center gap-2 pr-2.5 border-r border-white/10 cursor-move"
          >
            <div className="w-6 h-6 rounded-md bg-emerald-500/15 border border-emerald-500/30 flex items-center justify-center shrink-0">
              <ShieldCheck className="w-3.5 h-3.5 text-emerald-400" />
            </div>
            <div className="leading-tight">
              <div className="flex items-center gap-1.5">
                <span className="font-semibold text-[12px] text-slate-100 max-w-[130px] truncate">
                  {hostname}
                </span>
                {performanceMode === "low_spec" && (
                  <span
                    className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-emerald-500/15 border border-emerald-500/30 text-[9.5px] font-medium text-emerald-300"
                    title="Đang tối ưu cho máy cấu hình yếu"
                  >
                    <Zap className="w-2.5 h-2.5" />
                    Nhẹ
                  </span>
                )}
              </div>
              <div className="text-[10.5px] font-mono tabular-nums text-slate-400">
                {telemetry ? (
                  <>
                    <span className="text-emerald-400 font-medium">
                      {telemetry.fps} FPS • {telemetry.rtt_ms}ms
                    </span>{" "}
                    • {formatBandwidth(telemetry.kbps)}
                  </>
                ) : (
                  `E2EE ${fingerprint}`
                )}
              </div>
            </div>
          </div>

          {/* Group 2: Display, Quality, Scale & Fullscreen */}
          <div className="relative">
            <button
              type="button"
              onClick={() =>
                setOpenMenu(openMenu === "monitor" ? null : "monitor")
              }
              className="px-2 py-1 rounded-md hover:bg-white/10 text-slate-100 font-medium flex items-center gap-1 transition-colors cursor-pointer"
              title="Chuyển đổi màn hình từ xa"
            >
              <span>
                {selectedMonitor === null
                  ? "Tất cả"
                  : `Màn ${selectedMonitor + 1}`}
              </span>
              <ChevronDown className="w-3 h-3 text-slate-400" />
            </button>

            {openMenu === "monitor" && (
              <div className="absolute top-full left-0 mt-1.5 w-56 rounded-xl mv-toolbar-canvas py-1 z-50 overflow-hidden">
                {monitors.map((m) => (
                  <button
                    key={m.index}
                    type="button"
                    onClick={() => {
                      onSelectMonitor(m.index);
                      setOpenMenu(null);
                    }}
                    className={`w-full px-3 py-1.5 text-left flex items-center justify-between hover:bg-white/10 transition-colors cursor-pointer ${
                      selectedMonitor === m.index
                        ? "text-mv-accent-fg font-semibold bg-mv-accent-soft"
                        : "text-slate-200"
                    }`}
                  >
                    <span className="truncate">{m.friendly_name}</span>
                    <span className="text-[10.5px] font-mono text-slate-400">
                      {m.width}×{m.height}
                    </span>
                  </button>
                ))}
                {monitors.length > 1 && (
                  <button
                    type="button"
                    onClick={() => {
                      onSelectMonitor(null);
                      setOpenMenu(null);
                    }}
                    className={`w-full px-3 py-1.5 text-left border-t border-white/10 mt-1 pt-1.5 hover:bg-white/10 cursor-pointer ${
                      selectedMonitor === null
                        ? "text-mv-accent-fg font-semibold bg-mv-accent-soft"
                        : "text-slate-200"
                    }`}
                  >
                    Ghép tất cả màn hình
                  </button>
                )}
              </div>
            )}
          </div>

          <div className="relative">
            <button
              type="button"
              onClick={() =>
                setOpenMenu(openMenu === "quality" ? null : "quality")
              }
              className="px-2 py-1 rounded-md hover:bg-white/10 text-mv-accent-fg font-medium flex items-center gap-1 transition-colors cursor-pointer"
              title="Chất lượng hình ảnh & tốc độ khung hình"
            >
              <span>
                {quality === "UltraSharp"
                  ? "Siêu nét"
                  : quality === "Balanced"
                  ? "Cân bằng"
                  : "Tốc độ (30 FPS)"}
              </span>
              <ChevronDown className="w-3 h-3 opacity-75" />
            </button>

            {openMenu === "quality" && (
              <div className="absolute top-full left-0 mt-1.5 w-60 rounded-xl mv-toolbar-canvas py-1 z-50 overflow-hidden">
                {(
                  [
                    ["Speed", "Tốc độ 30 FPS (Máy yếu / Mạng 4G)"],
                    ["Balanced", "Cân bằng 60 FPS (Khuyên dùng)"],
                    ["UltraSharp", "Siêu nét 4:4:4 (Lập trình / Đồ họa)"],
                  ] as Array<[QualityPreset, string]>
                ).map(([q, label]) => (
                  <button
                    key={q}
                    type="button"
                    onClick={() => {
                      onChangeQuality(q);
                      setOpenMenu(null);
                    }}
                    className={`w-full px-3 py-1.5 text-left hover:bg-white/10 transition-colors cursor-pointer ${
                      quality === q
                        ? "text-mv-accent-fg font-semibold bg-mv-accent-soft"
                        : "text-slate-200"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
            )}
          </div>

          <button
            type="button"
            onClick={onToggleScaleMode}
            className="p-1.5 rounded-md hover:bg-white/10 text-slate-300 hover:text-white transition-colors cursor-pointer"
            title={
              scaleMode === "fit"
                ? "Đang vừa cửa sổ (Nhấn xem tỷ lệ gốc 1:1)"
                : "Đang tỷ lệ gốc 1:1 (Nhấn để co giãn vừa cửa sổ)"
            }
          >
            <Expand className="w-3.5 h-3.5" />
          </button>

          <button
            type="button"
            onClick={onToggleFullscreen}
            className="p-1.5 rounded-md hover:bg-white/10 text-slate-300 hover:text-white transition-colors cursor-pointer"
            title={isFullscreen ? "Thoát toàn màn hình" : "Toàn màn hình"}
          >
            {isFullscreen ? (
              <Minimize2 className="w-3.5 h-3.5" />
            ) : (
              <Maximize2 className="w-3.5 h-3.5" />
            )}
          </button>

          <div className="h-4 w-px bg-white/10 mx-0.5" />

          {/* Group 3: Input, Audio, Clipboard & System Keys */}
          <button
            type="button"
            disabled={!canControlInput}
            onClick={onToggleViewOnly}
            className={`p-1.5 rounded-md border transition-colors disabled:opacity-35 cursor-pointer ${
              !viewOnly
                ? "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg"
                : "border-transparent hover:bg-white/10 text-slate-400"
            }`}
            title={
              !canControlInput
                ? "Chủ máy hiện đang tắt quyền điều khiển chuột/phím"
                : viewOnly
                ? "Đang ở chế độ Chỉ xem (Nhấn bật điều khiển)"
                : "Đang bật điều khiển Chuột & Phím"
            }
          >
            <MousePointerClick className="w-3.5 h-3.5" />
          </button>

          <button
            type="button"
            disabled={!canAudio}
            onClick={onToggleAudio}
            className={`p-1.5 rounded-md border transition-colors disabled:opacity-35 disabled:cursor-not-allowed cursor-pointer ${
              canAudio && !audioMuted
                ? "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg"
                : "border-transparent hover:bg-white/10 text-slate-400"
            }`}
            title={
              !canAudio
                ? "Chủ máy đã tắt quyền nghe âm thanh"
                : audioMuted
                ? "Bật âm thanh từ xa"
                : "Tắt tiếng máy từ xa"
            }
          >
            {!canAudio || audioMuted ? (
              <VolumeX className="w-3.5 h-3.5" />
            ) : (
              <Volume2 className="w-3.5 h-3.5" />
            )}
          </button>

          <button
            type="button"
            disabled={!canClipboard}
            onClick={onToggleClipboard}
            className={`p-1.5 rounded-md border transition-colors disabled:opacity-35 disabled:cursor-not-allowed cursor-pointer ${
              canClipboard && clipboardEnabled
                ? "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg"
                : "border-transparent hover:bg-white/10 text-slate-400"
            }`}
            title={
              !canClipboard
                ? "Chủ máy đã tắt quyền đồng bộ Clipboard"
                : clipboardEnabled
                ? "Đang tự động đồng bộ Clipboard 2 chiều"
                : "Đã tắt đồng bộ Clipboard"
            }
          >
            <ClipboardCheck className="w-3.5 h-3.5" />
          </button>

          <div className="relative">
            <button
              type="button"
              disabled={!actionsAvailable}
              onClick={() =>
                setOpenMenu(openMenu === "actions" ? null : "actions")
              }
              className="px-2 py-1 rounded-md bg-white/8 hover:bg-white/14 border border-white/10 disabled:opacity-35 font-mono text-[11px] font-medium text-slate-100 cursor-pointer"
              title="Gửi tổ hợp phím hệ thống (Ctrl+Alt+Del, Task Manager...)"
            >
              Ctrl+Alt+Del
            </button>

            {openMenu === "actions" && actionsAvailable && (
              <div className="absolute top-full right-0 mt-1.5 w-56 rounded-xl mv-toolbar-canvas py-1 z-50 overflow-hidden">
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("CtrlAltDelete");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-slate-200 hover:bg-white/10 cursor-pointer"
                >
                  Gửi Ctrl + Alt + Delete
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("OpenTaskManager");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-slate-200 hover:bg-white/10 cursor-pointer"
                >
                  Mở Task Manager (Ctrl+Shift+Esc)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("ShowDesktop");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-slate-200 hover:bg-white/10 cursor-pointer"
                >
                  Thu nhỏ ra Desktop (Win+D)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("ToggleStartMenu");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-slate-200 hover:bg-white/10 cursor-pointer"
                >
                  Mở Start Menu (Phím Windows)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("LockWorkstation");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-amber-300 hover:bg-white/10 border-t border-white/10 mt-1 pt-1.5 flex items-center gap-1.5 cursor-pointer"
                >
                  <Lock className="w-3.5 h-3.5" /> Khóa màn hình máy từ xa
                </button>
              </div>
            )}
          </div>

          <div className="h-4 w-px bg-white/10 mx-0.5" />

          {/* Group 4: File Transfer, Chat, Pin & Disconnect */}
          <button
            type="button"
            disabled={!canFileTransfer}
            onClick={onOpenFileTransfer}
            className={`px-2.5 py-1 rounded-md font-medium flex items-center gap-1.5 transition-colors disabled:opacity-35 disabled:cursor-not-allowed cursor-pointer ${
              fileDrawerOpen && canFileTransfer
                ? "mv-btn-primary"
                : "bg-white/8 hover:bg-white/14 border border-white/10 text-slate-100"
            }`}
            title="Mở Trình quản lý & Truyền tệp 2 chiều"
          >
            <FolderSync className="w-3.5 h-3.5" />
            <span className="hidden sm:inline">Tệp tin</span>
          </button>

          <button
            type="button"
            onClick={onOpenChat}
            className="relative px-2.5 py-1 rounded-md bg-white/8 hover:bg-white/14 border border-white/10 text-slate-100 font-medium flex items-center gap-1.5 cursor-pointer"
            title="Trò chuyện trực tiếp với đối tác"
          >
            <MessageSquare className="w-3.5 h-3.5 text-mv-accent-fg" />
            <span className="hidden sm:inline">Chat</span>
            {unreadChatCount > 0 && (
              <span className="min-w-[16px] h-4 px-1 rounded-full bg-rose-600 text-[10px] font-bold text-white flex items-center justify-center">
                {unreadChatCount}
              </span>
            )}
          </button>

          <button
            type="button"
            onClick={() => setPinned(!pinned)}
            className="p-1.5 rounded-md hover:bg-white/10 text-slate-300 hover:text-white transition-colors cursor-pointer"
            title={pinned ? "Tự động thu gọn thanh công cụ" : "Ghim thanh công cụ"}
          >
            {pinned ? (
              <Pin className="w-3.5 h-3.5" />
            ) : (
              <PinOff className="w-3.5 h-3.5" />
            )}
          </button>

          <button
            type="button"
            onClick={onDisconnect}
            className="px-2.5 py-1 rounded-md bg-rose-600 hover:bg-rose-700 text-white font-semibold flex items-center gap-1 transition-colors cursor-pointer"
            title="Ngắt kết nối phiên điều khiển"
          >
            <PhoneOff className="w-3.5 h-3.5" />
            <span className="hidden md:inline">Kết thúc</span>
          </button>
        </div>
      )}
    </div>
  );
};
