import { invoke, Channel } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import type {
  AppSettings,
  ChatTextMessage,
  DirectoryListingDto,
  HostPermissions,
  IncomingHostSessionInfo,
  InputEvent,
  LanPeerAnnouncement,
  NetworkDiagnostics,
  NodeStatusSnapshot,
  QualityPreset,
  SavedPeerEntry,
  SessionMode,
  SystemServiceState,
  UpdaterUiSnapshot,
  VideoCodec,
  ViewerSessionSummary,
} from "../types/protocol";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function formatPartnerIdDisplay(raw: string): string {
  const digits = raw.replace(/\D/g, "").slice(0, 9);
  if (digits.length <= 3) return digits;
  if (digits.length <= 6) return `${digits.slice(0, 3)} ${digits.slice(3)}`;
  return `${digits.slice(0, 3)} ${digits.slice(3, 6)} ${digits.slice(6, 9)}`;
}

const FALLBACK_APP_VERSION =
  typeof __APP_VERSION__ !== "undefined" ? __APP_VERSION__ : "0.6.1";

const DEMO_SNAPSHOT: NodeStatusSnapshot = {
  app_version: FALLBACK_APP_VERSION,
  install_flavor: "Installed",
  partner_id: "842915307",
  formatted_partner_id: "842 915 307",
  session_password: "k9p4x2",
  endpoint_id_hex: "9b4f21c8e7a041d58f3209c417ae66029b4f21c8e7a041d58f3209c417ae6602",
  dht_published: true,
  is_elevated_admin: true,
  service_state: "Running",
  diagnostics: {
    topology: "ConeNatFriendly",
    public_ipv4: "113.161.72.18:51820",
    global_ipv6: null,
    local_ipv4s: ["192.168.1.25"],
    stun_rtt_ms: 14,
  },
  settings: {
    device_name: "DESKTOP-MINVIEWER",
    enable_fallback_relay: true,
    enable_lan_discovery: true,
    enable_dht_discovery: true,
    enable_stun_probe: true,
    accept_incoming_connections: true,
    require_interactive_approval: false,
    blocked_partner_ids: [],
    unattended_enabled: false,
    has_unattended_password: false,
    permissions: {
      allow_input: true,
      allow_clipboard: true,
      allow_file_transfer: true,
      allow_audio: true,
      allow_system_actions: true,
    },
    preferred_codec: "DirtyTilesJpeg",
    theme: "dark",
    backdrop_material: "mica",
    performance_mode: "balanced",
    language: "vi",
    auto_check_updates: true,
    launch_at_startup: false,
    start_minimized_to_tray: true,
    minimize_to_tray: true,
    skipped_update_version: null,
    update_manifest_url: null,
    saved_peers: [],
    audit_logs: [
      {
        id: "demo-audit-1",
        timestamp_ms: Date.now() - 3600_000,
        event_type: "OUTGOING_CONNECTED",
        peer_name: "WORKSTATION-LAB",
        peer_id: "914 208 635",
        details: "SPAKE2 + QUIC TLS 1.3 (e2ee:9b4f:21c8)",
      },
      {
        id: "demo-audit-2",
        timestamp_ms: Date.now() - 7200_000,
        event_type: "INCOMING_CONNECTED",
        peer_name: "LAPTOP-DEV",
        peer_id: "531 804 297",
        details: "RemoteControl E2EE verified (e2ee:41d5:8f32)",
      },
    ],
  },
  active_backdrop: "fallback",
  hardware_profile: {
    cpu_cores: 8,
    total_ram_mb: 16384,
    windows_transparency_enabled: true,
    recommended_mode: "balanced",
    low_spec_reason: null,
  },
  autostart_disabled_by_os: false,
  autostart_blocked_reason: null,
  autostart_blocked_reason_code: null,
  active_host_sessions: [],
  active_viewer_sessions_count: 0,
};

const DEMO_UPDATER: UpdaterUiSnapshot = {
  current_version: FALLBACK_APP_VERSION,
  install_flavor: "Installed",
  checking: false,
  downloading: false,
  available: null,
  is_skipped_by_user: false,
  last_checked_unix_ms: null,
  last_error: null,
  progress: null,
};

