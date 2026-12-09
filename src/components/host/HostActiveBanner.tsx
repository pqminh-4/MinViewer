import React from "react";
import { AnimatePresence, motion } from "motion/react";
import {
  Eye,
  EyeOff,
  MessageSquare,
  PhoneOff,
  ShieldAlert,
} from "lucide-react";
import { formatPartnerIdDisplay } from "../../lib/tauriBridge";
import type { IncomingHostSessionInfo } from "../../types/protocol";
import { MV_TRANSITION_MODAL } from "../ui/Primitives";

interface Props {
  sessions: IncomingHostSessionInfo[];
  unreadBySession: Record<string, number>;
  onTogglePauseScreen: (sessionId: string, nextPaused: boolean) => void;
  onOpenChat: (sessionId: string) => void;
  onDisconnect: (sessionId: string) => void;
}

export const HostActiveBanner: React.FC<Props> = ({
  sessions,
  unreadBySession,
  onTogglePauseScreen,
  onOpenChat,
  onDisconnect,
}) => {
  return (
    <div className="fixed bottom-4 left-4 z-30 flex flex-col gap-2 max-w-md pointer-events-none">
      <AnimatePresence>
        {sessions.map((s) => {
          const unread = unreadBySession[s.session_id] ?? 0;
          return (
            <motion.div
              key={s.session_id}
              initial={{ opacity: 0, y: 12 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: 8 }}
              transition={MV_TRANSITION_MODAL}
              className="pointer-events-auto px-3.5 py-2.5 rounded-xl mv-surface-floating border-mv-emerald-border flex items-center justify-between gap-3"
            >
              <div className="flex items-center gap-2.5 min-w-0">
                <div className="w-8 h-8 rounded-lg bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center shrink-0">
                  <ShieldAlert className="w-4 h-4 text-mv-emerald-fg" />
                </div>
                <div className="min-w-0">
                  <div className="text-[12.5px] font-semibold text-mv-fg truncate">
                    Đang chia sẻ với {s.viewer_name}
                  </div>
                  <div className="text-[11px] font-mono text-mv-secondary tabular-nums">
                    {formatPartnerIdDisplay(s.viewer_partner_id)} •{" "}
                    {s.session_fingerprint}
                  </div>
                </div>
              </div>

              <div className="flex items-center gap-1.5 shrink-0">
                <button
                  type="button"
                  onClick={() =>
                    onTogglePauseScreen(s.session_id, !s.paused_screen)
                  }
                  className={`p-1.5 rounded-lg border text-xs transition-colors cursor-pointer ${
                    s.paused_screen
                      ? "bg-mv-amber-soft text-mv-amber-fg border-mv-amber-border"
                      : "mv-btn-secondary"
                  }`}
                  title={
                    s.paused_screen
                      ? "Tiếp tục chia sẻ màn hình"
                      : "Tạm che màn hình của bạn (Chế độ riêng tư)"
                  }
                >
                  {s.paused_screen ? (
                    <EyeOff className="w-3.5 h-3.5" />
                  ) : (
                    <Eye className="w-3.5 h-3.5" />
                  )}
                </button>

                <button
                  type="button"
                  onClick={() => onOpenChat(s.session_id)}
                  className="relative p-1.5 rounded-lg mv-btn-secondary text-mv-accent-fg cursor-pointer"
                  title="Mở cửa sổ Chat với người điều khiển"
                >
                  <MessageSquare className="w-3.5 h-3.5" />
                  {unread > 0 && (
                    <span className="absolute -top-1 -right-1 min-w-[15px] h-3.5 px-1 rounded-full bg-mv-danger text-[9.5px] font-bold text-white flex items-center justify-center">
                      {unread}
                    </span>
                  )}
                </button>

                <button
                  type="button"
                  onClick={() => onDisconnect(s.session_id)}
                  className="px-2.5 py-1.5 rounded-lg bg-mv-danger hover:bg-mv-danger-hover text-[12px] font-medium text-white flex items-center gap-1 transition-colors cursor-pointer"
                  title="Ngắt kết nối ngay lập tức"
                >
                  <PhoneOff className="w-3.5 h-3.5" />
                  <span>Ngắt</span>
                </button>
              </div>
            </motion.div>
          );
        })}
      </AnimatePresence>
    </div>
  );
};
