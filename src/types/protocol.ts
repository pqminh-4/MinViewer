export type SessionMode = "RemoteControl" | "ViewOnly" | "FileTransferOnly";
export type QualityPreset = "Speed" | "Balanced" | "UltraSharp";
export type VideoCodec = "H264AnnexB" | "DirtyTilesJpeg" | "DirtyTilesLz4";
export type BackdropMaterial = "acrylic" | "mica_alt" | "mica" | "solid";
export type PerformanceMode = "full" | "balanced" | "low_spec";

export interface HardwareProfile {
  cpu_cores: number;
  total_ram_mb: number;
  windows_transparency_enabled: boolean;
  recommended_mode: PerformanceMode;
  low_spec_reason: string | null;
  low_spec_reason_codes?: string[];
}

export type NatTopology =
  | "OpenDirect"
  | "ConeNatFriendly"
  | "SymmetricStrict"
  | "LanOnlyOrOffline";

export type SystemServiceState =
  | "NotInstalled"
  | "Stopped"
  | "Running"
  | "UnsupportedPlatform";

export interface HostPermissions {
  allow_input: boolean;
  allow_clipboard: boolean;
  allow_file_transfer: boolean;
  allow_audio: boolean;
  allow_system_actions: boolean;
}

export interface MonitorDescriptor {
  index: number;
  id_name: string;
  friendly_name: string;
  width: number;
  height: number;
  virtual_x: number;
  virtual_y: number;
  scale_factor: number;
  refresh_hz: number;
  is_primary: boolean;
}

export interface HostSystemInfo {
  partner_id: string;
  hostname: string;
  username: string;
  os_version: string;
  monitors: MonitorDescriptor[];
  permissions: HostPermissions;
  is_elevated_admin: boolean;
  is_uac_service_running: boolean;
}

export interface NetworkDiagnostics {
  topology: NatTopology;
  public_ipv4: string | null;
  global_ipv6: string | null;
  local_ipv4s: string[];
  stun_rtt_ms: number | null;
}

export interface SavedPeerEntry {
  partner_id: string;
  alias: string;
  hostname: string;
  os_name: string;
  is_favorite: boolean;
  last_connected_unix_ms: number;
}

export interface SecurityAuditEntry {
  id: string;
  timestamp_ms: number;
  event_type: string;
  peer_name: string;
  peer_id: string;
  details: string;
}

export interface AppSettings {
  device_name: string;
  enable_fallback_relay: boolean;
  enable_lan_discovery: boolean;
  enable_dht_discovery?: boolean;
  enable_stun_probe?: boolean;
  accept_incoming_connections?: boolean;
  require_interactive_approval?: boolean;
  blocked_partner_ids?: string[];
  unattended_enabled: boolean;
  has_unattended_password: boolean;
  permissions: HostPermissions;
  preferred_codec: VideoCodec;
  theme: string;
  backdrop_material?: BackdropMaterial;
  performance_mode?: PerformanceMode;
  language?: string;
  auto_check_updates: boolean;
  launch_at_startup?: boolean;
  start_minimized_to_tray?: boolean;
  minimize_to_tray?: boolean;
  skipped_update_version: string | null;
  update_manifest_url: string | null;
  saved_peers: SavedPeerEntry[];
  audit_logs: SecurityAuditEntry[];
}

export interface IncomingHostSessionInfo {
  session_id: string;
  viewer_name: string;
  viewer_partner_id: string;
  session_fingerprint: string;
  mode: SessionMode;
  started_unix_ms: number;
  paused_screen: boolean;
  permissions: HostPermissions;
}

export interface NodeStatusSnapshot {
  app_version: string;
  install_flavor: string;
  partner_id: string;
  formatted_partner_id: string;
  session_password: string;
  endpoint_id_hex: string;
  dht_published: boolean;
  is_elevated_admin: boolean;
  service_state: SystemServiceState;
  diagnostics: NetworkDiagnostics | null;
  settings: AppSettings;
  active_backdrop?: string;
  hardware_profile?: HardwareProfile;
  autostart_disabled_by_os?: boolean;
  autostart_blocked_reason?: string | null;
  autostart_blocked_reason_code?: string | null;
  active_host_sessions: IncomingHostSessionInfo[];
  active_viewer_sessions_count: number;
}

