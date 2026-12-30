import React, { useEffect, useRef, useState } from "react";
import { AnimatePresence, MotionConfig, motion } from "motion/react";
import {
  EyeOff,
  FolderSync,
  RefreshCw,
  ShieldAlert,
  XCircle,
} from "lucide-react";
import { APP_TEXT, normalizeAppLang, type AppLang } from "../lib/i18n";
import { mvApi } from "../lib/tauriBridge";
import { applyThemeDom, MV_TRANSITION_MODAL } from "../components/ui/Primitives";
import { WebCodecsCanvas } from "../components/session/WebCodecsCanvas";
import { FloatingToolbar } from "../components/session/FloatingToolbar";
import { FileTransferDrawer } from "../components/transfer/FileTransferDrawer";
import { ChatWidget } from "../components/chat/ChatWidget";
import type {
  AppSettings,
  ChatIncomingPacket,
  HostPermissions,
  MonitorDescriptor,
  PerformanceMode,
  QualityPreset,
  SessionTelemetry,
  SpecialSystemAction,
  UiChatMessage,
  VideoCodec,
  ViewerSessionSummary,
} from "../types/protocol";

interface Props {
  sessionId: string;
  initialMode: string | null;
}

export const RemoteSessionWindow: React.FC<Props> = ({
  sessionId,
  initialMode,
}) => {
  const [activeSessionId, setActiveSessionId] = useState(sessionId);
  const [summary, setSummary] = useState<ViewerSessionSummary | null>(null);
  const [language, setLanguage] = useState<AppLang>("vi");
  const [perfMode, setPerfMode] = useState<PerformanceMode>("balanced");
  const userOverrodeQualityRef = useRef(false);

  const [monitors, setMonitors] = useState<MonitorDescriptor[]>([]);
  const [permissions, setPermissions] = useState<HostPermissions>({
    allow_input: true,
    allow_clipboard: true,
    allow_file_transfer: true,
    allow_audio: true,
    allow_system_actions: true,
  });
  const [selectedMonitor, setSelectedMonitor] = useState<number | null>(0);
  const [codec, setCodec] = useState<VideoCodec>("DirtyTilesJpeg");
  const [quality, setQuality] = useState<QualityPreset>("Balanced");
  const [scaleMode, setScaleMode] = useState<"fit" | "original">("fit");
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [viewOnly, setViewOnly] = useState(initialMode === "ViewOnly");
  const [audioMuted, setAudioMuted] = useState(false);
  const [audioVolume, setAudioVolume] = useState(0.9);
  const [clipboardEnabled, setClipboardEnabled] = useState(true);
  const [codecFallbackNotice, setCodecFallbackNotice] = useState<string | null>(
    null
  );

  const audioMutedRef = useRef(audioMuted);
  const clipboardEnabledRef = useRef(clipboardEnabled);
  audioMutedRef.current = audioMuted;
  clipboardEnabledRef.current = clipboardEnabled;

  const [chatOpen, setChatOpen] = useState(false);
  const [unreadChat, setUnreadChat] = useState(0);
  const [messages, setMessages] = useState<UiChatMessage[]>([]);
  const [peerTyping, setPeerTyping] = useState(false);
  const typingTimerRef = useRef<number | null>(null);

  const [fileDrawerOpen, setFileDrawerOpen] = useState(
    initialMode === "FileTransferOnly"
  );
  const [telemetry, setTelemetry] = useState<SessionTelemetry | null>(null);
  const [hostPaused, setHostPaused] = useState(false);
  const [uacWarning, setUacWarning] = useState(false);
  const [disconnectedReason, setDisconnectedReason] = useState<string | null>(
    null
  );
  const [reconnecting, setReconnecting] = useState(false);
  const [reconnectError, setReconnectError] = useState<string | null>(null);

  const t = APP_TEXT[language].session;

  useEffect(() => {
    void mvApi
      .getNodeSnapshot()
      .then((snap) => {
        const mode: PerformanceMode =
          snap.settings.performance_mode ?? "balanced";
        const nextLang = normalizeAppLang(snap.settings.language);
        setLanguage(nextLang);
        document.documentElement.lang = nextLang;
        setPerfMode(mode);
        applyThemeDom(snap.settings.theme === "light", "solid", mode);
        if (mode === "low_spec" && !userOverrodeQualityRef.current) {
          setQuality("Speed");
          void mvApi.setQuality(activeSessionId, "Speed", 30);
        }
      })
      .catch(() => {});

    // Đồng bộ lại trạng thái Audio/Clipboard hiện tại của cửa sổ sang phiên Rust (tránh lệch sau Kết nối lại 1 chạm — P1-07)
    void mvApi.setAudioMuted(activeSessionId, audioMutedRef.current);
    void mvApi.setClipboardSync(activeSessionId, clipboardEnabledRef.current);

    void mvApi
      .getViewerSessionInfo(activeSessionId)
      .then((info) => {
        setSummary(info);
        setMonitors(info.host_info.monitors);
        setPermissions(info.host_info.permissions);
        const primary =
          info.host_info.monitors.find((m) => m.is_primary)?.index ??
          info.host_info.monitors[0]?.index ??
          0;
        setSelectedMonitor(primary);
        if (
          !info.host_info.permissions.allow_input ||
          info.mode !== "RemoteControl"
        ) {
          setViewOnly(true);
        } else {
          setViewOnly(false);
        }
        if (info.mode === "FileTransferOnly") {
          setFileDrawerOpen(true);
        }
      })
      .catch((e) => {
        setDisconnectedReason(String(e));
      });

    const unsubs: Array<() => void> = [
      mvApi.subscribeEvent<AppSettings>("settings:updated", (cfg) => {
        const nextPerf: PerformanceMode = cfg.performance_mode ?? "balanced";
        const nextLang = normalizeAppLang(cfg.language);
        setLanguage(nextLang);
        document.documentElement.lang = nextLang;
        setPerfMode(nextPerf);
        applyThemeDom(cfg.theme === "light", "solid", nextPerf);
        if (nextPerf === "low_spec" && !userOverrodeQualityRef.current) {
          setQuality("Speed");
          void mvApi.setQuality(activeSessionId, "Speed", 30);
        }
      }),

      mvApi.subscribeEvent<SessionTelemetry>("viewer:telemetry", (tel) => {
        if (tel.session_id === activeSessionId) {
          setTelemetry(tel);
          if (tel.codec) {
            if (tel.codec.includes("H.264")) {
              setCodec("H264AnnexB");
            } else if (tel.codec.includes("LZ4")) {
              setCodec("DirtyTilesLz4");
            } else if (tel.codec.includes("Tiles")) {
              setCodec("DirtyTilesJpeg");
            }
          }
        }
      }),

      mvApi.subscribeEvent<{
        sessionId: string;
        fromHost?: boolean;
        packet: ChatIncomingPacket;
      }>("chat:incoming", (ev) => {
        if (ev.sessionId !== activeSessionId) return;

        const typingPkt = ev.packet?.TypingState;
        if (typingPkt && ev.fromHost === true) {
          if (typingTimerRef.current !== null) {
            window.clearTimeout(typingTimerRef.current);
            typingTimerRef.current = null;
          }
          setPeerTyping(typingPkt.is_typing);
          if (typingPkt.is_typing) {
            typingTimerRef.current = window.setTimeout(() => {
              typingTimerRef.current = null;
              setPeerTyping(false);
            }, 4000);
          }
          return;
        }

          if (!ev.packet?.TextMessage) return;
          const m = ev.packet.TextMessage;
          setPeerTyping(false);
          setMessages((prev) => [
            ...prev,
            {
              id: m.id,
              senderName: m.sender_name,
              fromHost: m.from_host,
              isMine: false,
              body: m.body,
              sentUnixMs: m.sent_unix_ms,
            },
          ]);
          setChatOpen((isOpen) => {
            if (!isOpen) setUnreadChat((c) => c + 1);
            return isOpen;
          });
        }
      ),

      mvApi.subscribeEvent<{
        sessionId: string;
        permissions: HostPermissions;
      }>("viewer:permissions", (ev) => {
        if (ev.sessionId !== activeSessionId) return;
        setPermissions(ev.permissions);
        if (!ev.permissions.allow_input) {
          setViewOnly(true);
        }
        if (!ev.permissions.allow_file_transfer) {
          setFileDrawerOpen(false);
        }
      }),

      mvApi.subscribeEvent<{
        sessionId: string;
        monitors: MonitorDescriptor[];
      }>("viewer:monitors", (ev) => {
        if (ev.sessionId !== activeSessionId) return;
        setMonitors(ev.monitors);
        setSelectedMonitor((cur) => {
          if (cur === null) return null;
          if (ev.monitors.some((m) => m.index === cur)) return cur;
          return (
            ev.monitors.find((m) => m.is_primary)?.index ??
            ev.monitors[0]?.index ??
            0
          );
        });
      }),

      mvApi.subscribeEvent<{ sessionId: string; paused: boolean }>(
        "viewer:host-paused",
        (ev) => {
          if (ev.sessionId === activeSessionId) setHostPaused(ev.paused);
        }
      ),

      mvApi.subscribeEvent<{
        sessionId: string;
        onUac: boolean;
        capturable: boolean;
      }>("viewer:secure-desktop", (ev) => {
        if (ev.sessionId === activeSessionId) {
          setUacWarning(ev.onUac && !ev.capturable);
        }
      }),

      mvApi.subscribeEvent<{ sessionId: string; reason: string }>(
        "viewer:disconnected",
        (ev) => {
          if (ev.sessionId === activeSessionId) {
            setPeerTyping(false);
            setDisconnectedReason(ev.reason);
          }
        }
      ),
    ];

    return () => {
      if (typingTimerRef.current !== null) {
        window.clearTimeout(typingTimerRef.current);
        typingTimerRef.current = null;
      }
      unsubs.forEach((fn) => fn());
    };
  }, [activeSessionId]);

  const handleSelectMonitor = (idx: number | null) => {
    setSelectedMonitor(idx);
    void mvApi.selectMonitor(activeSessionId, idx);
  };

  const handleChangeCodec = (nextCodec: VideoCodec) => {
    setCodec(nextCodec);
    void mvApi.setCodec(activeSessionId, nextCodec);
  };

  const handleChangeQuality = (q: QualityPreset) => {
    userOverrodeQualityRef.current = true;
    setQuality(q);
    const fps = q === "Speed" ? 30 : 60;
    void mvApi.setQuality(activeSessionId, q, fps);
  };

  const handleToggleFullscreen = async () => {
    const next = !isFullscreen;
    setIsFullscreen(next);
    await mvApi.windowSetFullscreen(next);
  };

  const handleToggleAudio = () => {
    const next = !audioMuted;
    setAudioMuted(next);
    void mvApi.setAudioMuted(activeSessionId, next);
  };

  const handleToggleClipboard = () => {
    const next = !clipboardEnabled;
    setClipboardEnabled(next);
    void mvApi.setClipboardSync(activeSessionId, next);
  };

  const handleSpecialAction = (act: SpecialSystemAction) => {
    if (
      !permissions.allow_input ||
      !permissions.allow_system_actions ||
      viewOnly
    ) {
      return;
    }
    mvApi.sendRemoteInput(activeSessionId, { SpecialAction: act });
  };

  const handleSendChat = async (text: string) => {
    try {
      const res = await mvApi.sendChat(activeSessionId, text, false);
      const m = res.TextMessage;
      setMessages((prev) => [
        ...prev,
        {
          id: m.id,
          senderName: m.sender_name,
          fromHost: false,
          isMine: true,
          body: m.body,
          sentUnixMs: m.sent_unix_ms,
        },
      ]);
    } catch {
      // ignore if session closed
    }
  };

  const handleReconnect = async () => {
    setReconnecting(true);
    setReconnectError(null);
    try {
      const nextSummary = await mvApi.reconnectViewerSession(activeSessionId);
      setSummary(nextSummary);
      setMonitors(nextSummary.host_info.monitors);
      setPermissions(nextSummary.host_info.permissions);
      setHostPaused(false);
      setUacWarning(false);
      setTelemetry(null);
      setDisconnectedReason(null);
      setActiveSessionId(nextSummary.session_id);
    } catch (err) {
      setReconnectError(String(err));
    } finally {
      setReconnecting(false);
    }
  };

  const handleDisconnect = async () => {
    await mvApi.disconnectSession(activeSessionId, false);
    mvApi.windowClose();
  };

  const canControlInput =
    summary?.mode === "RemoteControl" && permissions.allow_input;

  return (
    <MotionConfig reducedMotion={perfMode === "low_spec" ? "always" : "user"}>
      <div className="relative w-screen h-screen bg-mv-canvas text-mv-fg flex flex-col overflow-hidden select-none">
        {summary && (
          <FloatingToolbar
            hostname={summary.host_info.hostname}
            fingerprint={summary.session_fingerprint}
            language={language}
            performanceMode={perfMode}
            monitors={monitors}
            selectedMonitor={selectedMonitor}
            onSelectMonitor={handleSelectMonitor}
            codec={codec}
            onChangeCodec={handleChangeCodec}
            quality={quality}
            onChangeQuality={handleChangeQuality}
            scaleMode={scaleMode}
            onToggleScaleMode={() =>
              setScaleMode((s) => (s === "fit" ? "original" : "fit"))
            }
            isFullscreen={isFullscreen}
            onToggleFullscreen={() => void handleToggleFullscreen()}
            viewOnly={viewOnly}
            canControlInput={Boolean(canControlInput)}
            canSystemActions={permissions.allow_system_actions}
            canAudio={permissions.allow_audio}
            canClipboard={permissions.allow_clipboard}
            canFileTransfer={permissions.allow_file_transfer}
            onToggleViewOnly={() => {
              if (canControlInput) setViewOnly((v) => !v);
            }}
            audioMuted={audioMuted}
            onToggleAudio={handleToggleAudio}
            audioVolume={audioVolume}
            onChangeAudioVolume={setAudioVolume}
            clipboardEnabled={clipboardEnabled}
            onToggleClipboard={handleToggleClipboard}
            fileDrawerOpen={fileDrawerOpen}
            unreadChatCount={unreadChat}
            onOpenChat={() => {
              setChatOpen((v) => !v);
              setUnreadChat(0);
            }}
            onOpenFileTransfer={() => {
              if (permissions.allow_file_transfer) {
                setFileDrawerOpen((v) => !v);
              }
            }}
            onSpecialAction={handleSpecialAction}
            telemetry={telemetry}
            onMinimizeWindow={() => mvApi.windowMinimize()}
            onMaximizeWindow={() => mvApi.windowToggleMaximize()}
            onDisconnect={() => void handleDisconnect()}
          />
        )}

        <AnimatePresence>
          {codecFallbackNotice && (
            <motion.div
              key="codec-fallback"
              initial={{ opacity: 0, y: -8 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: -8 }}
              transition={MV_TRANSITION_MODAL}
              className="fixed top-16 left-1/2 -translate-x-1/2 z-30 px-4 py-2 rounded-xl mv-toolbar-canvas border-mv-amber-border flex items-center gap-2.5 text-[12px] text-mv-amber-fg"
            >
              <span>{codecFallbackNotice}</span>
              <button
                type="button"
                onClick={() => setCodecFallbackNotice(null)}
                className="text-slate-300 hover:text-white cursor-pointer"
              >
                ×
              </button>
            </motion.div>
          )}
        </AnimatePresence>

        <AnimatePresence>
          {uacWarning && (
            <motion.div
              key="uac-warn"
              initial={{ opacity: 0, y: -8 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: -8 }}
              transition={MV_TRANSITION_MODAL}
              className="fixed top-16 left-1/2 -translate-x-1/2 z-30 px-4 py-2.5 rounded-xl mv-toolbar-canvas border-mv-amber-border flex items-center gap-2.5 text-[12px] text-mv-amber-fg"
            >
              <ShieldAlert className="w-4 h-4 shrink-0" />
              <span>
                {t.uacWarnPrefix} <strong>{t.uacWarnBold}</strong>.
              </span>
            </motion.div>
          )}
        </AnimatePresence>

        <AnimatePresence>
          {hostPaused && (
            <motion.div
              key="host-paused"
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={{ duration: 0.14 }}
              className="absolute inset-0 z-20 bg-mv-canvas/95 flex flex-col items-center justify-center gap-3 text-center p-6"
            >
              <div className="w-12 h-12 rounded-xl bg-mv-amber-soft border border-mv-amber-border flex items-center justify-center text-mv-amber-fg">
                <EyeOff className="w-6 h-6" />
              </div>
              <h3 className="text-[15px] font-semibold text-mv-fg">
                {t.hostPausedTitle}
              </h3>
              <p className="text-[12.5px] text-mv-secondary max-w-sm leading-relaxed">
                {t.hostPausedDesc}
              </p>
            </motion.div>
          )}
        </AnimatePresence>

        {!summary ? (
          <div className="flex-1 mv-window-shell flex flex-col">
            <div
              data-tauri-drag-region
              className="h-10 px-3 flex items-center justify-end gap-1.5 border-b border-mv-subtle bg-mv-rail shrink-0"
            >
              <button
                type="button"
                onClick={() => mvApi.windowMinimize()}
                className="px-2.5 py-1 rounded-md text-mv-secondary hover:bg-mv-hover hover:text-mv-fg text-[12px] cursor-pointer"
              >
                —
              </button>
              <button
                type="button"
                onClick={() => void handleDisconnect()}
                className="px-2.5 py-1 rounded-md text-mv-secondary hover:bg-mv-danger hover:text-white text-[12px] cursor-pointer"
              >
                ×
              </button>
            </div>
            <div className="flex-1 flex flex-col items-center justify-center gap-3 text-mv-fg">
              <div className="w-8 h-8 rounded-full border-2 border-mv-strong border-t-mv-accent animate-spin mv-spin-essential" />
              <span className="text-[13px] text-mv-secondary font-medium">
                {t.loadingSession}
              </span>
            </div>
          </div>
        ) : summary.mode !== "FileTransferOnly" ? (
          <WebCodecsCanvas
            key={activeSessionId}
            sessionId={activeSessionId}
            viewOnly={viewOnly}
            scaleMode={scaleMode}
            selectedMonitor={selectedMonitor}
            audioMuted={audioMuted}
            audioVolume={audioVolume}
            performanceMode={perfMode}
            language={language}
            onCodecFallback={(fb) => {
              setCodec(fb);
              setCodecFallbackNotice(t.h264FallbackToast);
              window.setTimeout(() => setCodecFallbackNotice(null), 7000);
            }}
          />
        ) : (
          <div className="flex-1 mv-window-shell flex flex-col items-center justify-center gap-3 text-mv-fg text-sm">
            <div className="w-12 h-12 rounded-xl bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center text-mv-emerald-fg">
              <FolderSync className="w-6 h-6" />
            </div>
            <span className="font-semibold text-[14px]">{t.fileOnlyTitle}</span>
            {!fileDrawerOpen && (
              <button
                type="button"
                onClick={() => setFileDrawerOpen(true)}
                className="mt-1 px-4 py-2 rounded-lg mv-btn-primary text-[12.5px] font-medium cursor-pointer"
              >
                {t.reopenFileDrawer}
              </button>
            )}
          </div>
        )}

        <FileTransferDrawer
          open={fileDrawerOpen}
          sessionId={activeSessionId}
          remoteHostname={summary?.host_info.hostname ?? t.partnerFallback}
          language={language}
          onClose={() => setFileDrawerOpen(false)}
        />

        <ChatWidget
          open={chatOpen}
          peerName={summary?.host_info.hostname ?? t.partnerFallback}
          language={language}
          messages={messages}
          peerTyping={peerTyping}
          onTypingChange={(typing) =>
            mvApi.sendChatTyping(activeSessionId, typing, false)
          }
          onSend={(msg) => void handleSendChat(msg)}
          onClose={() => setChatOpen(false)}
        />

        <AnimatePresence>
          {disconnectedReason && (
            <motion.div
              key="disconnect-modal"
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={{ duration: 0.14 }}
              className="fixed inset-0 z-50 mv-modal-backdrop flex items-center justify-center p-4"
            >
              <motion.div
                initial={{ opacity: 0, scale: 0.97, y: 8 }}
                animate={{ opacity: 1, scale: 1, y: 0 }}
                exit={{ opacity: 0, scale: 0.97 }}
                transition={MV_TRANSITION_MODAL}
                className="w-full max-w-md rounded-xl mv-surface-floating p-6 text-center"
              >
                <div className="w-11 h-11 rounded-xl bg-mv-danger-soft border border-mv-danger-border flex items-center justify-center text-mv-danger-fg mx-auto mb-3">
                  <XCircle className="w-5 h-5" />
                </div>
                <h3 className="text-[15px] font-semibold text-mv-fg">
                  {t.disconnectedTitle}
                </h3>
                <p className="text-[12.5px] text-mv-secondary mt-2 leading-relaxed">
                  {disconnectedReason}
                </p>

                {reconnectError && (
                  <div className="mt-3 px-3 py-2 rounded-lg bg-mv-danger-soft border border-mv-danger-border text-[12px] text-mv-danger-fg text-left">
                    {reconnectError}
                  </div>
                )}

                <div className="mt-5 flex flex-col sm:flex-row gap-2.5">
                  <button
                    type="button"
                    disabled={reconnecting}
                    onClick={() => void handleReconnect()}
                    className="flex-1 py-2.5 px-4 rounded-lg mv-btn-primary disabled:opacity-50 text-[13px] font-semibold flex items-center justify-center gap-2 cursor-pointer"
                  >
                    <RefreshCw
                      className={`w-4 h-4 ${
                        reconnecting ? "animate-spin mv-spin-essential" : ""
                      }`}
                    />
                    <span>
                      {reconnecting ? t.reconnectingBtn : t.reconnectBtn}
                    </span>
                  </button>
                  <button
                    type="button"
                    disabled={reconnecting}
                    onClick={() => mvApi.windowClose()}
                    className="py-2.5 px-4 rounded-lg mv-btn-secondary disabled:opacity-50 text-[13px] font-medium cursor-pointer"
                  >
                    {t.closeWindowBtn}
                  </button>
                </div>
              </motion.div>
            </motion.div>
          )}
        </AnimatePresence>
      </div>
    </MotionConfig>
  );
};