export const mvApi = {
  async getNodeSnapshot(): Promise<NodeStatusSnapshot> {
    if (!isTauriRuntime()) return DEMO_SNAPSHOT;
    return invoke<NodeStatusSnapshot>("get_node_snapshot");
  },

  async regeneratePassword(): Promise<string> {
    if (!isTauriRuntime()) return "m7x3q8";
    return invoke<string>("regenerate_password");
  },

  async copySensitiveText(text: string): Promise<void> {
    if (!isTauriRuntime()) {
      await navigator.clipboard.writeText(text);
      return;
    }
    return invoke("copy_sensitive_text_cmd", { text });
  },

  async respondIncomingConsent(
    requestId: string,
    allow: boolean,
    blockPartnerId?: string | null
  ): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("respond_incoming_consent_cmd", {
      requestId,
      allow,
      blockPartnerId: blockPartnerId ?? null,
    });
  },

  async setUnattendedPassword(password: string | null): Promise<AppSettings> {
    if (!isTauriRuntime()) {
      const hasPw = Boolean(password && password.trim().length >= 6);
      DEMO_SNAPSHOT.settings = {
        ...DEMO_SNAPSHOT.settings,
        has_unattended_password: hasPw,
        unattended_enabled: hasPw,
      };
      return DEMO_SNAPSHOT.settings;
    }
    return invoke<AppSettings>("set_unattended_password_cmd", { password });
  },

  async listLanDevices(): Promise<LanPeerAnnouncement[]> {
    if (!isTauriRuntime()) return [];
    return invoke<LanPeerAnnouncement[]>("list_lan_devices");
  },

  async refreshNetworkDiagnostics(): Promise<NetworkDiagnostics> {
    if (!isTauriRuntime()) return DEMO_SNAPSHOT.diagnostics!;
    return invoke<NetworkDiagnostics>("refresh_network_diagnostics");
  },

  async updateHostPermissions(permissions: HostPermissions): Promise<void> {
    if (!isTauriRuntime()) {
      DEMO_SNAPSHOT.settings = { ...DEMO_SNAPSHOT.settings, permissions };
      return;
    }
    return invoke("update_host_permissions", { permissions });
  },

  async updateHostSessionPermissions(
    sessionId: string,
    permissions: HostPermissions
  ): Promise<IncomingHostSessionInfo | null> {
    if (!isTauriRuntime()) {
      DEMO_SNAPSHOT.active_host_sessions = DEMO_SNAPSHOT.active_host_sessions.map(
        (s) => (s.session_id === sessionId ? { ...s, permissions } : s)
      );
      return (
        DEMO_SNAPSHOT.active_host_sessions.find(
          (s) => s.session_id === sessionId
        ) ?? null
      );
    }
    return invoke<IncomingHostSessionInfo>("update_host_session_permissions", {
      sessionId,
      permissions,
    });
  },

  async clearAuditLogs(): Promise<void> {
    if (!isTauriRuntime()) {
      DEMO_SNAPSHOT.settings = { ...DEMO_SNAPSHOT.settings, audit_logs: [] };
      return;
    }
    return invoke("clear_audit_logs_cmd");
  },

  async updateAppSettings(newSettings: AppSettings): Promise<void> {
    if (!isTauriRuntime()) {
      DEMO_SNAPSHOT.settings = { ...newSettings };
      return;
    }
    return invoke("update_app_settings", { newSettings });
  },

  async toggleFavoritePeer(partnerId: string, alias?: string): Promise<SavedPeerEntry[]> {
    if (!isTauriRuntime()) return [];
    return invoke<SavedPeerEntry[]>("toggle_favorite_peer", {
      partnerId,
      alias: alias ?? null,
    });
  },

  async upsertSavedPeer(
    partnerId: string,
    alias: string,
    isFavorite?: boolean
  ): Promise<SavedPeerEntry[]> {
    if (!isTauriRuntime()) return [];
    return invoke<SavedPeerEntry[]>("upsert_saved_peer_cmd", {
      partnerId,
      alias,
      isFavorite: isFavorite ?? null,
    });
  },

  async removeSavedPeer(partnerId: string): Promise<SavedPeerEntry[]> {
    if (!isTauriRuntime()) return [];
    return invoke<SavedPeerEntry[]>("remove_saved_peer", { partnerId });
  },

  async connectToPartner(
    partnerId: string,
    password: string,
    mode: SessionMode
  ): Promise<ViewerSessionSummary> {
    return invoke<ViewerSessionSummary>("connect_to_partner_cmd", {
      partnerId,
      password,
      mode,
    });
  },

  async reconnectViewerSession(
    sessionId: string
  ): Promise<ViewerSessionSummary> {
    return invoke<ViewerSessionSummary>("reconnect_viewer_session_cmd", {
      sessionId,
    });
  },

  async getViewerSessionInfo(sessionId: string): Promise<ViewerSessionSummary> {
    return invoke<ViewerSessionSummary>("get_viewer_session_info", { sessionId });
  },

  async attachSessionStreams(
    sessionId: string,
    onVideoBinary: (bytes: Uint8Array) => void,
    onAudioBinary: (bytes: Uint8Array) => void
  ): Promise<void> {
    if (!isTauriRuntime()) return;
    const videoChannel = new Channel<ArrayBuffer | number[]>();
    videoChannel.onmessage = (msg) => {
      if (msg instanceof ArrayBuffer) {
        onVideoBinary(new Uint8Array(msg));
      } else if (ArrayBuffer.isView(msg)) {
        onVideoBinary(new Uint8Array(msg.buffer, msg.byteOffset, msg.byteLength));
      } else if (Array.isArray(msg)) {
        onVideoBinary(new Uint8Array(msg));
      }
    };

    const audioChannel = new Channel<ArrayBuffer | number[]>();
    audioChannel.onmessage = (msg) => {
      if (msg instanceof ArrayBuffer) {
        onAudioBinary(new Uint8Array(msg));
      } else if (ArrayBuffer.isView(msg)) {
        onAudioBinary(new Uint8Array(msg.buffer, msg.byteOffset, msg.byteLength));
      } else if (Array.isArray(msg)) {
        onAudioBinary(new Uint8Array(msg));
      }
    };

    await invoke("attach_session_streams", {
      sessionId,
      videoChannel,
      audioChannel,
    });
  },

  sendRemoteInput(sessionId: string, event: InputEvent): void {
    if (!isTauriRuntime()) return;
    void invoke("send_remote_input", { sessionId, event });
  },

  async selectMonitor(sessionId: string, monitorIndex: number | null): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("viewer_select_monitor", { sessionId, monitorIndex });
  },

  async setQuality(
    sessionId: string,
    preset: QualityPreset,
    targetFps: number
  ): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("viewer_set_quality", { sessionId, preset, targetFps });
  },

  async setCodec(sessionId: string, codec: VideoCodec): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("viewer_set_codec", { sessionId, codec });
  },

  async requestKeyframe(sessionId: string): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("viewer_request_keyframe", { sessionId });
  },

  async setAudioMuted(sessionId: string, muted: boolean): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("viewer_set_audio_muted", { sessionId, muted });
  },

  async setClipboardSync(sessionId: string, enabled: boolean): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("viewer_set_clipboard_sync", { sessionId, enabled });
  },

  async sendChat(
    sessionId: string,
    body: string,
    asHost: boolean
  ): Promise<ChatTextMessage> {
    return invoke<ChatTextMessage>("send_session_chat", {
      sessionId,
      body,
      asHost,
    });
  },

  sendChatTyping(sessionId: string, typing: boolean, asHost: boolean): void {
    if (!isTauriRuntime()) return;
    void invoke("send_session_typing", { sessionId, typing, asHost });
  },

  async hostPauseScreen(sessionId: string, paused: boolean): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("host_pause_screen", { sessionId, paused });
  },

  async disconnectSession(sessionId: string, asHost: boolean): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("disconnect_session_cmd", { sessionId, asHost });
  },

  async listLocalDir(path: string): Promise<DirectoryListingDto> {
    return invoke<DirectoryListingDto>("list_local_dir_cmd", { path });
  },

  async listRemoteDir(sessionId: string, path: string): Promise<DirectoryListingDto> {
    return invoke<DirectoryListingDto>("list_remote_dir_cmd", { sessionId, path });
  },

  async createRemoteDir(sessionId: string, path: string): Promise<void> {
    return invoke("create_remote_dir_cmd", { sessionId, path });
  },

  async deleteRemoteEntry(sessionId: string, path: string): Promise<void> {
    return invoke("delete_remote_entry_cmd", { sessionId, path });
  },

  async renameRemoteEntry(
    sessionId: string,
    oldPath: string,
    newPath: string
  ): Promise<void> {
    return invoke("rename_remote_entry_cmd", { sessionId, oldPath, newPath });
  },

  async uploadFileToRemote(
    sessionId: string,
    localPath: string,
    remoteDir: string
  ): Promise<string> {
    return invoke<string>("upload_file_to_remote_cmd", {
      sessionId,
      localPath,
      remoteDir,
    });
  },

  async uploadPathToRemote(
    sessionId: string,
    localPath: string,
    remoteDir: string
  ): Promise<number> {
    return invoke<number>("upload_path_to_remote_cmd", {
      sessionId,
      localPath,
      remoteDir,
    });
  },

  async downloadFileFromRemote(
    sessionId: string,
    remotePath: string,
    localDir: string
  ): Promise<string> {
    return invoke<string>("download_file_from_remote_cmd", {
      sessionId,
      remotePath,
      localDir,
    });
  },

  async downloadDirFromRemote(
    sessionId: string,
    remoteDir: string,
    localDir: string
  ): Promise<number> {
    return invoke<number>("download_dir_from_remote_cmd", {
      sessionId,
      remoteDir,
      localDir,
    });
  },

  async cancelFileTransfer(sessionId: string, transferId: string): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("cancel_file_transfer_cmd", { sessionId, transferId });
  },

  async manageUacService(install: boolean): Promise<SystemServiceState> {
    if (!isTauriRuntime()) return "Running";
    return invoke<SystemServiceState>("manage_uac_service_cmd", { install });
  },

  async elevateCurrentApp(): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("elevate_current_app_cmd");
  },

  async hideToTray(): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("hide_to_tray_cmd");
  },

  async quitApplication(): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("quit_application_cmd");
  },

  async getUpdateStatus(): Promise<UpdaterUiSnapshot> {
    if (!isTauriRuntime()) return DEMO_UPDATER;
    return invoke<UpdaterUiSnapshot>("get_update_status_cmd");
  },

  async checkForUpdates(manual: boolean): Promise<UpdaterUiSnapshot> {
    if (!isTauriRuntime()) {
      DEMO_UPDATER.last_checked_unix_ms = Date.now();
      return { ...DEMO_UPDATER };
    }
    return invoke<UpdaterUiSnapshot>("check_for_updates_cmd", { manual });
  },

  async skipUpdateVersion(version: string | null): Promise<UpdaterUiSnapshot> {
    if (!isTauriRuntime()) return DEMO_UPDATER;
    return invoke<UpdaterUiSnapshot>("skip_update_version_cmd", { version });
  },

  async cancelUpdateDownload(): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("cancel_update_download_cmd");
  },

  async downloadAndApplyUpdate(forceDisconnectSessions: boolean): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke("download_and_apply_update_cmd", { forceDisconnectSessions });
  },

  async openDedicatedSessionWindow(summary: ViewerSessionSummary): Promise<void> {
    // Nhãn cửa sổ gắn đầy đủ `session-${session_id}` để Backend tự động thu hồi phiên khi bấm Alt+F4 / đóng cửa sổ
    const label = `session-${summary.session_id}`;
    const url = `index.html?view=session&sessionId=${encodeURIComponent(summary.session_id)}&mode=${encodeURIComponent(summary.mode)}`;
    if (!isTauriRuntime()) {
      window.location.href = url;
      return;
    }

    const existing = await WebviewWindow.getByLabel(label);
    if (existing) {
      await existing.setFocus();
      return;
    }

    new WebviewWindow(label, {
      url,
      title: `${summary.host_info.hostname} (${formatPartnerIdDisplay(summary.host_info.partner_id)}) — MinViewer`,
      width: 1280,
      height: 780,
      minWidth: 800,
      minHeight: 540,
      decorations: false,
      center: true,
      resizable: true,
    });
  },

  /**
   * Đăng ký lắng nghe sự kiện Tauri an toàn tuyệt đối dưới `<React.StrictMode>`:
   * Nếu component unmount trước khi `listen()` kịp resolve, listener được hủy ngay lập tức không bị rò rỉ.
   */
  subscribeEvent<T>(eventName: string, handler: (payload: T) => void): () => void {
    if (!isTauriRuntime()) return () => {};
    let disposed = false;
    let unlistenFn: UnlistenFn | null = null;

    void listen<T>(eventName, (ev) => {
      if (!disposed) {
        handler(ev.payload);
      }
    }).then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlistenFn = fn;
      }
    });

    return () => {
      disposed = true;
      if (unlistenFn) {
        unlistenFn();
        unlistenFn = null;
      }
    };
  },

  windowMinimize(): void {
    if (isTauriRuntime()) void getCurrentWindow().minimize();
  },

  windowToggleMaximize(): void {
    if (isTauriRuntime()) void getCurrentWindow().toggleMaximize();
  },

  windowClose(): void {
    if (isTauriRuntime()) void getCurrentWindow().close();
  },

  async windowSetFullscreen(fullscreen: boolean): Promise<void> {
    if (isTauriRuntime()) await getCurrentWindow().setFullscreen(fullscreen);
  },
};
