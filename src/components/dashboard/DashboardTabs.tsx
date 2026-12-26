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
  Eye,
  EyeOff,
  FolderSync,
  Gauge,
  KeyRound,
  Laptop,
  Layers,
  Lock,
  Moon,
  Palette,
  PanelBottomClose,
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
  onUpdateSavedPeers: (peers: AppSettings["saved_peers"]) => void;
  onQuickConnect: (partnerId: string, mode?: SessionMode) => void;
}

export const ContactsTab: React.FC<ContactsTabProps> = ({
  snapshot,
  onUpdateSavedPeers,
  onQuickConnect,
}) => {
  const [filter, setFilter] = useState<"all" | "fav">("all");
  const [query, setQuery] = useState("");
  const allPeers = snapshot?.settings.saved_peers ?? [];
  const favCount = allPeers.filter((p) => p.is_favorite).length;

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

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-[19px] font-semibold tracking-[-0.02em] text-mv-fg">
            Thiết bị đã lưu
          </h1>
          <p className="text-[12.5px] text-mv-secondary mt-0.5">
            Các máy đối tác đã từng kết nối được lưu cục bộ để truy cập lại nhanh chóng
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

      {allPeers.length > 0 && (
        <div className="relative max-w-sm">
          <Search className="w-4 h-4 text-mv-muted absolute left-3 top-1/2 -translate-y-1/2" />
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Tìm theo tên máy hoặc Partner ID..."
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
              ? "Không tìm thấy thiết bị phù hợp"
              : filter === "fav"
              ? "Chưa có thiết bị yêu thích nào"
              : "Sổ địa chỉ thiết bị đang trống"}
          </div>
          <p className="text-[12.5px] text-mv-secondary mt-1 max-w-md mx-auto">
            {query.trim()
              ? "Hãy thử từ khóa hoặc mã Partner ID khác."
              : "Khi bạn kết nối thành công tới một máy đối tác, Partner ID 9 số sẽ tự động được lưu tại đây."}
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
                          ).toLocaleDateString("vi-VN")}
                        </span>
                      </>
                    )}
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
                  className="ml-1 px-3 py-1.5 rounded-lg mv-btn-primary text-[12px] font-medium flex items-center gap-1 cursor-pointer"
                >
                  <span>Kết nối</span>
                  <ArrowRight className="w-3 h-3" />
                </button>
              </div>
            </StudioCard>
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
    <div className="space-y-5">
      <div>
        <h1 className="text-[19px] font-semibold tracking-[-0.02em] text-mv-fg">
          Truyền tệp nhanh P2P
        </h1>
        <p className="text-[12.5px] text-mv-secondary mt-0.5">
          Mở thẳng trình quản lý tệp 2 cột mà không cần truyền hình ảnh màn hình, tiết kiệm băng thông tối đa
        </p>
      </div>

      <StudioCard className="rounded-xl p-6 max-w-lg space-y-4">
        <div className="flex items-center justify-between gap-3">
          <div className="flex items-center gap-2.5">
            <div className="w-8 h-8 rounded-lg bg-mv-emerald-soft border border-mv-emerald-border flex items-center justify-center shrink-0">
              <FolderSync className="w-4 h-4 text-mv-emerald-fg" />
            </div>
            <h2 className="text-[14.5px] font-semibold text-mv-fg">
              Kết nối kênh truyền tệp
            </h2>
          </div>
          <StudioBadge tone="emerald" mono>
            BLAKE3 Resume
          </StudioBadge>
        </div>

        <div className="space-y-4 pt-1">
          <div>
            <label
              htmlFor="ft-id-input"
              className="block text-[12px] font-medium text-mv-secondary mb-1.5"
            >
              ID đối tác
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
              Mật khẩu đối tác
            </label>
            <div className="relative">
              <KeyRound className="w-4 h-4 text-mv-muted absolute left-3 top-1/2 -translate-y-1/2" />
              <input
                id="ft-pw-input"
                type={revealPw ? "text" : "password"}
                value={targetPassword}
                onChange={(e) => onChangePassword(e.target.value)}
                placeholder="Mật khẩu phiên hoặc cố định"
                className="w-full pl-9 pr-9 py-2.5 rounded-lg mv-input text-[13px] font-mono text-mv-fg placeholder:text-mv-muted/60"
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
          <div className="px-3 py-2 rounded-lg bg-mv-danger-soft border border-mv-danger-border text-[12px] text-mv-danger-fg">
            {connectError}
          </div>
        )}

        <button
          type="button"
          disabled={connecting}
          onClick={onSubmitFileTransfer}
          className="w-full py-2.5 rounded-lg mv-btn-primary disabled:opacity-50 text-[13px] font-semibold flex items-center justify-center gap-2 cursor-pointer"
        >
          {connecting ? (
            <>
              <RefreshCw className="w-4 h-4 animate-spin mv-spin-essential" />
              <span>Đang mở kênh truyền tệp QUIC...</span>
            </>
          ) : (
            <>
              <span>Mở Trình Quản lý & Truyền tệp</span>
              <ArrowRight className="w-4 h-4" />
            </>
          )}
        </button>

        <div className="pt-3 border-t border-mv-subtle flex items-center justify-between text-[11.5px] text-mv-muted">
          <span className="flex items-center gap-1.5">
            <Lock className="w-3.5 h-3.5 text-mv-emerald-fg" />
            <span>Chia khối 256 KB • Kiểm tra toàn vẹn BLAKE3</span>
          </span>
          <span className="font-mono">QUIC</span>
        </div>
      </StudioCard>
    </div>
  );
};

