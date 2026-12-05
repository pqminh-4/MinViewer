import React, { useState } from "react";
import { motion } from "motion/react";
import {
  Activity,
  AlertTriangle,
  ArrowRight,
  ArrowUpCircle,
  BookUser,
  CheckCircle2,
  Eye,
  EyeOff,
  FolderSync,
  KeyRound,
  Laptop,
  Layers,
  Lock,
  Moon,
  PanelBottomClose,
  Power,
  RefreshCw,
  Rocket,
  Shield,
  ShieldCheck,
  Sparkles,
  Star,
  Sun,
  Trash2,
  Wifi,
} from "lucide-react";
import { formatPartnerIdDisplay, mvApi } from "../../lib/tauriBridge";
import type {
  AppSettings,
  BackdropMaterial,
  NodeStatusSnapshot,
  SessionMode,
  UpdaterUiSnapshot,
} from "../../types/protocol";
import {
  AuroraCard,
  MV_SPRING_SNAPPY,
  SegmentedControl,
  StatusDot,
  ToggleSwitch,
} from "../ui/Primitives";

interface ContactsTabProps {
  snapshot: NodeStatusSnapshot | null;
  onUpdateSavedPeers: (peers: AppSettings["saved_peers"]) => void;
  onQuickConnect: (partnerId: string, mode?: SessionMode) => void;
}

export const ContactsTab: React.FC<ContactsTabProps> = ({
  snapshot,
  onUpdateSavedPeers,
  onQuickConnect,
}) => {
  const [filter, setFilter] = useState<"all" | "fav">("all");
  const allPeers = snapshot?.settings.saved_peers ?? [];
  const favCount = allPeers.filter((p) => p.is_favorite).length;
  const visiblePeers =
    filter === "fav" ? allPeers.filter((p) => p.is_favorite) : allPeers;

  return (
    <div className="max-w-4xl mx-auto space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-[15px] font-bold text-mv-fg">
            Sổ Địa Chỉ P2P & Lịch Sử Thiết Bị
          </h2>
          <p className="text-xs text-mv-secondary mt-0.5">
            Các trạm máy đã kết nối thành công được lưu cục bộ để kết nối lại chỉ với 1 cú nhấp
          </p>
        </div>

        <SegmentedControl
          size="xs"
          value={filter}
          onChange={setFilter}
          options={[
            { value: "all", label: `Tất cả (${allPeers.length})` },
            { value: "fav", label: `Yêu thích (${favCount})` },
          ]}
        />
      </div>

      {visiblePeers.length === 0 ? (
        <AuroraCard className="rounded-2xl p-10 text-center">
          <div className="w-11 h-11 rounded-xl bg-mv-elevated border border-mv-subtle flex items-center justify-center mx-auto mb-3 text-mv-accent-fg shadow-[inset_0_1px_0_var(--mv-specular-top)]">
            <BookUser className="w-5 h-5" />
          </div>
          <div className="text-xs font-semibold text-mv-fg">
            {filter === "fav"
              ? "Chưa có thiết bị nào được gắn sao yêu thích"
              : "Sổ địa chỉ thiết bị đang trống"}
          </div>
          <p className="text-xs text-mv-secondary mt-1 max-w-md mx-auto">
            Khi bạn kết nối thành công tới một máy đối tác, định danh Partner ID 9 số sẽ tự động lưu tại đây.
          </p>
        </AuroraCard>
      ) : (
        <div className="grid grid-cols-1 md:grid-cols-2 gap-3">
          {visiblePeers.map((peer) => (
            <AuroraCard
              key={peer.partner_id}
              className="rounded-2xl p-3.5 flex items-center justify-between gap-3"
            >
              <div className="flex items-center gap-3 min-w-0">
                <div className="w-9 h-9 rounded-xl bg-mv-accent-soft border border-mv-accent-border flex items-center justify-center shrink-0 shadow-[inset_0_1px_0_var(--mv-specular-top)]">
                  <Laptop className="w-4 h-4 text-mv-accent-fg" />
                </div>
                <div className="min-w-0">
                  <div className="text-xs font-bold text-mv-fg truncate">
                    {peer.alias || peer.hostname}
                  </div>
                  <div className="text-[11px] font-mono font-semibold text-mv-accent-fg tabular-nums mt-0.5">
                    ID: {formatPartnerIdDisplay(peer.partner_id)}
                  </div>
                </div>
              </div>

              <div className="flex items-center gap-1 shrink-0">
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
                  title="Đánh dấu yêu thích"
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
                  title="Xóa khỏi sổ địa chỉ"
                >
                  <Trash2 className="w-3.5 h-3.5" />
                </button>
                <button
                  type="button"
                  onClick={() => onQuickConnect(peer.partner_id)}
                  className="ml-1 px-3 py-1.5 rounded-xl mv-btn-aurora text-xs font-semibold flex items-center gap-1 cursor-pointer"
                >
                  <span>Kết nối</span>
                  <ArrowRight className="w-3 h-3" />
                </button>
              </div>
            </AuroraCard>
          ))}
        </div>
      )}
    </div>
  );
};

interface QuickTransferTabProps {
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

