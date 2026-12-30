import React, { useMemo, useState } from "react";
import {
  Activity,
  AlertCircle,
  AlertTriangle,
  ArrowRight,
  ArrowUpCircle,
  BookUser,
  Check,
  CheckCircle2,
  Cpu,
  Download,
  Eye,
  EyeOff,
  FolderSync,
  Gauge,
  Globe,
  KeyRound,
  Laptop,
  Layers,
  Lock,
  Moon,
  Palette,
  PanelBottomClose,
  Pencil,
  Plus,
  Power,
  RefreshCw,
  Rocket,
  Search,
  Shield,
  ShieldCheck,
  Sparkles,
  Star,
  Sun,
  Trash2,
  Wifi,
  Zap,
} from "lucide-react";
import { APP_TEXT, type AppLang } from "../../lib/i18n";
import { formatPartnerIdDisplay, mvApi } from "../../lib/tauriBridge";
import type {
  AppSettings,
  BackdropMaterial,
  NodeStatusSnapshot,
  PerformanceMode,
  SessionMode,
  UpdaterUiSnapshot,
} from "../../types/protocol";
import {
  SegmentedControl,
  StatusDot,
  StudioBadge,
  StudioCard,
  ToggleSwitch,
} from "../ui/Primitives";

interface ContactsTabProps {
  snapshot: NodeStatusSnapshot | null;
  language: AppLang;
  onUpdateSavedPeers: (peers: AppSettings["saved_peers"]) => void;
  onQuickConnect: (partnerId: string, mode?: SessionMode) => void;
}

export const ContactsTab: React.FC<ContactsTabProps> = ({
  snapshot,
  language,
  onUpdateSavedPeers,
  onQuickConnect,
}) => {
  const [filter, setFilter] = useState<"all" | "fav">("all");
  const [query, setQuery] = useState("");
  const [peerModal, setPeerModal] = useState<{
    mode: "add" | "edit";
    partnerId: string;
    alias: string;
    error: string | null;
  } | null>(null);
  const allPeers = snapshot?.settings.saved_peers ?? [];
  const favCount = allPeers.filter((p) => p.is_favorite).length;
  const t = APP_TEXT[language].contacts;

  const visiblePeers = useMemo(() => {
    const base =
      filter === "fav" ? allPeers.filter((p) => p.is_favorite) : allPeers;
    const q = query.trim().toLowerCase();
    if (!q) return base;
    const digitsQ = q.replace(/\s+/g, "");
    return base.filter(
      (p) =>
        p.alias.toLowerCase().includes(q) ||
        p.hostname.toLowerCase().includes(q) ||
        p.partner_id.includes(digitsQ)
    );
  }, [allPeers, filter, query]);

  const handleSavePeerModal = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!peerModal) return;
    const digits = peerModal.partnerId.replace(/\D/g, "");
    if (digits.length !== 9) {
      setPeerModal({ ...peerModal, error: t.errInvalidPeerId });
      return;
    }
    try {
      const updated = await mvApi.upsertSavedPeer(
        digits,
        peerModal.alias.trim() || formatPartnerIdDisplay(digits)
      );
      onUpdateSavedPeers(updated);
      setPeerModal(null);
    } catch (err) {
      setPeerModal({ ...peerModal, error: String(err) });
    }
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-[19px] font-semibold tracking-[-0.02em] text-mv-fg">
            {t.heading}
          </h1>
          <p className="text-[12.5px] text-mv-secondary mt-0.5">{t.sub}</p>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() =>
              setPeerModal({
                mode: "add",
                partnerId: "",
                alias: "",
                error: null,
              })
            }
            className="px-3 py-1.5 rounded-lg mv-btn-primary text-[12px] font-medium flex items-center gap-1.5 cursor-pointer"
          >
            <Plus className="w-3.5 h-3.5" />
            <span>{t.addBtn}</span>
          </button>

          <SegmentedControl
            size="xs"
            value={filter}
            onChange={setFilter}
            options={[
              { value: "all", label: t.all(allPeers.length) },
              { value: "fav", label: t.fav(favCount) },
            ]}
          />
        </div>
      </div>

      {allPeers.length > 0 && (
        <div className="relative max-w-sm">
          <Search className="w-4 h-4 text-mv-muted absolute left-3 top-1/2 -translate-y-1/2" />
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t.searchPlaceholder}
            className="w-full pl-9 pr-3 py-2 rounded-lg mv-input text-[12.5px] text-mv-fg placeholder:text-mv-muted"
          />
        </div>
      )}

      {visiblePeers.length === 0 ? (
        <StudioCard className="rounded-xl p-10 text-center">
          <div className="w-10 h-10 rounded-lg bg-mv-recessed border border-mv-subtle flex items-center justify-center mx-auto mb-3 text-mv-secondary">
            <BookUser className="w-5 h-5" />
          </div>
          <div className="text-[13.5px] font-semibold text-mv-fg">
            {query.trim()
              ? t.emptySearchTitle
              : filter === "fav"
              ? t.emptyFavTitle
              : t.emptyAllTitle}
          </div>
          <p className="text-[12.5px] text-mv-secondary mt-1 max-w-md mx-auto">
            {query.trim() ? t.emptySearchDesc : t.emptyAllDesc}
          </p>
        </StudioCard>
      ) : (
        <div className="grid grid-cols-1 md:grid-cols-2 gap-3.5">
          {visiblePeers.map((peer) => (
            <StudioCard
              key={peer.partner_id}
              interactive
              className="rounded-xl p-4 flex items-center justify-between gap-3"
            >
              <div className="flex items-center gap-3 min-w-0">
                <div className="w-9 h-9 rounded-lg bg-mv-recessed border border-mv-subtle flex items-center justify-center shrink-0">
                  <Laptop className="w-4 h-4 text-mv-accent-fg" />
                </div>
                <div className="min-w-0">
                  <div className="text-[13px] font-semibold text-mv-fg truncate">
                    {peer.alias || peer.hostname}
                  </div>
                  <div className="flex items-center gap-2 mt-0.5 text-[11.5px] text-mv-secondary">
                    <span className="font-mono font-medium text-mv-accent-fg tabular-nums">
                      {formatPartnerIdDisplay(peer.partner_id)}
                    </span>
                    {peer.last_connected_unix_ms > 0 && (
                      <>
                        <span className="text-mv-muted">•</span>
                        <span className="truncate text-mv-muted">
                          {new Date(
                            peer.last_connected_unix_ms
                          ).toLocaleDateString(APP_TEXT[language].locale)}
                        </span>
                      </>
                    )}
                  </div>
                </div>
              </div>

              <div className="flex items-center gap-1 shrink-0">
                <button
                  type="button"
                  onClick={() =>
                    setPeerModal({
                      mode: "edit",
                      partnerId: formatPartnerIdDisplay(peer.partner_id),
                      alias: peer.alias || peer.hostname,
                      error: null,
                    })
                  }
                  className="p-1.5 rounded-lg text-mv-muted hover:text-mv-fg hover:bg-mv-hover transition-colors cursor-pointer"
                  title={t.editAliasTooltip}
                >
                  <Pencil className="w-3.5 h-3.5" />
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    const updated = await mvApi.toggleFavoritePeer(
                      peer.partner_id
                    );
                    onUpdateSavedPeers(updated);
                  }}
                  className={`p-1.5 rounded-lg border transition-colors cursor-pointer ${
                    peer.is_favorite
                      ? "text-mv-amber-fg bg-mv-amber-soft border-mv-amber-border"
                      : "text-mv-muted border-transparent hover:bg-mv-hover hover:text-mv-fg"
                  }`}
                  title={t.favoriteTooltip}
                >
                  <Star
                    className={`w-3.5 h-3.5 ${
                      peer.is_favorite ? "fill-current" : ""
                    }`}
                  />
                </button>
                <button
                  type="button"
                  onClick={async () => {
                    const updated = await mvApi.removeSavedPeer(peer.partner_id);
                    onUpdateSavedPeers(updated);
                  }}
                  className="p-1.5 rounded-lg text-mv-muted hover:text-mv-danger-fg hover:bg-mv-danger-soft transition-colors cursor-pointer"
                  title={t.removeTooltip}
                >
                  <Trash2 className="w-3.5 h-3.5" />
                </button>
                <button
                  type="button"
                  onClick={() => onQuickConnect(peer.partner_id)}
                  className="ml-1 px-3 py-1.5 rounded-lg mv-btn-primary text-[12px] font-medium flex items-center gap-1 cursor-pointer"
                >
                  <span>{t.connectBtn}</span>
                  <ArrowRight className="w-3 h-3" />
                </button>
              </div>
            </StudioCard>
          ))}
        </div>
      )}

      {/* Modal Thêm thiết bị / Đổi tên gợi nhớ Danh bạ (P2-09) */}
      {peerModal && (
        <div className="fixed inset-0 z-50 mv-modal-backdrop flex items-center justify-center p-4">
          <form
            onSubmit={(e) => void handleSavePeerModal(e)}
            className="w-full max-w-md rounded-xl mv-surface-floating p-5 space-y-4"
          >
            <h3 className="text-[14.5px] font-semibold text-mv-fg">
              {peerModal.mode === "add" ? t.addModalTitle : t.editModalTitle}
            </h3>

            <div className="space-y-3">
              <div>
                <label className="block text-[12px] font-medium text-mv-secondary mb-1">
                  {APP_TEXT[language].home.partnerIdLabel}
                </label>
                <input
                  type="text"
                  inputMode="numeric"
                  disabled={peerModal.mode === "edit"}
                  value={peerModal.partnerId}
                  onChange={(e) =>
                    setPeerModal({
                      ...peerModal,
                      partnerId: formatPartnerIdDisplay(e.target.value),
                      error: null,
                    })
                  }
                  placeholder="842 915 307"
                  className="w-full px-3 py-2 rounded-lg mv-input font-mono text-[14px] text-mv-fg disabled:opacity-60"
                />
              </div>

              <div>
                <label className="block text-[12px] font-medium text-mv-secondary mb-1">
                  {t.aliasLabel}
                </label>
                <input
                  autoFocus
                  type="text"
                  value={peerModal.alias}
                  onChange={(e) =>
                    setPeerModal({
                      ...peerModal,
                      alias: e.target.value,
                      error: null,
                    })
                  }
                  placeholder={t.aliasPlaceholder}
                  className="w-full px-3 py-2 rounded-lg mv-input text-[13px] text-mv-fg"
                />
              </div>

              {peerModal.error && (
                <div className="px-3 py-2 rounded-lg bg-mv-danger-soft border border-mv-danger-border text-[12px] text-mv-danger-fg">
                  {peerModal.error}
                </div>
              )}
            </div>

            <div className="flex items-center justify-end gap-2 pt-1">
              <button
                type="button"
                onClick={() => setPeerModal(null)}
                className="px-3.5 py-1.5 rounded-lg mv-btn-secondary text-[12.5px] font-medium cursor-pointer"
              >
                {t.cancelBtn}
              </button>
              <button
                type="submit"
                className="px-4 py-1.5 rounded-lg mv-btn-primary text-[12.5px] font-semibold cursor-pointer"
              >
                {t.savePeerBtn}
              </button>
            </div>
          </form>
        </div>
      )}
    </div>
  );
};

