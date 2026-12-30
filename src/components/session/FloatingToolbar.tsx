import React, { useState } from "react";
import {
  ChevronDown,
  ClipboardCheck,
  Cpu,
  Expand,
  FolderSync,
  Lock,
  Maximize2,
  MessageSquare,
  Minimize2,
  Minus,
  MousePointerClick,
  PhoneOff,
  Pin,
  PinOff,
  ShieldCheck,
  Square,
  Volume2,
  VolumeX,
  Zap,
} from "lucide-react";
import { APP_TEXT, type AppLang } from "../../lib/i18n";
import type {
  MonitorDescriptor,
  PerformanceMode,
  QualityPreset,
  SessionTelemetry,
  SpecialSystemAction,
  VideoCodec,
} from "../../types/protocol";
import { StatusDot } from "../ui/Primitives";

interface Props {
  hostname: string;
  fingerprint: string;
  language?: AppLang;
  performanceMode?: PerformanceMode;
  monitors: MonitorDescriptor[];
  selectedMonitor: number | null;
  onSelectMonitor: (idx: number | null) => void;
  codec: VideoCodec;
  onChangeCodec: (c: VideoCodec) => void;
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
  audioVolume: number;
  onChangeAudioVolume: (v: number) => void;
  clipboardEnabled: boolean;
  onToggleClipboard: () => void;
  fileDrawerOpen?: boolean;
  unreadChatCount: number;
  onOpenChat: () => void;
  onOpenFileTransfer: () => void;
  onSpecialAction: (act: SpecialSystemAction) => void;
  telemetry: SessionTelemetry | null;
  onMinimizeWindow: () => void;
  onMaximizeWindow: () => void;
  onDisconnect: () => void;
}

