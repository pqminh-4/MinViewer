import React, { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Lock, MessageSquare, Send, X } from "lucide-react";
import type { UiChatMessage } from "../../types/protocol";
import { MV_SPRING_SMOOTH, StatusDot } from "../ui/Primitives";

interface Props {
  open: boolean;
  peerName: string;
  messages: UiChatMessage[];
  onSend: (text: string) => void;
  onClose: () => void;
}

export const ChatWidget: React.FC<Props> = ({
  open,
  peerName,
  messages,
  onSend,
  onClose,
}) => {
  const [draft, setDraft] = useState("");
  const bottomRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (open) {
      bottomRef.current?.scrollIntoView({ behavior: "smooth" });
    }
  }, [open, messages.length]);

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = draft.trim();
    if (!trimmed) return;
    onSend(trimmed);
    setDraft("");
  };

  return (
    <AnimatePresence>
      {open && (
        <motion.div
          key="chat-widget"
          initial={{ opacity: 0, y: 18, scale: 0.95 }}
          animate={{ opacity: 1, y: 0, scale: 1 }}
          exit={{ opacity: 0, y: 14, scale: 0.96 }}
          transition={MV_SPRING_SMOOTH}
          className="fixed right-4 bottom-4 z-40 w-80 sm:w-[356px] h-[432px] rounded-2xl mv-glass-floating flex flex-col overflow-hidden"
        >
          <div className="px-3.5 py-2.5 bg-mv-elevated/80 border-b border-mv-subtle mv-aurora-divider flex items-center justify-between">
            <div className="flex items-center gap-2.5 min-w-0">
              <StatusDot color="emerald" pulse size="sm" />
              <div className="truncate">
                <div className="text-xs font-bold text-mv-fg truncate">
                  Trò chuyện với {peerName}
                </div>
                <div className="text-[10.5px] font-mono text-mv-secondary flex items-center gap-1">
                  <Lock className="w-2.5 h-2.5 text-mv-emerald-fg" />
                  <span>Mã hóa đầu-cuối P2P (SPAKE2)</span>
                </div>
              </div>
            </div>
            <button
              type="button"
              onClick={onClose}
              className="p-1.5 rounded-lg text-mv-secondary hover:text-mv-fg hover:bg-mv-hover transition-colors cursor-pointer"
            >
              <X className="w-4 h-4" />
            </button>
          </div>

          <div className="flex-1 overflow-y-auto p-3.5 space-y-2.5 bg-mv-recessed/55">
            {messages.length === 0 ? (
              <div className="h-full flex flex-col items-center justify-center text-center px-4 text-mv-secondary text-xs">
                <div className="w-10 h-10 rounded-xl bg-mv-elevated border border-mv-subtle flex items-center justify-center mb-2.5 text-mv-accent-fg shadow-[inset_0_1px_0_var(--mv-specular-top)]">
                  <MessageSquare className="w-4.5 h-4.5" />
                </div>
                <p className="font-semibold text-mv-fg">
                  Kênh trò chuyện P2P đã sẵn sàng
                </p>
                <p className="text-[11px] text-mv-muted mt-1">
                  Tin nhắn được truyền trực tiếp qua luồng QUIC mã hóa mà không lưu trên bất kỳ máy chủ nào.
                </p>
              </div>
            ) : (
              messages.map((m) => (
                <motion.div
                  key={m.id}
                  initial={{ opacity: 0, y: 6 }}
                  animate={{ opacity: 1, y: 0 }}
                  transition={{ duration: 0.16 }}
                  className={`flex flex-col ${
                    m.isMine ? "items-end" : "items-start"
                  }`}
                >
                  <span className="text-[10px] font-mono text-mv-muted mb-0.5 px-1">
                    {m.isMine ? "Bạn" : m.senderName} •{" "}
                    {new Date(m.sentUnixMs).toLocaleTimeString("vi-VN", {
                      hour: "2-digit",
                      minute: "2-digit",
                    })}
                  </span>
                  <div
                    className={`max-w-[84%] px-3 py-2 rounded-2xl text-xs leading-relaxed break-words ${
                      m.isMine
                        ? "bg-gradient-to-br from-indigo-500 via-blue-500 to-sky-500 text-white rounded-br-sm shadow-[inset_0_1px_0_rgba(255,255,255,0.28),0_4px_14px_-4px_rgba(79,70,229,0.55)]"
                        : "bg-mv-elevated/90 text-mv-fg border border-mv-subtle rounded-bl-sm shadow-[inset_0_1px_0_var(--mv-specular-top)]"
                    }`}
                  >
                    {m.body}
                  </div>
                </motion.div>
              ))
            )}
            <div ref={bottomRef} />
          </div>

          <form
            onSubmit={submit}
            className="p-2.5 border-t border-mv-subtle bg-mv-panel/80 flex items-center gap-2"
          >
            <input
              type="text"
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              placeholder="Nhập tin nhắn P2P..."
              className="flex-1 mv-input-glass rounded-xl px-3 py-1.5 text-xs text-mv-fg placeholder:text-mv-muted"
            />
            <button
              type="submit"
              disabled={!draft.trim()}
              className="p-2 rounded-xl mv-btn-aurora disabled:opacity-40 cursor-pointer"
              title="Gửi tin nhắn"
            >
              <Send className="w-3.5 h-3.5" />
            </button>
          </form>
        </motion.div>
      )}
    </AnimatePresence>
  );
};
