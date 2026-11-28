import React, { useEffect, useRef, useState } from "react";
import { Lock, MessageSquare, Send, X } from "lucide-react";
import type { UiChatMessage } from "../../types/protocol";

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

  if (!open) return null;

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = draft.trim();
    if (!trimmed) return;
    onSend(trimmed);
    setDraft("");
  };

  return (
    <div className="fixed right-4 bottom-4 z-40 w-80 sm:w-[348px] h-[420px] rounded-xl bg-mv-panel/95 backdrop-blur-xl border border-mv-strong shadow-2xl flex flex-col overflow-hidden">
      <div className="px-3.5 py-2.5 bg-mv-elevated border-b border-mv-subtle flex items-center justify-between">
        <div className="flex items-center gap-2.5 min-w-0">
          <span className="w-2 h-2 rounded-full bg-emerald-400 shrink-0" />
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
          className="p-1 rounded-md text-mv-secondary hover:text-mv-fg hover:bg-mv-hover transition-colors cursor-pointer"
        >
          <X className="w-4 h-4" />
        </button>
      </div>

      <div className="flex-1 overflow-y-auto p-3.5 space-y-2.5 bg-mv-canvas/60">
        {messages.length === 0 ? (
          <div className="h-full flex flex-col items-center justify-center text-center px-4 text-mv-secondary text-xs">
            <div className="w-9 h-9 rounded-lg bg-mv-elevated border border-mv-subtle flex items-center justify-center mb-2 text-mv-muted">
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
            <div
              key={m.id}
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
                className={`max-w-[84%] px-3 py-2 rounded-xl text-xs leading-relaxed break-words ${
                  m.isMine
                    ? "bg-mv-accent text-white rounded-br-xs"
                    : "bg-mv-elevated text-mv-fg border border-mv-subtle rounded-bl-xs"
                }`}
              >
                {m.body}
              </div>
            </div>
          ))
        )}
        <div ref={bottomRef} />
      </div>

      <form
        onSubmit={submit}
        className="p-2.5 border-t border-mv-subtle bg-mv-panel flex items-center gap-2"
      >
        <input
          type="text"
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          placeholder="Nhập tin nhắn P2P..."
          className="flex-1 bg-mv-input border border-mv-strong rounded-lg px-3 py-1.5 text-xs text-mv-fg placeholder:text-mv-muted focus:outline-none focus:border-mv-accent"
        />
        <button
          type="submit"
          disabled={!draft.trim()}
          className="p-2 rounded-lg bg-mv-accent hover:bg-mv-accent-hover disabled:opacity-40 text-white transition-colors cursor-pointer"
          title="Gửi tin nhắn"
        >
          <Send className="w-3.5 h-3.5" />
        </button>
      </form>
    </div>
  );
};
