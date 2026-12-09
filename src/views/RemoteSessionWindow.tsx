import React, { useEffect, useRef, useState } from "react";
import { AnimatePresence, MotionConfig, motion } from "motion/react";
import { EyeOff, FolderSync, ShieldAlert, XCircle } from "lucide-react";
import { mvApi } from "../lib/tauriBridge";
import { applyThemeDom, MV_TRANSITION_MODAL } from "../components/ui/Primitives";
import { WebCodecsCanvas } from "../components/session/WebCodecsCanvas";
import { FloatingToolbar } from "../components/session/FloatingToolbar";
import { FileTransferDrawer } from "../components/transfer/FileTransferDrawer";
import { ChatWidget } from "../components/chat/ChatWidget";
import type {
  AppSettings,
  ChatTextMessage,
  HostPermissions,
  MonitorDescriptor,
  PerformanceMode,
  QualityPreset,
  SessionTelemetry,
  SpecialSystemAction,
  UiChatMessage,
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
  const [summary, setSummary] = useState<ViewerSessionSummary | null>(null);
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
  const [quality, setQuality] = useState<QualityPreset>("Balanced");
  const [scaleMode, setScaleMode] = useState<"fit" | "original">("fit");
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [viewOnly, setViewOnly] = useState(initialMode === "ViewOnly");
  const [audioMuted, setAudioMuted] = useState(false);
  const [clipboardEnabled, setClipboardEnabled] = useState(true);

  const [chatOpen, setChatOpen] = useState(false);
  const [unreadChat, setUnreadChat] = useState(0);
  const [messages, setMessages] = useState<UiChatMessage[]>([]);

  const [fileDrawerOpen, setFileDrawerOpen] = useState(
    initialMode === "FileTransferOnly"
  );
  const [telemetry, setTelemetry] = useState<SessionTelemetry | null>(null);
  const [hostPaused, setHostPaused] = useState(false);
  const [uacWarning, setUacWarning] = useState(false);
  const [disconnectedReason, setDisconnectedReason] = useState<string | null>(
    null
  );

  useEffect(() => {
    void mvApi
      .getNodeSnapshot()
      .then((snap) => {
        const mode: PerformanceMode =
          snap.settings.performance_mode ?? "balanced";
        setPerfMode(mode);
        applyThemeDom(snap.settings.theme === "light", "solid", mode);
        if (mode === "low_spec" && !userOverrodeQualityRef.current) {
          setQuality("Speed");
          void mvApi.setQuality(sessionId, "Speed", 30);
        }
      })
      .catch(() => {});

    void mvApi
      .getViewerSessionInfo(sessionId)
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
        setPerfMode(nextPerf);
        applyThemeDom(cfg.theme === "light", "solid", nextPerf);
        if (nextPerf === "low_spec" && !userOverrodeQualityRef.current) {
          setQuality("Speed");
          void mvApi.setQuality(sessionId, "Speed", 30);
        }
      }),

      mvApi.subscribeEvent<SessionTelemetry>("viewer:telemetry", (t) => {
        if (t.session_id === sessionId) setTelemetry(t);
      }),

      mvApi.subscribeEvent<{ sessionId: string; packet: ChatTextMessage }>(
        "chat:incoming",
        (ev) => {
          if (ev.sessionId !== sessionId || !ev.packet?.TextMessage) return;
          const m = ev.packet.TextMessage;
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
        if (ev.sessionId !== sessionId) return;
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
        if (ev.sessionId !== sessionId) return;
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
          if (ev.sessionId === sessionId) setHostPaused(ev.paused);
        }
      ),

      mvApi.subscribeEvent<{
        sessionId: string;
        onUac: boolean;
        capturable: boolean;
      }>("viewer:secure-desktop", (ev) => {
        if (ev.sessionId === sessionId) {
          setUacWarning(ev.onUac && !ev.capturable);
        }
      }),

      mvApi.subscribeEvent<{ sessionId: string; reason: string }>(
        "viewer:disconnected",
        (ev) => {
          if (ev.sessionId === sessionId) {
            setDisconnectedReason(ev.reason);
          }
        }
      ),
    ];

    return () => {
      unsubs.forEach((fn) => fn());
    };
  }, [sessionId]);

  const handleSelectMonitor = (idx: number | null) => {
    setSelectedMonitor(idx);
    void mvApi.selectMonitor(sessionId, idx);
  };

  const handleChangeQuality = (q: QualityPreset) => {
    userOverrodeQualityRef.current = true;
    setQuality(q);
    const fps = q === "Speed" ? 30 : 60;
    void mvApi.setQuality(sessionId, q, fps);
  };

  const handleToggleFullscreen = async () => {
    const next = !isFullscreen;
    setIsFullscreen(next);
    await mvApi.windowSetFullscreen(next);
  };

  const handleToggleAudio = () => {
    const next = !audioMuted;
    setAudioMuted(next);
    void mvApi.setAudioMuted(sessionId, next);
  };

  const handleToggleClipboard = () => {
    const next = !clipboardEnabled;
    setClipboardEnabled(next);
    void mvApi.setClipboardSync(sessionId, next);
  };

  const handleSpecialAction = (act: SpecialSystemAction) => {
    if (
      !permissions.allow_input ||
      !permissions.allow_system_actions ||
      viewOnly
    ) {
      return;
    }
    mvApi.sendRemoteInput(sessionId, { SpecialAction: act });
  };

  const handleSendChat = async (text: string) => {
    try {
      const res = await mvApi.sendChat(sessionId, text, false);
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

  const handleDisconnect = async () => {
    await mvApi.disconnectSession(sessionId, false);
    mvApi.windowClose();
  };

  const canControlInput =
    summary?.mode === "RemoteControl" && permissions.allow_input;

  return (
    <MotionConfig reducedMotion={perfMode === "low_spec" ? "always" : "user"}>
      <div className="relative w-screen h-screen bg-[#080a0f] text-mv-fg flex flex-col overflow-hidden select-none">
        {summary && (
          <FloatingToolbar
            hostname={summary.host_info.hostname}
            fingerprint={summary.session_fingerprint}
            performanceMode={perfMode}
            monitors={monitors}
            selectedMonitor={selectedMonitor}
            onSelectMonitor={handleSelectMonitor}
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
            onDisconnect={() => void handleDisconnect()}
          />
        )}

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
                Máy đối tác đang hiển thị hộp thoại Windows UAC. Để tương tác UAC, đối tác cần bật{" "}
                <strong>Dịch vụ UAC MinViewer</strong>.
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
              className="absolute inset-0 z-20 bg-[#0b0d11]/95 flex flex-col items-center justify-center gap-3 text-center p-6"
            >
              <div className="w-12 h-12 rounded-xl bg-mv-amber-soft border border-mv-amber-border flex items-center justify-center text-mv-amber-fg">
                <EyeOff className="w-6 h-6" />
              </div>
              <h3 className="text-[15px] font-semibold text-mv-fg">
                Đối tác đang tạm che màn hình riêng tư
              </h3>
              <p className="text-[12.5px] text-mv-secondary max-w-sm leading-relaxed">
                Hình ảnh sẽ tự động hiển thị trở lại khi chủ máy tiếp tục chia sẻ. Bạn vẫn có thể trò chuyện hoặc truyền tệp tin.
              </p>
            </motion.div>
          )}
        </AnimatePresence>

        {summary && summary.mode !== "FileTransferOnly" ? (
          <WebCodecsCanvas
            sessionId={sessionId}
            viewOnly={viewOnly}
            scaleMode={scaleMode}
            selectedMonitor={selectedMonitor}
            audioMuted={audioMuted}
            performanceMode={perfMode}
          />
        ) : (
          <div className="flex-1 mv-window-shell flex flex-col items-center justify-center gap-3 text-mv-fg text-sm">
            <div className="w-12 h-12 rounded-xl bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center text-mv-emerald-fg">
              <FolderSync className="w-6 h-6" />
            </div>
            <span className="font-semibold text-[14px]">
              Phiên kết nối đang ở chế độ Chỉ Truyền Tệp Tin
            </span>
            {!fileDrawerOpen && (
              <button
                type="button"
                onClick={() => setFileDrawerOpen(true)}
                className="mt-1 px-4 py-2 rounded-lg mv-btn-primary text-[12.5px] font-medium cursor-pointer"
              >
                Mở lại Trình Quản lý & Truyền Tệp
              </button>
            )}
          </div>
        )}

        <FileTransferDrawer
          open={fileDrawerOpen}
          sessionId={sessionId}
          remoteHostname={summary?.host_info.hostname ?? "Đối tác"}
          onClose={() => setFileDrawerOpen(false)}
        />

        <ChatWidget
          open={chatOpen}
          peerName={summary?.host_info.hostname ?? "Đối tác"}
          messages={messages}
          onSend={(t) => void handleSendChat(t)}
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
                  Phiên kết nối đã kết thúc
                </h3>
                <p className="text-[12.5px] text-mv-secondary mt-2 leading-relaxed">
                  {disconnectedReason}
                </p>
                <button
                  type="button"
                  onClick={() => mvApi.windowClose()}
                  className="mt-5 w-full py-2.5 rounded-lg mv-btn-primary text-[13px] font-semibold cursor-pointer"
                >
                  Đóng cửa sổ phiên
                </button>
              </motion.div>
            </motion.div>
          )}
        </AnimatePresence>
      </div>
    </MotionConfig>
  );
};