export const FloatingToolbar: React.FC<Props> = ({
  hostname,
  fingerprint,
  language = "vi",
  performanceMode = "balanced",
  monitors,
  selectedMonitor,
  onSelectMonitor,
  codec,
  onChangeCodec,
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
  audioVolume,
  onChangeAudioVolume,
  clipboardEnabled,
  onToggleClipboard,
  fileDrawerOpen = false,
  unreadChatCount,
  onOpenChat,
  onOpenFileTransfer,
  onSpecialAction,
  telemetry,
  onMinimizeWindow,
  onMaximizeWindow,
  onDisconnect,
}) => {
  const [pinned, setPinned] = useState(true);
  const [hovered, setHovered] = useState(false);
  const [openMenu, setOpenMenu] = useState<
    "monitor" | "codec" | "quality" | "actions" | "volume" | null
  >(null);

  const t = APP_TEXT[language].toolbar;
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
          <span className="text-slate-400">{t.hoverHint}</span>
        </div>
      ) : (
        <div className="mt-2 px-2 py-1.5 rounded-xl mv-toolbar-canvas max-w-[calc(100vw-16px)] flex flex-wrap items-center justify-center gap-1 text-[12px]">
          {/* Group 1: Host Identity & Live Telemetry */}
          <div
            data-tauri-drag-region
            className="flex items-center gap-2 pr-2 border-r border-white/10 cursor-move min-w-0"
          >
            <div className="w-6 h-6 rounded-md bg-emerald-500/15 border border-emerald-500/30 flex items-center justify-center shrink-0">
              <ShieldCheck className="w-3.5 h-3.5 text-emerald-400" />
            </div>
            <div className="leading-tight">
              <div className="flex items-center gap-1.5">
                <span className="font-semibold text-[12px] text-slate-100 max-w-[110px] truncate">
                  {hostname}
                </span>
                {performanceMode === "low_spec" && (
                  <span
                    className="inline-flex items-center gap-0.5 px-1.5 py-0.2 rounded bg-emerald-500/15 border border-emerald-500/30 text-[9.5px] font-medium text-emerald-300"
                    title={t.lowSpecTooltip}
                  >
                    <Zap className="w-2.5 h-2.5" />
                    {t.lowSpecTag}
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

          {/* Group 2: Display, Live Codec, Quality, Scale & Fullscreen */}
          <div className="relative">
            <button
              type="button"
              onClick={() =>
                setOpenMenu(openMenu === "monitor" ? null : "monitor")
              }
              className="px-2 py-1 rounded-md hover:bg-white/10 text-slate-100 font-medium flex items-center gap-1 transition-colors cursor-pointer"
              title={t.monitorTooltip}
            >
              <span>
                {selectedMonitor === null
                  ? t.allMonitors
                  : t.monitorIndex(selectedMonitor + 1)}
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
                    {t.mergeMonitors}
                  </button>
                )}
              </div>
            )}
          </div>

          {/* Live Codec Switcher */}
          <div className="relative">
            <button
              type="button"
              onClick={() => setOpenMenu(openMenu === "codec" ? null : "codec")}
              className="px-2 py-1 rounded-md hover:bg-white/10 text-slate-200 font-mono text-[11px] font-medium flex items-center gap-1 transition-colors cursor-pointer"
              title={t.codecTooltip}
            >
              <Cpu className="w-3 h-3 text-mv-accent-fg shrink-0" />
              <span>{t.codecShort[codec]}</span>
              <ChevronDown className="w-3 h-3 text-slate-400" />
            </button>

            {openMenu === "codec" && (
              <div className="absolute top-full left-0 mt-1.5 w-64 rounded-xl mv-toolbar-canvas py-1 z-50 overflow-hidden">
                {(
                  [
                    "DirtyTilesJpeg",
                    "DirtyTilesLz4",
                    "H264AnnexB",
                  ] as VideoCodec[]
                ).map((c) => (
                  <button
                    key={c}
                    type="button"
                    onClick={() => {
                      onChangeCodec(c);
                      setOpenMenu(null);
                    }}
                    className={`w-full px-3 py-1.5 text-left hover:bg-white/10 transition-colors cursor-pointer ${
                      codec === c
                        ? "text-mv-accent-fg font-semibold bg-mv-accent-soft"
                        : "text-slate-200"
                    }`}
                  >
                    {t.codecLabels[c]}
                  </button>
                ))}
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
              title={t.qualityTooltip}
            >
              <span>
                {quality === "UltraSharp"
                  ? t.qualityUltra
                  : quality === "Balanced"
                  ? t.qualityBalanced
                  : t.qualitySpeed}
              </span>
              <ChevronDown className="w-3 h-3 opacity-75" />
            </button>

            {openMenu === "quality" && (
              <div className="absolute top-full left-0 mt-1.5 w-64 rounded-xl mv-toolbar-canvas py-1 z-50 overflow-hidden">
                {(["Speed", "Balanced", "UltraSharp"] as QualityPreset[]).map(
                  (q) => (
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
                      {t.qualityOpts[q]}
                    </button>
                  )
                )}
              </div>
            )}
          </div>

          <button
            type="button"
            onClick={onToggleScaleMode}
            className="p-1.5 rounded-md hover:bg-white/10 text-slate-300 hover:text-white transition-colors cursor-pointer"
            title={scaleMode === "fit" ? t.scaleFitTooltip : t.scaleOrigTooltip}
          >
            <Expand className="w-3.5 h-3.5" />
          </button>

          <button
            type="button"
            onClick={onToggleFullscreen}
            className="p-1.5 rounded-md hover:bg-white/10 text-slate-300 hover:text-white transition-colors cursor-pointer"
            title={isFullscreen ? t.exitFullscreen : t.enterFullscreen}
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
                ? t.inputDenied
                : viewOnly
                ? t.inputViewOnly
                : t.inputActive
            }
          >
            <MousePointerClick className="w-3.5 h-3.5" />
          </button>

          <div className="relative flex items-center">
            <button
              type="button"
              disabled={!canAudio}
              onClick={onToggleAudio}
              onContextMenu={(e) => {
                e.preventDefault();
                if (canAudio) {
                  setOpenMenu(openMenu === "volume" ? null : "volume");
                }
              }}
              className={`p-1.5 rounded-l-md border transition-colors disabled:opacity-35 disabled:cursor-not-allowed cursor-pointer ${
                canAudio && !audioMuted
                  ? "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg"
                  : "border-transparent hover:bg-white/10 text-slate-400"
              }`}
              title={
                !canAudio
                  ? t.audioDenied
                  : audioMuted
                  ? t.audioUnmute
                  : t.audioMute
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
              disabled={!canAudio}
              onClick={() =>
                setOpenMenu(openMenu === "volume" ? null : "volume")
              }
              className="px-0.5 py-1.5 rounded-r-md hover:bg-white/10 text-slate-400 hover:text-slate-100 disabled:opacity-35 cursor-pointer"
              title={t.volumeTooltip}
            >
              <ChevronDown className="w-2.5 h-2.5" />
            </button>
            {openMenu === "volume" && canAudio && (
              <div className="absolute top-full left-1/2 -translate-x-1/2 mt-1.5 px-3 py-2.5 rounded-xl mv-toolbar-canvas z-50 w-44 flex items-center gap-2.5">
                <input
                  type="range"
                  min={0}
                  max={100}
                  value={audioMuted ? 0 : Math.round(audioVolume * 100)}
                  onChange={(e) => {
                    const v = Number(e.target.value) / 100;
                    onChangeAudioVolume(v);
                    if (audioMuted && v > 0) onToggleAudio();
                  }}
                  className="w-full accent-sky-400 cursor-pointer"
                />
                <span className="font-mono text-[10.5px] text-slate-200 tabular-nums w-8 text-right">
                  {audioMuted ? 0 : Math.round(audioVolume * 100)}%
                </span>
              </div>
            )}
          </div>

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
                ? t.clipDenied
                : clipboardEnabled
                ? t.clipOn
                : t.clipOff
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
              title={t.sysActionsTooltip}
            >
              Ctrl+Alt+Del
            </button>

            {openMenu === "actions" && actionsAvailable && (
              <div className="absolute top-full right-0 mt-1.5 w-60 rounded-xl mv-toolbar-canvas py-1 z-50 overflow-hidden">
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("CtrlAltDelete");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-slate-200 hover:bg-white/10 cursor-pointer"
                >
                  {t.actCad}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("OpenTaskManager");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-slate-200 hover:bg-white/10 cursor-pointer"
                >
                  {t.actTaskMgr}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("ShowDesktop");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-slate-200 hover:bg-white/10 cursor-pointer"
                >
                  {t.actDesktop}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("ToggleStartMenu");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-slate-200 hover:bg-white/10 cursor-pointer"
                >
                  {t.actStart}
                </button>
                <button
                  type="button"
                  onClick={() => {
                    onSpecialAction("LockWorkstation");
                    setOpenMenu(null);
                  }}
                  className="w-full px-3 py-1.5 text-left text-amber-300 hover:bg-white/10 border-t border-white/10 mt-1 pt-1.5 flex items-center gap-1.5 cursor-pointer"
                >
                  <Lock className="w-3.5 h-3.5" /> {t.actLock}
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
            title={t.filesTooltip}
          >
            <FolderSync className="w-3.5 h-3.5" />
            <span className="hidden sm:inline">{t.filesBtn}</span>
          </button>

          <button
            type="button"
            onClick={onOpenChat}
            className="relative px-2.5 py-1 rounded-md bg-white/8 hover:bg-white/14 border border-white/10 text-slate-100 font-medium flex items-center gap-1.5 cursor-pointer"
            title={t.chatTooltip}
          >
            <MessageSquare className="w-3.5 h-3.5 text-mv-accent-fg" />
            <span className="hidden sm:inline">{t.chatBtn}</span>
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
            title={pinned ? t.unpinTooltip : t.pinTooltip}
          >
            {pinned ? (
              <Pin className="w-3.5 h-3.5" />
            ) : (
              <PinOff className="w-3.5 h-3.5" />
            )}
          </button>

          <button
            type="button"
            onClick={onMinimizeWindow}
            className="p-1.5 rounded-md hover:bg-white/10 text-slate-300 hover:text-white transition-colors cursor-pointer"
            title={t.minimizeWindow}
          >
            <Minus className="w-3.5 h-3.5" />
          </button>

          <button
            type="button"
            onClick={onMaximizeWindow}
            className="p-1.5 rounded-md hover:bg-white/10 text-slate-300 hover:text-white transition-colors cursor-pointer"
            title={t.maximizeWindow}
          >
            <Square className="w-3 h-3" />
          </button>

          <button
            type="button"
            onClick={onDisconnect}
            className="px-2.5 py-1 rounded-md bg-rose-600 hover:bg-rose-700 text-white font-semibold flex items-center gap-1 transition-colors cursor-pointer"
            title={t.endTooltip}
          >
            <PhoneOff className="w-3.5 h-3.5" />
            <span className="hidden lg:inline">{t.endBtn}</span>
          </button>
        </div>
      )}
    </div>
  );
};