export const AuditLogTab: React.FC<{ snapshot: NodeStatusSnapshot | null }> = ({
  snapshot,
}) => {
  const [kindFilter, setKindFilter] = useState<
    "all" | "incoming" | "outgoing" | "update"
  >("all");
  const logs = snapshot?.settings.audit_logs ?? [];

  const filteredLogs = useMemo(() => {
    if (kindFilter === "all") return logs;
    return logs.filter((log) => {
      if (kindFilter === "update") return log.event_type === "SOFTWARE_UPDATE";
      if (kindFilter === "incoming")
        return log.event_type.startsWith("INCOMING");
      return (
        !log.event_type.startsWith("INCOMING") &&
        log.event_type !== "SOFTWARE_UPDATE"
      );
    });
  }, [logs, kindFilter]);

  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-[19px] font-semibold tracking-[-0.02em] text-mv-fg">
            Nhật ký bảo mật
          </h1>
          <p className="text-[12.5px] text-mv-secondary mt-0.5">
            Lịch sử kết nối P2P, chiều truy cập và mã vân tay xác thực SPAKE2 / TLS 1.3
          </p>
        </div>

        <SegmentedControl
          size="xs"
          value={kindFilter}
          onChange={setKindFilter}
          options={[
            { value: "all", label: `Tất cả (${logs.length})` },
            { value: "incoming", label: "Đến" },
            { value: "outgoing", label: "Đi" },
            { value: "update", label: "Cập nhật" },
          ]}
        />
      </div>

      <StudioCard className="rounded-xl overflow-hidden">
        <div className="px-4 py-2.5 bg-mv-elevated border-b border-mv-subtle grid grid-cols-12 gap-3 text-[11px] font-semibold text-mv-secondary">
          <div className="col-span-2">Loại</div>
          <div className="col-span-4">Thiết bị đối tác</div>
          <div className="col-span-4">Chi tiết xác thực</div>
          <div className="col-span-2 text-right">Thời gian</div>
        </div>

        {filteredLogs.length === 0 ? (
          <div className="p-10 text-center text-[12.5px] text-mv-secondary">
            Chưa có bản ghi nhật ký phù hợp trên thiết bị này.
          </div>
        ) : (
          <div className="divide-y divide-mv-subtle">
            {filteredLogs.map((log) => {
              const incoming = log.event_type.startsWith("INCOMING");
              const isUpdate = log.event_type === "SOFTWARE_UPDATE";
              return (
                <div
                  key={log.id}
                  className="px-4 py-3 grid grid-cols-12 gap-3 items-center text-[12.5px] hover:bg-mv-hover transition-colors"
                >
                  <div className="col-span-2">
                    <StudioBadge
                      tone={
                        isUpdate ? "emerald" : incoming ? "amber" : "accent"
                      }
                    >
                      {isUpdate
                        ? "Cập nhật"
                        : incoming
                        ? "Kết nối đến"
                        : "Kết nối đi"}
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
                    {new Date(log.timestamp_ms).toLocaleString("vi-VN")}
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

const PERF_TIERS: Array<{
  id: PerformanceMode;
  title: string;
  tag: string;
  desc: string;
  highlights: string[];
  icon: React.ElementType;
}> = [
  {
    id: "full",
    title: "Đầy đủ",
    tag: "Máy mạnh",
    desc: "Trải nghiệm trực quan cao cấp nhất với kính DWM nhẹ và chuyển cảnh mượt.",
    highlights: [
      "Hỗ trợ Mica / Mica Alt / Acrylic",
      "Bóng đổ tinh tế & chuyển cảnh mượt",
      "Mặc định 60 FPS khi điều khiển",
    ],
    icon: Sparkles,
  },
  {
    id: "balanced",
    title: "Cân bằng",
    tag: "Khuyên dùng",
    desc: "Giao diện sắc nét, loại bỏ hoàn toàn CSS blur nặng để máy luôn mát và nhanh.",
    highlights: [
      "0% CSS backdrop-blur trên mọi thẻ",
      "Chuyển tab tức thì, tiết kiệm GPU",
      "Mặc định 60 FPS, toolbar không blur",
    ],
    icon: Gauge,
  },
  {
    id: "low_spec",
    title: "Máy cấu hình yếu",
    tag: "Siêu mượt",
    desc: "Tối ưu triệt để CPU, GPU và RAM cho laptop văn phòng, máy cũ hoặc máy ảo.",
    highlights: [
      "Tắt toàn bộ kính mờ DWM, bóng đổ & animation",
      "Giảm tần suất polling nền & dừng khi ẩn khay",
      "Tự động 30 FPS + tối ưu canvas & chuột 60Hz",
    ],
    icon: Zap,
  },
];

const BACKDROP_OPTIONS: Array<{
  id: BackdropMaterial;
  title: string;
  desc: string;
  swatch: string;
}> = [
  {
    id: "mica",
    title: "Mica Chuẩn",
    desc: "Nhẹ nhàng theo hình nền Windows 11, tiêu thụ GPU rất thấp",
    swatch: "from-slate-500/30 to-slate-800/50",
  },
  {
    id: "mica_alt",
    title: "Mica Alt",
    desc: "Tông sâu hơn, phù hợp cửa sổ làm việc nhiều tab",
    swatch: "from-slate-600/40 to-slate-900/75",
  },
  {
    id: "acrylic",
    title: "Acrylic",
    desc: "Kính mờ xuyên thấu trực tiếp (chỉ kích hoạt ở mức Đầy đủ)",
    swatch: "from-mv-accent/35 via-mv-accent-soft to-slate-900/60",
  },
  {
    id: "solid",
    title: "Đặc (Solid)",
    desc: "Tắt xuyên thấu DWM hoàn toàn, tương phản cao nhất",
    swatch: "from-slate-800 to-slate-950",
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
  const [section, setSection] = useState<SettingsSection>("appearance");
  const [showUnattendedPw, setShowUnattendedPw] = useState(false);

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
    if (perfMode === "low_spec") return "Đặc (Khóa theo Máy yếu)";
    switch (activeBackdrop) {
      case "acrylic":
        return "Win11 DWM Acrylic";
      case "mica_alt":
        return "Win11 DWM Mica Alt";
      case "mica":
        return "Win11 DWM Mica";
      case "solid":
        return "Bề mặt Đặc (Solid)";
      default:
        return "Studio Đặc";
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
          Cài đặt hệ thống
        </h1>
        <p className="text-[12.5px] text-mv-secondary mt-0.5">
          Tinh chỉnh giao diện, hiệu năng cho phần cứng của bạn, bảo mật truy cập và mạng P2P
        </p>
      </div>

      {/* Categorized Horizontal Sub-Tabs */}
      <div className="flex flex-wrap items-center gap-1.5 border-b border-mv-subtle pb-3">
        {(
          [
            ["appearance", Palette, "Giao diện & Hiệu năng"],
            ["system", Rocket, "Hệ thống & Khay"],
            ["unattended", ShieldCheck, "Truy cập cố định"],
            ["network", Wifi, "Mạng & Video"],
            ["updates", ArrowUpCircle, "Cập nhật"],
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

      {/* SECTION 1: Giao diện & Hiệu năng */}
      {section === "appearance" && (
        <div className="space-y-4">
          {/* Performance Tier Selector */}
          <StudioCard as="section" className="rounded-xl p-4 space-y-3.5">
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div>
                <div className="flex flex-wrap items-center gap-2">
                  <h2 className="text-[14.5px] font-semibold text-mv-fg">
                    Chế độ Hiệu năng & Tối ưu Phần cứng
                  </h2>
                  {hw && (
                    <StudioBadge mono>
                      <Cpu className="w-3 h-3" />
                      {hw.cpu_cores} luồng{ramLabel ? ` • ${ramLabel}` : ""}
                    </StudioBadge>
                  )}
                </div>
                <p className="text-[12.5px] text-mv-secondary mt-0.5">
                  Chọn mức phù hợp với máy của bạn. Chế độ Máy yếu giúp ứng dụng phản hồi tức thì và nhẹ tối đa.
                </p>
              </div>
            </div>

            {hw?.low_spec_reason && perfMode !== "low_spec" && (
              <div className="px-3.5 py-2.5 rounded-lg bg-mv-amber-soft border border-mv-amber-border text-[12px] text-mv-amber-fg flex items-center justify-between gap-3">
                <span>{hw.low_spec_reason}</span>
                <button
                  type="button"
                  onClick={() =>
                    onSaveSettings({ performance_mode: "low_spec" })
                  }
                  className="px-2.5 py-1 rounded-md mv-btn-primary text-[11.5px] font-medium shrink-0 cursor-pointer"
                >
                  Áp dụng ngay
                </button>
              </div>
            )}

            <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
              {PERF_TIERS.map((tier) => {
                const active = perfMode === tier.id;
                const Icon = tier.icon;
                return (
                  <button
                    key={tier.id}
                    type="button"
                    onClick={() =>
                      onSaveSettings({ performance_mode: tier.id })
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
                              active ? "text-mv-accent-fg" : "text-mv-secondary"
                            }`}
                          />
                          {tier.title}
                        </span>
                        <StudioBadge
                          tone={
                            active
                              ? "accent"
                              : tier.id === "low_spec"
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
              })}
            </div>
          </StudioCard>

          {/* Theme & Window Backdrop Material */}
          <StudioCard as="section" className="rounded-xl p-4 space-y-3.5">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div>
                <div className="flex flex-wrap items-center gap-2">
                  <h2 className="text-[14.5px] font-semibold text-mv-fg">
                    Chủ đề màu & Chất liệu cửa sổ
                  </h2>
                  <StudioBadge mono>
                    <Layers className="w-3 h-3" />
                    {activeBackdropLabel}
                  </StudioBadge>
                </div>
                <p className="text-[12.5px] text-mv-secondary mt-0.5">
                  Tùy chỉnh giao diện Tối / Sáng và hiệu ứng nền cửa sổ Windows 11
                </p>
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
                        Tối (Deep Sky Slate)
                      </span>
                    ),
                  },
                  {
                    value: "light",
                    label: (
                      <span className="inline-flex items-center gap-1.5">
                        <Sun className="w-3 h-3" />
                        Sáng (Warm Porcelain)
                      </span>
                    ),
                  },
                ]}
              />
            </div>

            {perfMode === "low_spec" && (
              <div className="px-3.5 py-2 rounded-lg mv-surface-recessed text-[12px] text-mv-secondary">
                Chế độ <strong>Máy cấu hình yếu</strong> đang tự động khóa chất liệu cửa sổ về <strong>Đặc (Solid)</strong> để giảm 100% tải kính mờ DWM. Tùy chọn bên dưới sẽ được áp dụng lại khi bạn chuyển về Cân bằng hoặc Đầy đủ.
              </div>
            )}

            <div className="grid grid-cols-2 md:grid-cols-4 gap-3">
              {BACKDROP_OPTIONS.map((opt) => {
                const active = currentMaterial === opt.id;
                const lockedByPerf =
                  perfMode === "low_spec" && opt.id !== "solid";
                return (
                  <button
                    key={opt.id}
                    type="button"
                    disabled={lockedByPerf}
                    onClick={() =>
                      onSaveSettings({ backdrop_material: opt.id })
                    }
                    className={`p-3 rounded-xl border text-left transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed ${
                      active && !lockedByPerf
                        ? "bg-mv-accent-soft border-mv-accent"
                        : "bg-mv-recessed border-mv-subtle hover:border-mv-strong"
                    }`}
                  >
                    <div
                      className={`h-7 rounded-md mb-2.5 border border-white/10 bg-gradient-to-br ${opt.swatch}`}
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

      {/* SECTION 2: Hệ thống & Khay */}
      {section === "system" && (
        <div className="space-y-5">
          <StudioCard as="section" className="rounded-xl p-5 space-y-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div>
                <h2 className="text-[14.5px] font-semibold text-mv-fg">
                  Khởi động cùng Windows & Khay hệ thống
                </h2>
                <p className="text-[12.5px] text-mv-secondary mt-0.5">
                  Giữ kết nối P2P sẵn sàng ngay khi mở máy mà không chiếm thanh tác vụ
                </p>
              </div>
              {autostartDisabledByOs ? (
                <StudioBadge tone="amber">Đang bị Task Manager tắt</StudioBadge>
              ) : launchAtStartup ? (
                <StudioBadge tone="emerald">Tự khởi động: Bật</StudioBadge>
              ) : (
                <StudioBadge>Khay hệ thống sẵn sàng</StudioBadge>
              )}
            </div>

            <div className="divide-y divide-mv-subtle rounded-xl mv-surface-recessed">
              <div className="p-3.5 flex items-center justify-between gap-4">
                <div>
                  <div className="text-[13px] font-medium text-mv-fg">
                    Khởi động cùng Windows
                  </div>
                  <div className="text-[12px] text-mv-secondary mt-0.5">
                    Tự động chạy MinViewer khi bạn đăng nhập tài khoản Windows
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
                className={`p-3.5 flex items-center justify-between gap-4 ${
                  !launchAtStartup ? "opacity-55" : ""
                }`}
              >
                <div>
                  <div className="text-[13px] font-medium text-mv-fg">
                    Khởi động ẩn dưới khay hệ thống
                  </div>
                  <div className="text-[12px] text-mv-secondary mt-0.5">
                    Không mở cửa sổ lớn che màn hình khi mới khởi động máy
                  </div>
                </div>
                <ToggleSwitch
                  disabled={!launchAtStartup}
                  checked={startMinimizedToTray}
                  label="Khởi động ẩn dưới khay hệ thống"
                  onChange={(checked) =>
                    onSaveSettings({ start_minimized_to_tray: checked })
                  }
                />
              </div>

              <div className="p-3.5 flex items-center justify-between gap-4">
                <div>
                  <div className="text-[13px] font-medium text-mv-fg">
                    Bấm đóng (×) để thu gọn xuống khay
                  </div>
                  <div className="text-[12px] text-mv-secondary mt-0.5">
                    Giữ P2P và Dịch vụ UAC trực tuyến khi đóng cửa sổ chính (dừng polling UI hoàn toàn)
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
              <div className="px-3.5 py-2.5 rounded-lg bg-mv-amber-soft border border-mv-amber-border text-mv-amber-fg text-[12px] flex items-start gap-2">
                <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" />
                <span>{autostartBlockedReason}</span>
              </div>
            )}

            {!autostartBlockedReason && autostartDisabledByOs && (
              <div className="px-3.5 py-2.5 rounded-lg bg-mv-amber-soft border border-mv-amber-border text-mv-amber-fg text-[12px] flex items-start gap-2">
                <AlertTriangle className="w-4 h-4 shrink-0 mt-0.5" />
                <span>
                  Mục khởi động MinViewer hiện đang bị tắt trong Windows Task Manager. Hãy bật lại công tắc ở trên để kích hoạt.
                </span>
              </div>
            )}

            {!autostartBlockedReason && isPortable && (
              <div className="px-3.5 py-2 rounded-lg mv-surface-recessed text-[11.5px] text-mv-secondary">
                Đang chạy <strong>Bản Portable</strong>: nếu bạn di chuyển tệp <code>.exe</code> sang thư mục khác, hãy tắt rồi bật lại Tự khởi động.
              </div>
            )}

            {settingsErrorMsg && (
              <div className="px-3.5 py-2.5 rounded-lg bg-mv-danger-soft border border-mv-danger-border text-mv-danger-fg text-[12px]">
                {settingsErrorMsg}
              </div>
            )}

            <div className="pt-2 flex flex-wrap items-center justify-between gap-3">
              <span className="text-[12px] text-mv-muted">
                Nhấn chuột phải biểu tượng khay để sao chép nhanh ID/Mật khẩu hoặc thoát hẳn.
              </span>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={() => void mvApi.hideToTray()}
                  className="px-3 py-1.5 rounded-lg mv-btn-secondary text-[12px] font-medium flex items-center gap-1.5 cursor-pointer"
                >
                  <PanelBottomClose className="w-3.5 h-3.5" />
                  <span>Thu xuống khay ngay</span>
                </button>
                <button
                  type="button"
                  onClick={() => void mvApi.quitApplication()}
                  className="px-3 py-1.5 rounded-lg bg-mv-danger-soft hover:bg-mv-danger hover:text-white border border-mv-danger-border text-mv-danger-fg text-[12px] font-medium flex items-center gap-1.5 transition-colors cursor-pointer"
                >
                  <Power className="w-3.5 h-3.5" />
                  <span>Thoát hoàn toàn</span>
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
                    Dịch vụ nền Windows (UAC Session 0)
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
                      ? "Đang hoạt động"
                      : snapshot.service_state === "Stopped"
                      ? "Đã cài • Đang dừng"
                      : "Chưa cài đặt"}
                  </StudioBadge>
                </div>
                <p className="text-[12.5px] text-mv-secondary mt-1 leading-relaxed">
                  Hỗ trợ nhìn thấy và bấm chọn hộp thoại bảo mật UAC, màn hình khóa Windows (Win+L). Tự động tắt sạch khi bạn thoát MinViewer.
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
                      ? "Khởi động Dịch vụ"
                      : "Cài đặt & Bật Dịch vụ"}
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
                  Gỡ Dịch vụ
                </button>
              )}

              {!snapshot.is_elevated_admin && (
                <button
                  type="button"
                  onClick={() => void mvApi.elevateCurrentApp()}
                  className="px-3.5 py-2 rounded-lg mv-btn-secondary text-[12.5px] font-medium cursor-pointer"
                >
                  Chạy quyền Admin
                </button>
              )}
            </div>
          </StudioCard>
        </div>
      )}

      {/* SECTION 3: Truy cập cố định */}
      {section === "unattended" && (
        <StudioCard as="section" className="rounded-xl p-5 space-y-5">
          <div className="flex flex-wrap items-start justify-between gap-4">
            <div>
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-[14.5px] font-semibold text-mv-fg">
                  Truy cập cố định không người trực (Unattended Access)
                </h2>
                {snapshot.settings.has_unattended_password && (
                  <StudioBadge tone="emerald">
                    Đã bảo vệ bằng Windows DPAPI
                  </StudioBadge>
                )}
              </div>
              <p className="text-[12.5px] text-mv-secondary mt-0.5">
                Khóa dẫn xuất Argon2id được mã hóa gắn với tài khoản Windows cục bộ, không lưu mật khẩu thuần.
              </p>
            </div>

            <div className="flex items-center gap-2.5 shrink-0">
              <span className="text-[12px] font-medium text-mv-secondary">
                {snapshot.settings.unattended_enabled ? "Đang bật" : "Đang tắt"}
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

          <div className="grid grid-cols-1 md:grid-cols-2 gap-4 pt-1">
            <div>
              <label className="block text-[12px] font-medium text-mv-secondary mb-1.5">
                Tên hiển thị của máy này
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
                    Lưu
                  </button>
                )}
              </div>
            </div>

            <form onSubmit={onSaveUnattended}>
              <label className="block text-[12px] font-medium text-mv-secondary mb-1.5">
                {snapshot.settings.has_unattended_password
                  ? "Đổi mật khẩu cố định mới"
                  : "Đặt mật khẩu truy cập cố định"}
              </label>
              <div className="flex gap-1.5">
                <div className="relative flex-1 min-w-0">
                  <input
                    type={showUnattendedPw ? "text" : "password"}
                    value={unattendedPwInput}
                    onChange={(e) => onChangeUnattendedPw(e.target.value)}
                    placeholder="Tối thiểu 6 ký tự..."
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
                  {savingUnattended ? "..." : "Đặt"}
                </button>
                {snapshot.settings.has_unattended_password && (
                  <button
                    type="button"
                    disabled={savingUnattended}
                    onClick={onClearUnattended}
                    className="px-3 py-2 rounded-lg bg-mv-danger-soft hover:bg-mv-danger hover:text-white border border-mv-danger-border text-[12.5px] font-medium text-mv-danger-fg shrink-0 transition-colors cursor-pointer"
                    title="Xóa mật khẩu cố định khỏi máy"
                  >
                    Xóa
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
        </StudioCard>
      )}

      {/* SECTION 4: Mạng & Video */}
      {section === "network" && (
        <StudioCard as="section" className="rounded-xl p-5 space-y-5">
          <div className="flex items-center justify-between gap-3">
            <div>
              <h2 className="text-[14.5px] font-semibold text-mv-fg">
                Mạng P2P, Bộ mã hóa Video & Chẩn đoán NAT
              </h2>
              <p className="text-[12.5px] text-mv-secondary mt-0.5">
                Truyền tải trực tiếp QUIC over UDP kết hợp lựa chọn bộ mã hóa hình ảnh tối ưu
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
              <span>Chẩn đoán lại</span>
            </button>
          </div>

          <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
            <div className="p-3.5 rounded-xl mv-surface-recessed flex items-center justify-between gap-3">
              <div>
                <div className="text-[12.5px] font-semibold text-mv-fg">
                  Đục lỗ NAT hai chiều
                </div>
                <div className="text-[11.5px] text-mv-secondary mt-0.5">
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

            <div className="p-3.5 rounded-xl mv-surface-recessed flex items-center justify-between gap-3">
              <div>
                <div className="text-[12.5px] font-semibold text-mv-fg">
                  Khám phá mạng LAN
                </div>
                <div className="text-[11.5px] text-mv-secondary mt-0.5">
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

            <div className="p-3.5 rounded-xl mv-surface-recessed flex flex-col justify-between gap-1.5">
              <label className="text-[11.5px] font-medium text-mv-secondary">
                Codec hiển thị ưu tiên
              </label>
              <select
                value={snapshot.settings.preferred_codec}
                onChange={(e) =>
                  onSaveSettings({
                    preferred_codec:
                      e.target.value as AppSettings["preferred_codec"],
                  })
                }
                className="w-full px-2.5 py-1.5 rounded-lg mv-input text-[12px] font-medium text-mv-fg"
              >
                <option value="DirtyTilesJpeg">
                  4:4:4 Dirty-Tiles (Siêu nét, 0% CPU tĩnh)
                </option>
                <option value="H264AnnexB">
                  H.264 Low-Latency (Mượt video + ABR)
                </option>
              </select>
            </div>
          </div>

          <div className="grid grid-cols-1 sm:grid-cols-3 gap-3 text-[12.5px]">
            <div className="p-3.5 rounded-xl mv-surface-recessed">
              <div className="text-[11px] font-medium text-mv-muted">
                Loại NAT
              </div>
              <div className="font-mono font-semibold mt-1 text-mv-emerald-fg flex items-center gap-1.5">
                <StatusDot color="emerald" size="xs" />
                <span>{snapshot.diagnostics?.topology ?? "Đang kiểm tra..."}</span>
              </div>
            </div>

            <div className="p-3.5 rounded-xl mv-surface-recessed">
              <div className="text-[11px] font-medium text-mv-muted">
                Địa chỉ STUN Public
              </div>
              <div className="font-mono font-medium mt-1 text-mv-fg truncate">
                {snapshot.diagnostics?.public_ipv4 ?? "Nội bộ LAN"}
              </div>
            </div>

            <div className="p-3.5 rounded-xl mv-surface-recessed">
              <div className="text-[11px] font-medium text-mv-muted">
                IP LAN Nội bộ
              </div>
              <div className="font-mono font-medium mt-1 text-mv-fg truncate">
                {snapshot.diagnostics?.local_ipv4s.join(", ") || "127.0.0.1"}
              </div>
            </div>
          </div>
        </StudioCard>
      )}

      {/* SECTION 5: Cập nhật */}
      {section === "updates" && (
        <StudioCard as="section" className="rounded-xl p-5 space-y-4">
          <div className="flex flex-wrap items-start justify-between gap-4">
            <div>
              <div className="flex flex-wrap items-center gap-2">
                <h2 className="text-[14.5px] font-semibold text-mv-fg">
                  Phiên bản & Cập nhật tự động
                </h2>
                <StudioBadge mono>
                  v{snapshot.app_version} •{" "}
                  {snapshot.install_flavor === "Portable"
                    ? "Portable"
                    : "Bản Cài đặt"}
                </StudioBadge>
                {updater?.available && (
                  <StudioBadge tone="emerald">
                    Có bản mới v{updater.available.version}
                  </StudioBadge>
                )}
              </div>
              <p className="text-[12.5px] text-mv-secondary mt-0.5">
                Tự động kiểm tra GitHub Releases, xác thực chữ ký Ed25519 + BLAKE3 và bảo toàn cấu hình.
              </p>
            </div>

            <div className="flex items-center gap-2.5 shrink-0">
              <span className="text-[12px] font-medium text-mv-secondary">
                Tự kiểm tra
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
                  Lần kiểm tra gần nhất:{" "}
                  <span className="font-mono text-mv-fg">
                    {new Date(updater.last_checked_unix_ms).toLocaleTimeString(
                      "vi-VN"
                    )}
                  </span>
                </span>
              ) : (
                <span>Kiểm tra ngầm mỗi khi mở ứng dụng và định kỳ 6 giờ.</span>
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
                  <span>Cập nhật lên v{updater.available.version}</span>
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
                  {updater?.checking
                    ? "Đang kiểm tra..."
                    : "Kiểm tra cập nhật"}
                </span>
              </button>
            </div>
          </div>
        </StudioCard>
      )}
    </div>
  );
};