export interface IncomingConsentPromptDto {
  request_id: string;
  viewer_name: string;
  viewer_partner_id: string;
  formatted_viewer_id: string;
  mode: SessionMode;
  session_fingerprint: string;
  timeout_secs: number;
}

export interface UpdateAvailableInfo {
  version: string;
  current_version: string;
  pub_date: string;
  notes_vi: string;
  notes_en: string;
  mandatory: boolean;
  platform_key: string;
  install_flavor: string;
  download_url: string;
  size_bytes: number;
  blake3: string;
  ed25519_sig: string;
  ed25519_sig_v2?: string | null;
}

export type UpdateProgressPhase = "downloading" | "verifying" | "applying";

export interface UpdateDownloadProgress {
  phase: UpdateProgressPhase;
  downloaded_bytes: number;
  total_bytes: number;
  percent: number;
  speed_mbps: number;
}

export interface UpdaterUiSnapshot {
  current_version: string;
  install_flavor: string;
  checking: boolean;
  downloading: boolean;
  available: UpdateAvailableInfo | null;
  is_skipped_by_user: boolean;
  last_checked_unix_ms: number | null;
  last_error: string | null;
  progress: UpdateDownloadProgress | null;
}

export interface LanPeerAnnouncement {
  partner_id: string;
  hostname: string;
  os_name: string;
  endpoint_id_hex: string;
  quic_addrs: string[];
  announced_unix_ms?: number;
  signature_hex?: string;
}

export interface ViewerSessionSummary {
  session_id: string;
  host_info: HostSystemInfo;
  session_fingerprint: string;
  mode: SessionMode;
  connected_unix_ms: number;
}

export interface SessionTelemetry {
  session_id: string;
  fps: number;
  kbps: number;
  rtt_ms: number;
  codec: string;
  frame_width: number;
  frame_height: number;
}

export interface ChatTextMessage {
  TextMessage: {
    id: string;
    sender_name: string;
    from_host: boolean;
    body: string;
    sent_unix_ms: number;
  };
}

export interface ChatTypingStatePacket {
  TypingState: {
    is_typing: boolean;
  };
}

export type ChatIncomingPacket = Partial<ChatTextMessage> &
  Partial<ChatTypingStatePacket>;

export interface UiChatMessage {
  id: string;
  senderName: string;
  fromHost: boolean;
  isMine: boolean;
  body: string;
  sentUnixMs: number;
}

export interface RemoteFileEntry {
  name: string;
  full_path: string;
  is_dir: boolean;
  is_drive_root: boolean;
  size_bytes: number;
  modified_unix_ms: number;
}

export interface DirectoryListingDto {
  current_path: string;
  parent_path: string | null;
  entries: RemoteFileEntry[];
}

export interface FileTransferProgressEvent {
  session_id: string;
  transfer_id: string;
  file_name: string;
  direction: "upload" | "download";
  transferred_bytes: number;
  total_bytes: number;
  speed_mbps: number;
  status: "running" | "completed" | "cancelled" | "error";
  error: string | null;
}

export type MouseBtn = "Left" | "Right" | "Middle" | "Back" | "Forward";

export type SpecialSystemAction =
  | "CtrlAltDelete"
  | "LockWorkstation"
  | "ShowDesktop"
  | "OpenTaskManager"
  | "ToggleStartMenu";

export type InputEvent =
  | {
      MouseMove: {
        x_norm: number;
        y_norm: number;
        monitor_index: number | null;
      };
    }
  | {
      MouseButton: {
        button: MouseBtn;
        pressed: boolean;
        x_norm: number;
        y_norm: number;
        monitor_index: number | null;
      };
    }
  | {
      MouseWheel: {
        delta_x: number;
        delta_y: number;
      };
    }
  | {
      KeyScancode: {
        scancode: number;
        extended: boolean;
        pressed: boolean;
      };
    }
  | {
      UnicodeText: {
        text: string;
      };
    }
  | "ReleaseAllModifiers"
  | {
      SpecialAction: SpecialSystemAction;
    };