  return (
    <div className="max-w-xl mx-auto">
      <AuroraCard tone="emerald" className="rounded-2xl p-5 space-y-4">
        <div className="flex items-start justify-between gap-3">
          <div className="flex items-center gap-3">
            <div className="w-9 h-9 rounded-xl bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center shrink-0 shadow-[inset_0_1px_0_var(--mv-specular-top)]">
              <FolderSync className="w-4.5 h-4.5 text-mv-emerald-fg" />
            </div>
            <div>
              <h2 className="text-[15px] font-bold text-mv-fg">
                Truyền Tệp P2P Đa Luồng QUIC
              </h2>
              <p className="text-xs text-mv-secondary mt-0.5">
                Mở trực tiếp Trình quản lý tệp 2 cột mà không cần truyền luồng hình ảnh màn hình
              </p>
            </div>
          </div>
          <span className="font-mono text-[10px] font-semibold px-2.5 py-0.5 rounded-full bg-mv-emerald-soft border border-mv-emerald-border text-mv-emerald-fg shrink-0">
            BLAKE3 Resume
          </span>
        </div>

        <div className="space-y-3 pt-1">
          <div>
            <div className="flex items-center justify-between text-[11px] font-semibold text-mv-secondary mb-1.5">
              <label htmlFor="ft-id-input" className="uppercase tracking-wider">
                ID ĐỐI TÁC NHẬN / GỬI TỆP
              </label>
              {rawDigitsLength === 9 && (
                <span
                  className={
                    isChecksumValid ? "text-mv-emerald-fg" : "text-mv-danger-fg"
                  }
                >
                  {isChecksumValid ? "✓ Định dạng hợp lệ" : "✗ Sai số kiểm tra"}
                </span>
              )}
            </div>
            <input
              id="ft-id-input"
              type="text"
              inputMode="numeric"
              value={targetIdInput}
              onChange={(e) =>
                onChangeTargetId(formatPartnerIdDisplay(e.target.value))
              }
              placeholder="842 915 307"
              className="w-full px-3.5 py-2.5 rounded-xl mv-input-glass text-lg font-bold tracking-wider font-mono tabular-nums text-mv-fg"
            />
          </div>

          <div>
            <label
              htmlFor="ft-pw-input"
              className="block text-[11px] font-semibold uppercase tracking-wider text-mv-secondary mb-1.5"
            >
              MẬT KHẨU ĐỐI TÁC
            </label>
            <div className="relative">
              <KeyRound className="w-4 h-4 text-mv-muted absolute left-3.5 top-1/2 -translate-y-1/2" />
              <input
                id="ft-pw-input"
                type={revealPw ? "text" : "password"}
                value={targetPassword}
                onChange={(e) => onChangePassword(e.target.value)}
                placeholder="Nhập mật khẩu phiên hoặc mật khẩu cố định"
                className="w-full pl-10 pr-9 py-2.5 rounded-xl mv-input-glass text-xs font-mono text-mv-fg"
              />
              <button
                type="button"
                onClick={() => setRevealPw((v) => !v)}
                className="absolute right-2.5 top-1/2 -translate-y-1/2 p-1 rounded text-mv-muted hover:text-mv-fg cursor-pointer"
                title={revealPw ? "Ẩn mật khẩu" : "Hiện mật khẩu"}
              >
                {revealPw ? (
                  <EyeOff className="w-3.5 h-3.5" />
                ) : (
                  <Eye className="w-3.5 h-3.5" />
                )}
              </button>
            </div>
          </div>
        </div>

        {connectError && (
          <div className="px-3 py-2 rounded-xl bg-mv-danger-soft border border-mv-danger-border text-xs text-mv-danger-fg">
            {connectError}
          </div>
        )}

        <button
          type="button"
          disabled={connecting}
          onClick={onSubmitFileTransfer}
          className="w-full py-2.5 rounded-xl mv-btn-aurora disabled:opacity-50 text-xs font-bold flex items-center justify-center gap-2 cursor-pointer"
        >
          {connecting ? (
            <>
              <RefreshCw className="w-3.5 h-3.5 animate-spin" />
              <span>Đang thiết lập kênh truyền tệp QUIC...</span>
            </>
          ) : (
            <>
              <span>Mở Trình Quản Lý & Truyền Tệp P2P</span>
              <ArrowRight className="w-3.5 h-3.5" />
            </>
          )}
        </button>

        <div className="pt-2.5 border-t border-mv-subtle flex items-center justify-between text-[11px] text-mv-muted">
          <span className="flex items-center gap-1.5">
            <Lock className="w-3 h-3 text-mv-emerald-fg" />
            Chia khối 256 KB • Đối chiếu băm BLAKE3 toàn vẹn
          </span>
          <span className="font-mono">QUIC Stream</span>
        </div>
      </AuroraCard>
    </div>
  );
};