interface QuickTransferTabProps {
  language: AppLang;
  targetIdInput: string;
  onChangeTargetId: (val: string) => void;
  targetPassword: string;
  onChangePassword: (val: string) => void;
  isChecksumValid: boolean;
  rawDigitsLength: number;
  connecting: boolean;
  connectError: string | null;
  onSubmitFileTransfer: () => void;
}

export const QuickTransferTab: React.FC<QuickTransferTabProps> = ({
  language,
  targetIdInput,
  onChangeTargetId,
  targetPassword,
  onChangePassword,
  isChecksumValid,
  rawDigitsLength,
  connecting,
  connectError,
  onSubmitFileTransfer,
}) => {
  const [revealPw, setRevealPw] = useState(false);
  const t = APP_TEXT[language].quickTransfer;
  const h = APP_TEXT[language].home;

  return (
    <div className="space-y-5">
      <div>
        <h1 className="text-[19px] font-semibold tracking-[-0.02em] text-mv-fg">
          {t.heading}
        </h1>
        <p className="text-[12.5px] text-mv-secondary mt-0.5">{t.sub}</p>
      </div>

      <StudioCard className="rounded-xl p-6 max-w-lg space-y-4">
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="w-8 h-8 rounded-lg bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center shrink-0">
              <FolderSync className="w-4 h-4 text-mv-emerald-fg" />
            </div>
            <h2 className="text-[14.5px] font-semibold text-mv-fg">
              {t.cardTitle}
            </h2>
          </div>
          <StudioBadge tone="emerald" mono>
            BLAKE3 Resume
          </StudioBadge>
        </div>

        <form
          onSubmit={(e) => {
            e.preventDefault();
            onSubmitFileTransfer();
          }}
          className="space-y-4 pt-1"
        >
          <div>
            <label
              htmlFor="ft-id-input"
              className="block text-[12px] font-medium text-mv-secondary mb-1.5"
            >
              {h.partnerIdLabel}
            </label>
            <div className="relative">
              <input
                id="ft-id-input"
                type="text"
                inputMode="numeric"
                value={targetIdInput}
                onChange={(e) =>
                  onChangeTargetId(formatPartnerIdDisplay(e.target.value))
                }
                placeholder="842 915 307"
                className="w-full pl-3.5 pr-10 py-2.5 rounded-lg mv-input text-[18px] font-semibold tracking-[0.06em] font-mono tabular-nums text-mv-fg placeholder:text-mv-muted/45"
              />
              {rawDigitsLength === 9 && (
                <span className="absolute right-3 top-1/2 -translate-y-1/2">
                  {isChecksumValid ? (
                    <CheckCircle2 className="w-4 h-4 text-mv-emerald-fg" />
                  ) : (
                    <AlertCircle className="w-4 h-4 text-mv-danger-fg" />
                  )}
                </span>
              )}
            </div>
          </div>

          <div>
            <label
              htmlFor="ft-pw-input"
              className="block text-[12px] font-medium text-mv-secondary mb-1.5"
            >
              {h.partnerPwLabel}
            </label>
            <div className="relative">
              <KeyRound className="w-4 h-4 text-mv-muted absolute left-3 top-1/2 -translate-y-1/2" />
              <input
                id="ft-pw-input"
                type={revealPw ? "text" : "password"}
                value={targetPassword}
                onChange={(e) => onChangePassword(e.target.value)}
                placeholder={h.partnerPwPlaceholder}
                className="w-full pl-9 pr-9 py-2.5 rounded-lg mv-input text-[13px] font-mono text-mv-fg placeholder:text-mv-muted/60"
              />
              <button
                type="button"
                onClick={() => setRevealPw((v) => !v)}
                className="absolute right-2.5 top-1/2 -translate-y-1/2 p-1 rounded text-mv-muted hover:text-mv-fg cursor-pointer"
                title={revealPw ? h.hidePassword : h.showPassword}
              >
                {revealPw ? (
                  <EyeOff className="w-3.5 h-3.5" />
                ) : (
                  <Eye className="w-3.5 h-3.5" />
                )}
              </button>
            </div>
          </div>

          {connectError && (
            <div className="px-3 py-2 rounded-lg bg-mv-danger-soft border border-mv-danger-border text-[12px] text-mv-danger-fg">
              {connectError}
            </div>
          )}

          <button
            type="submit"
            disabled={connecting}
            className="w-full py-2.5 rounded-lg mv-btn-primary disabled:opacity-50 text-[13px] font-semibold flex items-center justify-center gap-2 cursor-pointer"
          >
            {connecting ? (
              <>
                <RefreshCw className="w-4 h-4 animate-spin mv-spin-essential" />
                <span>{t.connectingBtn}</span>
              </>
            ) : (
              <>
                <span>{t.openBtn}</span>
                <ArrowRight className="w-4 h-4" />
              </>
            )}
          </button>
        </form>

        <div className="pt-3 border-t border-mv-subtle flex items-center justify-between text-[11.5px] text-mv-muted">
          <span className="flex items-center gap-1.5">
            <Lock className="w-3.5 h-3.5 text-mv-emerald-fg" />
            <span>{t.footer}</span>
          </span>
          <span className="font-mono">QUIC</span>
        </div>
      </StudioCard>
    </div>
  );
};

