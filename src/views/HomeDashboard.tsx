import React, { useCallback, useEffect, useRef, useState } from "react";
import { MotionConfig } from "motion/react";
import {
  AlertCircle,
  ArrowRight,
  BookUser,
  Check,
  CheckCircle2,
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
  Volume2,
  X,
  Zap,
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
  SegmentedControl,
  StatusDot,
  StudioBadge,
  StudioCard,
} from "../components/ui/Primitives";
import { formatPartnerIdDisplay, mvApi } from "../lib/tauriBridge";
import type {
  AppSettings,
  ChatTextMessage,
  HostPermissions,
  LanPeerAnnouncement,
  NodeStatusSnapshot,
  PerformanceMode,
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
  const activeTabRef = useRef<NavTab>("remote");
  activeTabRef.current = activeTab;

  const [snapshot, setSnapshot] = useState<NodeStatusSnapshot | null>(null);
  const [activeBackdrop, setActiveBackdrop] = useState<string>("fallback");
  const [lanPeers, setLanPeers] = useState<LanPeerAnnouncement[]>([]);
  const [showPassword, setShowPassword] = useState(true);
  const [showTargetPassword, setShowTargetPassword] = useState(false);
  const [copiedField, setCopiedField] = useState<"id" | "pw" | "both" | null>(
    null
  );
  const [lowSpecHintDismissed, setLowSpecHintDismissed] = useState(false);

  // Partner connect form
  const [targetIdInput, setTargetIdInput] = useState("");
  const [targetPassword, setTargetPassword] = useState("");
  const [connectMode, setConnectMode] = useState<SessionMode>("RemoteControl");
  const [connecting, setConnecting] = useState(false);
  const [connectError, setConnectError] = useState<string | null>(null);

  // Device name & Unattended access drafts
  const [deviceNameDraft, setDeviceNameDraft] = useState("");
  const [deviceNameDirty, setDeviceNameDirty] = useState(false);
  const deviceNameDirtyRef = useRef(false);
  const [unattendedPwInput, setUnattendedPwInput] = useState("");
  const [unattendedStatusMsg, setUnattendedStatusMsg] = useState<string | null>(
    null
  );
  const [savingUnattended, setSavingUnattended] = useState(false);

  // Host multi-session chat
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

  // Auto-updater state
  const [updater, setUpdater] = useState<UpdaterUiSnapshot | null>(null);
  const [updateModalOpen, setUpdateModalOpen] = useState(false);
  const [updateBannerDismissed, setUpdateBannerDismissed] = useState(false);
  const [updateErrorMsg, setUpdateErrorMsg] = useState<string | null>(null);
  const [updateFeedbackMsg, setUpdateFeedbackMsg] = useState<string | null>(
    null
  );

  const perfMode: PerformanceMode =
    snapshot?.settings.performance_mode ?? "balanced";
  const theme: "dark" | "light" =
    snapshot?.settings.theme === "light" ? "light" : "dark";
  const isLight = theme === "light";

  const reloadSnapshot = useCallback(async (forceLan = false) => {
    try {
      const snap = await mvApi.getNodeSnapshot();
      setSnapshot(snap);
      if (snap.active_backdrop) {
        setActiveBackdrop(snap.active_backdrop);
      }
      setDeviceNameDraft((prev) =>
        deviceNameDirtyRef.current ? prev : snap.settings.device_name
      );
      if (
        (forceLan || activeTabRef.current === "remote") &&
        snap.settings.enable_lan_discovery
      ) {
        const peers = await mvApi.listLanDevices();
        setLanPeers(peers);
      }
    } catch {
      // ignore transient init
    }
  }, []);

  // Event subscriptions (mounted once)
  useEffect(() => {
    void reloadSnapshot(true);
    void mvApi.getUpdateStatus().then(setUpdater).catch(() => {});

    const unsubs: Array<() => void> = [
      mvApi.subscribeEvent("node:ready", () => void reloadSnapshot(true)),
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
      unsubs.forEach((u) => u());
    };
  }, [reloadSnapshot]);

  // Smart Visibility-Aware Polling: pauses completely when hidden in tray/minimized
  useEffect(() => {
    const intervalMs =
      perfMode === "low_spec" ? 12000 : perfMode === "balanced" ? 6000 : 5000;
    let timerId: number | null = null;

    const startPolling = () => {
      if (timerId !== null || document.hidden) return;
      timerId = window.setInterval(() => {
        if (!document.hidden) {
          void reloadSnapshot();
        }
      }, intervalMs);
    };

    const stopPolling = () => {
      if (timerId !== null) {
        window.clearInterval(timerId);
        timerId = null;
      }
    };

    const onVisibilityChange = () => {
      if (document.hidden) {
        stopPolling();
      } else {
        void reloadSnapshot();
        startPolling();
      }
    };

    startPolling();
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      stopPolling();
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [perfMode, reloadSnapshot]);

  // Synchronize root DOM theme, backdrop, and performance attributes atomically
  useEffect(() => {
    const effectiveBackdrop =
      perfMode === "low_spec" ||
      snapshot?.settings.backdrop_material === "solid"
        ? "solid"
        : activeBackdrop;
    applyThemeDom(isLight, effectiveBackdrop, perfMode);
  }, [isLight, activeBackdrop, snapshot?.settings.backdrop_material, perfMode]);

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
        "Đã mã hóa khóa bằng Windows DPAPI và xuất bản khe cố định thành công."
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
  const savedPeersCount = snapshot?.settings.saved_peers.length ?? 0;

  const networkSummary = (() => {
    if (!isNodeReady) {
      return { dot: "amber" as const, label: "Đang khởi tạo P2P..." };
    }
    const diag = snapshot?.diagnostics;
    const rttSuffix =
      diag?.stun_rtt_ms != null ? ` • ${diag.stun_rtt_ms}ms` : "";
    if (!diag) {
      return {
        dot: "emerald" as const,
        label: snapshot?.dht_published ? "P2P Trực tuyến" : "LAN Sẵn sàng",
      };
    }
    switch (diag.topology) {
      case "OpenDirect":
        return { dot: "emerald" as const, label: `NAT Mở${rttSuffix}` };
      case "ConeNatFriendly":
        return { dot: "emerald" as const, label: `P2P Sẵn sàng${rttSuffix}` };
      case "SymmetricStrict":
        return { dot: "amber" as const, label: `Symmetric NAT${rttSuffix}` };
      default:
        return { dot: "accent" as const, label: "Mạng nội bộ LAN" };
    }
  })();

  const showLowSpecSuggestion =
    !lowSpecHintDismissed &&
    perfMode !== "low_spec" &&
    snapshot?.hardware_profile?.recommended_mode === "low_spec";

  return (
    <MotionConfig reducedMotion={perfMode === "low_spec" ? "always" : "user"}>
      <div className="w-screen h-screen flex flex-col overflow-hidden mv-window-shell text-mv-fg border border-mv-subtle">
        <Titlebar
          appVersion={snapshot?.app_version}
          theme={theme}
          onToggleTheme={() =>
            void handleSaveSettings({
              theme: isLight ? "dark" : "light",
            })
          }
          performanceMode={perfMode}
          onToggleLowSpec={() =>
            void handleSaveSettings({
              performance_mode: perfMode === "low_spec" ? "balanced" : "low_spec",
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
          {/* Left Studio Navigation Rail */}
          <aside className="w-[228px] border-r border-mv-subtle bg-mv-rail px-3 py-3.5 flex flex-col justify-between shrink-0 z-10">
            <div className="space-y-4">
              {/* Quiet Local Workstation Summary */}
              <div className="px-2.5 py-2 rounded-lg">
                <div className="text-[13px] font-semibold text-mv-fg truncate">
                  {snapshot?.settings.device_name ?? "Đang khởi tạo..."}
                </div>
                <div className="flex items-center gap-1.5 mt-1 text-[11.5px] text-mv-secondary">
                  <StatusDot
                    color={isNodeReady ? "emerald" : "amber"}
                    pulse={isNodeReady}
                    size="xs"
                  />
                  <span className="truncate">
                    {isNodeReady
                      ? snapshot?.dht_published
                        ? "DHT & LAN Trực tuyến"
                        : "Mạng LAN sẵn sàng"
                      : "Đang kết nối mạng..."}
                  </span>
                </div>
              </div>

              <div className="h-px bg-mv-subtle mx-1" />

              <nav className="space-y-1">
                {(
                  [
                    ["remote", MonitorSmartphone, "Điều khiển", 0, "text-sky-500"],
                    ["contacts", BookUser, "Thiết bị đã lưu", savedPeersCount, "text-indigo-400"],
                    ["transfer", FolderSync, "Truyền tệp", 0, "text-emerald-500"],
                    ["audit", History, "Nhật ký", 0, "text-amber-500"],
                    ["settings", Settings, "Cài đặt", 0, "text-slate-400"],
                  ] as Array<[NavTab, React.ElementType, string, number, string]>
                ).map(([key, Icon, label, count, iconTint]) => {
                  const active = activeTab === key;
                  return (
                    <button
                      key={key}
                      type="button"
                      onClick={() => setActiveTab(key)}
                      className={`w-full px-2.5 py-2 rounded-lg text-[13px] flex items-center justify-between gap-2 cursor-pointer border ${
                        active
                          ? "bg-mv-panel text-mv-fg font-semibold border-mv-subtle shadow-[0_1px_2px_rgba(0,0,0,0.06)]"
                          : "border-transparent text-mv-secondary font-medium hover:text-mv-fg hover:bg-mv-hover"
                      }`}
                    >
                      <span className="flex items-center gap-2.5 min-w-0">
                        <Icon
                          className={`w-4 h-4 shrink-0 ${
                            active ? iconTint : "text-mv-muted"
                          }`}
                        />
                        <span className="truncate">{label}</span>
                      </span>
                      {count > 0 && (
                        <span className="font-mono text-[10.5px] px-1.5 py-0.2 rounded bg-mv-elevated text-mv-secondary tabular-nums">
                          {count}
                        </span>
                      )}
                    </button>
                  );
                })}
              </nav>
            </div>

            {/* Bottom Compact UAC Status + Explicit Quit */}
            <div className="space-y-2 pt-3 border-t border-mv-subtle">
              <div className="px-2.5 py-2 rounded-lg mv-surface-recessed space-y-2">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[11.5px] font-medium text-mv-secondary flex items-center gap-1.5">
                    <Shield className="w-3.5 h-3.5 text-mv-muted shrink-0" />
                    <span>Dịch vụ UAC</span>
                  </span>
                  <span className="inline-flex items-center gap-1.5 text-[11px] font-medium">
                    <StatusDot
                      color={
                        snapshot?.service_state === "Running"
                          ? "emerald"
                          : snapshot?.is_elevated_admin
                          ? "accent"
                          : "amber"
                      }
                      size="xs"
                    />
                    <span
                      className={
                        snapshot?.service_state === "Running"
                          ? "text-mv-emerald-fg"
                          : "text-mv-secondary"
                      }
                    >
                      {snapshot?.service_state === "Running"
                        ? "Hoạt động"
                        : snapshot?.service_state === "Stopped"
                        ? "Đang dừng"
                        : snapshot?.is_elevated_admin
                        ? "Admin"
                        : "Chưa bật"}
                    </span>
                  </span>
                </div>

                {snapshot?.service_state !== "Running" && (
                  <button
                    type="button"
                    disabled={serviceBusy}
                    onClick={() => void handleManageService(true)}
                    className="w-full py-1.5 rounded-md mv-btn-secondary text-[11.5px] font-medium cursor-pointer disabled:opacity-50"
                  >
                    {serviceBusy
                      ? "Đang xử lý..."
                      : snapshot?.service_state === "Stopped"
                      ? "Khởi động UAC Service"
                      : "Bật Dịch vụ UAC"}
                  </button>
                )}
              </div>

              {(snapshot?.settings.minimize_to_tray ?? true) && (
                <button
                  type="button"
                  onClick={() => void mvApi.quitApplication()}
                  title="Đóng hoàn toàn ứng dụng và dừng dịch vụ nền MinViewerService"
                  className="w-full px-2.5 py-1.5 rounded-lg mv-btn-ghost hover:bg-mv-danger-soft hover:text-mv-danger-fg text-[12px] font-medium flex items-center justify-center gap-1.5 cursor-pointer"
                >
                  <Power className="w-3.5 h-3.5" />
                  <span>Thoát hoàn toàn</span>
                </button>
              )}
            </div>
          </aside>

          {/* Main Workspace Canvas */}
          <main className="flex-1 overflow-y-auto px-7 py-6 relative">
            <div className="max-w-5xl mx-auto space-y-5">
              {visibleAvailableUpdate && !updateBannerDismissed && (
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
              )}

              {showLowSpecSuggestion && (
                <div className="px-4 py-2.5 rounded-xl bg-mv-amber-soft border border-mv-amber-border flex flex-wrap items-center justify-between gap-3 text-[12.5px]">
                  <div className="flex items-center gap-2.5 text-mv-amber-fg min-w-0">
                    <Zap className="w-4 h-4 shrink-0" />
                    <span className="truncate">
                      {snapshot?.hardware_profile?.low_spec_reason ??
                        "Phát hiện cấu hình phù hợp với Chế độ máy yếu để chạy mượt hơn."}
                    </span>
                  </div>
                  <div className="flex items-center gap-2 shrink-0">
                    <button
                      type="button"
                      onClick={() =>
                        void handleSaveSettings({ performance_mode: "low_spec" })
                      }
                      className="px-3 py-1 rounded-md mv-btn-primary text-[12px] font-medium cursor-pointer"
                    >
                      Bật Chế độ máy yếu
                    </button>
                    <button
                      type="button"
                      onClick={() => setLowSpecHintDismissed(true)}
                      className="p-1 rounded-md text-mv-amber-fg hover:bg-mv-hover cursor-pointer"
                      title="Ẩn gợi ý"
                    >
                      <X className="w-3.5 h-3.5" />
                    </button>
                  </div>
                </div>
              )}

              {activeTab === "remote" && (
                <div className="space-y-5">
                  {/* Minimalist Page Header + Single Consolidated Network Status */}
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div>
                      <h1 className="text-[19px] font-semibold tracking-[-0.02em] text-mv-fg">
                        Điều khiển từ xa
                      </h1>
                      <p className="text-[12.5px] text-mv-secondary mt-0.5">
                        Kết nối trực tiếp P2P mã hóa đầu-cuối, không qua máy chủ trung gian
                      </p>
                    </div>

                    <div className="flex items-center gap-1.5">
                      <div
                        title={`Ed25519: ${formatEndpointFingerprint(
                          snapshot?.endpoint_id_hex
                        )} • QUIC TLS 1.3 + SPAKE2`}
                        className="inline-flex items-center gap-2 px-3 py-1.5 rounded-lg bg-mv-panel border border-mv-subtle text-[12px] font-medium text-mv-fg"
                      >
                        <StatusDot
                          color={networkSummary.dot}
                          pulse={isNodeReady}
                          size="xs"
                        />
                        <span className="tabular-nums">
                          {networkSummary.label}
                        </span>
                        <span className="text-mv-muted">•</span>
                        <span className="inline-flex items-center gap-1 text-mv-emerald-fg font-mono text-[11px]">
                          <Lock className="w-3 h-3" />
                          E2EE
                        </span>
                      </div>

                      <button
                        type="button"
                        disabled={diagRefreshing}
                        onClick={() => void handleRefreshDiagnostics()}
                        title="Kiểm tra lại trạng thái mạng & độ trễ STUN"
                        className="p-2 rounded-lg mv-btn-secondary text-mv-secondary hover:text-mv-fg cursor-pointer disabled:opacity-50"
                      >
                        <RefreshCw
                          className={`w-3.5 h-3.5 ${
                            diagRefreshing
                              ? "animate-spin mv-spin-essential"
                              : ""
                          }`}
                        />
                      </button>
                    </div>
                  </div>

                  {/* 2-Column Hero Command Deck */}
                  <div className="grid grid-cols-1 lg:grid-cols-2 gap-5">
                    {/* Left Card: Allow Remote Control */}
                    <StudioCard
                      as="section"
                      className="rounded-xl p-5 flex flex-col justify-between"
                    >
                      <div>
                        <div className="flex items-center justify-between gap-2 mb-4">
                          <div className="flex items-center gap-2.5 min-w-0">
                            <div className="w-8 h-8 rounded-lg bg-mv-accent-soft border border-mv-accent-border flex items-center justify-center shrink-0">
                              <Monitor className="w-4 h-4 text-mv-accent-fg" />
                            </div>
                            <h2 className="text-[14.5px] font-semibold text-mv-fg truncate">
                              Cho phép điều khiển máy này
                            </h2>
                          </div>
                          <StudioBadge tone="emerald">
                            <StatusDot color="emerald" size="xs" />
                            Sẵn sàng
                          </StudioBadge>
                        </div>

                        {/* Clean Recessed Credential Block */}
                        <div className="rounded-xl mv-surface-recessed p-4 space-y-3.5 mb-3.5">
                          <div>
                            <div className="flex items-center justify-between text-[11.5px] text-mv-secondary mb-1.5">
                              <span>ID của bạn</span>
                              {copiedField === "id" && (
                                <span className="text-mv-emerald-fg font-medium flex items-center gap-1">
                                  <Check className="w-3 h-3" /> Đã sao chép
                                </span>
                              )}
                            </div>
                            <div className="flex items-center justify-between gap-2">
                              <span className="text-[29px] leading-none font-semibold tracking-[0.06em] font-mono tabular-nums text-mv-fg select-text">
                                {snapshot?.formatted_partner_id ?? "--- --- ---"}
                              </span>
                              <button
                                type="button"
                                onClick={() =>
                                  snapshot &&
                                  void copyText(
                                    snapshot.formatted_partner_id,
                                    "id"
                                  )
                                }
                                className="p-2 rounded-lg mv-btn-ghost cursor-pointer"
                                title="Sao chép ID của bạn"
                              >
                                {copiedField === "id" ? (
                                  <Check className="w-4 h-4 text-mv-emerald-fg" />
                                ) : (
                                  <Copy className="w-4 h-4" />
                                )}
                              </button>
                            </div>
                          </div>

                          <div className="pt-3.5 border-t border-mv-subtle">
                            <div className="flex items-center justify-between text-[11.5px] text-mv-secondary mb-1.5">
                              <span>Mật khẩu phiên tạm thời</span>
                              {copiedField === "pw" && (
                                <span className="text-mv-emerald-fg font-medium flex items-center gap-1">
                                  <Check className="w-3 h-3" /> Đã sao chép
                                </span>
                              )}
                            </div>
                            <div className="flex items-center justify-between gap-2">
                              <span className="text-[20px] leading-none font-semibold tracking-[0.14em] font-mono text-mv-fg select-text">
                                {showPassword
                                  ? snapshot?.session_password ?? "••••••"
                                  : "••••••"}
                              </span>
                              <div className="flex items-center gap-0.5">
                                <button
                                  type="button"
                                  onClick={() => setShowPassword(!showPassword)}
                                  className="p-1.5 rounded-lg mv-btn-ghost cursor-pointer"
                                  title={
                                    showPassword
                                      ? "Ẩn mật khẩu"
                                      : "Hiện mật khẩu"
                                  }
                                >
                                  {showPassword ? (
                                    <EyeOff className="w-3.5 h-3.5" />
                                  ) : (
                                    <Eye className="w-3.5 h-3.5" />
                                  )}
                                </button>
                                <button
                                  type="button"
                                  onClick={() => void handleRegeneratePassword()}
                                  className="p-1.5 rounded-lg mv-btn-ghost cursor-pointer"
                                  title="Tạo mật khẩu mới (thu hồi mật khẩu cũ ngay)"
                                >
                                  <RefreshCw className="w-3.5 h-3.5" />
                                </button>
                                <button
                                  type="button"
                                  onClick={() =>
                                    snapshot &&
                                    void copyText(snapshot.session_password, "pw")
                                  }
                                  className="p-1.5 rounded-lg mv-btn-ghost cursor-pointer"
                                  title="Sao chép mật khẩu"
                                >
                                  {copiedField === "pw" ? (
                                    <Check className="w-3.5 h-3.5 text-mv-emerald-fg" />
                                  ) : (
                                    <Copy className="w-3.5 h-3.5" />
                                  )}
                                </button>
                              </div>
                            </div>
                          </div>
                        </div>

                        <button
                          type="button"
                          onClick={() => {
                            if (!snapshot) return;
                            const invite = `MinViewer P2P\nID: ${snapshot.formatted_partner_id}\nMật khẩu: ${snapshot.session_password}`;
                            void copyText(invite, "both");
                          }}
                          className={`w-full py-2 px-3 rounded-lg border text-[12.5px] font-medium flex items-center justify-center gap-2 transition-colors cursor-pointer ${
                            copiedField === "both"
                              ? "bg-mv-emerald-soft border-mv-emerald-border text-mv-emerald-fg"
                              : "mv-btn-secondary"
                          }`}
                        >
                          {copiedField === "both" ? (
                            <>
                              <Check className="w-3.5 h-3.5" />
                              <span>Đã sao chép ID & Mật khẩu</span>
                            </>
                          ) : (
                            <>
                              <Share2 className="w-3.5 h-3.5 text-mv-secondary" />
                              <span>Sao chép nhanh ID & Mật khẩu</span>
                            </>
                          )}
                        </button>
                      </div>

                      {/* Clean Permission Grid */}
                      <div className="mt-4 pt-4 border-t border-mv-subtle">
                        <div className="text-[11.5px] font-medium text-mv-secondary mb-2.5">
                          Quyền cấp cho đối tác
                        </div>
                        <div className="grid grid-cols-2 gap-2 text-[12px]">
                          {(
                            [
                              ["allow_input", MousePointerClick, "Chuột & Phím"],
                              ["allow_file_transfer", FolderSync, "Truyền tệp"],
                              ["allow_clipboard", ClipboardCheck, "Clipboard"],
                              ["allow_audio", Volume2, "Âm thanh"],
                              [
                                "allow_system_actions",
                                Command,
                                "Lệnh hệ thống (Ctrl+Alt+Del, UAC)",
                              ],
                            ] as Array<
                              [keyof HostPermissions, React.ElementType, string]
                            >
                          ).map(([k, Icon, label]) => {
                            const on = snapshot?.settings.permissions[k] ?? true;
                            return (
                              <button
                                key={k}
                                type="button"
                                onClick={() => void handlePermissionToggle(k)}
                                className={`px-2.5 py-2 rounded-lg border flex items-center justify-between gap-2 transition-colors cursor-pointer ${
                                  k === "allow_system_actions" ? "col-span-2" : ""
                                } ${
                                  on
                                    ? "bg-mv-recessed border-mv-strong text-mv-fg"
                                    : "bg-transparent border-mv-subtle text-mv-muted hover:border-mv-strong"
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
                                  className={`w-4 h-4 rounded-[4px] border flex items-center justify-center shrink-0 ${
                                    on
                                      ? "bg-mv-accent border-mv-accent text-white"
                                      : "bg-mv-input border-mv-strong"
                                  }`}
                                >
                                  {on && (
                                    <Check className="w-3 h-3 stroke-[2.75]" />
                                  )}
                                </span>
                              </button>
                            );
                          })}
                        </div>
                      </div>
                    </StudioCard>

                    {/* Right Card: Connect to Partner */}
                    <StudioCard
                      as="section"
                      className="rounded-xl p-5 flex flex-col justify-between"
                    >
                      <form
                        onSubmit={(e) => void handleConnectSubmit(e)}
                        className="space-y-4"
                      >
                        <div className="flex items-center gap-2.5">
                          <div className="w-8 h-8 rounded-lg bg-mv-elevated border border-mv-subtle flex items-center justify-center shrink-0">
                            <MonitorSmartphone className="w-4 h-4 text-mv-fg" />
                          </div>
                          <h2 className="text-[14.5px] font-semibold text-mv-fg">
                            Kết nối tới máy khác
                          </h2>
                        </div>

                        <div>
                          <label
                            htmlFor="partner-id-input"
                            className="block text-[12px] font-medium text-mv-secondary mb-1.5"
                          >
                            ID đối tác
                          </label>
                          <div className="relative">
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
                              className="w-full pl-3.5 pr-10 py-2.5 rounded-lg mv-input text-[19px] font-semibold tracking-[0.06em] font-mono tabular-nums text-mv-fg placeholder:text-mv-muted/45"
                            />
                            {rawTargetDigits.length === 9 && (
                              <span
                                className="absolute right-3 top-1/2 -translate-y-1/2"
                                title={
                                  isTargetIdChecksumValid
                                    ? "Định dạng ID hợp lệ"
                                    : "Sai số kiểm tra chống gõ nhầm"
                                }
                              >
                                {isTargetIdChecksumValid ? (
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
                            htmlFor="partner-pw-input"
                            className="block text-[12px] font-medium text-mv-secondary mb-1.5"
                          >
                            Mật khẩu đối tác
                          </label>
                          <div className="relative">
                            <KeyRound className="w-4 h-4 text-mv-muted absolute left-3 top-1/2 -translate-y-1/2" />
                            <input
                              id="partner-pw-input"
                              type={showTargetPassword ? "text" : "password"}
                              value={targetPassword}
                              onChange={(e) => {
                                setConnectError(null);
                                setTargetPassword(e.target.value);
                              }}
                              placeholder="Mật khẩu phiên hoặc cố định"
                              className="w-full pl-9 pr-9 py-2.5 rounded-lg mv-input text-[13px] font-mono text-mv-fg placeholder:text-mv-muted/60"
                            />
                            <button
                              type="button"
                              onClick={() =>
                                setShowTargetPassword(!showTargetPassword)
                              }
                              className="absolute right-2.5 top-1/2 -translate-y-1/2 p-1 rounded text-mv-muted hover:text-mv-fg cursor-pointer"
                              title={
                                showTargetPassword
                                  ? "Ẩn mật khẩu"
                                  : "Hiện mật khẩu"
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
                          <div className="text-[12px] font-medium text-mv-secondary mb-1.5">
                            Chế độ làm việc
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

                        {connectError && (
                          <div className="px-3 py-2 rounded-lg bg-mv-danger-soft border border-mv-danger-border text-[12px] text-mv-danger-fg leading-relaxed">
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
                              <span>Đang kết nối & xác thực SPAKE2...</span>
                            </>
                          ) : (
                            <>
                              <span>Bắt đầu kết nối</span>
                              <ArrowRight className="w-4 h-4" />
                            </>
                          )}
                        </button>
                      </form>

                      <div className="mt-5 pt-3.5 border-t border-mv-subtle flex items-center justify-between text-[11.5px] text-mv-muted">
                        <span className="flex items-center gap-1.5">
                          <Lock className="w-3.5 h-3.5 text-mv-emerald-fg" />
                          <span>Bảo mật SPAKE2 + QUIC TLS 1.3</span>
                        </span>
                        {perfMode === "low_spec" && (
                          <span className="font-mono text-[11px] text-mv-emerald-fg">
                            30 FPS nhẹ
                          </span>
                        )}
                      </div>
                    </StudioCard>
                  </div>

                  {/* Quiet LAN Discovery Section */}
                  <section className="space-y-2.5">
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-2">
                        <Radio className="w-4 h-4 text-mv-emerald-fg" />
                        <h3 className="text-[13px] font-semibold text-mv-fg">
                          Thiết bị trong cùng mạng LAN
                        </h3>
                        <StudioBadge mono>{lanPeers.length}</StudioBadge>
                      </div>
                      <span className="text-[11.5px] text-mv-muted">
                        Tự động phát hiện qua mạng nội bộ
                      </span>
                    </div>

                    {lanPeers.length === 0 ? (
                      <div className="px-4 py-3 rounded-xl mv-surface-recessed text-[12.5px] text-mv-secondary">
                        Chưa phát hiện máy tính nào khác đang mở MinViewer trong cùng mạng Wi-Fi / Ethernet.
                      </div>
                    ) : (
                      <div className="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 gap-3">
                        {lanPeers.map((peer) => (
                          <StudioCard
                            key={peer.partner_id}
                            interactive
                            className="rounded-xl p-3 flex items-center justify-between gap-2.5 cursor-pointer"
                            onClick={() => handleQuickSelectPeer(peer.partner_id)}
                          >
                            <div className="flex items-center gap-2.5 min-w-0">
                              <div className="w-8 h-8 rounded-lg bg-mv-recessed border border-mv-subtle flex items-center justify-center shrink-0">
                                <Laptop className="w-4 h-4 text-mv-accent-fg" />
                              </div>
                              <div className="min-w-0">
                                <div className="text-[12.5px] font-semibold text-mv-fg truncate flex items-center gap-1.5">
                                  <StatusDot color="emerald" size="xs" />
                                  <span className="truncate">
                                    {peer.hostname}
                                  </span>
                                </div>
                                <div className="text-[11.5px] text-mv-secondary font-mono tabular-nums">
                                  {formatPartnerIdDisplay(peer.partner_id)}
                                </div>
                              </div>
                            </div>
                            <ArrowRight className="w-4 h-4 text-mv-muted shrink-0" />
                          </StudioCard>
                        ))}
                      </div>
                    )}
                  </section>
                </div>
              )}

              {activeTab === "contacts" && (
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
              )}

              {activeTab === "transfer" && (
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
              )}

              {activeTab === "audit" && <AuditLogTab snapshot={snapshot} />}

              {activeTab === "settings" && snapshot && (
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
              )}
            </div>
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
    </MotionConfig>
  );
};
