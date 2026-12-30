import React, { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { Lock, MessageSquare, Send, X } from "lucide-react";
import { APP_TEXT, type AppLang } from "../../lib/i18n";
import type { UiChatMessage } from "../../types/protocol";
import { MV_TRANSITION_MODAL, StatusDot } from "../ui/Primitives";

interface Props {
  open: boolean;
  peerName: string;
  language?: AppLang;
  messages: UiChatMessage[];
  peerTyping?: boolean;
  onTypingChange?: (typing: boolean) => void;
  onSend: (text: string) => void;
  onClose: () => void;
}

export const ChatWidget: React.FC<Props> = ({
  open,
  peerName,
  language = "vi",
  messages,
  peerTyping = false,
  onTypingChange,
  onSend,
  onClose,
}) => {
  const [draft, setDraft] = useState("");
  const bottomRef = useRef<HTMLDivElement | null>(null);
  const typingSentRef = useRef(false);
  const idleTimerRef = useRef<number | null>(null);
  const onTypingRef = useRef(onTypingChange);
  onTypingRef.current = onTypingChange;

  const t = APP_TEXT[language].chat;

  const clearTypingState = () => {
    if (idleTimerRef.current !== null) {
      window.clearTimeout(idleTimerRef.current);
      idleTimerRef.current = null;
    }
    if (typingSentRef.current) {
      typingSentRef.current = false;
      onTypingRef.current?.(false);
    }
  };

  useEffect(() => {
    if (open) {
      bottomRef.current?.scrollIntoView({ behavior: "auto" });
    } else {
      clearTypingState();
    }
  }, [open, messages.length, peerTyping]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  useEffect(() => {
    return () => {
      clearTypingState();
    };
  }, []);

  const handleDraftChange = (nextVal: string) => {
    setDraft(nextVal);
    if (!onTypingRef.current) return;

    if (nextVal.trim().length === 0) {
      clearTypingState();
      return;
    }

    if (!typingSentRef.current) {
      typingSentRef.current = true;
      onTypingRef.current(true);
    }
    if (idleTimerRef.current !== null) {
      window.clearTimeout(idleTimerRef.current);
    }
    idleTimerRef.current = window.setTimeout(() => {
      idleTimerRef.current = null;
      if (typingSentRef.current) {
        typingSentRef.current = false;
        onTypingRef.current?.(false);
      }
    }, 2200);
  };

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = draft.trim();
    if (!trimmed) return;
    clearTypingState();
    onSend(trimmed);
    setDraft("");
  };

  return (
    <AnimatePresence>
      {open && (
        <motion.div
          key="chat-widget"
          initial={{ opacity: 0, y: 12 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0, y: 8 }}
          transition={MV_TRANSITION_MODAL}
          className="fixed right-4 bottom-4 z-40 w-80 sm:w-[356px] h-[432px] rounded-xl mv-surface-floating flex flex-col overflow-hidden"
        >
          <div className="px-4 py-3 bg-mv-elevated border-b border-mv-subtle flex items-center justify-between">
            <div className="flex items-center gap-2.5 min-w-0">
              <StatusDot color="emerald" size="sm" />
              <div className="truncate">
                <div className="text-[13px] font-semibold text-mv-fg truncate">
                  {t.title(peerName)}
                </div>
                <div className="text-[11px] font-mono text-mv-secondary flex items-center gap-1">
                  <Lock className="w-2.5 h-2.5 text-mv-emerald-fg" />
                  <span>{t.e2eeSub}</span>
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

          <div className="flex-1 overflow-y-auto p-3.5 space-y-2.5 bg-mv-recessed">
            {messages.length === 0 && !peerTyping ? (
              <div className="h-full flex flex-col items-center justify-center text-center px-4 text-mv-secondary text-[12.5px]">
                <div className="w-9 h-9 rounded-lg bg-mv-panel border border-mv-subtle flex items-center justify-center mb-2.5 text-mv-accent-fg">
                  <MessageSquare className="w-4 h-4" />
                </div>
                <p className="font-semibold text-mv-fg">{t.emptyTitle}</p>
                <p className="text-[11.5px] text-mv-muted mt-1 leading-relaxed">
                  {t.emptyDesc}
                </p>
              </div>
            ) : (
              <>
                {messages.map((m) => (
                  <div
                    key={m.id}
                    className={`flex flex-col ${
                      m.isMine ? "items-end" : "items-start"
                    }`}
                  >
                    <span className="text-[10.5px] font-mono text-mv-muted mb-0.5 px-1">
                      {m.isMine ? t.you : m.senderName} •{" "}
                      {new Date(m.sentUnixMs).toLocaleTimeString(
                        APP_TEXT[language].locale,
                        {
                          hour: "2-digit",
                          minute: "2-digit",
                        }
                      )}
                    </span>
                    <div
                      className={`max-w-[84%] px-3 py-2 rounded-xl text-[12.5px] leading-relaxed break-words ${
                        m.isMine
                          ? "bg-mv-accent text-white rounded-br-sm"
                          : "bg-mv-panel text-mv-fg border border-mv-subtle rounded-bl-sm"
                      }`}
                    >
                      {m.body}
                    </div>
                  </div>
                ))}

                {peerTyping && (
                  <div className="flex items-center gap-2 px-2 py-1 text-[11.5px] text-mv-secondary">
                    <span className="inline-flex items-center gap-0.5">
                      <span className="w-1.5 h-1.5 rounded-full bg-mv-accent animate-pulse" />
                      <span className="w-1.5 h-1.5 rounded-full bg-mv-accent/70 animate-pulse" />
                      <span className="w-1.5 h-1.5 rounded-full bg-mv-accent/45 animate-pulse" />
                    </span>
                    <span className="italic truncate">
                      {t.typing(peerName)}
                    </span>
                  </div>
                )}
              </>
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
              onChange={(e) => handleDraftChange(e.target.value)}
              placeholder={t.placeholder}
              className="flex-1 mv-input rounded-lg px-3 py-1.5 text-[12.5px] text-mv-fg placeholder:text-mv-muted"
            />
            <button
              type="submit"
              disabled={!draft.trim()}
              className="p-2 rounded-lg mv-btn-primary disabled:opacity-40 cursor-pointer"
              title={t.sendTooltip}
            >
              <Send className="w-3.5 h-3.5" />
            </button>
          </form>
        </motion.div>
      )}
    </AnimatePresence>
  );
};