interface AuditLogTabProps {
  snapshot: NodeStatusSnapshot | null;
  language: AppLang;
  onClearLogs: () => Promise<void>;
}

export const AuditLogTab: React.FC<AuditLogTabProps> = ({
  snapshot,
  language,
  onClearLogs,
}) => {
  const [kindFilter, setKindFilter] = useState<
    "all" | "incoming" | "outgoing" | "update"
  >("all");
  const [searchQuery, setSearchQuery] = useState("");
  const [confirmingClear, setConfirmingClear] = useState(false);
  const [clearing, setClearing] = useState(false);

  const logs = snapshot?.settings.audit_logs ?? [];
  const t = APP_TEXT[language].audit;

  const filteredLogs = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    const digitsQ = q.replace(/\s+/g, "");
    return logs.filter((log) => {
      if (kindFilter === "update" && log.event_type !== "SOFTWARE_UPDATE") {
        return false;
      }
      if (kindFilter === "incoming" && !log.event_type.startsWith("INCOMING")) {
        return false;
      }
      if (
        kindFilter === "outgoing" &&
        (log.event_type.startsWith("INCOMING") ||
          log.event_type === "SOFTWARE_UPDATE")
      ) {
        return false;
      }
      if (!q) return true;
      return (
        log.peer_name.toLowerCase().includes(q) ||
        log.peer_id.toLowerCase().includes(q) ||
        log.peer_id.replace(/\s+/g, "").includes(digitsQ) ||
        log.details.toLowerCase().includes(q) ||
        log.event_type.toLowerCase().includes(q)
      );
    });
  }, [logs, kindFilter, searchQuery]);

  const handleExportJson = () => {
    const payload = {
      exported_at: new Date().toISOString(),
      device_name: snapshot?.settings.device_name ?? "MinViewer",
      partner_id: snapshot?.formatted_partner_id ?? "",
      total_entries: filteredLogs.length,
      entries: filteredLogs,
    };
    const blob = new Blob([JSON.stringify(payload, null, 2)], {
      type: "application/json;charset=utf-8",
    });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    const stamp = new Date().toISOString().slice(0, 10);
    a.href = url;
    a.download = `minviewer-audit-log-${stamp}.json`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    // Trì hoãn thu hồi Blob URL để WebView2 tải xuống xong không bị hủy ngẫu nhiên (P2-10)
    window.setTimeout(() => URL.revokeObjectURL(url), 1500);
  };

  const handleConfirmClear = async () => {
    setClearing(true);
    try {
      await onClearLogs();
      setConfirmingClear(false);
    } finally {
      setClearing(false);
    }
  };

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-[19px] font-semibold tracking-[-0.02em] text-mv-fg">
            {t.heading}
          </h1>
          <p className="text-[12.5px] text-mv-secondary mt-0.5">{t.sub}</p>
        </div>

        <SegmentedControl
          size="xs"
          value={kindFilter}
          onChange={setKindFilter}
          options={[
            { value: "all", label: t.all(logs.length) },
            { value: "incoming", label: t.incoming },
            { value: "outgoing", label: t.outgoing },
            { value: "update", label: t.update },
          ]}
        />
      </div>

      {/* Search + Export JSON + Clear Controls */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="relative flex-1 min-w-[220px] max-w-md">
          <Search className="w-4 h-4 text-mv-muted absolute left-3 top-1/2 -translate-y-1/2" />
          <input
            type="text"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder={t.searchPlaceholder}
            className="w-full pl-9 pr-3 py-2 rounded-lg mv-input text-[12.5px] text-mv-fg placeholder:text-mv-muted"
          />
        </div>

        <div className="flex items-center gap-2 shrink-0">
          <button
            type="button"
            disabled={filteredLogs.length === 0}
            onClick={handleExportJson}
            className="px-3 py-1.5 rounded-lg mv-btn-secondary disabled:opacity-40 text-[12px] font-medium flex items-center gap-1.5 cursor-pointer"
          >
            <Download className="w-3.5 h-3.5 text-mv-accent-fg" />
            <span>{t.exportJson}</span>
          </button>

          {logs.length > 0 &&
            (!confirmingClear ? (
              <button
                type="button"
                onClick={() => setConfirmingClear(true)}
                className="px-3 py-1.5 rounded-lg bg-mv-danger-soft hover:bg-mv-danger hover:text-white border border-mv-danger-border text-mv-danger-fg text-[12px] font-medium flex items-center gap-1.5 transition-colors cursor-pointer"
              >
                <Trash2 className="w-3.5 h-3.5" />
                <span>{t.clearBtn}</span>
              </button>
            ) : (
              <div className="inline-flex items-center gap-1.5">
                <button
                  type="button"
                  disabled={clearing}
                  onClick={() => void handleConfirmClear()}
                  className="px-3 py-1.5 rounded-lg bg-mv-danger hover:bg-mv-danger-hover text-white text-[12px] font-semibold cursor-pointer disabled:opacity-50"
                >
                  {t.confirmClearBtn}
                </button>
                <button
                  type="button"
                  disabled={clearing}
                  onClick={() => setConfirmingClear(false)}
                  className="px-2.5 py-1.5 rounded-lg mv-btn-secondary text-[12px] font-medium cursor-pointer"
                >
                  {t.cancelClearBtn}
                </button>
              </div>
            ))}
        </div>
      </div>

      <StudioCard className="rounded-xl overflow-hidden">
        <div className="px-4 py-2.5 bg-mv-elevated border-b border-mv-subtle grid grid-cols-12 gap-3 text-[11px] font-semibold text-mv-secondary">
          <div className="col-span-2">{t.colType}</div>
          <div className="col-span-4">{t.colPeer}</div>
          <div className="col-span-4">{t.colDetails}</div>
          <div className="col-span-2 text-right">{t.colTime}</div>
        </div>

        {filteredLogs.length === 0 ? (
          <div className="p-10 text-center text-[12.5px] text-mv-secondary">
            {t.empty}
          </div>
        ) : (
          <div className="divide-y divide-mv-subtle">
            {filteredLogs.map((log) => {
              const incoming = log.event_type.startsWith("INCOMING");
              const isUpdate = log.event_type === "SOFTWARE_UPDATE";
              const isAuthFail = log.event_type === "AUTH_FAILED";
              const isEnded = log.event_type === "SESSION_ENDED";
              return (
                <div
                  key={log.id}
                  className="px-4 py-3 grid grid-cols-12 gap-3 items-center text-[12.5px] hover:bg-mv-hover transition-colors"
                >
                  <div className="col-span-2">
                    <StudioBadge
                      tone={
                        isAuthFail
                          ? "danger"
                          : isEnded
                          ? "neutral"
                          : isUpdate
                          ? "emerald"
                          : incoming
                          ? "amber"
                          : "accent"
                      }
                    >
                      {isAuthFail
                        ? t.badgeAuthFailed
                        : isEnded
                        ? t.badgeEnded
                        : isUpdate
                        ? t.badgeUpdate
                        : incoming
                        ? t.badgeIncoming
                        : t.badgeOutgoing}
                    </StudioBadge>
                  </div>
                  <div className="col-span-4 min-w-0">
                    <div className="font-medium text-mv-fg truncate">
                      {log.peer_name}
                    </div>
                    <div className="text-[11.5px] font-mono text-mv-secondary tabular-nums">
                      {log.peer_id}
                    </div>
                  </div>
                  <div className="col-span-4 min-w-0 font-mono text-[11.5px] text-mv-secondary truncate">
                    {log.details}
                  </div>
                  <div className="col-span-2 text-right text-[11.5px] font-mono text-mv-muted tabular-nums">
                    {new Date(log.timestamp_ms).toLocaleString(
                      APP_TEXT[language].locale
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </StudioCard>
    </div>
  );
};

interface SystemSettingsTabProps {
  snapshot: NodeStatusSnapshot;
  language: AppLang;
  activeBackdrop: string;
  updater: UpdaterUiSnapshot | null;
  updateFeedbackMsg: string | null;
  onManualCheckUpdate: () => void;
  onOpenUpdateModal: () => void;
  deviceNameDraft: string;
  deviceNameDirty: boolean;
  onChangeDeviceName: (val: string) => void;
  onCommitDeviceName: () => void;
  unattendedPwInput: string;
  onChangeUnattendedPw: (val: string) => void;
  unattendedStatusMsg: string | null;
  savingUnattended: boolean;
  onSaveUnattended: (e: React.FormEvent) => void;
  onClearUnattended: () => void;
  onSaveSettings: (patch: Partial<AppSettings>) => void;
  settingsErrorMsg?: string | null;
  diagRefreshing: boolean;
  onRefreshDiagnostics: () => void;
  serviceBusy: boolean;
  onManageService: (install: boolean) => void;
}

type SettingsSection =
  | "appearance"
  | "system"
  | "unattended"
  | "network"
  | "updates";

const PERF_ICONS: Record<PerformanceMode, React.ElementType> = {
  full: Sparkles,
  balanced: Gauge,
  low_spec: Zap,
};

const BACKDROP_SWATCHES: Array<{ id: BackdropMaterial; swatch: string }> = [
  { id: "mica", swatch: "from-slate-500/30 to-slate-800/50" },
  { id: "mica_alt", swatch: "from-slate-600/40 to-slate-900/75" },
  { id: "acrylic", swatch: "from-mv-accent/35 via-mv-accent-soft to-slate-900/60" },
  { id: "solid", swatch: "from-slate-800 to-slate-950" },
];

export const SystemSettingsTab: React.FC<SystemSettingsTabProps> = ({
  snapshot,
  language,
  activeBackdrop,
  updater,
  updateFeedbackMsg,
  onManualCheckUpdate,
  onOpenUpdateModal,
  deviceNameDraft,
  deviceNameDirty,
  onChangeDeviceName,
  onCommitDeviceName,
  unattendedPwInput,
  onChangeUnattendedPw,
  unattendedStatusMsg,
  savingUnattended,
  onSaveUnattended,
  onClearUnattended,
  onSaveSettings,
  settingsErrorMsg,
  diagRefreshing,
  onRefreshDiagnostics,
  serviceBusy,
  onManageService,
}) => {
  const [section, setSection] = useState<SettingsSection>("appearance");
  const [showUnattendedPw, setShowUnattendedPw] = useState(false);

  const t = APP_TEXT[language].settings;
  const navT = APP_TEXT[language].nav;

  const launchAtStartup = snapshot.settings.launch_at_startup ?? false;
  const startMinimizedToTray = snapshot.settings.start_minimized_to_tray ?? true;
  const minimizeToTray = snapshot.settings.minimize_to_tray ?? true;
  const autostartBlockedReason = snapshot.autostart_blocked_reason ?? null;
  const autostartDisabledByOs = snapshot.autostart_disabled_by_os ?? false;
  const isPortable = snapshot.install_flavor === "Portable";

  const perfMode: PerformanceMode =
    snapshot.settings.performance_mode ?? "balanced";
  const currentMaterial: BackdropMaterial =
    snapshot.settings.backdrop_material ?? "mica";
  const currentTheme: "dark" | "light" =
    snapshot.settings.theme === "light" ? "light" : "dark";
  const hw = snapshot.hardware_profile;

  const activeBackdropLabel = (() => {
    if (perfMode === "low_spec") return t.backdropLowSpecLock;
    switch (activeBackdrop) {
      case "acrylic":
        return "Win11 DWM Acrylic";
      case "mica_alt":
        return "Win11 DWM Mica Alt";
      case "mica":
        return "Win11 DWM Mica";
      case "solid":
        return t.backdropSolid;
      default:
        return t.backdropDefault;
    }
  })();

  const ramLabel =
    hw && hw.total_ram_mb > 0
      ? `${(hw.total_ram_mb / 1024).toFixed(hw.total_ram_mb >= 8192 ? 0 : 1)} GB RAM`
      : null;

  return (
    <div className="space-y-5">
      <div>
        <h1 className="text-[19px] font-semibold tracking-[-0.02em] text-mv-fg">
          {t.heading}
        </h1>
        <p className="text-[12.5px] text-mv-secondary mt-0.5">{t.sub}</p>
      </div>

      {/* Categorized Horizontal Sub-Tabs */}
      <div className="flex flex-wrap items-center gap-1.5 border-b border-mv-subtle pb-3">
        {(
          [
            ["appearance", Palette, t.tabs.appearance],
            ["system", Rocket, t.tabs.system],
            ["unattended", ShieldCheck, t.tabs.unattended],
            ["network", Wifi, t.tabs.network],
            ["updates", ArrowUpCircle, t.tabs.updates],
          ] as Array<[SettingsSection, React.ElementType, string]>
        ).map(([id, Icon, label]) => {
          const active = section === id;
          return (
            <button
              key={id}
              type="button"
              onClick={() => setSection(id)}
              className={`px-3 py-1.5 rounded-lg text-[12.5px] font-medium flex items-center gap-1.5 transition-colors cursor-pointer border ${
                active
                  ? "bg-mv-panel text-mv-fg border-mv-strong font-semibold"
                  : "border-transparent text-mv-secondary hover:text-mv-fg hover:bg-mv-hover"
              }`}
            >
              <Icon
                className={`w-3.5 h-3.5 ${
                  active ? "text-mv-accent-fg" : "text-mv-muted"
                }`}
              />
              <span>{label}</span>
              {id === "updates" && updater?.available && (
                <StatusDot color="emerald" size="xs" />
              )}
            </button>
          );
        })}
      </div>

      {/* SECTION 1: Appearance, Language & Performance */}
      {section === "appearance" && (
        <div className="space-y-4">
          <StudioCard as="section" className="rounded-xl p-4 space-y-3.5">
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div>
                <div className="flex flex-wrap items-center gap-2">
                  <h2 className="text-[14.5px] font-semibold text-mv-fg">
                    {t.perfHeading}
                  </h2>
                  {hw && (
                    <StudioBadge mono>
                      <Cpu className="w-3 h-3" />
                      {t.coresLabel(hw.cpu_cores)}
                      {ramLabel ? ` • ${ramLabel}` : ""}
                    </StudioBadge>
                  )}
                </div>
                <p className="text-[12.5px] text-mv-secondary mt-0.5">
                  {t.perfSub}
                </p>
              </div>
            </div>

            {(hw?.low_spec_reason || (hw?.low_spec_reason_codes?.length ?? 0) > 0) &&
              perfMode !== "low_spec" && (
                <div className="px-3.5 py-2.5 rounded-lg bg-mv-amber-soft border border-mv-amber-border text-[12px] text-mv-amber-fg flex items-center justify-between gap-3">
                  <span>
                    {hw?.low_spec_reason_codes &&
                    hw.low_spec_reason_codes.length > 0
                      ? `${t.lowSpecCodes.prefix} ${hw.low_spec_reason_codes
                          .map(
                            (c) =>
                              t.lowSpecCodes[
                                c as keyof typeof t.lowSpecCodes
                              ] ?? c
                          )
                          .join(" • ")}.`
                      : hw?.low_spec_reason}
                  </span>
                  <button
                    type="button"
                    onClick={() =>
                      onSaveSettings({ performance_mode: "low_spec" })
                    }
                    className="px-2.5 py-1 rounded-md mv-btn-primary text-[11.5px] font-medium shrink-0 cursor-pointer"
                  >
                    {t.applyNow}
                  </button>
                </div>
              )}

            <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
              {(["full", "balanced", "low_spec"] as PerformanceMode[]).map(
                (tierId) => {
                  const tier = t.perfTiers[tierId];
                  const active = perfMode === tierId;
                  const Icon = PERF_ICONS[tierId];
                  return (
                    <button
                      key={tierId}
                      type="button"
                      onClick={() =>
                        onSaveSettings({ performance_mode: tierId })
                      }
                      className={`p-4 rounded-xl border text-left transition-colors cursor-pointer flex flex-col justify-between gap-3 ${
                        active
                          ? "bg-mv-accent-soft border-mv-accent text-mv-fg"
                          : "bg-mv-recessed border-mv-subtle hover:border-mv-strong"
                      }`}
                    >
                      <div className="space-y-2">
                        <div className="flex items-center justify-between gap-2">
                          <span className="flex items-center gap-2 font-semibold text-[13.5px] text-mv-fg">
                            <Icon
                              className={`w-4 h-4 ${
                                active
                                  ? "text-mv-accent-fg"
                                  : "text-mv-secondary"
                              }`}
                            />
                            {tier.title}
                          </span>
                          <StudioBadge
                            tone={
                              active
                                ? "accent"
                                : tierId === "low_spec"
                                ? "emerald"
                                : "neutral"
                            }
                          >
                            {tier.tag}
                          </StudioBadge>
                        </div>
                        <p className="text-[12px] text-mv-secondary leading-relaxed">
                          {tier.desc}
                        </p>
                      </div>

                      <ul className="space-y-1.5 pt-2.5 border-t border-mv-subtle text-[11.5px] text-mv-secondary">
                        {tier.highlights.map((item) => (
                          <li key={item} className="flex items-start gap-1.5">
                            <Check className="w-3.5 h-3.5 text-mv-emerald-fg shrink-0 mt-0.5" />
                            <span>{item}</span>
                          </li>
                        ))}
                      </ul>
                    </button>
                  );
                }
              )}
            </div>
          </StudioCard>

          {/* Theme, Language & Window Backdrop Material */}
          <StudioCard as="section" className="rounded-xl p-4 space-y-3.5">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div>
                <div className="flex flex-wrap items-center gap-2">
                  <h2 className="text-[14.5px] font-semibold text-mv-fg">
                    {t.appearanceHeading}
                  </h2>
                  <StudioBadge mono>
                    <Layers className="w-3 h-3" />
                    {activeBackdropLabel}
                  </StudioBadge>
                </div>
                <p className="text-[12.5px] text-mv-secondary mt-0.5">
                  {t.appearanceSub}
                </p>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <SegmentedControl
                  size="xs"
                  value={language}
                  onChange={(nextLang) => onSaveSettings({ language: nextLang })}
                  options={[
                    {
                      value: "vi",
                      label: (
                        <span className="inline-flex items-center gap-1">
                          <Globe className="w-3 h-3" />
                          Tiếng Việt
                        </span>
                      ),
                    },
                    { value: "en", label: "English" },
                  ]}
                />

                <SegmentedControl
                  size="xs"
                  value={currentTheme}
                  onChange={(nextTheme) => onSaveSettings({ theme: nextTheme })}
                  options={[
                    {
                      value: "dark",
                      label: (
                        <span className="inline-flex items-center gap-1.5">
                          <Moon className="w-3 h-3" />
                          {t.themeDark}
                        </span>
                      ),
                    },
                    {
                      value: "light",
                      label: (
                        <span className="inline-flex items-center gap-1.5">
                          <Sun className="w-3 h-3" />
                          {t.themeLight}
                        </span>
                      ),
                    },
                  ]}
                />
              </div>
            </div>

            {perfMode === "low_spec" && (
              <div className="px-3.5 py-2 rounded-lg mv-surface-recessed text-[12px] text-mv-secondary">
                {t.lowSpecBackdropNotePrefix ? `${t.lowSpecBackdropNotePrefix} ` : ""}
                <strong>{t.lowSpecBackdropNoteBold1}</strong>{" "}
                {t.lowSpecBackdropNoteMid}{" "}
                <strong>{t.lowSpecBackdropNoteBold2}</strong>{" "}
                {t.lowSpecBackdropNoteSuffix}
              </div>
            )}

            <div className="grid grid-cols-2 md:grid-cols-4 gap-3">
              {BACKDROP_SWATCHES.map(({ id, swatch }) => {
                const opt = t.backdrops[id];
                const active = currentMaterial === id;
                const lockedByPerf = perfMode === "low_spec" && id !== "solid";
                return (
                  <button
                    key={id}
                    type="button"
                    disabled={lockedByPerf}
                    onClick={() => onSaveSettings({ backdrop_material: id })}
                    className={`p-3 rounded-xl border text-left transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed ${
                      active && !lockedByPerf
                        ? "bg-mv-accent-soft border-mv-accent"
                        : "bg-mv-recessed border-mv-subtle hover:border-mv-strong"
                    }`}
                  >
                    <div
                      className={`h-7 rounded-md mb-2.5 border border-white/10 bg-gradient-to-br ${swatch}`}
                    />
                    <div className="text-[12.5px] font-semibold text-mv-fg">
                      {opt.title}
                    </div>
                    <p className="text-[11px] text-mv-secondary mt-1 leading-snug">
                      {opt.desc}
                    </p>
                  </button>
                );
              })}
            </div>
          </StudioCard>
        </div>
      )}

      {/* SECTION 2: System & Tray */}
      {section === "system" && (
        <div className="space-y-5">
          <StudioCard as="section" className="rounded-xl p-5 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <h2 className="text-[14.5px] font-semibold text-mv-fg">
                  {t.startupHeading}
                </h2>
                <p className="text-[12.5px] text-mv-secondary mt-0.5">
                  {t.startupSub}
                </p>
              </div>
              {autostartDisabledByOs ? (
                <StudioBadge tone="amber">{t.startupDisabledByOs}</StudioBadge>
              ) : launchAtStartup ? (
                <StudioBadge tone="emerald">{t.startupOnBadge}</StudioBadge>
              ) : (
                <StudioBadge>{t.trayReadyBadge}</StudioBadge>
              )}
            </div>

            <div className="divide-y divide-mv-subtle rounded-xl mv-surface-recessed">
              <div className="p-3.5 flex items-center justify-between gap-4">
                <div>
                  <div className="text-[13px] font-medium text-mv-fg">
                    {t.launchAtStartupTitle}
                  </div>
                  <div className="text-[12px] text-mv-secondary mt-0.5">
                    {t.launchAtStartupDesc}
                  </div>
                </div>
                <ToggleSwitch
                  disabled={Boolean(autostartBlockedReason)}
                  checked={launchAtStartup}
                  label={t.launchAtStartupTitle}
                  onChange={(checked) =>
                    onSaveSettings({ launch_at_startup: checked })
                  }
                />
              </div>

              <div
                className={`p-3.5 flex items-center justify-between gap-4 ${
                  !launchAtStartup ? "opacity-55" : ""
                }`}
              >
                <div>
                  <div className="text-[13px] font-medium text-mv-fg">
                    {t.startMinimizedTitle}
                  </div>
                  <div className="text-[12px] text-mv-secondary mt-0.5">
                    {t.startMinimizedDesc}
                  </div>
                </div>
                <ToggleSwitch
                  disabled={!launchAtStartup}
                  checked={startMinimizedToTray}
                  label={t.startMinimizedTitle}
                  onChange={(checked) =>
                    onSaveSettings({ start_minimized_to_tray: checked })
                  }
                />
              </div>

              <div className="p-3.5 flex items-center justify-between gap-4">
                <div>
                  <div className="text-[13px] font-medium text-mv-fg">
                    {t.minimizeToTrayTitle}
                  </div>
                  <div className="text-[12px] text-mv-secondary mt-0.5">
                    {t.minimizeToTrayDesc}
                  </div>
                </div>
                <ToggleSwitch
                  checked={minimizeToTray}
                  label={t.minimizeToTrayTitle}
                  onChange={(checked) =>
                    onSaveSettings({ minimize_to_tray: checked })
                  }
                />
              </div>
            </div>

            {(autostartBlockedReason || snapshot.autostart_blocked_reason_code) && (
              <div className="px-3.5 py-2.5 rounded-lg bg-mv-amber-soft border border-mv-amber-border text-mv-amber-fg text-[12px] flex items-start gap-2">
                <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" />
                <span>
                  {snapshot.autostart_blocked_reason_code
                    ? t.autostartBlockedCodes[
                        snapshot.autostart_blocked_reason_code as keyof typeof t.autostartBlockedCodes
                      ] ?? autostartBlockedReason
                    : autostartBlockedReason}
                </span>
              </div>
            )}

            {!autostartBlockedReason && autostartDisabledByOs && (
              <div className="px-3.5 py-2.5 rounded-lg bg-mv-amber-soft border border-mv-amber-border text-mv-amber-fg text-[12px] flex items-start gap-2">
                <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" />
                <span>{t.osDisabledWarn}</span>
              </div>
            )}

            {!autostartBlockedReason && isPortable && (
              <div className="px-3.5 py-2 rounded-lg mv-surface-recessed text-[11.5px] text-mv-secondary">
                {t.portableAutostartNote}
              </div>
            )}

            {settingsErrorMsg && (
              <div className="px-3.5 py-2.5 rounded-lg bg-mv-danger-soft border border-mv-danger-border text-mv-danger-fg text-[12px]">
                {settingsErrorMsg}
              </div>
            )}

            <div className="pt-2 flex flex-wrap items-center justify-between gap-3">
              <span className="text-[12px] text-mv-muted">{t.trayHint}</span>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => void mvApi.hideToTray()}
                  className="px-3 py-1.5 rounded-lg mv-btn-secondary text-[12px] font-medium flex items-center gap-1.5 cursor-pointer"
                >
                  <PanelBottomClose className="w-3.5 h-3.5" />
                  <span>{t.hideToTrayNow}</span>
                </button>
                <button
                  type="button"
                  onClick={() => void mvApi.quitApplication()}
                  className="px-3 py-1.5 rounded-lg bg-mv-danger-soft hover:bg-mv-danger hover:text-white border border-mv-danger-border text-mv-danger-fg text-[12px] font-medium flex items-center gap-1.5 transition-colors cursor-pointer"
                >
                  <Power className="w-3.5 h-3.5" />
                  <span>{navT.quitFull}</span>
                </button>
              </div>
            </div>
          </StudioCard>

          {/* UAC Session 0 Service */}
          <StudioCard
            as="section"
            className="rounded-xl p-5 flex flex-wrap items-center justify-between gap-4"
          >
            <div className="flex items-start gap-3 max-w-xl">
              <div className="w-8 h-8 rounded-lg bg-mv-recessed border border-mv-subtle flex items-center justify-center shrink-0 mt-0.5">
                <Activity className="w-4 h-4 text-mv-accent-fg" />
              </div>
              <div>
                <div className="flex flex-wrap items-center gap-2">
                  <h2 className="text-[14.5px] font-semibold text-mv-fg">
                    {t.uacHeading}
                  </h2>
                  <StudioBadge
                    tone={
                      snapshot.service_state === "Running"
                        ? "emerald"
                        : snapshot.service_state === "Stopped"
                        ? "amber"
                        : "neutral"
                    }
                  >
                    {snapshot.service_state === "Running"
                      ? t.uacBadgeRunning
                      : snapshot.service_state === "Stopped"
                      ? t.uacBadgeStopped
                      : t.uacBadgeNotInstalled}
                  </StudioBadge>
                </div>
                <p className="text-[12.5px] text-mv-secondary mt-1 leading-relaxed">
                  {t.uacDesc}
                </p>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              {snapshot.service_state !== "Running" && (
                <button
                  type="button"
                  disabled={serviceBusy}
                  onClick={() => onManageService(true)}
                  className="px-3.5 py-2 rounded-lg mv-btn-primary text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                >
                  <Shield className="w-3.5 h-3.5" />
                  <span>
                    {snapshot.service_state === "Stopped"
                      ? t.uacStartBtn
                      : t.uacInstallBtn}
                  </span>
                </button>
              )}

              {(snapshot.service_state === "Running" ||
                snapshot.service_state === "Stopped") && (
                <button
                  type="button"
                  disabled={serviceBusy}
                  onClick={() => onManageService(false)}
                  className="px-3.5 py-2 rounded-lg bg-mv-danger-soft hover:bg-mv-danger hover:text-white border border-mv-danger-border text-mv-danger-fg text-[12.5px] font-medium transition-colors cursor-pointer"
                >
                  {t.uacRemoveBtn}
                </button>
              )}

              {!snapshot.is_elevated_admin && (
                <button
                  type="button"
                  onClick={() => void mvApi.elevateCurrentApp()}
                  className="px-3.5 py-2 rounded-lg mv-btn-secondary text-[12.5px] font-medium cursor-pointer"
                >
                  {t.runAsAdminBtn}
                </button>
              )}
            </div>
          </StudioCard>
        </div>
      )}

      {/* SECTION 3: Unattended Access */}
      {section === "unattended" && (
        <StudioCard as="section" className="rounded-xl p-5 space-y-5">
          <div className="flex flex-wrap items-start justify-between gap-4">
            <div>
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-[14.5px] font-semibold text-mv-fg">
                  {t.unattendedHeading}
                </h2>
                {snapshot.settings.has_unattended_password && (
                  <StudioBadge tone="emerald">
                    {t.unattendedDpapiBadge}
                  </StudioBadge>
                )}
              </div>
              <p className="text-[12.5px] text-mv-secondary mt-0.5">
                {t.unattendedDesc}
              </p>
            </div>

            <div className="flex items-center gap-2.5 shrink-0">
              <span className="text-[12px] font-medium text-mv-secondary">
                {snapshot.settings.unattended_enabled
                  ? t.enabledLabel
                  : t.disabledLabel}
              </span>
              <ToggleSwitch
                disabled={!snapshot.settings.has_unattended_password}
                checked={snapshot.settings.unattended_enabled}
                label={t.unattendedHeading}
                onChange={(checked) =>
                  onSaveSettings({ unattended_enabled: checked })
                }
              />
            </div>
          </div>

          <div className="grid grid-cols-1 md:grid-cols-2 gap-4 pt-1">
            <div>
              <label className="block text-[12px] font-medium text-mv-secondary mb-1.5">
                {t.deviceNameLabel}
              </label>
              <div className="flex gap-2">
                <div className="relative flex-1">
                  <input
                    type="text"
                    value={deviceNameDraft}
                    onChange={(e) => onChangeDeviceName(e.target.value)}
                    onBlur={onCommitDeviceName}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        onCommitDeviceName();
                      }
                    }}
                    className="w-full px-3 py-2 rounded-lg mv-input text-[13px] font-medium text-mv-fg"
                  />
                  <span className="hidden sm:inline font-mono text-[11px] text-mv-muted absolute right-2.5 top-1/2 -translate-y-1/2 pointer-events-none">
                    {snapshot.formatted_partner_id}
                  </span>
                </div>
                {deviceNameDirty && (
                  <button
                    type="button"
                    onClick={onCommitDeviceName}
                    className="px-3.5 py-2 rounded-lg mv-btn-primary text-[12.5px] font-medium shrink-0 cursor-pointer"
                  >
                    {t.saveBtn}
                  </button>
                )}
              </div>
            </div>

            <form onSubmit={onSaveUnattended}>
              <label className="block text-[12px] font-medium text-mv-secondary mb-1.5">
                {snapshot.settings.has_unattended_password
                  ? t.changeUnattendedLabel
                  : t.setUnattendedLabel}
              </label>
              <div className="flex gap-1.5">
                <div className="relative flex-1 min-w-0">
                  <input
                    type={showUnattendedPw ? "text" : "password"}
                    value={unattendedPwInput}
                    onChange={(e) => onChangeUnattendedPw(e.target.value)}
                    placeholder={t.unattendedPlaceholder}
                    className="w-full pl-3 pr-8 py-2 rounded-lg mv-input text-[13px] font-mono text-mv-fg"
                  />
                  <button
                    type="button"
                    onClick={() => setShowUnattendedPw((v) => !v)}
                    className="absolute right-2 top-1/2 -translate-y-1/2 p-1 text-mv-muted hover:text-mv-fg cursor-pointer"
                  >
                    {showUnattendedPw ? (
                      <EyeOff className="w-3.5 h-3.5" />
                    ) : (
                      <Eye className="w-3.5 h-3.5" />
                    )}
                  </button>
                </div>
                <button
                  type="submit"
                  disabled={
                    savingUnattended || unattendedPwInput.trim().length < 6
                  }
                  className="px-3.5 py-2 rounded-lg mv-btn-primary disabled:opacity-40 text-[12.5px] font-medium shrink-0 cursor-pointer"
                >
                  {savingUnattended ? "..." : t.setBtn}
                </button>
                {snapshot.settings.has_unattended_password && (
                  <button
                    type="button"
                    disabled={savingUnattended}
                    onClick={onClearUnattended}
                    className="px-3 py-2 rounded-lg bg-mv-danger-soft hover:bg-mv-danger hover:text-white border border-mv-danger-border text-[12.5px] font-medium text-mv-danger-fg shrink-0 transition-colors cursor-pointer"
                  >
                    {t.clearBtn}
                  </button>
                )}
              </div>
            </form>
          </div>

          {unattendedStatusMsg && (
            <div className="text-[12.5px] font-medium text-mv-emerald-fg">
              {unattendedStatusMsg}
            </div>
          )}

          {/* Ghi chú minh bạch về phạm vi Pre-login Unattended (P1-12) */}
          <div className="px-3.5 py-2.5 rounded-lg mv-surface-recessed text-[11.5px] text-mv-secondary leading-relaxed">
            {t.unattendedPreloginNote}
          </div>

          {/* Kiểm soát Truy cập, Hộp thoại Chấp thuận 30s & Danh sách chặn Partner ID (P1-12) */}
          <div className="pt-3 border-t border-mv-subtle space-y-3">
            <h3 className="text-[13.5px] font-semibold text-mv-fg">
              {t.accessControlHeading}
            </h3>

            <div className="divide-y divide-mv-subtle rounded-xl mv-surface-recessed">
              <div className="p-3.5 flex items-center justify-between gap-4">
                <div>
                  <div className="text-[13px] font-medium text-mv-fg">
                    {t.acceptIncomingTitle}
                  </div>
                  <div className="text-[12px] text-mv-secondary mt-0.5">
                    {t.acceptIncomingDesc}
                  </div>
                </div>
                <ToggleSwitch
                  checked={snapshot.settings.accept_incoming_connections ?? true}
                  label={t.acceptIncomingTitle}
                  onChange={(checked) =>
                    onSaveSettings({ accept_incoming_connections: checked })
                  }
                />
              </div>

              <div className="p-3.5 flex items-center justify-between gap-4">
                <div>
                  <div className="text-[13px] font-medium text-mv-fg">
                    {t.requireApprovalTitle}
                  </div>
                  <div className="text-[12px] text-mv-secondary mt-0.5">
                    {t.requireApprovalDesc}
                  </div>
                </div>
                <ToggleSwitch
                  checked={snapshot.settings.require_interactive_approval ?? false}
                  label={t.requireApprovalTitle}
                  onChange={(checked) =>
                    onSaveSettings({ require_interactive_approval: checked })
                  }
                />
              </div>
            </div>

            <div className="p-3.5 rounded-xl mv-surface-recessed space-y-2">
              <div className="text-[12px] font-semibold text-mv-secondary">
                {t.blockedIdsHeading} (
                {(snapshot.settings.blocked_partner_ids ?? []).length})
              </div>
              {(snapshot.settings.blocked_partner_ids ?? []).length === 0 ? (
                <div className="text-[12px] text-mv-muted">
                  {t.blockedIdsEmpty}
                </div>
              ) : (
                <div className="flex flex-wrap gap-2">
                  {(snapshot.settings.blocked_partner_ids ?? []).map((bid) => (
                    <div
                      key={bid}
                      className="inline-flex items-center gap-2 px-2.5 py-1 rounded-lg bg-mv-panel border border-mv-subtle text-[12px] font-mono text-mv-fg"
                    >
                      <span>{formatPartnerIdDisplay(bid)}</span>
                      <button
                        type="button"
                        onClick={() =>
                          onSaveSettings({
                            blocked_partner_ids: (
                              snapshot.settings.blocked_partner_ids ?? []
                            ).filter((x) => x !== bid),
                          })
                        }
                        className="text-[11px] font-sans font-medium text-mv-danger-fg hover:underline cursor-pointer"
                      >
                        {t.unblockBtn}
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          </div>
        </StudioCard>
      )}

      {/* SECTION 4: Network & Video */}
      {section === "network" && (
        <StudioCard as="section" className="rounded-xl p-5 space-y-5">
          <div className="flex items-center justify-between gap-3">
            <div>
              <h2 className="text-[14.5px] font-semibold text-mv-fg">
                {t.networkHeading}
              </h2>
              <p className="text-[12.5px] text-mv-secondary mt-0.5">
                {t.networkSub}
              </p>
            </div>
            <button
              type="button"
              disabled={diagRefreshing}
              onClick={onRefreshDiagnostics}
              className="px-3 py-1.5 rounded-lg mv-btn-secondary text-[12px] font-medium flex items-center gap-1.5 shrink-0 cursor-pointer disabled:opacity-50"
            >
              <RefreshCw
                className={`w-3.5 h-3.5 ${
                  diagRefreshing ? "animate-spin mv-spin-essential" : ""
                }`}
              />
              <span>{t.rediagnoseBtn}</span>
            </button>
          </div>

          <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
            <div className="p-3.5 rounded-xl mv-surface-recessed flex items-center justify-between gap-3">
              <div>
                <div className="text-[12.5px] font-semibold text-mv-fg">
                  {t.natPunchTitle}
                </div>
                <div className="text-[11.5px] text-mv-secondary mt-0.5">
                  {t.natPunchSub}
                </div>
              </div>
              <ToggleSwitch
                checked={snapshot.settings.enable_fallback_relay}
                onChange={(checked) =>
                  onSaveSettings({ enable_fallback_relay: checked })
                }
              />
            </div>

            <div className="p-3.5 rounded-xl mv-surface-recessed flex items-center justify-between gap-3">
              <div>
                <div className="text-[12.5px] font-semibold text-mv-fg">
                  {t.lanDiscTitle}
                </div>
                <div className="text-[11.5px] text-mv-secondary mt-0.5">
                  {t.lanDiscSub}
                </div>
              </div>
              <ToggleSwitch
                checked={snapshot.settings.enable_lan_discovery}
                onChange={(checked) =>
                  onSaveSettings({ enable_lan_discovery: checked })
                }
              />
            </div>

            <div className="p-3.5 rounded-xl mv-surface-recessed flex items-center justify-between gap-3">
              <div>
                <div className="text-[12.5px] font-semibold text-mv-fg">
                  {t.dhtTitle}
                </div>
                <div className="text-[11.5px] text-mv-secondary mt-0.5">
                  {t.dhtSub}
                </div>
              </div>
              <ToggleSwitch
                checked={snapshot.settings.enable_dht_discovery ?? true}
                onChange={(checked) =>
                  onSaveSettings({ enable_dht_discovery: checked })
                }
              />
            </div>

            <div className="p-3.5 rounded-xl mv-surface-recessed flex items-center justify-between gap-3">
              <div>
                <div className="text-[12.5px] font-semibold text-mv-fg">
                  {t.stunTitle}
                </div>
                <div className="text-[11.5px] text-mv-secondary mt-0.5">
                  {t.stunSub}
                </div>
              </div>
              <ToggleSwitch
                checked={snapshot.settings.enable_stun_probe ?? true}
                onChange={(checked) =>
                  onSaveSettings({ enable_stun_probe: checked })
                }
              />
            </div>
          </div>

          <div className="p-3.5 rounded-xl mv-surface-recessed flex flex-col sm:flex-row sm:items-center justify-between gap-2">
            <label className="text-[12.5px] font-medium text-mv-fg">
              {t.preferredCodecLabel}
            </label>
            <select
              value={snapshot.settings.preferred_codec}
              onChange={(e) =>
                onSaveSettings({
                  preferred_codec:
                    e.target.value as AppSettings["preferred_codec"],
                })
              }
              className="w-full sm:w-80 px-2.5 py-1.5 rounded-lg mv-input text-[12px] font-medium text-mv-fg"
            >
              <option value="DirtyTilesJpeg">{t.codecJpegOpt}</option>
              <option value="DirtyTilesLz4">{t.codecLz4Opt}</option>
              <option value="H264AnnexB">{t.codecH264Opt}</option>
            </select>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3 text-[12.5px]">
            <div className="p-3.5 rounded-xl mv-surface-recessed">
              <div className="text-[11px] font-medium text-mv-muted">
                {t.natTypeLabel}
              </div>
              <div className="font-semibold mt-1 text-mv-emerald-fg flex items-center gap-1.5">
                <StatusDot color="emerald" size="xs" />
                <span>
                  {snapshot.diagnostics?.topology
                    ? t.natTopologyLabels[snapshot.diagnostics.topology] ??
                      snapshot.diagnostics.topology
                    : t.checkingLabel}
                </span>
              </div>
            </div>

            <div className="p-3.5 rounded-xl mv-surface-recessed">
              <div className="text-[11px] font-medium text-mv-muted">
                {t.stunPublicLabel}
              </div>
              <div className="font-mono font-medium mt-1 text-mv-fg truncate">
                {snapshot.diagnostics?.public_ipv4 ?? t.lanLocalLabel}
              </div>
            </div>

            <div className="p-3.5 rounded-xl mv-surface-recessed">
              <div className="text-[11px] font-medium text-mv-muted">
                {t.localIpLabel}
              </div>
              <div className="font-mono font-medium mt-1 text-mv-fg truncate">
                {snapshot.diagnostics?.local_ipv4s.join(", ") || "127.0.0.1"}
              </div>
            </div>
          </div>
        </StudioCard>
      )}

      {/* SECTION 5: Updates */}
      {section === "updates" && (
        <StudioCard as="section" className="rounded-xl p-5 space-y-4">
          <div className="flex flex-wrap items-start justify-between gap-4">
            <div>
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-[14.5px] font-semibold text-mv-fg">
                  {t.updatesHeading}
                </h2>
                <StudioBadge mono>
                  v{snapshot.app_version} •{" "}
                  {snapshot.install_flavor === "Portable"
                    ? "Portable"
                    : t.installedFlavor}
                </StudioBadge>
                {updater?.available && (
                  <StudioBadge tone="emerald">
                    {t.newAvailableBadge(updater.available.version)}
                  </StudioBadge>
                )}
              </div>
              <p className="text-[12.5px] text-mv-secondary mt-0.5">
                {t.updatesDesc}
              </p>
            </div>

            <div className="flex items-center gap-2.5 shrink-0">
              <span className="text-[12px] font-medium text-mv-secondary">
                {t.autoCheckLabel}
              </span>
              <ToggleSwitch
                checked={snapshot.settings.auto_check_updates ?? true}
                label={t.autoCheckLabel}
                onChange={(checked) =>
                  onSaveSettings({ auto_check_updates: checked })
                }
              />
            </div>
          </div>

          <div className="pt-3.5 flex flex-wrap items-center justify-between gap-3 border-t border-mv-subtle">
            <div className="text-[12.5px] text-mv-secondary">
              {updateFeedbackMsg ? (
                <span className="font-medium text-mv-emerald-fg flex items-center gap-1.5">
                  <CheckCircle2 className="w-4 h-4 shrink-0" />
                  <span>{updateFeedbackMsg}</span>
                </span>
              ) : updater?.last_error ? (
                <span className="text-mv-danger-fg">{updater.last_error}</span>
              ) : updater?.last_checked_unix_ms ? (
                <span>
                  {t.lastCheckedLabel}{" "}
                  <span className="font-mono text-mv-fg">
                    {new Date(updater.last_checked_unix_ms).toLocaleTimeString(
                      APP_TEXT[language].locale
                    )}
                  </span>
                </span>
              ) : (
                <span>{t.bgCheckHint}</span>
              )}
            </div>

            <div className="flex items-center gap-2">
              {updater?.available && (
                <button
                  type="button"
                  onClick={onOpenUpdateModal}
                  className="px-3.5 py-2 rounded-lg mv-btn-primary text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer"
                >
                  <ArrowUpCircle className="w-3.5 h-3.5" />
                  <span>{t.updateToBtn(updater.available.version)}</span>
                </button>
              )}

              <button
                type="button"
                disabled={updater?.checking || updater?.downloading}
                onClick={onManualCheckUpdate}
                className="px-3.5 py-2 rounded-lg mv-btn-secondary disabled:opacity-50 text-[12.5px] font-medium flex items-center gap-1.5 cursor-pointer"
              >
                <RefreshCw
                  className={`w-3.5 h-3.5 ${
                    updater?.checking ? "animate-spin mv-spin-essential" : ""
                  }`}
                />
                <span>
                  {updater?.checking ? t.checkingUpdateBtn : t.checkUpdateBtn}
                </span>
              </button>
            </div>
          </div>
        </StudioCard>
      )}
    </div>
  );
};
