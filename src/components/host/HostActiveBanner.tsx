import React, { useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import {
  Check,
  ClipboardCheck,
  Command,
  Eye,
  EyeOff,
  FolderSync,
  MessageSquare,
  MousePointerClick,
  PhoneOff,
  ShieldAlert,
  SlidersHorizontal,
  Volume2,
} from "lucide-react";
import { APP_TEXT, type AppLang } from "../../lib/i18n";
import { formatPartnerIdDisplay } from "../../lib/tauriBridge";
import type {
  HostPermissions,
  IncomingHostSessionInfo,
} from "../../types/protocol";
import { MV_TRANSITION_MODAL } from "../ui/Primitives";

interface Props {
  sessions: IncomingHostSessionInfo[];
  unreadBySession: Record<string, number>;
  language: AppLang;
  onTogglePauseScreen: (sessionId: string, nextPaused: boolean) => void;
  onUpdateSessionPermissions: (
    sessionId: string,
    permissions: HostPermissions
  ) => void;
  onOpenChat: (sessionId: string) => void;
  onDisconnect: (sessionId: string) => void;
}

export const HostActiveBanner: React.FC<Props> = ({
  sessions,
  unreadBySession,
  language,
  onTogglePauseScreen,
  onUpdateSessionPermissions,
  onOpenChat,
  onDisconnect,
}) => {
  const [openPermsSessionId, setOpenPermsSessionId] = useState<string | null>(
    null
  );
  const t = APP_TEXT[language].hostBanner;
  const permLabels = APP_TEXT[language].home.perms;

  const permRows: Array<[keyof HostPermissions, React.ElementType, string]> = [
    ["allow_input", MousePointerClick, permLabels.allow_input],
    ["allow_file_transfer", FolderSync, permLabels.allow_file_transfer],
    ["allow_clipboard", ClipboardCheck, permLabels.allow_clipboard],
    ["allow_audio", Volume2, permLabels.allow_audio],
    ["allow_system_actions", Command, permLabels.allow_system_actions],
  ];

  return (
    <div className="fixed bottom-4 left-4 z-30 flex flex-col gap-2 max-w-md pointer-events-none">
      <AnimatePresence>
        {sessions.map((s) => {
          const unread = unreadBySession[s.session_id] ?? 0;
          const permsOpen = openPermsSessionId === s.session_id;
          return (
            <motion.div
              key={s.session_id}
              initial={{ opacity: 0, y: 12 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: 8 }}
              transition={MV_TRANSITION_MODAL}
              className="pointer-events-auto rounded-xl mv-surface-floating border-mv-emerald-border overflow-hidden"
            >
              <div className="px-3.5 py-2.5 flex items-center justify-between gap-3">
                <div className="flex items-center gap-2.5 min-w-0">
                  <div className="w-8 h-8 rounded-lg bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center shrink-0">
                    <ShieldAlert className="w-4 h-4 text-mv-emerald-fg" />
                  </div>
                  <div className="min-w-0">
                    <div className="text-[12.5px] font-semibold text-mv-fg truncate">
                      {t.sharingWith(s.viewer_name)}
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
                      setOpenPermsSessionId(permsOpen ? null : s.session_id)
                    }
                    className={`p-1.5 rounded-lg border text-xs transition-colors cursor-pointer ${
                      permsOpen
                        ? "bg-mv-accent-soft text-mv-accent-fg border-mv-accent-border"
                        : "mv-btn-secondary"
                    }`}
                    title={t.permsBtnTooltip}
                  >
                    <SlidersHorizontal className="w-3.5 h-3.5" />
                  </button>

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
                        ? t.resumeScreenTooltip
                        : t.pauseScreenTooltip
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
                    title={t.chatTooltip}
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
                    title={t.disconnectTooltip}
                  >
                    <PhoneOff className="w-3.5 h-3.5" />
                    <span>{t.disconnectBtn}</span>
                  </button>
                </div>
              </div>

              {permsOpen && (
                <div className="px-3.5 py-2.5 border-t border-mv-subtle bg-mv-recessed space-y-2">
                  <div className="text-[11px] font-medium text-mv-secondary">
                    {t.sessionPermsTitle}
                  </div>
                  <div className="grid grid-cols-2 gap-1.5 text-[11.5px]">
                    {permRows.map(([key, Icon, label]) => {
                      const on = s.permissions[key];
                      return (
                        <button
                          key={key}
                          type="button"
                          onClick={() =>
                            onUpdateSessionPermissions(s.session_id, {
                              ...s.permissions,
                              [key]: !on,
                            })
                          }
                          className={`px-2 py-1.5 rounded-lg border flex items-center justify-between gap-1.5 cursor-pointer ${
                            key === "allow_system_actions" ? "col-span-2" : ""
                          } ${
                            on
                              ? "bg-mv-panel border-mv-strong text-mv-fg"
                              : "bg-transparent border-mv-subtle text-mv-muted hover:border-mv-strong"
                          }`}
                        >
                          <span className="flex items-center gap-1.5 truncate">
                            <Icon
                              className={`w-3 h-3 shrink-0 ${
                                on ? "text-mv-accent-fg" : "text-mv-muted"
                              }`}
                            />
                            <span className="truncate font-medium">
                              {label}
                            </span>
                          </span>
                          <span
                            className={`w-3.5 h-3.5 rounded-[3px] border flex items-center justify-center shrink-0 ${
                              on
                                ? "bg-mv-accent border-mv-accent text-white"
                                : "bg-mv-input border-mv-strong"
                            }`}
                          >
                            {on && <Check className="w-2.5 h-2.5 stroke-[3]" />}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}
            </motion.div>
          );
        })}
      </AnimatePresence>
    </div>
  );
};
