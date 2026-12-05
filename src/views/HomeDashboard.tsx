import React, { useEffect, useRef, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import {
  ArrowRight,
  BookUser,
  Check,
  ClipboardCheck,
  Command,
  Copy,
  Eye,
  EyeOff,
  FolderSync,
  History,
  KeyRound,
  Laptop,
  Lock,
  Monitor,
  MonitorSmartphone,
  MousePointerClick,
  Power,
  Radio,
  RefreshCw,
  Settings,
  Share2,
  Shield,
  ShieldCheck,
  Volume2,
} from "lucide-react";
import { Titlebar } from "../components/layout/Titlebar";
import { HostActiveBanner } from "../components/host/HostActiveBanner";
import { ChatWidget } from "../components/chat/ChatWidget";
import { UpdateBanner } from "../components/updater/UpdateBanner";
import { UpdateModal } from "../components/updater/UpdateModal";
import {
  AuditLogTab,
  ContactsTab,
  QuickTransferTab,
  SystemSettingsTab,
} from "../components/dashboard/DashboardTabs";
import {
  applyThemeDom,
  AuroraCard,
  MV_EASE_OUT,
  MV_SPRING_SNAPPY,
  SegmentedControl,
  StatusDot,
} from "../components/ui/Primitives";
import { formatPartnerIdDisplay, mvApi } from "../lib/tauriBridge";
import type {
  AppSettings,
  ChatTextMessage,
  HostPermissions,
  LanPeerAnnouncement,
  NodeStatusSnapshot,
  SessionMode,
  UiChatMessage,
  UpdateDownloadProgress,
  UpdaterUiSnapshot,
} from "../types/protocol";

type NavTab = "remote" | "contacts" | "transfer" | "audit" | "settings";

function checkLuhn9Digit(digits: string): boolean {
  if (!/^[1-9]\d{8}$/.test(digits)) return false;
  let sum = 0;
  for (let i = 7; i >= 0; i--) {
    let val = Number(digits[i]);
    if ((7 - i) % 2 === 0) {
      val *= 2;
      if (val > 9) val -= 9;
    }
    sum += val;
  }
  const expected = (10 - (sum % 10)) % 10;
  return expected === Number(digits[8]);
}

function formatEndpointFingerprint(hex?: string): string {
  if (!hex || hex.length < 16) return "ed25519:ready";
  return `${hex.slice(0, 4)}:${hex.slice(4, 8)}:${hex.slice(8, 12)}:${hex.slice(
    12,
    16
  )}`;
}

export const HomeDashboard: React.FC = () => {
  const [activeTab, setActiveTab] = useState<NavTab>("remote");
  const [snapshot, setSnapshot] = useState<NodeStatusSnapshot | null>(null);
  const [activeBackdrop, setActiveBackdrop] = useState<string>("fallback");
  const [lanPeers, setLanPeers] = useState<LanPeerAnnouncement[]>([]);
  const [showPassword, setShowPassword] = useState(true);
  const [showTargetPassword, setShowTargetPassword] = useState(false);
  const [copiedField, setCopiedField] = useState<"id" | "pw" | "both" | null>(
    null
  );

  // Form kết nối đối tác
  const [targetIdInput, setTargetIdInput] = useState("");
  const [targetPassword, setTargetPassword] = useState("");
  const [connectMode, setConnectMode] = useState<SessionMode>("RemoteControl");
  const [connecting, setConnecting] = useState(false);
  const [connectError, setConnectError] = useState<string | null>(null);

  // Form cài đặt Tên thiết bị & Mật khẩu cố định (DPAPI)
  const [deviceNameDraft, setDeviceNameDraft] = useState("");
  const [deviceNameDirty, setDeviceNameDirty] = useState(false);
  const deviceNameDirtyRef = useRef(false);
  const [unattendedPwInput, setUnattendedPwInput] = useState("");
  const [unattendedStatusMsg, setUnattendedStatusMsg] = useState<string | null>(
    null
  );
  const [savingUnattended, setSavingUnattended] = useState(false);

  // Chat đa phiên phía Host khi có người điều khiển máy này
  const [hostChatSessionId, setHostChatSessionId] = useState<string | null>(
    null
  );
  const [hostMessages, setHostMessages] = useState<
    Record<string, UiChatMessage[]>
  >({});
  const [hostUnreadBySession, setHostUnreadBySession] = useState<
    Record<string, number>
  >({});

  const [serviceBusy, setServiceBusy] = useState(false);
  const [diagRefreshing, setDiagRefreshing] = useState(false);
  const [settingsErrorMsg, setSettingsErrorMsg] = useState<string | null>(null);

  // Trạng thái Tự động Cập nhật (Auto-Updater)
  const [updater, setUpdater] = useState<UpdaterUiSnapshot | null>(null);
  const [updateModalOpen, setUpdateModalOpen] = useState(false);
  const [updateBannerDismissed, setUpdateBannerDismissed] = useState(false);
  const [updateErrorMsg, setUpdateErrorMsg] = useState<string | null>(null);
  const [updateFeedbackMsg, setUpdateFeedbackMsg] = useState<string | null>(
    null
  );

  const reloadSnapshot = async () => {
    try {
      const snap = await mvApi.getNodeSnapshot();
      setSnapshot(snap);
      if (snap.active_backdrop) {
        setActiveBackdrop(snap.active_backdrop);
      }
      setDeviceNameDraft((prev) =>
        deviceNameDirtyRef.current ? prev : snap.settings.device_name
      );
      const peers = await mvApi.listLanDevices();
      setLanPeers(peers);
    } catch {
      // ignore transient init
    }
  };

  useEffect(() => {
    void reloadSnapshot();
    void mvApi.getUpdateStatus().then(setUpdater).catch(() => {});
    const pollId = window.setInterval(() => {
      void reloadSnapshot();
    }, 3500);

    const unsubs: Array<() => void> = [
      mvApi.subscribeEvent("node:ready", () => void reloadSnapshot()),
      mvApi.subscribeEvent("node:dht-status", () => void reloadSnapshot()),
      mvApi.subscribeEvent("service:state-changed", () => void reloadSnapshot()),
      mvApi.subscribeEvent("host:session-started", () => void reloadSnapshot()),
      mvApi.subscribeEvent<AppSettings>("settings:updated", (updated) => {
        setSnapshot((prev) => (prev ? { ...prev, settings: updated } : prev));
        void reloadSnapshot();
      }),
      mvApi.subscribeEvent<string>("window:backdrop-changed", (mode) => {
        if (mode) setActiveBackdrop(mode);
      }),
      mvApi.subscribeEvent<UpdaterUiSnapshot>(
        "updater:status-changed",
        (st) => {
          setUpdater(st);
        }
      ),
      mvApi.subscribeEvent<UpdateDownloadProgress>(
        "updater:download-progress",
        (prog) => {
          setUpdater((prev) =>
            prev ? { ...prev, downloading: true, progress: prog } : prev
          );
        }
      ),
      mvApi.subscribeEvent<string>("host:session-ended", (endedId) => {
        setHostChatSessionId((cur) => (cur === endedId ? null : cur));
        setHostUnreadBySession((prev) => {
          const next = { ...prev };
          delete next[endedId];
          return next;
        });
        void reloadSnapshot();
      }),
      mvApi.subscribeEvent<{ sessionId: string; packet: ChatTextMessage }>(
        "chat:incoming",
        (ev) => {
          const m = ev.packet?.TextMessage;
          if (!m || m.from_host) return;
          setHostMessages((prev) => ({
            ...prev,
            [ev.sessionId]: [
              ...(prev[ev.sessionId] ?? []),
              {
                id: m.id,
                senderName: m.sender_name,
                fromHost: false,
                isMine: false,
                body: m.body,
                sentUnixMs: m.sent_unix_ms,
              },
            ],
          }));
          setHostChatSessionId((cur) => {
            if (cur !== ev.sessionId) {
              setHostUnreadBySession((u) => ({
                ...u,
                [ev.sessionId]: (u[ev.sessionId] ?? 0) + 1,
              }));
            }
            return cur;
          });
        }
      ),
    ];

    return () => {
      window.clearInterval(pollId);
      unsubs.forEach((u) => u());
    };
  }, []);

  const theme: "dark" | "light" =
    snapshot?.settings.theme === "light" ? "light" : "dark";
  const isLight = theme === "light";

  useEffect(() => {
    const requestedSolid = snapshot?.settings.backdrop_material === "solid";
    applyThemeDom(isLight, requestedSolid ? "solid" : activeBackdrop);
  }, [isLight, activeBackdrop, snapshot?.settings.backdrop_material]);

  const copyText = async (text: string, tag: "id" | "pw" | "both") => {
    await navigator.clipboard.writeText(text);
    setCopiedField(tag);
    window.setTimeout(() => setCopiedField(null), 1800);
  };

  const handleRegeneratePassword = async () => {
    const newPw = await mvApi.regeneratePassword();
    setSnapshot((prev) =>
      prev ? { ...prev, session_password: newPw } : prev
    );
  };

  const handlePermissionToggle = async (key: keyof HostPermissions) => {
    if (!snapshot) return;
    const updated: HostPermissions = {
      ...snapshot.settings.permissions,
      [key]: !snapshot.settings.permissions[key],
    };
    setSnapshot({
      ...snapshot,
      settings: { ...snapshot.settings, permissions: updated },
    });
    await mvApi.updateHostPermissions(updated);
  };

  const handleSaveSettings = async (patch: Partial<AppSettings>) => {
    if (!snapshot) return;
    setSettingsErrorMsg(null);
    const next: AppSettings = { ...snapshot.settings, ...patch };
    setSnapshot({ ...snapshot, settings: next });
    try {
      await mvApi.updateAppSettings(next);
      if ("launch_at_startup" in patch) {
        await reloadSnapshot();
      }
    } catch (err) {
      setSettingsErrorMsg(String(err));
      await reloadSnapshot();
    }
  };

  const handleCommitDeviceName = async () => {
    const trimmed = deviceNameDraft.trim();
    if (!snapshot || !trimmed) return;
    deviceNameDirtyRef.current = false;
    setDeviceNameDirty(false);
    if (trimmed !== snapshot.settings.device_name) {
      await handleSaveSettings({ device_name: trimmed });
    }
  };

  const handleSaveUnattendedPassword = async (e: React.FormEvent) => {
    e.preventDefault();
    setUnattendedStatusMsg(null);
    const trimmed = unattendedPwInput.trim();
    if (trimmed.length < 6) {
      setUnattendedStatusMsg(
        "Mật khẩu truy cập cố định cần tối thiểu 6 ký tự."
      );
      return;
    }
    setSavingUnattended(true);
    try {
      const updatedCfg = await mvApi.setUnattendedPassword(trimmed);
      setSnapshot((prev) => (prev ? { ...prev, settings: updatedCfg } : prev));
      setUnattendedPwInput("");
      setUnattendedStatusMsg(
        "Đã mã hóa khóa bằng Windows DPAPI và xuất bản khe cố định thành công!"
      );
    } catch (err) {
      setUnattendedStatusMsg(String(err));
    } finally {
      setSavingUnattended(false);
    }
  };

  const handleClearUnattendedPassword = async () => {
    setSavingUnattended(true);
    setUnattendedStatusMsg(null);
    try {
      const updatedCfg = await mvApi.setUnattendedPassword(null);
      setSnapshot((prev) => (prev ? { ...prev, settings: updatedCfg } : prev));
      setUnattendedPwInput("");
      setUnattendedStatusMsg("Đã xóa mật khẩu truy cập cố định.");
    } catch (err) {
      setUnattendedStatusMsg(String(err));
    } finally {
      setSavingUnattended(false);
    }
  };

  const rawTargetDigits = targetIdInput.replace(/\D/g, "");
  const isTargetIdChecksumValid =
    rawTargetDigits.length === 9 && checkLuhn9Digit(rawTargetDigits);

  const handleConnectSubmit = async (
    e?: React.FormEvent,
    overrideMode?: SessionMode
  ) => {
    e?.preventDefault();
    setConnectError(null);

    if (rawTargetDigits.length !== 9) {
      setConnectError("Vui lòng nhập đủ 9 chữ số ID của máy đối tác.");
      return;
    }
    if (!isTargetIdChecksumValid) {
      setConnectError(
        "Mã ID 9 số không hợp lệ (sai số kiểm tra chống gõ nhầm). Vui lòng kiểm tra lại từng chữ số."
      );
      return;
    }
    if (rawTargetDigits === snapshot?.partner_id) {
      setConnectError(
        "Đây là ID của chính máy tính hiện tại. Hãy nhập ID của máy đối tác cần điều khiển."
      );
      return;
    }
    if (targetPassword.trim().length < 4) {
      setConnectError(
        "Vui lòng nhập mật khẩu phiên của đối tác (tối thiểu 4 ký tự)."
      );
      return;
    }

    setConnecting(true);
    try {
      const summary = await mvApi.connectToPartner(
        rawTargetDigits,
        targetPassword.trim(),
        overrideMode ?? connectMode
      );
      await mvApi.openDedicatedSessionWindow(summary);
      void reloadSnapshot();
    } catch (err) {
      setConnectError(String(err));
    } finally {
      setConnecting(false);
    }
  };

  const handleQuickSelectPeer = (partnerId: string, mode?: SessionMode) => {
    setTargetIdInput(formatPartnerIdDisplay(partnerId));
    if (mode) setConnectMode(mode);
    setActiveTab("remote");
  };

  const handleRefreshDiagnostics = async () => {
    setDiagRefreshing(true);
    try {
      const d = await mvApi.refreshNetworkDiagnostics();
      setSnapshot((prev) => (prev ? { ...prev, diagnostics: d } : prev));
    } finally {
      setDiagRefreshing(false);
    }
  };

  const handleManageService = async (install: boolean) => {
    setServiceBusy(true);
    try {
      const nextState = await mvApi.manageUacService(install);
      setSnapshot((prev) =>
        prev ? { ...prev, service_state: nextState } : prev
      );
    } catch (err) {
      window.alert(String(err));
    } finally {
      setServiceBusy(false);
    }
  };

  const handleManualCheckUpdate = async () => {
    setUpdateFeedbackMsg(null);
    setUpdateErrorMsg(null);
    try {
      const res = await mvApi.checkForUpdates(true);
      setUpdater(res);
      if (res.available) {
        setUpdateBannerDismissed(false);
        setUpdateModalOpen(true);
      } else {
        setUpdateFeedbackMsg(
          `Bạn đang sử dụng phiên bản mới nhất (v${res.current_version}).`
        );
      }
    } catch (err) {
      const msg = String(err);
      setUpdater((prev) =>
        prev ? { ...prev, checking: false, last_error: msg } : prev
      );
    }
  };

  const handleConfirmUpdate = async (forceDisconnect: boolean) => {
    setUpdateErrorMsg(null);
    try {
      await mvApi.downloadAndApplyUpdate(forceDisconnect);
    } catch (err) {
      setUpdateErrorMsg(String(err));
    }
  };

  const handleSkipUpdateVersion = async (version: string) => {
    try {
      const next = await mvApi.skipUpdateVersion(version);
      setUpdater(next);
      setUpdateModalOpen(false);
      void reloadSnapshot();
    } catch (err) {
      setUpdateErrorMsg(String(err));
    }
  };

  const visibleAvailableUpdate =
    updater?.available && !updater.is_skipped_by_user ? updater.available : null;
  const totalActiveP2pSessions =
    (snapshot?.active_host_sessions.length ?? 0) +
    (snapshot?.active_viewer_sessions_count ?? 0);

  const handleHostSendChat = async (text: string) => {
    if (!hostChatSessionId) return;
    try {
      const pkt = await mvApi.sendChat(hostChatSessionId, text, true);
      const m = pkt.TextMessage;
      setHostMessages((prev) => ({
        ...prev,
        [hostChatSessionId]: [
          ...(prev[hostChatSessionId] ?? []),
          {
            id: m.id,
            senderName: m.sender_name,
            fromHost: true,
            isMine: true,
            body: m.body,
            sentUnixMs: m.sent_unix_ms,
          },
        ],
      }));
    } catch {
      setHostChatSessionId(null);
    }
  };

  const isNodeReady = Boolean(snapshot && snapshot.partner_id !== "---------");

  return (
    <div className="w-screen h-screen flex flex-col overflow-hidden mv-window-shell text-mv-fg ring-1 ring-inset ring-mv-subtle">
      <Titlebar
        appVersion={snapshot?.app_version}
        dhtPublished={snapshot?.dht_published ?? false}
        diagnostics={snapshot?.diagnostics ?? null}
        pureP2p={!(snapshot?.settings.enable_fallback_relay ?? true)}
        theme={theme}
        onToggleTheme={() =>
          void handleSaveSettings({
            theme: isLight ? "dark" : "light",
          })
        }
        updateAvailableVersion={visibleAvailableUpdate?.version ?? null}
        isDownloadingUpdate={updater?.downloading ?? false}
        minimizeToTray={snapshot?.settings.minimize_to_tray ?? true}
        onOpenUpdateModal={() => {
          setUpdateErrorMsg(null);
          setUpdateModalOpen(true);
        }}
      />

      <div className="flex-1 flex min-h-0 relative">
        {/* Left Navigation Rail (224px Frosted Linear / Raycast Rail) */}
        <aside className="w-[224px] border-r border-mv-subtle bg-mv-rail backdrop-blur-2xl p-3 flex flex-col justify-between shrink-0 z-10">
          <div className="space-y-3.5">
            {/* Local Workstation Identity Glass Card */}
            <div className="px-3 py-2.5 rounded-xl bg-mv-elevated/75 border border-mv-subtle shadow-[inset_0_1px_0_var(--mv-specular-top)]">
              <div className="text-[9.5px] font-bold uppercase tracking-widest text-mv-muted">
                Trạm Máy Cục Bộ
              </div>
              <div className="text-xs font-bold text-mv-fg truncate mt-0.5">
                {snapshot?.settings.device_name ?? "Đang khởi tạo..."}
              </div>
              <div className="flex items-center gap-1.5 mt-1.5 text-[10.5px] text-mv-emerald-fg font-medium">
                <StatusDot color="emerald" pulse size="xs" />
                <span>Ed25519 Sẵn sàng</span>
              </div>
            </div>

            <nav className="space-y-1">
              {(
                [
                  ["remote", MonitorSmartphone, "Điều khiển máy"],
                  ["contacts", BookUser, "Sổ địa chỉ P2P"],
                  ["transfer", FolderSync, "Truyền tệp nhanh"],
                  ["audit", History, "Nhật ký bảo mật"],
                  ["settings", Settings, "Cài đặt hệ thống"],
                ] as Array<[NavTab, React.ElementType, string]>
              ).map(([key, Icon, label]) => {
                const active = activeTab === key;
                return (
                  <button
                    key={key}
                    type="button"
                    onClick={() => setActiveTab(key)}
                    className={`relative w-full px-3 py-2.5 rounded-xl text-xs font-semibold flex items-center gap-2.5 transition-colors duration-150 cursor-pointer group ${
                      active
                        ? "text-mv-fg"
                        : "text-mv-secondary hover:text-mv-fg hover:bg-mv-hover/70"
                    }`}
                  >
                    {active && (
                      <>
                        <motion.span
                          layoutId="mv-nav-active-pill"
                          transition={MV_SPRING_SNAPPY}
                          className="absolute inset-0 rounded-xl bg-mv-accent-soft border border-mv-accent-border shadow-[inset_0_1px_0_var(--mv-specular-top),0_4px_16px_-6px_rgba(99,102,241,0.45)]"
                        />
                        <motion.span
                          layoutId="mv-nav-active-bar"
                          transition={MV_SPRING_SNAPPY}
                          className="absolute left-0 top-2 bottom-2 w-[3px] rounded-full bg-gradient-to-b from-indigo-400 via-sky-400 to-violet-400 shadow-[0_0_10px_rgba(56,189,248,0.85)]"
                        />
                      </>
                    )}
                    <Icon
                      className={`relative z-10 w-4 h-4 shrink-0 transition-colors ${
                        active
                          ? "text-mv-accent-fg drop-shadow-[0_0_6px_rgba(129,140,248,0.65)]"
                          : "text-mv-muted group-hover:text-mv-fg"
                      }`}
                    />
                    <span className="relative z-10 truncate">{label}</span>
                  </button>
                );
              })}
            </nav>
          </div>

          {/* Bottom UAC Session 0 Security Card + Explicit Quit */}
          <div className="space-y-2">
            <div className="p-3 rounded-xl mv-glass-recessed text-xs space-y-2">
              <div className="flex items-center justify-between gap-1">
                <span className="font-semibold text-[11px] text-mv-secondary flex items-center gap-1.5 whitespace-nowrap">
                  <Shield className="w-3.5 h-3.5 text-mv-accent-fg shrink-0" />
                  UAC Service
                </span>
                <span
                  className={`px-2 py-0.5 rounded-full text-[10px] font-bold whitespace-nowrap border ${
                    snapshot?.service_state === "Running"
                      ? "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg"
                      : snapshot?.service_state === "Stopped"
                      ? "bg-mv-amber-soft border-mv-amber-border text-mv-amber-fg"
                      : snapshot?.is_elevated_admin
                      ? "bg-mv-accent-soft border-mv-accent-border text-mv-accent-fg"
                      : "bg-mv-amber-soft border-mv-amber-border text-mv-amber-fg"
                  }`}
                >
                  {snapshot?.service_state === "Running"
                    ? "Hoạt động"
                    : snapshot?.service_state === "Stopped"
                    ? "Đang dừng"
                    : snapshot?.is_elevated_admin
                    ? "Admin"
                    : "Chuẩn"}
                </span>
              </div>
              <p className="text-[10.5px] leading-snug text-mv-muted font-mono">
                {snapshot?.service_state === "Running"
                  ? "Session 0 • Xuyên UAC & Win+L"
                  : snapshot?.service_state === "Stopped"
                  ? "Dịch vụ đã cài nhưng đang dừng."
                  : "Bật dịch vụ nền để điều khiển hộp thoại UAC."}
              </p>
              {snapshot?.service_state !== "Running" && (
                <button
                  type="button"
                  disabled={serviceBusy}
                  onClick={() => void handleManageService(true)}
                  className="w-full py-1.5 rounded-lg mv-btn-aurora text-[11px] font-semibold cursor-pointer disabled:opacity-50"
                >
                  {serviceBusy
                    ? "Đang xử lý..."
                    : snapshot?.service_state === "Stopped"
                    ? "Khởi động lại Dịch vụ UAC"
                    : "Bật Dịch vụ UAC"}
                </button>
              )}
            </div>

            {(snapshot?.settings.minimize_to_tray ?? true) && (
              <button
                type="button"
                onClick={() => void mvApi.quitApplication()}
                title="Đóng hoàn toàn ứng dụng và dừng sạch Dịch vụ nền MinViewerService"
                className="w-full px-3 py-2 rounded-xl border border-mv-subtle bg-mv-elevated/55 hover:bg-mv-danger-soft hover:border-mv-danger-border hover:text-mv-danger-fg text-[11px] font-semibold text-mv-secondary flex items-center justify-center gap-1.5 transition-colors cursor-pointer"
              >
                <Power className="w-3.5 h-3.5" />
                <span>Thoát hoàn toàn</span>
              </button>
            )}
          </div>
        </aside>

        {/* Main Workspace Stage */}
        <main className="flex-1 overflow-y-auto px-5 py-4 relative">
          <AnimatePresence>
            {visibleAvailableUpdate && !updateBannerDismissed && (
              <motion.div
                key="update-banner"
                initial={{ opacity: 0, y: -10 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -10 }}
                transition={{ duration: 0.22, ease: MV_EASE_OUT }}
                className="max-w-5xl mx-auto mb-3.5"
              >
                <UpdateBanner
                  update={visibleAvailableUpdate}
                  downloading={updater?.downloading ?? false}
                  progressPercent={updater?.progress?.percent}
                  onOpenModal={() => {
                    setUpdateErrorMsg(null);
                    setUpdateModalOpen(true);
                  }}
                  onDismissSession={() => setUpdateBannerDismissed(true)}
                />
              </motion.div>
            )}
          </AnimatePresence>

          <AnimatePresence mode="wait" initial={false}>
            {activeTab === "remote" && (
              <motion.div
                key="tab-remote"
                initial={{ opacity: 0, y: 8 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -6 }}
                transition={{ duration: 0.2, ease: MV_EASE_OUT }}
                className="max-w-5xl mx-auto space-y-3.5"
              >
                {/* Top P2P Mesh Network Telemetry Strip */}
                <AuroraCard
                  tone={isNodeReady ? "emerald" : "default"}
                  className="rounded-2xl px-4 py-2.5 flex flex-wrap items-center justify-between gap-3"
                >
                  <div className="flex items-center gap-3 min-w-0">
                    <div className="w-8 h-8 rounded-xl bg-mv-accent-soft border border-mv-accent-border flex items-center justify-center shrink-0 shadow-[inset_0_1px_0_var(--mv-specular-top)]">
                      <ShieldCheck className="w-4 h-4 text-mv-accent-fg" />
                    </div>
                    <div className="min-w-0">
                      <div className="flex items-center gap-2">
                        <span className="text-xs font-bold text-mv-fg">
                          {isNodeReady
                            ? "Mạng P2P Trực Tuyến"
                            : "Đang Khởi Tạo Nút P2P..."}
                        </span>
                        <span
                          className={`inline-flex items-center gap-1.5 font-mono text-[9.5px] font-bold px-2 py-0.5 rounded-full border uppercase ${
                            isNodeReady
                              ? "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg"
                              : "bg-mv-amber-soft border-mv-amber-border text-mv-amber-fg"
                          }`}
                        >
                          <StatusDot
                            color={isNodeReady ? "emerald" : "amber"}
                            pulse
                            size="xs"
                          />
                          {isNodeReady ? "READY" : "INIT"}
                        </span>
                      </div>
                      <div className="text-[11px] font-mono text-mv-muted truncate mt-0.5">
                        Ed25519:{" "}
                        <span className="text-mv-secondary">
                          {formatEndpointFingerprint(snapshot?.endpoint_id_hex)}
                        </span>{" "}
                        • Rendezvous:{" "}
                        <span className="text-mv-emerald-fg">
                          {snapshot?.dht_published
                            ? "DHT + LAN Connected"
                            : "LAN Multicast"}
                        </span>
                      </div>
                    </div>
                  </div>

                  <div className="flex items-center gap-4 text-[11px]">
                    <div className="hidden sm:block text-right">
                      <div className="text-[9.5px] font-bold uppercase tracking-wider text-mv-muted">
                        Độ trễ STUN
                      </div>
                      <div className="font-mono font-bold text-mv-fg tabular-nums">
                        {snapshot?.diagnostics?.stun_rtt_ms != null
                          ? `${snapshot.diagnostics.stun_rtt_ms} ms`
                          : snapshot?.diagnostics
                          ? "Nội bộ LAN"
                          : "Đang đo..."}
                      </div>
                    </div>
                    <div className="hidden lg:block text-right">
                      <div className="text-[9.5px] font-bold uppercase tracking-wider text-mv-muted">
                        Chế độ mã hóa
                      </div>
                      <div className="font-mono font-bold text-mv-emerald-fg">
                        SPAKE2 + ChaCha20
                      </div>
                    </div>
                    <button
                      type="button"
                      disabled={diagRefreshing}
                      onClick={() => void handleRefreshDiagnostics()}
                      className="px-3 py-1.5 rounded-xl mv-btn-glass text-xs font-semibold text-mv-fg flex items-center gap-1.5 cursor-pointer disabled:opacity-50"
                    >
                      <RefreshCw
                        className={`w-3 h-3 ${
                          diagRefreshing ? "animate-spin" : ""
                        }`}
                      />
                      <span>Làm mới</span>
                    </button>
                  </div>
                </AuroraCard>

                {/* 2-Column Command Deck */}
                <div className="grid grid-cols-1 lg:grid-cols-2 gap-3.5">
                  {/* Left Card: Cho phép điều khiển máy này */}
                  <AuroraCard
                    as="section"
                    tone="accent"
                    className="rounded-2xl p-4 flex flex-col justify-between"
                  >
                    <div>
                      <div className="flex items-center justify-between gap-2 mb-3">
                        <div className="flex items-center gap-2 min-w-0">
                          <Monitor className="w-4 h-4 text-mv-accent-fg shrink-0" />
                          <h2 className="text-xs font-bold uppercase tracking-wider text-mv-fg truncate">
                            Cho Phép Điều Khiển
                          </h2>
                        </div>
                        <span className="inline-flex items-center gap-1.5 px-2.5 py-0.5 rounded-full text-[10.5px] font-semibold bg-mv-emerald-soft border border-mv-emerald-border text-mv-emerald-fg shrink-0 whitespace-nowrap">
                          <StatusDot color="emerald" pulse size="xs" />
                          Sẵn sàng nhận lệnh
                        </span>
                      </div>

                      {/* Unified Recessed Glass Credential Vault */}
                      <div className="rounded-xl mv-glass-recessed p-3.5 space-y-2.5 mb-2.5">
                        <div>
                          <div className="flex items-center justify-between text-[10.5px] font-mono text-mv-muted mb-1">
                            <span>ID CỦA BẠN (CỐ ĐỊNH)</span>
                            {copiedField === "id" ? (
                              <span className="text-mv-emerald-fg font-semibold flex items-center gap-1">
                                <Check className="w-3 h-3" /> Đã chép ID
                              </span>
                            ) : (
                              <span>LUHN-9 VERIFIED</span>
                            )}
                          </div>
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-[30px] leading-none font-bold tracking-wider font-mono tabular-nums mv-text-aurora select-text">
                              {snapshot?.formatted_partner_id ?? "--- --- ---"}
                            </span>
                            <motion.button
                              type="button"
                              whileTap={{ scale: 0.9 }}
                              onClick={() =>
                                snapshot &&
                                void copyText(snapshot.formatted_partner_id, "id")
                              }
                              className="p-2 rounded-lg text-mv-secondary hover:bg-mv-hover hover:text-mv-fg border border-transparent hover:border-mv-subtle transition-colors cursor-pointer"
                              title="Sao chép ID của bạn"
                            >
                              {copiedField === "id" ? (
                                <Check className="w-4 h-4 text-mv-emerald-fg" />
                              ) : (
                                <Copy className="w-4 h-4" />
                              )}
                            </motion.button>
                          </div>
                        </div>

                        <div className="pt-2.5 border-t border-mv-subtle">
                          <div className="flex items-center justify-between text-[10.5px] font-mono text-mv-muted mb-1">
                            <span>MẬT KHẨU PHIÊN TẠM THỜI</span>
                            {copiedField === "pw" ? (
                              <span className="text-mv-emerald-fg font-semibold flex items-center gap-1">
                                <Check className="w-3 h-3" /> Đã chép mật khẩu
                              </span>
                            ) : (
                              <span className="text-mv-emerald-fg">
                                SPAKE2 EPHEMERAL
                              </span>
                            )}
                          </div>
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-xl font-bold tracking-widest font-mono text-mv-emerald-fg select-text">
                              {showPassword
                                ? snapshot?.session_password ?? "••••••"
                                : "••••••"}
                            </span>
                            <div className="flex items-center gap-0.5">
                              <motion.button
                                type="button"
                                whileTap={{ scale: 0.9 }}
                                onClick={() => setShowPassword(!showPassword)}
                                className="p-1.5 rounded-lg text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
                                title={
                                  showPassword ? "Ẩn mật khẩu" : "Hiện mật khẩu"
                                }
                              >
                                {showPassword ? (
                                  <EyeOff className="w-3.5 h-3.5" />
                                ) : (
                                  <Eye className="w-3.5 h-3.5" />
                                )}
                              </motion.button>
                              <motion.button
                                type="button"
                                whileTap={{ rotate: 180, scale: 0.9 }}
                                transition={MV_SPRING_SNAPPY}
                                onClick={() => void handleRegeneratePassword()}
                                className="p-1.5 rounded-lg text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
                                title="Sinh mật khẩu ngẫu nhiên mới (thu hồi mật khẩu cũ ngay lập tức)"
                              >
                                <RefreshCw className="w-3.5 h-3.5" />
                              </motion.button>
                              <motion.button
                                type="button"
                                whileTap={{ scale: 0.9 }}
                                onClick={() =>
                                  snapshot &&
                                  void copyText(snapshot.session_password, "pw")
                                }
                                className="p-1.5 rounded-lg text-mv-secondary hover:bg-mv-hover hover:text-mv-fg transition-colors cursor-pointer"
                                title="Sao chép mật khẩu"
                              >
                                {copiedField === "pw" ? (
                                  <Check className="w-3.5 h-3.5 text-mv-emerald-fg" />
                                ) : (
                                  <Copy className="w-3.5 h-3.5" />
                                )}
                              </motion.button>
                            </div>
                          </div>
                        </div>
                      </div>

                      <motion.button
                        type="button"
                        whileTap={{ scale: 0.985 }}
                        onClick={() => {
                          if (!snapshot) return;
                          const invite = `MinViewer P2P\nID: ${snapshot.formatted_partner_id}\nMật khẩu: ${snapshot.session_password}`;
                          void copyText(invite, "both");
                        }}
                        className={`w-full py-2 px-3 rounded-xl border text-xs font-semibold flex items-center justify-center gap-2 transition-all cursor-pointer ${
                          copiedField === "both"
                            ? "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg shadow-[0_0_18px_-4px_rgba(16,185,129,0.5)]"
                            : "mv-btn-glass text-mv-fg"
                        }`}
                      >
                        {copiedField === "both" ? (
                          <>
                            <Check className="w-3.5 h-3.5" />
                            <span>Đã sao chép trọn bộ ID & Mật khẩu!</span>
                          </>
                        ) : (
                          <>
                            <Share2 className="w-3.5 h-3.5 text-mv-accent-fg" />
                            <span>Sao chép nhanh cả ID + Mật khẩu gửi đối tác</span>
                          </>
                        )}
                      </motion.button>
                    </div>

                    {/* Permission Matrix */}
                    <div className="mt-3 pt-3 border-t border-mv-subtle">
                      <div className="text-[10px] font-bold uppercase tracking-wider text-mv-muted mb-2">
                        Quyền được cấp cho phiên này
                      </div>
                      <div className="grid grid-cols-2 gap-1.5 text-[11.5px]">
                        {(
                          [
                            ["allow_input", MousePointerClick, "Chuột & Phím"],
                            ["allow_file_transfer", FolderSync, "Truyền tệp tin"],
                            ["allow_clipboard", ClipboardCheck, "Đồng bộ Copy"],
                            ["allow_audio", Volume2, "Nghe âm thanh"],
                            [
                              "allow_system_actions",
                              Command,
                              "Lệnh hệ thống nâng cao (Ctrl+Alt+Del, UAC)",
                            ],
                          ] as Array<
                            [keyof HostPermissions, React.ElementType, string]
                          >
                        ).map(([k, Icon, label]) => {
                          const on = snapshot?.settings.permissions[k] ?? true;
                          return (
                            <motion.button
                              key={k}
                              type="button"
                              whileTap={{ scale: 0.98 }}
                              onClick={() => void handlePermissionToggle(k)}
                              className={`px-2.5 py-1.5 rounded-xl border flex items-center justify-between gap-2 transition-all duration-150 cursor-pointer ${
                                k === "allow_system_actions" ? "col-span-2" : ""
                              } ${
                                on
                                  ? "bg-mv-recessed/90 border-mv-accent-border/45 text-mv-fg hover:border-mv-accent-border shadow-[inset_0_1px_0_var(--mv-specular-top)]"
                                  : "bg-mv-recessed/40 border-mv-subtle text-mv-muted hover:border-mv-strong"
                              }`}
                            >
                              <span className="flex items-center gap-2 truncate">
                                <Icon
                                  className={`w-3.5 h-3.5 shrink-0 ${
                                    on ? "text-mv-accent-fg" : "text-mv-muted"
                                  }`}
                                />
                                <span className="truncate font-medium">
                                  {label}
                                </span>
                              </span>
                              <span
                                className={`w-4 h-4 rounded-[5px] border flex items-center justify-center shrink-0 transition-all ${
                                  on
                                    ? "bg-gradient-to-br from-indigo-500 to-sky-500 border-indigo-300/50 text-white shadow-[0_0_8px_-1px_rgba(99,102,241,0.6)]"
                                    : "bg-mv-input border-mv-strong"
                                }`}
                              >
                                {on && <Check className="w-3 h-3 stroke-[2.75]" />}
                              </span>
                            </motion.button>
                          );
                        })}
                      </div>
                    </div>
                  </AuroraCard>

                  {/* Right Card: Điều khiển máy tính khác */}
                  <AuroraCard
                    as="section"
                    tone="default"
                    className="rounded-2xl p-4 flex flex-col justify-between"
                  >
                    <form
                      onSubmit={(e) => void handleConnectSubmit(e)}
                      className="space-y-3"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-2">
                          <MonitorSmartphone className="w-4 h-4 text-mv-accent-fg shrink-0" />
                          <h2 className="text-xs font-bold uppercase tracking-wider text-mv-fg">
                            Điều Khiển Máy Tính Khác
                          </h2>
                        </div>
                        <span className="font-mono text-[10px] px-2 py-0.5 rounded-full bg-mv-recessed border border-mv-subtle text-mv-muted">
                          QUIC Direct Connect
                        </span>
                      </div>

                      <div>
                        <div className="flex items-center justify-between text-[10.5px] font-bold uppercase tracking-wider text-mv-secondary mb-1.5">
                          <label htmlFor="partner-id-input">ID ĐỐI TÁC</label>
                          {rawTargetDigits.length === 9 && (
                            <span
                              className={
                                isTargetIdChecksumValid
                                  ? "text-mv-emerald-fg font-mono"
                                  : "text-mv-danger-fg font-mono"
                              }
                            >
                              {isTargetIdChecksumValid
                                ? "✓ ĐỊNH DẠNG HỢP LỆ"
                                : "✗ SAI SỐ KIỂM TRA"}
                            </span>
                          )}
                        </div>
                        <input
                          id="partner-id-input"
                          type="text"
                          inputMode="numeric"
                          value={targetIdInput}
                          onChange={(e) => {
                            setConnectError(null);
                            setTargetIdInput(
                              formatPartnerIdDisplay(e.target.value)
                            );
                          }}
                          placeholder="914 208 635"
                          className="w-full px-3.5 py-2.5 rounded-xl mv-input-glass text-xl font-bold tracking-wider font-mono tabular-nums text-mv-fg placeholder:text-mv-muted/45"
                        />
                      </div>

                      <div>
                        <label
                          htmlFor="partner-pw-input"
                          className="block text-[10.5px] font-bold uppercase tracking-wider text-mv-secondary mb-1.5"
                        >
                          MẬT KHẨU ĐỐI TÁC
                        </label>
                        <div className="relative">
                          <KeyRound className="w-4 h-4 text-mv-muted absolute left-3.5 top-1/2 -translate-y-1/2" />
                          <input
                            id="partner-pw-input"
                            type={showTargetPassword ? "text" : "password"}
                            value={targetPassword}
                            onChange={(e) => {
                              setConnectError(null);
                              setTargetPassword(e.target.value);
                            }}
                            placeholder="Nhập mật khẩu phiên hoặc cố định"
                            className="w-full pl-10 pr-9 py-2.5 rounded-xl mv-input-glass text-xs font-mono text-mv-fg placeholder:text-mv-muted/60"
                          />
                          <button
                            type="button"
                            onClick={() =>
                              setShowTargetPassword(!showTargetPassword)
                            }
                            className="absolute right-2.5 top-1/2 -translate-y-1/2 p-1 rounded text-mv-muted hover:text-mv-fg cursor-pointer"
                            title={
                              showTargetPassword ? "Ẩn mật khẩu" : "Hiện mật khẩu"
                            }
                          >
                            {showTargetPassword ? (
                              <EyeOff className="w-3.5 h-3.5" />
                            ) : (
                              <Eye className="w-3.5 h-3.5" />
                            )}
                          </button>
                        </div>
                      </div>

                      <div>
                        <div className="text-[10.5px] font-bold uppercase tracking-wider text-mv-secondary mb-1.5">
                          Chế độ phiên làm việc
                        </div>
                        <SegmentedControl
                          fullWidth
                          value={connectMode}
                          onChange={setConnectMode}
                          options={[
                            { value: "RemoteControl", label: "Điều khiển" },
                            { value: "ViewOnly", label: "Chỉ xem" },
                            { value: "FileTransferOnly", label: "Truyền tệp" },
                          ]}
                        />
                      </div>

                      <AnimatePresence>
                        {connectError && (
                          <motion.div
                            initial={{ opacity: 0, y: -4 }}
                            animate={{ opacity: 1, y: 0 }}
                            exit={{ opacity: 0, y: -4 }}
                            className="px-3 py-2 rounded-xl bg-mv-danger-soft border border-mv-danger-border text-xs text-mv-danger-fg leading-relaxed"
                          >
                            {connectError}
                          </motion.div>
                        )}
                      </AnimatePresence>

                      <button
                        type="submit"
                        disabled={connecting}
                        className="w-full py-2.5 rounded-xl mv-btn-aurora disabled:opacity-50 text-xs font-bold flex items-center justify-center gap-2 cursor-pointer"
                      >
                        {connecting ? (
                          <>
                            <RefreshCw className="w-4 h-4 animate-spin" />
                            <span>Đang đục lỗ NAT & xác thực SPAKE2...</span>
                          </>
                        ) : (
                          <>
                            <span>Bắt đầu Kết nối P2P</span>
                            <ArrowRight className="w-4 h-4" />
                          </>
                        )}
                      </button>
                    </form>

                    <div className="mt-4 pt-3 border-t border-mv-subtle flex items-center justify-between text-[11px] font-mono text-mv-muted">
                      <span className="flex items-center gap-1.5">
                        <Lock className="w-3 h-3 text-mv-emerald-fg" />
                        Zero-Knowledge SPAKE2 + QUIC TLS 1.3
                      </span>
                      <span>LAN &lt; 15ms</span>
                    </div>
                  </AuroraCard>
                </div>

                {/* Bottom LAN Discovery Strip */}
                <AuroraCard
                  as="section"
                  tone="emerald"
                  className="rounded-2xl px-4 py-3.5"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2 mb-2.5">
                    <div className="flex items-center gap-2">
                      <Radio className="w-4 h-4 text-mv-emerald-fg" />
                      <h3 className="text-xs font-bold uppercase tracking-wider text-mv-fg">
                        Thiết Bị Trực Tuyến Trong Cùng Mạng LAN ({lanPeers.length})
                      </h3>
                    </div>
                    <span className="font-mono text-[10px] px-2.5 py-0.5 rounded-full bg-mv-recessed border border-mv-subtle text-mv-secondary">
                      Chữ ký số Ed25519 Verified
                    </span>
                  </div>

                  {lanPeers.length === 0 ? (
                    <div className="py-3 px-3 rounded-xl mv-glass-recessed text-center text-xs text-mv-secondary">
                      Chưa phát hiện máy tính nào khác đang mở MinViewer trong cùng mạng Wi-Fi / Ethernet nội bộ.
                    </div>
                  ) : (
                    <div className="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 gap-2.5">
                      {lanPeers.map((peer) => (
                        <motion.button
                          key={peer.partner_id}
                          type="button"
                          whileHover={{ y: -2 }}
                          whileTap={{ scale: 0.985 }}
                          transition={MV_SPRING_SNAPPY}
                          onClick={() => handleQuickSelectPeer(peer.partner_id)}
                          className="group p-2.5 rounded-xl border border-mv-subtle bg-mv-recessed/85 hover:border-mv-accent-border hover:bg-mv-elevated/80 text-left flex items-center justify-between gap-2 transition-colors cursor-pointer shadow-[inset_0_1px_0_var(--mv-specular-top)]"
                        >
                          <div className="flex items-center gap-2.5 min-w-0">
                            <div className="w-8 h-8 rounded-lg bg-mv-panel border border-mv-subtle flex items-center justify-center shrink-0">
                              <Laptop className="w-4 h-4 text-mv-accent-fg" />
                            </div>
                            <div className="min-w-0">
                              <div className="text-xs font-bold text-mv-fg truncate flex items-center gap-1.5">
                                <StatusDot color="emerald" size="xs" />
                                <span className="truncate">{peer.hostname}</span>
                              </div>
                              <div className="text-[11px] text-mv-accent-fg font-mono tabular-nums">
                                {formatPartnerIdDisplay(peer.partner_id)}
                              </div>
                            </div>
                          </div>
                          <div className="w-6 h-6 rounded-lg bg-mv-panel border border-mv-subtle group-hover:border-mv-accent-border group-hover:text-mv-accent-fg flex items-center justify-center text-mv-secondary shrink-0 transition-all group-hover:translate-x-0.5">
                            <ArrowRight className="w-3.5 h-3.5" />
                          </div>
                        </motion.button>
                      ))}
                    </div>
                  )}
                </AuroraCard>
              </motion.div>
            )}

            {activeTab === "contacts" && (
              <motion.div
                key="tab-contacts"
                initial={{ opacity: 0, y: 8 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -6 }}
                transition={{ duration: 0.2, ease: MV_EASE_OUT }}
              >
                <ContactsTab
                  snapshot={snapshot}
                  onUpdateSavedPeers={(updated) =>
                    setSnapshot((prev) =>
                      prev
                        ? {
                            ...prev,
                            settings: { ...prev.settings, saved_peers: updated },
                          }
                        : prev
                    )
                  }
                  onQuickConnect={handleQuickSelectPeer}
                />
              </motion.div>
            )}

            {activeTab === "transfer" && (
              <motion.div
                key="tab-transfer"
                initial={{ opacity: 0, y: 8 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -6 }}
                transition={{ duration: 0.2, ease: MV_EASE_OUT }}
              >
                <QuickTransferTab
                  targetIdInput={targetIdInput}
                  onChangeTargetId={(val) => {
                    setConnectError(null);
                    setTargetIdInput(val);
                  }}
                  targetPassword={targetPassword}
                  onChangePassword={(val) => {
                    setConnectError(null);
                    setTargetPassword(val);
                  }}
                  isChecksumValid={isTargetIdChecksumValid}
                  rawDigitsLength={rawTargetDigits.length}
                  connecting={connecting}
                  connectError={connectError}
                  onSubmitFileTransfer={() =>
                    void handleConnectSubmit(undefined, "FileTransferOnly")
                  }
                />
              </motion.div>
            )}

            {activeTab === "audit" && (
              <motion.div
                key="tab-audit"
                initial={{ opacity: 0, y: 8 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -6 }}
                transition={{ duration: 0.2, ease: MV_EASE_OUT }}
              >
                <AuditLogTab snapshot={snapshot} />
              </motion.div>
            )}

            {activeTab === "settings" && snapshot && (
              <motion.div
                key="tab-settings"
                initial={{ opacity: 0, y: 8 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -6 }}
                transition={{ duration: 0.2, ease: MV_EASE_OUT }}
              >
                <SystemSettingsTab
                  snapshot={snapshot}
                  activeBackdrop={activeBackdrop}
                  updater={updater}
                  updateFeedbackMsg={updateFeedbackMsg}
                  onManualCheckUpdate={() => void handleManualCheckUpdate()}
                  onOpenUpdateModal={() => {
                    setUpdateErrorMsg(null);
                    setUpdateModalOpen(true);
                  }}
                  deviceNameDraft={deviceNameDraft}
                  deviceNameDirty={deviceNameDirty}
                  onChangeDeviceName={(val) => {
                    setDeviceNameDraft(val);
                    deviceNameDirtyRef.current = true;
                    setDeviceNameDirty(true);
                  }}
                  onCommitDeviceName={() => void handleCommitDeviceName()}
                  unattendedPwInput={unattendedPwInput}
                  onChangeUnattendedPw={(val) => {
                    setUnattendedStatusMsg(null);
                    setUnattendedPwInput(val);
                  }}
                  unattendedStatusMsg={unattendedStatusMsg}
                  savingUnattended={savingUnattended}
                  onSaveUnattended={(e) => void handleSaveUnattendedPassword(e)}
                  onClearUnattended={() => void handleClearUnattendedPassword()}
                  onSaveSettings={(patch) => void handleSaveSettings(patch)}
                  settingsErrorMsg={settingsErrorMsg}
                  diagRefreshing={diagRefreshing}
                  onRefreshDiagnostics={() => void handleRefreshDiagnostics()}
                  serviceBusy={serviceBusy}
                  onManageService={(ins) => void handleManageService(ins)}
                />
              </motion.div>
            )}
          </AnimatePresence>
        </main>
      </div>

      <HostActiveBanner
        sessions={snapshot?.active_host_sessions ?? []}
        unreadBySession={hostUnreadBySession}
        onTogglePauseScreen={(sid, next) =>
          void mvApi.hostPauseScreen(sid, next).then(() => reloadSnapshot())
        }
        onOpenChat={(sid) => {
          setHostChatSessionId(sid);
          setHostUnreadBySession((prev) => ({ ...prev, [sid]: 0 }));
        }}
        onDisconnect={(sid) =>
          void mvApi.disconnectSession(sid, true).then(() => reloadSnapshot())
        }
      />

      <ChatWidget
        open={hostChatSessionId !== null}
        peerName={
          snapshot?.active_host_sessions.find(
            (s) => s.session_id === hostChatSessionId
          )?.viewer_name ?? "Người điều khiển"
        }
        messages={
          hostChatSessionId ? hostMessages[hostChatSessionId] ?? [] : []
        }
        onSend={(t) => void handleHostSendChat(t)}
        onClose={() => setHostChatSessionId(null)}
      />

      <UpdateModal
        open={updateModalOpen}
        update={updater?.available ?? null}
        language={snapshot?.settings.language}
        activeSessionsCount={totalActiveP2pSessions}
        downloading={updater?.downloading ?? false}
        progress={updater?.progress ?? null}
        errorMsg={updateErrorMsg}
        onClose={() => setUpdateModalOpen(false)}
        onConfirmUpdate={(forceDisconnect) =>
          void handleConfirmUpdate(forceDisconnect)
        }
        onCancelDownload={() => void mvApi.cancelUpdateDownload()}
        onSkipVersion={(ver) => void handleSkipUpdateVersion(ver)}
      />
    </div>
  );
};