export const AuditLogTab: React.FC<{ snapshot: NodeStatusSnapshot | null }> = ({
  snapshot,
}) => {
  const logs = snapshot?.settings.audit_logs ?? [];

  return (
    <div className="max-w-4xl mx-auto space-y-4">
      <div className="flex items-center justify-between gap-3">
        <div>
          <h2 className="text-[15px] font-bold text-mv-fg">
            Nhật Ký Kiểm Toán Bảo Mật (Security Audit Log)
          </h2>
          <p className="text-xs text-mv-secondary mt-0.5">
            Ghi nhận đầy đủ thời gian, chiều kết nối và mã vân tay xác thực SPAKE2 / TLS 1.3 của mọi phiên
          </p>
        </div>
        <span className="font-mono text-[11px] px-3 py-1 rounded-full bg-mv-elevated border border-mv-subtle text-mv-secondary shadow-[inset_0_1px_0_var(--mv-specular-top)]">
          Tổng: {logs.length} bản ghi
        </span>
      </div>

      <AuroraCard spotlight={false} className="rounded-2xl overflow-hidden">
        <div className="px-4 py-2.5 bg-mv-elevated/80 border-b border-mv-subtle grid grid-cols-12 gap-3 text-[10px] font-bold uppercase tracking-wider text-mv-muted">
          <div className="col-span-2">Chiều phiên</div>
          <div className="col-span-4">Thiết bị đối tác</div>
          <div className="col-span-4">Chi tiết xác thực E2EE</div>
          <div className="col-span-2 text-right">Thời gian</div>
        </div>

        {logs.length === 0 ? (
          <div className="p-10 text-center text-xs text-mv-secondary">
            Chưa có nhật ký phiên kết nối nào được ghi nhận trên trạm máy này.
          </div>
        ) : (
          <div className="divide-y divide-mv-subtle">
            {logs.map((log) => {
              const incoming = log.event_type.startsWith("INCOMING");
              const isUpdate = log.event_type === "SOFTWARE_UPDATE";
              return (
                <div
                  key={log.id}
                  className="px-4 py-2.5 grid grid-cols-12 gap-3 items-center text-xs hover:bg-mv-hover/60 transition-colors"
                >
                  <div className="col-span-2">
                    <span
                      className={`inline-flex px-2 py-0.5 rounded-full border text-[10px] font-semibold ${
                        isUpdate
                          ? "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg"
                          : incoming
                          ? "bg-mv-amber-soft border-mv-amber-border text-mv-amber-fg"
                          : "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg"
                      }`}
                    >
                      {isUpdate
                        ? "Nâng cấp App"
                        : incoming
                        ? "Kết nối đến"
                        : "Kết nối đi"}
                    </span>
                  </div>
                  <div className="col-span-4 min-w-0">
                    <div className="font-semibold text-mv-fg truncate">
                      {log.peer_name}
                    </div>
                    <div className="text-[11px] font-mono text-mv-accent-fg tabular-nums">
                      {log.peer_id}
                    </div>
                  </div>
                  <div className="col-span-4 min-w-0 font-mono text-[11px] text-mv-secondary truncate">
                    {log.details}
                  </div>
                  <div className="col-span-2 text-right text-[11px] font-mono text-mv-muted tabular-nums">
                    {new Date(log.timestamp_ms).toLocaleString("vi-VN")}
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </AuroraCard>
    </div>
  );
};

interface SystemSettingsTabProps {
  snapshot: NodeStatusSnapshot;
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

const BACKDROP_OPTIONS: Array<{
  id: BackdropMaterial;
  title: string;
  badge: string;
  desc: string;
  swatch: string;
}> = [
  {
    id: "acrylic",
    title: "Acrylic Glass",
    badge: "Raycast",
    desc: "Kính mờ xuyên thấu nền cửa sổ trực tiếp (Win 11)",
    swatch:
      "from-indigo-500/45 via-sky-400/30 to-violet-500/40 backdrop-blur-md",
  },
  {
    id: "mica_alt",
    title: "Mica Alt",
    badge: "Linear",
    desc: "Kính phủ tông màu hình nền sâu, dịu mắt dài lâu",
    swatch: "from-slate-600/50 via-indigo-500/35 to-slate-900/70",
  },
  {
    id: "mica",
    title: "Mica Chuẩn",
    badge: "Fluent",
    desc: "Lớp kính tinh tế nhẹ nhàng theo hệ điều hành",
    swatch: "from-slate-500/35 via-sky-500/20 to-slate-800/55",
  },
  {
    id: "solid",
    title: "Đặc (Solid)",
    badge: "Tiết kiệm GPU",
    desc: "Tắt xuyên thấu DWM, tương phản tối đa mọi lúc",
    swatch: "from-slate-800 via-slate-900 to-indigo-950",
  },
];

export const SystemSettingsTab: React.FC<SystemSettingsTabProps> = ({
  snapshot,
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
  const [showUnattendedPw, setShowUnattendedPw] = useState(false);

  const launchAtStartup = snapshot.settings.launch_at_startup ?? false;
  const startMinimizedToTray = snapshot.settings.start_minimized_to_tray ?? true;
  const minimizeToTray = snapshot.settings.minimize_to_tray ?? true;
  const autostartBlockedReason = snapshot.autostart_blocked_reason ?? null;
  const autostartDisabledByOs = snapshot.autostart_disabled_by_os ?? false;
  const isPortable = snapshot.install_flavor === "Portable";

  const currentMaterial: BackdropMaterial =
    snapshot.settings.backdrop_material ?? "acrylic";
  const currentTheme: "dark" | "light" =
    snapshot.settings.theme === "light" ? "light" : "dark";

  const activeBackdropLabel = (() => {
    switch (activeBackdrop) {
      case "acrylic":
        return "Win11 DWM Acrylic";
      case "mica_alt":
        return "Win11 DWM Mica Alt";
      case "mica":
        return "Win11 DWM Mica";
      case "solid":
        return "Opaque Solid";
      default:
        return "CSS Aurora Glass";
    }
  })();

  return (
    <div className="max-w-4xl mx-auto space-y-4">
      {/* Card 0: Giao diện Futuristic Glassmorphism & Chất liệu Kính mờ DWM */}
      <AuroraCard as="section" tone="accent" className="rounded-2xl p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="flex items-start gap-3">
            <div className="w-8 h-8 rounded-xl bg-mv-accent-soft border border-mv-accent-border flex items-center justify-center shrink-0 mt-0.5 shadow-[inset_0_1px_0_var(--mv-specular-top)]">
              <Sparkles className="w-4 h-4 text-mv-accent-fg" />
            </div>
            <div>
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="text-sm font-bold text-mv-fg">
                  Giao diện Glassmorphism & Chất liệu Kính mờ
                </h3>
                <span className="inline-flex items-center gap-1.5 font-mono px-2 py-0.5 rounded-full text-[10px] font-semibold bg-mv-emerald-soft border border-mv-emerald-border text-mv-emerald-fg">
                  <Layers className="w-3 h-3" />
                  {activeBackdropLabel}
                </span>
              </div>
              <p className="text-xs text-mv-secondary mt-0.5">
                Tùy chỉnh sắc thái Aurora Dark / Frosted Light và chất liệu kính mờ bản địa Windows 11 DWM theo thời gian thực
              </p>
            </div>
          </div>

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
                    Aurora Dark
                  </span>
                ),
              },
              {
                value: "light",
                label: (
                  <span className="inline-flex items-center gap-1.5">
                    <Sun className="w-3 h-3" />
                    Frosted Light
                  </span>
                ),
              },
            ]}
          />
        </div>

        <div className="grid grid-cols-2 md:grid-cols-4 gap-2.5">
          {BACKDROP_OPTIONS.map((opt) => {
            const active = currentMaterial === opt.id;
            return (
              <button
                key={opt.id}
                type="button"
                onClick={() => onSaveSettings({ backdrop_material: opt.id })}
                className={`relative p-3 rounded-xl border text-left transition-all cursor-pointer ${
                  active
                    ? "bg-mv-elevated/90 border-mv-accent-border shadow-[0_0_20px_-6px_rgba(99,102,241,0.55),inset_0_1px_0_var(--mv-specular-top)]"
                    : "bg-mv-recessed/70 border-mv-subtle hover:border-mv-strong hover:bg-mv-elevated/55"
                }`}
              >
                {active && (
                  <motion.span
                    layoutId="mv-backdrop-active-ring"
                    transition={MV_SPRING_SNAPPY}
                    className="pointer-events-none absolute inset-0 rounded-xl ring-1 ring-indigo-400/60"
                  />
                )}
                <div
                  className={`h-8 rounded-lg mb-2.5 border border-white/15 bg-gradient-to-br ${opt.swatch} relative overflow-hidden`}
                >
                  <span className="absolute inset-x-0 top-0 h-1/2 bg-gradient-to-b from-white/25 to-transparent" />
                  <span className="absolute bottom-1.5 left-2 h-1.5 w-8 rounded-full bg-white/45" />
                </div>
                <div className="flex items-center justify-between gap-1">
                  <span className="text-xs font-bold text-mv-fg truncate">
                    {opt.title}
                  </span>
                  <span className="font-mono text-[9px] px-1.5 py-0.5 rounded bg-mv-panel border border-mv-subtle text-mv-accent-fg shrink-0">
                    {opt.badge}
                  </span>
                </div>
                <p className="text-[10.5px] text-mv-secondary mt-1 leading-snug">
                  {opt.desc}
                </p>
              </button>
            );
          })}
        </div>
      </AuroraCard>

      {/* Card 0.5: Khởi động cùng Windows & Khay hệ thống (System Tray) */}
      <AuroraCard as="section" tone="accent" className="rounded-2xl p-5 space-y-4">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="flex items-start gap-3 max-w-xl">
            <div className="w-8 h-8 rounded-xl bg-mv-accent-soft border border-mv-accent-border flex items-center justify-center shrink-0 mt-0.5 shadow-[inset_0_1px_0_var(--mv-specular-top)]">
              <Rocket className="w-4 h-4 text-mv-accent-fg" />
            </div>
            <div>
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="text-sm font-bold text-mv-fg">
                  Khởi động cùng Windows & Khay hệ thống
                </h3>
                {autostartDisabledByOs ? (
                  <span className="px-2 py-0.5 rounded-full text-[10px] font-semibold bg-mv-amber-soft border border-mv-amber-border text-mv-amber-fg">
                    Đang bị Task Manager tắt
                  </span>
                ) : launchAtStartup ? (
                  <span className="px-2 py-0.5 rounded-full text-[10px] font-semibold bg-mv-emerald-soft border border-mv-emerald-border text-mv-emerald-fg">
                    Tự khởi động: BẬT
                  </span>
                ) : (
                  <span className="px-2 py-0.5 rounded-full text-[10px] font-semibold bg-mv-elevated border border-mv-subtle text-mv-secondary">
                    Khay hệ thống sẵn sàng
                  </span>
                )}
              </div>
              <p className="text-xs text-mv-secondary mt-0.5">
                Tự động sẵn sàng nhận kết nối P2P khi đăng nhập Windows và chạy gọn dưới khay hệ thống không chiếm thanh tác vụ
              </p>
            </div>
          </div>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
          <div className="p-3.5 rounded-xl border border-mv-subtle bg-mv-elevated/70 flex items-center justify-between gap-3 shadow-[inset_0_1px_0_var(--mv-specular-top)]">
            <div className="min-w-0">
              <div className="text-xs font-semibold text-mv-fg">
                Khởi động cùng Windows
              </div>
              <div className="text-[11px] text-mv-secondary mt-0.5 leading-snug">
                Tự chạy khi đăng nhập tài khoản Windows
              </div>
            </div>
            <ToggleSwitch
              disabled={Boolean(autostartBlockedReason)}
              checked={launchAtStartup}
              label="Bật hoặc tắt khởi động cùng Windows"
              onChange={(checked) =>
                onSaveSettings({ launch_at_startup: checked })
              }
            />
          </div>

          <div
            className={`p-3.5 rounded-xl border border-mv-subtle bg-mv-elevated/70 flex items-center justify-between gap-3 shadow-[inset_0_1px_0_var(--mv-specular-top)] transition-opacity ${
              !launchAtStartup ? "opacity-65" : ""
            }`}
          >
            <div className="min-w-0">
              <div className="text-xs font-semibold text-mv-fg">
                Khởi động ẩn dưới khay
              </div>
              <div className="text-[11px] text-mv-secondary mt-0.5 leading-snug">
                Không bật cửa sổ lớn che màn hình lúc mới vào máy
              </div>
            </div>
            <ToggleSwitch
              disabled={!launchAtStartup}
              checked={startMinimizedToTray}
              label="Khởi động ẩn dưới khay hệ thống khi mở máy"
              onChange={(checked) =>
                onSaveSettings({ start_minimized_to_tray: checked })
              }
            />
          </div>

          <div className="p-3.5 rounded-xl border border-mv-subtle bg-mv-elevated/70 flex items-center justify-between gap-3 shadow-[inset_0_1px_0_var(--mv-specular-top)]">
            <div className="min-w-0">
              <div className="text-xs font-semibold text-mv-fg">
                Đóng cửa sổ (×) ẩn xuống khay
              </div>
              <div className="text-[11px] text-mv-secondary mt-0.5 leading-snug">
                Giữ P2P & Dịch vụ UAC trực tuyến khi đóng cửa sổ
              </div>
            </div>
            <ToggleSwitch
              checked={minimizeToTray}
              label="Thu gọn xuống khay hệ thống khi bấm nút đóng"
              onChange={(checked) =>
                onSaveSettings({ minimize_to_tray: checked })
              }
            />
          </div>
        </div>

        {autostartBlockedReason && (
          <div className="px-3.5 py-2.5 rounded-xl bg-mv-amber-soft border border-mv-amber-border text-mv-amber-fg text-xs flex items-start gap-2">
            <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" />
            <span>{autostartBlockedReason}</span>
          </div>
        )}

        {!autostartBlockedReason && autostartDisabledByOs && (
          <div className="px-3.5 py-2.5 rounded-xl bg-mv-amber-soft border border-mv-amber-border text-mv-amber-fg text-xs flex items-start gap-2">
            <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" />
            <span>
              Mục khởi động MinViewer hiện đang bị tắt trong Windows Task Manager (Startup Apps). Hãy bật lại công tắc <strong>Khởi động cùng Windows</strong> ở trên để mở khóa tự động.
            </span>
          </div>
        )}

        {!autostartBlockedReason && isPortable && (
          <div className="px-3.5 py-2 rounded-xl mv-glass-recessed text-[11px] text-mv-secondary">
            Đang chạy <strong>Bản Portable</strong>: khi bật tự khởi động, Windows sẽ đăng ký đường dẫn tệp hiện tại. Nếu bạn di chuyển tệp <code>.exe</code> sang thư mục khác, hãy tắt rồi bật lại công tắc này.
          </div>
        )}

        {settingsErrorMsg && (
          <div className="px-3.5 py-2.5 rounded-xl bg-mv-danger-soft border border-mv-danger-border text-mv-danger-fg text-xs">
            {settingsErrorMsg}
          </div>
        )}

        <div className="pt-2.5 flex flex-wrap items-center justify-between gap-3 border-t border-mv-subtle">
          <span className="text-[11px] text-mv-secondary">
            Nhấn chuột trái biểu tượng khay để mở lại nhanh • Nhấn chuột phải để sao chép ID & Mật khẩu hoặc thoát hẳn.
          </span>
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={() => void mvApi.hideToTray()}
              className="px-3 py-1.5 rounded-xl mv-btn-glass text-mv-fg text-xs font-semibold flex items-center gap-1.5 cursor-pointer"
            >
              <PanelBottomClose className="w-3.5 h-3.5" />
              <span>Thu xuống khay ngay</span>
            </button>
            <button
              type="button"
              onClick={() => void mvApi.quitApplication()}
              className="px-3 py-1.5 rounded-xl bg-mv-danger-soft hover:bg-mv-danger hover:text-white border border-mv-danger-border text-mv-danger-fg text-xs font-semibold flex items-center gap-1.5 transition-colors cursor-pointer"
            >
              <Power className="w-3.5 h-3.5" />
              <span>Thoát hoàn toàn</span>
            </button>
          </div>
        </div>
      </AuroraCard>

      {/* Card 1: Truy cập cố định không người trực (DPAPI) */}
      <AuroraCard as="section" tone="emerald" className="rounded-2xl p-5 space-y-4">
        <div className="flex items-start justify-between gap-4">
          <div className="flex items-start gap-3">
            <div className="w-8 h-8 rounded-xl bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center shrink-0 mt-0.5">
              <ShieldCheck className="w-4 h-4 text-mv-emerald-fg" />
            </div>
            <div>
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="text-sm font-bold text-mv-fg">
                  Truy cập cố định không người trực (Unattended Access)
                </h3>
                {snapshot.settings.has_unattended_password && (
                  <span className="px-2 py-0.5 rounded-full text-[10px] font-semibold bg-mv-emerald-soft text-mv-emerald-fg border border-mv-emerald-border">
                    ✓ Đã bảo vệ bằng Windows DPAPI
                  </span>
                )}
              </div>
              <p className="text-xs text-mv-secondary mt-0.5">
                Khóa dẫn xuất Argon2id được mã hóa phần cứng gắn chặt với tài khoản Windows cục bộ (không lưu mật khẩu thuần)
              </p>
            </div>
          </div>

          <div className="flex items-center gap-2 shrink-0">
            <span className="text-[11px] font-semibold text-mv-secondary">
              {snapshot.settings.unattended_enabled ? "BẬT" : "TẮT"}
            </span>
            <ToggleSwitch
              disabled={!snapshot.settings.has_unattended_password}
              checked={snapshot.settings.unattended_enabled}
              label="Bật/tắt truy cập cố định"
              onChange={(checked) =>
                onSaveSettings({ unattended_enabled: checked })
              }
            />
          </div>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-2 gap-3.5 pt-1">
          <div>
            <label className="block text-[11px] font-semibold text-mv-secondary mb-1.5">
              Tên hiển thị của máy này trên mạng P2P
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
                  className="w-full px-3 py-2 rounded-xl mv-input-glass text-xs font-semibold text-mv-fg"
                />
                <span className="hidden sm:inline font-mono text-[10px] text-mv-muted absolute right-2.5 top-1/2 -translate-y-1/2 pointer-events-none">
                  ID: {snapshot.formatted_partner_id}
                </span>
              </div>
              {deviceNameDirty && (
                <button
                  type="button"
                  onClick={onCommitDeviceName}
                  className="px-3.5 py-2 rounded-xl mv-btn-aurora text-xs font-semibold shrink-0 cursor-pointer"
                >
                  Lưu
                </button>
              )}
            </div>
          </div>

          <form onSubmit={onSaveUnattended}>
            <label className="block text-[11px] font-semibold text-mv-secondary mb-1.5">
              {snapshot.settings.has_unattended_password
                ? "Đổi mật khẩu cố định mới (Zero-Knowledge Hash)"
                : "Đặt mật khẩu truy cập cố định"}
            </label>
            <div className="flex gap-1.5">
              <div className="relative flex-1 min-w-0">
                <input
                  type={showUnattendedPw ? "text" : "password"}
                  value={unattendedPwInput}
                  onChange={(e) => onChangeUnattendedPw(e.target.value)}
                  placeholder="Tối thiểu 6 ký tự..."
                  className="w-full pl-3 pr-8 py-2 rounded-xl mv-input-glass text-xs font-mono text-mv-fg"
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
                disabled={savingUnattended || unattendedPwInput.trim().length < 6}
                className="px-3.5 py-2 rounded-xl mv-btn-aurora disabled:opacity-40 text-xs font-semibold shrink-0 cursor-pointer"
              >
                {savingUnattended ? "..." : "Đặt"}
              </button>
              {snapshot.settings.has_unattended_password && (
                <button
                  type="button"
                  disabled={savingUnattended}
                  onClick={onClearUnattended}
                  className="px-3 py-2 rounded-xl bg-mv-danger-soft hover:bg-mv-danger hover:text-white border border-mv-danger-border text-xs font-semibold text-mv-danger-fg shrink-0 transition-colors cursor-pointer"
                  title="Xóa mật khẩu cố định khỏi máy"
                >
                  Xóa
                </button>
              )}
            </div>
          </form>
        </div>

        {unattendedStatusMsg && (
          <div className="text-xs font-medium text-mv-emerald-fg">
            {unattendedStatusMsg}
          </div>
        )}
      </AuroraCard>

      {/* Card 2: Kiến trúc Mạng P2P, Codec & Chẩn đoán NAT */}
      <AuroraCard as="section" className="rounded-2xl p-5 space-y-4">
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="w-8 h-8 rounded-xl bg-mv-accent-soft border border-mv-accent-border flex items-center justify-center shrink-0">
              <Wifi className="w-4 h-4 text-mv-accent-fg" />
            </div>
            <div>
              <h3 className="text-sm font-bold text-mv-fg">
                Mạng P2P Phi tập trung, Codec & Chẩn đoán NAT
              </h3>
              <p className="text-xs text-mv-secondary">
                Giao thức truyền dẫn trực tiếp QUIC over UDP và tối ưu bộ mã hóa màn hình theo thời gian thực
              </p>
            </div>
          </div>
          <span className="hidden sm:inline font-mono text-[10.5px] px-2.5 py-1 rounded-full bg-mv-recessed border border-mv-subtle text-mv-secondary">
            UDP QUIC: Live
          </span>
        </div>

        <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
          <div className="p-3 rounded-xl border border-mv-subtle bg-mv-elevated/70 flex items-center justify-between gap-3 shadow-[inset_0_1px_0_var(--mv-specular-top)]">
            <div>
              <div className="text-xs font-semibold text-mv-fg">
                Đục lỗ NAT hai chiều
              </div>
              <div className="text-[11px] text-mv-secondary mt-0.5">
                STUN + Dự phòng Relay E2EE
              </div>
            </div>
            <ToggleSwitch
              checked={snapshot.settings.enable_fallback_relay}
              onChange={(checked) =>
                onSaveSettings({ enable_fallback_relay: checked })
              }
            />
          </div>

          <div className="p-3 rounded-xl border border-mv-subtle bg-mv-elevated/70 flex items-center justify-between gap-3 shadow-[inset_0_1px_0_var(--mv-specular-top)]">
            <div>
              <div className="text-xs font-semibold text-mv-fg">
                Khám phá mạng LAN
              </div>
              <div className="text-[11px] text-mv-secondary mt-0.5">
                UDP Multicast + Ed25519
              </div>
            </div>
            <ToggleSwitch
              checked={snapshot.settings.enable_lan_discovery}
              onChange={(checked) =>
                onSaveSettings({ enable_lan_discovery: checked })
              }
            />
          </div>

          <div className="p-3 rounded-xl border border-mv-subtle bg-mv-elevated/70 flex flex-col justify-between gap-1.5 shadow-[inset_0_1px_0_var(--mv-specular-top)]">
            <label className="text-[10px] font-bold uppercase tracking-wider text-mv-muted">
              Cấu hình Codec hiển thị
            </label>
            <select
              value={snapshot.settings.preferred_codec}
              onChange={(e) =>
                onSaveSettings({
                  preferred_codec:
                    e.target.value as AppSettings["preferred_codec"],
                })
              }
              className="w-full px-2.5 py-1.5 rounded-lg mv-input-glass text-xs font-medium text-mv-fg"
            >
              <option value="DirtyTilesJpeg">
                4:4:4 Crisp Dirty-Tiles (0% CPU tĩnh)
              </option>
              <option value="H264AnnexB">
                H.264 Low-Latency (Mượt video + ABR)
              </option>
            </select>
          </div>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-12 gap-3 text-xs">
          <div className="sm:col-span-4 p-3 rounded-xl mv-glass-recessed">
            <div className="text-[10px] font-bold uppercase tracking-wider text-mv-muted">
              Phân loại NAT (NAT Type)
            </div>
            <div className="font-mono font-bold mt-1 text-mv-emerald-fg flex items-center gap-1.5">
              <StatusDot color="emerald" size="xs" />
              <span>{snapshot.diagnostics?.topology ?? "Đang kiểm tra..."}</span>
            </div>
          </div>

          <div className="sm:col-span-4 p-3 rounded-xl mv-glass-recessed">
            <div className="text-[10px] font-bold uppercase tracking-wider text-mv-muted">
              STUN Reflexive Public
            </div>
            <div className="font-mono font-semibold mt-1 text-mv-fg truncate">
              {snapshot.diagnostics?.public_ipv4 ?? "Nội bộ LAN"}
            </div>
          </div>

          <div className="sm:col-span-4 p-3 rounded-xl mv-glass-recessed flex items-center justify-between gap-2">
            <div className="min-w-0">
              <div className="text-[10px] font-bold uppercase tracking-wider text-mv-muted">
                Địa chỉ LAN Nội bộ
              </div>
              <div className="font-mono font-semibold mt-1 text-mv-fg truncate">
                {snapshot.diagnostics?.local_ipv4s.join(", ") || "127.0.0.1"}
              </div>
            </div>
            <button
              type="button"
              disabled={diagRefreshing}
              onClick={onRefreshDiagnostics}
              className="px-2.5 py-1.5 rounded-xl mv-btn-glass text-[11px] font-semibold text-mv-fg flex items-center gap-1.5 shrink-0 cursor-pointer"
            >
              <RefreshCw
                className={`w-3 h-3 ${diagRefreshing ? "animate-spin" : ""}`}
              />
              <span>Chẩn đoán</span>
            </button>
          </div>
        </div>
      </AuroraCard>

      {/* Card 3: Dịch vụ Hệ thống Windows Session 0 (UAC) */}
      <AuroraCard
        as="section"
        className="rounded-2xl p-5 flex flex-wrap items-center justify-between gap-4"
      >
        <div className="flex items-start gap-3 max-w-xl">
          <div className="w-8 h-8 rounded-xl bg-mv-elevated border border-mv-subtle flex items-center justify-center shrink-0 mt-0.5">
            <Activity className="w-4 h-4 text-mv-accent-fg" />
          </div>
          <div>
            <div className="flex items-center gap-2">
              <h3 className="text-sm font-bold text-mv-fg">
                Dịch vụ Nền Windows (MinViewerService • Session 0)
              </h3>
              <span
                className={`px-2 py-0.5 rounded-full text-[10px] font-semibold border ${
                  snapshot.service_state === "Running"
                    ? "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg"
                    : snapshot.service_state === "Stopped"
                    ? "bg-mv-amber-soft border-mv-amber-border text-mv-amber-fg"
                    : "bg-mv-elevated border-mv-subtle text-mv-secondary"
                }`}
              >
                {snapshot.service_state === "Running"
                  ? "Đang hoạt động"
                  : snapshot.service_state === "Stopped"
                  ? "Đã cài • Đang dừng"
                  : "Chưa cài đặt"}
              </span>
            </div>
            <p className="text-xs text-mv-secondary mt-0.5">
              Cho phép truyền hình ảnh và điều khiển chuột/phím xuyên qua hộp thoại bảo mật UAC và màn hình khóa Windows (Win+L). Tự động bật khi mở MinViewer và dừng hoàn toàn khi bạn tắt app.
            </p>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {snapshot.service_state !== "Running" && (
            <button
              type="button"
              disabled={serviceBusy}
              onClick={() => onManageService(true)}
              className="px-3.5 py-2 rounded-xl mv-btn-aurora text-xs font-semibold flex items-center gap-1.5 cursor-pointer"
            >
              <Shield className="w-3.5 h-3.5" />
              <span>
                {snapshot.service_state === "Stopped"
                  ? "Khởi động Dịch vụ UAC"
                  : "Cài đặt & Chạy Dịch vụ UAC"}
              </span>
            </button>
          )}

          {(snapshot.service_state === "Running" ||
            snapshot.service_state === "Stopped") && (
            <button
              type="button"
              disabled={serviceBusy}
              onClick={() => onManageService(false)}
              className="px-3.5 py-2 rounded-xl bg-mv-danger-soft hover:bg-mv-danger hover:text-white border border-mv-danger-border text-mv-danger-fg text-xs font-semibold transition-colors cursor-pointer"
            >
              Gỡ Dịch vụ Hệ thống
            </button>
          )}

          {!snapshot.is_elevated_admin && (
            <button
              type="button"
              onClick={() => void mvApi.elevateCurrentApp()}
              className="px-3.5 py-2 rounded-xl mv-btn-glass text-mv-fg text-xs font-semibold cursor-pointer"
            >
              Chạy quyền Administrator
            </button>
          )}
        </div>
      </AuroraCard>

      {/* Card 4: Cập nhật Phần mềm Tự động (Ed25519 Signed Auto-Updater) */}
      <AuroraCard as="section" className="rounded-2xl p-5 space-y-3.5">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="flex items-start gap-3 max-w-xl">
            <div className="w-8 h-8 rounded-xl bg-mv-accent-soft border border-mv-accent-border flex items-center justify-center shrink-0 mt-0.5">
              <ArrowUpCircle className="w-4 h-4 text-mv-accent-fg" />
            </div>
            <div>
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="text-sm font-bold text-mv-fg">
                  Phiên bản & Cập nhật Tự động
                </h3>
                <span className="font-mono px-2 py-0.5 rounded-full text-[10px] font-semibold bg-mv-elevated border border-mv-subtle text-mv-secondary">
                  v{snapshot.app_version} •{" "}
                  {snapshot.install_flavor === "Portable"
                    ? "Bản Portable"
                    : "Bản Cài đặt"}
                </span>
                {updater?.available && (
                  <span className="px-2 py-0.5 rounded-full text-[10px] font-semibold bg-mv-emerald-soft border border-mv-emerald-border text-mv-emerald-fg">
                    Có bản mới v{updater.available.version}
                  </span>
                )}
              </div>
              <p className="text-xs text-mv-secondary mt-0.5">
                Kiểm tra bản phát hành mới từ GitHub Releases, xác thực chữ ký số Ed25519 + BLAKE3 và tự động nâng cấp không mất cấu hình.
              </p>
            </div>
          </div>

          <div className="flex items-center gap-2 shrink-0">
            <span className="text-[11px] font-semibold text-mv-secondary">
              Tự động kiểm tra
            </span>
            <ToggleSwitch
              checked={snapshot.settings.auto_check_updates ?? true}
              label="Tự động kiểm tra phiên bản mới"
              onChange={(checked) =>
                onSaveSettings({ auto_check_updates: checked })
              }
            />
          </div>
        </div>

        <div className="pt-2.5 flex flex-wrap items-center justify-between gap-3 border-t border-mv-subtle">
          <div className="text-xs text-mv-secondary flex items-center gap-1.5">
            {updateFeedbackMsg ? (
              <span className="font-medium text-mv-emerald-fg flex items-center gap-1.5">
                <CheckCircle2 className="w-3.5 h-3.5 shrink-0" />
                <span>{updateFeedbackMsg}</span>
              </span>
            ) : updater?.last_error ? (
              <span className="text-mv-danger-fg">{updater.last_error}</span>
            ) : updater?.last_checked_unix_ms ? (
              <span>
                Lần kiểm tra gần nhất:{" "}
                <span className="font-mono text-mv-fg">
                  {new Date(updater.last_checked_unix_ms).toLocaleTimeString(
                    "vi-VN"
                  )}
                </span>
              </span>
            ) : (
              <span>Tự động kiểm tra ngầm mỗi khi mở ứng dụng và định kỳ 6 giờ.</span>
            )}
          </div>

          <div className="flex items-center gap-2">
            {updater?.available && (
              <button
                type="button"
                onClick={onOpenUpdateModal}
                className="px-3.5 py-2 rounded-xl mv-btn-aurora text-xs font-semibold flex items-center gap-1.5 cursor-pointer"
              >
                <ArrowUpCircle className="w-3.5 h-3.5" />
                <span>Cập nhật lên v{updater.available.version}</span>
              </button>
            )}

            <button
              type="button"
              disabled={updater?.checking || updater?.downloading}
              onClick={onManualCheckUpdate}
              className="px-3.5 py-2 rounded-xl mv-btn-glass disabled:opacity-50 text-mv-fg text-xs font-semibold flex items-center gap-1.5 cursor-pointer"
            >
              <RefreshCw
                className={`w-3.5 h-3.5 ${
                  updater?.checking ? "animate-spin" : ""
                }`}
              />
              <span>
                {updater?.checking ? "Đang kiểm tra..." : "Kiểm tra cập nhật ngay"}
              </span>
            </button>
          </div>
        </div>
      </AuroraCard>
    </div>
  );
};
