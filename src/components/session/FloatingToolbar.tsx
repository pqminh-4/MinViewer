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
} from "lucide-react";
import type {
  MonitorDescriptor,
  QualityPreset,
  SessionTelemetry,
  SpecialSystemAction,
} from "../../types/protocol";

interface Props {
  hostname: string;
  fingerprint: string;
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
      className="fixed top-0 left-1/2 -translate-x-1/2 z-30 flex flex-col items-center"
    >
      {!visible && (
        <div className="px-4 py-0.5 rounded-b-lg bg-mv-panel/95 border border-t-0 border-mv-strong text-[11px] font-mono text-mv-secondary shadow-lg cursor-pointer flex items-center gap-2">
          <span className="w-1.5 h-1.5 rounded-full bg-emerald-400" />
          <span className="font-sans font-semibold text-mv-fg">{hostname}</span>
          <span>• Di chuột lên để mở thanh công cụ</span>
        </div>
      )}

      {visible && (
        <div className="mt-2 px-2.5 py-1.5 rounded-xl bg-mv-panel/95 backdrop-blur-xl border border-mv-strong shadow-2xl flex items-center gap-1.5 text-xs">
          {/* Host Identity & Live Telemetry */}
          <div
            data-tauri-drag-region
            className="flex items-center gap-2 pr-2.5 border-r border-mv-subtle cursor-move"
          >
            <div className="w-6 h-6 rounded-md bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center shrink-0">
              <ShieldCheck className="w-3.5 h-3.5 text-mv-emerald-fg" />
            </div>
            <div className="leading-tight">
              <div className="font-bold text-[11.5px] text-mv-fg max-w-[130px] truncate">
                {hostname}
              </div>
              <div className="text-[10px] font-mono tabular-nums text-mv-secondary">
                {telemetry ? (
                  <>
                    <span className="text-mv-emerald-fg font-semibold">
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

          {/* Monitor Switcher */}
          <div className="relative">
            <button
              type="button"
              onClick={() =>
                setOpenMenu(openMenu === "monitor" ? null : "monitor")
              }
              className="px-2 py-1 rounded-lg hover:bg-mv-hover text-mv-fg font-medium flex items-center gap-1 transition-colors cursor-pointer"
              title="Chuyển đổi màn hình từ xa"
            >
              <span>
                {selectedMonitor === null
                  ? "Tất cả"
                  : `Màn ${selectedMonitor + 1}`}
              </span>
              <ChevronDown className="w-3 h-3 text-mv-muted" />
            </button>

            {openMenu === "monitor" && (
              <div className="absolute top-full left-0 mt-1.5 w-56 rounded-xl bg-mv-panel border border-mv-strong shadow-xl py-1 z-50">
                {monitors.map((m) => (
                  <button
                    key={m.index}
                    type="button"
                    onClick={() => {
                      onSelectMonitor(m.index);
                      setOpenMenu(null);
                    }}
                    className={`w-full px-3 py-1.5 text-left flex items-center justify-between hover:bg-mv-hover ${
                      selectedMonitor === m.index
                        ? "text-mv-accent-fg font-semibold"
                        : "text-mv-fg"
                    }`}
                  >
                    <span className="truncate">{m.friendly_name}</span>
                    <span className="text-[10px] font-mono text-mv-muted">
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
                    className={`w-full px-3 py-1.5 text-left border-t border-mv-subtle mt-1 pt-1.5 hover:bg-mv-hover ${
                      selectedMonitor === null
                        ? "text-mv-accent-fg font-semibold"
                        : "text-mv-fg"
                    }`}
                  >
                    Ghép chung tất cả màn hình
                  </button>
                )}
              </div>
            )}
          </div>

          {/* Quality Preset */}
          <div className="relative">
            <button
              type="button"
              onClick={() =>
                setOpenMenu(openMenu === "quality" ? null : "quality")
              }
              className="px-2 py-1 rounded-lg hover:bg-mv-hover text-mv-accent-fg font-semibold flex items-center gap-1 cursor-pointer"
              title="Chất lượng hình ảnh & tốc độ khung hình"
            >
              <span>
                {quality === "UltraSharp"
                  ? "Siêu nét"
                  : quality === "Balanced"
                  ? "Cân bằng"
                  : "Tốc độ"}
              </span>
              <ChevronDown className="w-3 h-3 opacity-75" />
            </button>

            {openMenu === "quality" && (
              <div className="absolute top-full left-0 mt-1.5 w-56 rounded-xl bg-mv-panel border border-mv-strong shadow-xl py-1 z-50">
                {(
                  [
                    ["Speed", "Tối ưu tốc độ (Mạng yếu/4G)"],
                    ["Balanced", "Cân bằng 60 FPS (Khuyên dùng)"],
                    ["UltraSharp", "Siêu nét 4:4:4 (Lập trình/Đồ họa)"],
                  ] as Array<[QualityPreset, string]>
                ).map(([q, label]) => (
                  <button
                    key={q}
                    type="button"
                    onClick={() => {
                      onChangeQuality(q);
                      setOpenMenu(null);
                    }}
                    className={`w-full px-3 py-1.5 text-left hover:bg-mv-hover ${
                      quality === q
                        ? "text-mv-accent-fg font-semibold"
                        : "text-mv-fg"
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
            className="p-1.5 rounded-lg hover:bg-mv-hover text-mv-secondary hover:text-mv-fg transition-colors cursor-pointer"
            title={
              scaleMode === "fit"
                ? "Đang co giãn vừa cửa sổ (Nhấn để xem tỷ lệ 1:1)"
                : "Đang xem tỷ lệ gốc 1:1 (Nhấn để co giãn vừa cửa sổ)"
            }
          >
            <Expand className="w-3.5 h-3.5" />
          </button>

          <button
            type="button"
            onClick={onToggleFullscreen}
            className="p-1.5 rounded-lg hover:bg-mv-hover text-mv-secondary hover:text-mv-fg transition-colors cursor-pointer"
            title={isFullscreen ? "Thoát toàn màn hình" : "Toàn màn hình"}
          >
            {isFullscreen ? (
              <Minimize2 className="w-3.5 h-3.5" />
            ) : (
              <Maximize2 className="w-3.5 h-3.5" />
            )}
          </button>

          <div className="h-4 w-px bg-mv-subtle mx-0.5" />

          {/* Input, Audio, Clipboard & Ctrl+Alt+Del Controls */}
          <button
            type="button"
            disabled={!canControlInput}
            onClick={onToggleViewOnly}
            className={`p-1.5 rounded-lg border transition-colors disabled:opacity-40 cursor-pointer ${
              !viewOnly
                ? "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg"
                : "border-mv-subtle hover:bg-mv-hover text-mv-muted"
            }`}
            title={
              !canControlInput
                ? "Chủ máy hiện đang tắt quyền điều khiển chuột/bàn phím"
                : viewOnly
                ? "Đang ở chế độ Chỉ xem (Nhấn để bật điều khiển chuột/phím)"
                : "Đang bật điều khiển Chuột & Bàn phím"
            }
          >
            <MousePointerClick className="w-3.5 h-3.5" />
          </button>

          <button
            type="button"
            disabled={!canAudio}
            onClick={onToggleAudio}
            className={`p-1.5 rounded-lg border transition-colors disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer ${
              canAudio && !audioMuted
                ? "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg"
                : "border-mv-subtle hover:bg-mv-hover text-mv-muted"
            }`}
            title={
              !canAudio
                ? "Chủ máy đã tắt quyền nghe âm thanh hệ thống"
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
            className={`p-1.5 rounded-lg border transition-colors disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer ${
              canClipboard && clipboardEnabled
                ? "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg"
                : "border-mv-subtle hover:bg-mv-hover text-mv-muted"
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
              className="px-2 py-1 rounded-lg border border-mv-subtle bg-mv-elevated hover:bg-mv-hover disabled:opacity-35 font-mono text-[11px] font-semibold text-mv-fg transition-colors cursor-pointer"
              title={
                !canSystemActions
                  ? "Chủ máy đã tắt quyền thực hiện lệnh hệ thống đặc biệt"
                  : "Gửi tổ hợp phím hệ thống (Ctrl+Alt+Del, Task Manager...)"
              }
            >
              Ctrl+Alt+Del
            </button>

            {openMenu === "actions" && actionsAvailable && (
              <div className="absolute top-full right-0 mt-1.5 w-56 rounded-xl bg-mv-panel border border-mv-strong shadow-xl py-1 z-50">
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("CtrlAltDelete");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-mv-fg hover:bg-mv-hover"
                >
                  Gửi Ctrl + Alt + Delete
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("OpenTaskManager");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-mv-fg hover:bg-mv-hover"
                >
                  Mở Task Manager (Ctrl+Shift+Esc)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("ShowDesktop");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-mv-fg hover:bg-mv-hover"
                >
                  Thu nhỏ ra Desktop (Win+D)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("ToggleStartMenu");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-mv-fg hover:bg-mv-hover"
                >
                  Mở Start Menu (Phím Windows)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("LockWorkstation");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-mv-amber-fg hover:bg-mv-hover border-t border-mv-subtle mt-1 pt-1.5 flex items-center gap-1.5"
                >
                  <Lock className="w-3.5 h-3.5" /> Khóa màn hình máy từ xa
                </button>
              </div>
            )}
          </div>

          <div className="h-4 w-px bg-mv-subtle mx-0.5" />

          {/* File Transfer, Chat, Pin & Disconnect */}
          <button
            type="button"
            disabled={!canFileTransfer}
            onClick={onOpenFileTransfer}
            className={`px-2.5 py-1 rounded-lg font-semibold flex items-center gap-1.5 transition-colors disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer ${
              fileDrawerOpen && canFileTransfer
                ? "bg-mv-accent text-white"
                : "border border-mv-subtle bg-mv-elevated hover:bg-mv-hover text-mv-fg"
            }`}
            title={
              !canFileTransfer
                ? "Chủ máy đã tắt quyền truyền tệp tin trong phiên này"
                : "Mở Trình quản lý & Truyền File 2 chiều"
            }
          >
            <FolderSync className="w-3.5 h-3.5" />
            <span className="hidden sm:inline">Tệp tin</span>
          </button>

          <button
            type="button"
            onClick={onOpenChat}
            className="relative px-2.5 py-1 rounded-lg border border-mv-subtle bg-mv-elevated hover:bg-mv-hover text-mv-fg font-semibold flex items-center gap-1.5 transition-colors cursor-pointer"
            title="Trò chuyện trực tiếp với đối tác"
          >
            <MessageSquare className="w-3.5 h-3.5 text-mv-accent-fg" />
            <span className="hidden sm:inline">Chat</span>
            {unreadChatCount > 0 && (
              <span className="min-w-[16px] h-4 px-1 rounded-full bg-mv-danger text-[10px] font-bold text-white flex items-center justify-center">
                {unreadChatCount}
              </span>
            )}
          </button>

          <button
            type="button"
            onClick={() => setPinned(!pinned)}
            className="p-1.5 rounded-lg hover:bg-mv-hover text-mv-secondary hover:text-mv-fg transition-colors cursor-pointer"
            title={
              pinned ? "Tự động thu gọn thanh công cụ" : "Ghim thanh công cụ"
            }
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
            className="px-2.5 py-1 rounded-lg bg-mv-danger hover:bg-mv-danger-hover text-white font-semibold flex items-center gap-1 transition-colors cursor-pointer"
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
