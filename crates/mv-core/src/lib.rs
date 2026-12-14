pub mod autostart;
pub mod clipboard;
pub mod config;
pub mod events;
pub mod hardware;
pub mod scancodes;
pub mod session_host;
pub mod session_viewer;
pub mod single_instance;
pub mod updater_service;
pub mod window_effects;

pub use config::{
    app_data_dir, decrypt_unattended_material_dpapi, encrypt_unattended_material_dpapi,
    identity_key_file_path, load_settings_with_secret, normalize_performance_mode, push_audit_log,
    save_settings_with_secret, settings_file_path, AppSettings, SavedPeerEntry, SecurityAuditEntry,
};
pub use events::AppEvent;
pub use hardware::{detect_hardware_profile, HardwareProfile};
pub use session_host::{
    spawn_verified_host_session, ActiveHostSessionHandle, IncomingHostSessionInfo,
};
pub use session_viewer::{
    spawn_verified_viewer_session, ActiveViewerSessionHandle, CursorOverlaySnapshot,
    FileTransferProgressEvent, SessionTelemetry, ViewerSessionSummary,
};
pub use updater_service::{UpdaterRuntimeState, UpdaterUiSnapshot};

use mv_capture::list_system_monitors;
use mv_input::is_process_elevated;
use mv_net::{NetworkDiagnostics, NodeConfig, P2pNode};
use mv_protocol::{
    derive_password_material, format_partner_id, generate_session_password, normalize_partner_id,
    normalize_password, ChatPacket, DerivedPasswordMaterial, FileRpcRequest, FileRpcResponse,
    HostPermissions, HostSystemInfo, LanPeerAnnouncement, RemoteFileEntry, SessionMode,
};
use mv_service::{
    detect_os_version_string, query_system_service_state, relaunch_as_administrator,
    relaunch_as_administrator_and_wait, SystemServiceState,
};
use mv_transfer::list_local_directory;
use parking_lot::RwLock;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, watch, Semaphore};
use tracing::{info, warn};

const MAX_CONCURRENT_HANDSHAKES: usize = 16;
const MAX_SAVED_PEERS: usize = 200;

/// Tùy chọn khởi chạy phiên GUI truyền từ `main.rs`
#[derive(Debug, Clone, Default)]
pub struct StartupOptions {
    pub autostart: bool,
    pub start_minimized: bool,
    pub replace_instance: bool,
    pub portable_flag: bool,
}

/// Trạng thái tổng thể của nút MinViewer dùng cho Dashboard
#[derive(Debug, Clone, Serialize)]
pub struct NodeStatusSnapshot {
    pub app_version: String,
    pub install_flavor: String,
    pub partner_id: String,
    pub formatted_partner_id: String,
    pub session_password: String,
    pub endpoint_id_hex: String,
    pub dht_published: bool,
    pub is_elevated_admin: bool,
    pub service_state: SystemServiceState,
    pub diagnostics: Option<NetworkDiagnostics>,
    pub settings: AppSettings,
    pub active_backdrop: String,
    pub hardware_profile: HardwareProfile,
    pub autostart_disabled_by_os: bool,
    pub autostart_blocked_reason: Option<String>,
    pub active_host_sessions: Vec<IncomingHostSessionInfo>,
    pub active_viewer_sessions_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct DirectoryListingDto {
    pub current_path: String,
    pub parent_path: Option<String>,
    pub entries: Vec<RemoteFileEntry>,
}

/// Bộ nhớ trạng thái lõi ứng dụng độc lập giao diện (100% Pure Rust, không phụ thuộc Tauri/Slint)
pub struct AppSharedState {
    pub os_version: String,
    pub startup_opts: StartupOptions,
    pub events_tx: broadcast::Sender<AppEvent>,
    pub settings: Arc<RwLock<AppSettings>>,
    pub active_backdrop: Arc<RwLock<String>>,
    pub hardware_profile: HardwareProfile,
    pub cached_partner_id: Arc<RwLock<Option<String>>>,
    pub autostart_disabled_by_os: Arc<RwLock<bool>>,
    pub autostart_blocked_reason: Arc<RwLock<Option<String>>>,
    pub encrypted_unattended_b64: Arc<RwLock<String>>,
    pub session_password: Arc<RwLock<String>>,
    pub session_material: Arc<RwLock<Option<DerivedPasswordMaterial>>>,
    pub unattended_material: Arc<RwLock<Option<DerivedPasswordMaterial>>>,
    pub dht_published: Arc<RwLock<bool>>,
    pub diagnostics: Arc<RwLock<Option<NetworkDiagnostics>>>,
    pub node: Arc<tokio::sync::RwLock<Option<P2pNode>>>,
    pub engine_lifecycle_lock: Arc<tokio::sync::Mutex<()>>,
    pub engine_stop_tx: Arc<RwLock<Option<watch::Sender<bool>>>>,
    pub host_sessions: Arc<RwLock<HashMap<String, Arc<ActiveHostSessionHandle>>>>,
    pub viewer_sessions: Arc<RwLock<HashMap<String, Arc<ActiveViewerSessionHandle>>>>,
    pub updater: Arc<UpdaterRuntimeState>,
    pub explicit_quit: Arc<AtomicBool>,
    pub shutting_down: Arc<AtomicBool>,
    pub skip_service_stop_on_exit: Arc<AtomicBool>,
    pub single_instance_guard: parking_lot::Mutex<Option<single_instance::SingleInstanceGuard>>,
}

impl AppSharedState {
    pub fn new(startup_opts: StartupOptions) -> Self {
        let settings_existed = settings_file_path().exists();
        let (mut cfg, enc_b64) = load_settings_with_secret();
        let hardware_profile = detect_hardware_profile();
        if !settings_existed && hardware_profile.recommended_mode == "low_spec" {
            cfg.performance_mode = "low_spec".into();
        }
        let unatt_mat = decrypt_unattended_material_dpapi(&enc_b64);
        let auto_status = autostart::query_autostart_status();
        if cfg.launch_at_startup != auto_status.enabled {
            cfg.launch_at_startup = auto_status.enabled;
            save_settings_with_secret(&cfg, &enc_b64);
        }
        let (events_tx, _) = broadcast::channel(1024);

        Self {
            os_version: detect_os_version_string(),
            startup_opts,
            events_tx,
            settings: Arc::new(RwLock::new(cfg)),
            active_backdrop: Arc::new(RwLock::new("fallback".into())),
            hardware_profile,
            cached_partner_id: Arc::new(RwLock::new(None)),
            autostart_disabled_by_os: Arc::new(RwLock::new(auto_status.disabled_by_os)),
            autostart_blocked_reason: Arc::new(RwLock::new(auto_status.blocked_reason)),
            encrypted_unattended_b64: Arc::new(RwLock::new(enc_b64)),
            session_password: Arc::new(RwLock::new(generate_session_password())),
            session_material: Arc::new(RwLock::new(None)),
            unattended_material: Arc::new(RwLock::new(unatt_mat)),
            dht_published: Arc::new(RwLock::new(false)),
            diagnostics: Arc::new(RwLock::new(None)),
            node: Arc::new(tokio::sync::RwLock::new(None)),
            engine_lifecycle_lock: Arc::new(tokio::sync::Mutex::new(())),
            engine_stop_tx: Arc::new(RwLock::new(None)),
            host_sessions: Arc::new(RwLock::new(HashMap::new())),
            viewer_sessions: Arc::new(RwLock::new(HashMap::new())),
            updater: Arc::new(UpdaterRuntimeState::new()),
            explicit_quit: Arc::new(AtomicBool::new(false)),
            shutting_down: Arc::new(AtomicBool::new(false)),
            skip_service_stop_on_exit: Arc::new(AtomicBool::new(false)),
            single_instance_guard: parking_lot::Mutex::new(None),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.events_tx.subscribe()
    }

    pub fn emit(&self, ev: AppEvent) {
        let _ = self.events_tx.send(ev);
    }

    pub fn active_unattended_material(&self) -> Option<DerivedPasswordMaterial> {
        if self.settings.read().unattended_enabled {
            self.unattended_material.read().clone()
        } else {
            None
        }
    }

    /// Đồng bộ trạng thái autostart từ Windows Registry (phòng người dùng đổi trong Task Manager)
    pub fn refresh_autostart_from_os(&self) {
        let auto_status = autostart::query_autostart_status();
        *self.autostart_disabled_by_os.write() = auto_status.disabled_by_os;
        *self.autostart_blocked_reason.write() = auto_status.blocked_reason;
        let enc = self.encrypted_unattended_b64.read().clone();
        let updated = {
            let mut cfg = self.settings.write();
            if cfg.launch_at_startup != auto_status.enabled {
                cfg.launch_at_startup = auto_status.enabled;
                save_settings_with_secret(&cfg, &enc);
                Some(cfg.clone())
            } else {
                None
            }
        };
        if let Some(cfg) = updated {
            self.emit(AppEvent::SettingsUpdated(cfg));
        }
        self.emit(AppEvent::TraySyncNeeded);
    }

    /// Khởi động hoặc khởi động lại nóng nút mạng P2P (QUIC + Mainline DHT + LAN Discovery).
    /// Tuần tự hóa bằng `engine_lifecycle_lock` để tránh rò rỉ P2pNode khi gọi chồng lặp hoặc đang shutdown.
    pub async fn start_or_restart_p2p_engine(self: &Arc<Self>) {
        let _lifecycle_guard = self.engine_lifecycle_lock.lock().await;
        if self.shutting_down.load(Ordering::SeqCst) {
            return;
        }

        if let Some(prev_stop) = self.engine_stop_tx.write().take() {
            let _ = prev_stop.send(true);
        }
        if let Some(old_node) = self.node.write().await.take() {
            old_node.close().await;
        }
        *self.dht_published.write() = false;
        self.emit(AppEvent::DhtStatus(false));

        let cfg_snapshot = self.settings.read().clone();
        let node_cfg = NodeConfig {
            identity_key_path: Some(identity_key_file_path()),
            hostname: cfg_snapshot.device_name.clone(),
            os_name: self.os_version.clone(),
            enable_fallback_relay: cfg_snapshot.enable_fallback_relay,
            enable_lan_discovery: cfg_snapshot.enable_lan_discovery,
            custom_dht_bootstrap: None,
        };

        let node = match P2pNode::bind(node_cfg).await {
            Ok(n) => n,
            Err(e) => {
                warn!("Lỗi khởi tạo P2pNode: {e}");
                return;
            }
        };

        if self.shutting_down.load(Ordering::SeqCst) {
            node.close().await;
            return;
        }

        let partner_id = node.partner_id().to_string();
        if self.session_material.read().is_none() {
            let pid_c = partner_id.clone();
            let sess_pw = self.session_password.read().clone();
            if let Ok(Ok(mat)) =
                tokio::task::spawn_blocking(move || derive_password_material(&pid_c, &sess_pw))
                    .await
            {
                *self.session_material.write() = Some(mat);
            }
        }

        if self.shutting_down.load(Ordering::SeqCst) {
            node.close().await;
            return;
        }

        let (stop_tx, stop_rx) = watch::channel(false);
        *self.engine_stop_tx.write() = Some(stop_tx);
        *self.node.write().await = Some(node.clone());
        *self.cached_partner_id.write() = Some(partner_id.clone());
        self.emit(AppEvent::TraySyncNeeded);
        self.emit(AppEvent::NodeReady(partner_id));

        // 1. Chẩn đoán NAT & Xuất bản khe mã hóa lên Mainline DHT song song (không để STUN chậm cản DHT)
        {
            let node_pub = node.clone();
            let state_pub = self.clone();
            let mut stop_pub = stop_rx.clone();
            tokio::spawn(async move {
                let mut republish_ticker = tokio::time::interval(Duration::from_secs(20 * 60));
                loop {
                    tokio::select! {
                        _ = republish_ticker.tick() => {
                            let node_diag = node_pub.clone();
                            let state_diag = state_pub.clone();
                            tokio::spawn(async move {
                                let diag = node_diag.diagnose_network().await;
                                *state_diag.diagnostics.write() = Some(diag.clone());
                                state_diag.emit(AppEvent::Diagnostics(diag));
                            });

                            let Some(sess_mat) = state_pub.session_material.read().clone() else {
                                continue;
                            };
                            let unatt_mat = state_pub.active_unattended_material();
                            match node_pub
                                .publish_host_materials(&sess_mat, unatt_mat.as_ref())
                                .await
                            {
                                Ok(()) => {
                                    *state_pub.dht_published.write() = true;
                                    state_pub.emit(AppEvent::DhtStatus(true));
                                }
                                Err(e) => {
                                    warn!("Chưa xuất bản xong khe DHT: {e}");
                                    *state_pub.dht_published.write() = false;
                                    state_pub.emit(AppEvent::DhtStatus(false));
                                }
                            }
                        }
                        _ = stop_pub.changed() => break,
                    }
                }
            });
        }

        // 2. Vòng lặp lắng nghe kết nối đến (Host Accept Loop):
        // - Chấp nhận song song có giới hạn (Semaphore 16) -> chống 1 peer treo khóa toàn bộ Host
        // - Luôn đọc mật khẩu/quyền/codec MỚI NHẤT sau khi có kết nối tới -> đổi/hủy mật khẩu có hiệu lực tức thì!
        {
            let node_acc = node;
            let state_acc = self.clone();
            let mut stop_acc = stop_rx;
            let handshake_sem = Arc::new(Semaphore::new(MAX_CONCURRENT_HANDSHAKES));
            tokio::spawn(async move {
                loop {
                    let incoming_opt = tokio::select! {
                        inc = node_acc.accept_incoming() => inc,
                        _ = stop_acc.changed() => break,
                    };
                    let Some(incoming) = incoming_opt else {
                        break;
                    };

                    let Ok(permit) = handshake_sem.clone().try_acquire_owned() else {
                        incoming.ignore();
                        continue;
                    };

                    let node_h = node_acc.clone();
                    let state_h = state_acc.clone();
                    tokio::spawn(async move {
                        let _permit = permit;
                        let mut valid_materials = Vec::with_capacity(2);
                        if let Some(sm) = state_h.session_material.read().clone() {
                            valid_materials.push(sm);
                        }
                        if let Some(um) = state_h.active_unattended_material() {
                            valid_materials.push(um);
                        }

                        let (hostname, perms, codec) = {
                            let s = state_h.settings.read();
                            (s.device_name.clone(), s.permissions, s.preferred_codec)
                        };

                        let username = std::env::var("USERNAME")
                            .or_else(|_| std::env::var("USER"))
                            .unwrap_or_else(|_| "User".into());

                        let host_info = HostSystemInfo {
                            partner_id: node_h.partner_id().to_string(),
                            hostname,
                            username,
                            os_version: state_h.os_version.clone(),
                            monitors: list_system_monitors(),
                            permissions: perms,
                            is_elevated_admin: is_process_elevated(),
                            is_uac_service_running: query_system_service_state()
                                == SystemServiceState::Running,
                        };

                        match node_h
                            .authenticate_incoming(incoming, &valid_materials, host_info)
                            .await
                        {
                            Ok(verified) => {
                                let updated_cfg = {
                                    let enc = state_h.encrypted_unattended_b64.read().clone();
                                    let mut cfg = state_h.settings.write();
                                    push_audit_log(
                                        &mut cfg,
                                        &enc,
                                        "INCOMING_CONNECTED",
                                        &verified.viewer_name,
                                        &format_partner_id(&verified.viewer_partner_id),
                                        &format!(
                                            "Phiên đến đã xác thực E2EE ({})",
                                            verified.session_fingerprint
                                        ),
                                    );
                                    cfg.clone()
                                };
                                state_h.emit(AppEvent::SettingsUpdated(updated_cfg));

                                let map_insert = state_h.host_sessions.clone();
                                let map_remove = state_h.host_sessions.clone();
                                let state_for_end = state_h.clone();
                                let _handle = spawn_verified_host_session(
                                    state_h.events_tx.clone(),
                                    verified,
                                    perms,
                                    codec,
                                    move |h| {
                                        let sid = h.info.read().session_id.clone();
                                        map_insert.write().insert(sid, h);
                                    },
                                    move |closed_id| {
                                        map_remove.write().remove(&closed_id);
                                        state_for_end.emit(AppEvent::TraySyncNeeded);
                                    },
                                );
                                state_h.emit(AppEvent::TraySyncNeeded);
                            }
                            Err(e) => {
                                warn!("Từ chối kết nối đến không hợp lệ: {e}");
                                let updated_cfg = {
                                    let enc = state_h.encrypted_unattended_b64.read().clone();
                                    let mut cfg = state_h.settings.write();
                                    push_audit_log(
                                        &mut cfg,
                                        &enc,
                                        "AUTH_FAILED",
                                        "Kết nối đến",
                                        "—",
                                        &format!("Từ chối xác thực: {e}"),
                                    );
                                    cfg.clone()
                                };
                                state_h.emit(AppEvent::SettingsUpdated(updated_cfg));
                            }
                        }
                    });
                }
            });
        }
    }

    pub async fn trigger_dht_republish(self: &Arc<Self>) {
        let Some(node) = self.node.read().await.clone() else {
            return;
        };
        let Some(sess_mat) = self.session_material.read().clone() else {
            return;
        };
        let unatt_mat = self.active_unattended_material();
        let st = self.clone();
        tokio::spawn(async move {
            match node
                .publish_host_materials(&sess_mat, unatt_mat.as_ref())
                .await
            {
                Ok(()) => {
                    *st.dht_published.write() = true;
                    st.emit(AppEvent::DhtStatus(true));
                }
                Err(e) => {
                    warn!("Xuất bản lại khe DHT thất bại: {e}");
                    *st.dht_published.write() = false;
                    st.emit(AppEvent::DhtStatus(false));
                }
            }
        });
    }

    pub fn get_node_snapshot_sync(&self) -> NodeStatusSnapshot {
        let partner_id = self
            .cached_partner_id
            .read()
            .clone()
            .unwrap_or_else(|| "---------".into());
        let active_host_sessions = self
            .host_sessions
            .read()
            .values()
            .map(|h| h.info.read().clone())
            .collect();
        let active_viewer_sessions_count = self.viewer_sessions.read().len();

        NodeStatusSnapshot {
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            install_flavor: self.updater.flavor.label_code().to_string(),
            formatted_partner_id: format_partner_id(&partner_id),
            partner_id,
            session_password: self.session_password.read().clone(),
            endpoint_id_hex: String::new(),
            dht_published: *self.dht_published.read(),
            is_elevated_admin: is_process_elevated(),
            service_state: query_system_service_state(),
            diagnostics: self.diagnostics.read().clone(),
            settings: self.settings.read().clone(),
            active_backdrop: self.active_backdrop.read().clone(),
            hardware_profile: self.hardware_profile.clone(),
            autostart_disabled_by_os: *self.autostart_disabled_by_os.read(),
            autostart_blocked_reason: self.autostart_blocked_reason.read().clone(),
            active_host_sessions,
            active_viewer_sessions_count,
        }
    }

    pub async fn get_node_snapshot(&self) -> NodeStatusSnapshot {
        let mut snap = self.get_node_snapshot_sync();
        if let Some(n) = self.node.read().await.clone() {
            let pid = n.partner_id().to_string();
            snap.formatted_partner_id = format_partner_id(&pid);
            snap.partner_id = pid;
            snap.endpoint_id_hex = hex::encode(n.endpoint_id().as_bytes());
        }
        snap
    }

    pub async fn regenerate_password(self: &Arc<Self>) -> Result<String, String> {
        let new_pw = generate_session_password();
        *self.session_password.write() = new_pw.clone();
        // Xóa material cũ ngay lập tức để nếu nút P2P đang khởi động lại, nó sẽ dẫn xuất mật khẩu MỚI thay vì giữ mật khẩu cũ
        *self.session_material.write() = None;

        if let Some(node) = self.node.read().await.clone() {
            let pid = node.partner_id().to_string();
            let new_pw_clone = new_pw.clone();
            let mat =
                tokio::task::spawn_blocking(move || derive_password_material(&pid, &new_pw_clone))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
            *self.session_material.write() = Some(mat);
            self.trigger_dht_republish().await;
        }
        self.emit(AppEvent::TraySyncNeeded);
        Ok(new_pw)
    }

    pub async fn set_unattended_password(
        self: &Arc<Self>,
        password: Option<String>,
    ) -> Result<AppSettings, String> {
        let Some(node) = self.node.read().await.clone() else {
            return Err("Nút mạng P2P đang khởi động, vui lòng thử lại sau giây lát".into());
        };
        let partner_id = node.partner_id().to_string();

        match password {
            Some(raw_pw) if !raw_pw.trim().is_empty() => {
                let norm_pw = normalize_password(&raw_pw).map_err(|e| e.to_string())?;
                if norm_pw.chars().count() < 6 {
                    return Err("Mật khẩu truy cập cố định phải có tối thiểu 6 ký tự".into());
                }
                let mat = tokio::task::spawn_blocking(move || {
                    derive_password_material(&partner_id, &norm_pw)
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;

                let encrypted_b64 = encrypt_unattended_material_dpapi(&mat)?;
                *self.unattended_material.write() = Some(mat);
                *self.encrypted_unattended_b64.write() = encrypted_b64.clone();

                let out_cfg = {
                    let mut cfg = self.settings.write();
                    cfg.has_unattended_password = true;
                    cfg.unattended_enabled = true;
                    push_audit_log(
                        &mut cfg,
                        &encrypted_b64,
                        "UNATTENDED_UPDATED",
                        "Hệ thống cục bộ",
                        "—",
                        "Đã thiết lập & mã hóa mật khẩu truy cập cố định (Windows DPAPI)",
                    );
                    cfg.clone()
                };

                self.emit(AppEvent::SettingsUpdated(out_cfg.clone()));
                self.trigger_dht_republish().await;
                Ok(out_cfg)
            }
            _ => {
                *self.unattended_material.write() = None;
                *self.encrypted_unattended_b64.write() = String::new();
                let out_cfg = {
                    let mut cfg = self.settings.write();
                    cfg.has_unattended_password = false;
                    cfg.unattended_enabled = false;
                    push_audit_log(
                        &mut cfg,
                        "",
                        "UNATTENDED_DISABLED",
                        "Hệ thống cục bộ",
                        "—",
                        "Đã xóa và thu hồi mật khẩu truy cập cố định",
                    );
                    cfg.clone()
                };
                self.emit(AppEvent::SettingsUpdated(out_cfg.clone()));
                self.trigger_dht_republish().await;
                Ok(out_cfg)
            }
        }
    }

    pub async fn list_lan_devices(&self) -> Vec<LanPeerAnnouncement> {
        let Some(node) = self.node.read().await.clone() else {
            return Vec::new();
        };
        node.list_lan_peers()
    }

    pub async fn refresh_network_diagnostics(&self) -> Result<NetworkDiagnostics, String> {
        let Some(node) = self.node.read().await.clone() else {
            return Err("Nút mạng P2P đang khởi động, vui lòng đợi giây lát".into());
        };
        let diag = node.diagnose_network().await;
        *self.diagnostics.write() = Some(diag.clone());
        self.emit(AppEvent::Diagnostics(diag.clone()));
        Ok(diag)
    }

    pub fn update_host_permissions(&self, permissions: HostPermissions) {
        let updated = {
            let enc = self.encrypted_unattended_b64.read().clone();
            let mut cfg = self.settings.write();
            cfg.permissions = permissions;
            save_settings_with_secret(&cfg, &enc);
            cfg.clone()
        };
        for sess in self.host_sessions.read().values() {
            sess.set_permissions(permissions);
        }
        self.emit(AppEvent::SettingsUpdated(updated));
    }

    /// Cập nhật quyền riêng cho một phiên Host cụ thể (không làm đổi cấu hình mặc định của các phiên khác)
    pub fn update_host_session_permissions(&self, session_id: &str, permissions: HostPermissions) {
        if let Some(sess) = self.host_sessions.read().get(session_id) {
            sess.set_permissions(permissions);
            self.emit(AppEvent::TraySyncNeeded);
        }
    }

    pub async fn update_app_settings(
        self: &Arc<Self>,
        mut new_settings: AppSettings,
    ) -> Result<AppSettings, String> {
        new_settings.update_manifest_url = match new_settings.update_manifest_url {
            Some(raw) if !raw.trim().is_empty() => {
                let trimmed = raw.trim().to_string();
                mv_updater::validate_allowed_update_url(&trimmed)?;
                Some(trimmed)
            }
            _ => None,
        };

        new_settings.backdrop_material =
            window_effects::normalize_backdrop_material(&new_settings.backdrop_material).to_string();
        new_settings.performance_mode =
            normalize_performance_mode(&new_settings.performance_mode).to_string();

        let prev_autostart = self.settings.read().launch_at_startup;
        if prev_autostart != new_settings.launch_at_startup {
            let status = autostart::set_autostart_enabled(
                new_settings.launch_at_startup,
                self.startup_opts.portable_flag,
            )?;
            *self.autostart_disabled_by_os.write() = status.disabled_by_os;
            *self.autostart_blocked_reason.write() = status.blocked_reason;
            new_settings.launch_at_startup = status.enabled;
        }

        let (restart_net, hostname_changed, republish_dht, perms_changed, codec_changed) = {
            let enc = self.encrypted_unattended_b64.read().clone();
            let has_pw = !enc.is_empty() && self.unattended_material.read().is_some();
            new_settings.has_unattended_password = has_pw;
            if !has_pw {
                new_settings.unattended_enabled = false;
            }

            let mut cfg = self.settings.write();
            let restart_net = cfg.enable_fallback_relay != new_settings.enable_fallback_relay
                || cfg.enable_lan_discovery != new_settings.enable_lan_discovery;
            let hostname_changed = cfg.device_name != new_settings.device_name;
            let unattended_toggled = cfg.unattended_enabled != new_settings.unattended_enabled;
            let perms_changed = cfg.permissions != new_settings.permissions;
            let codec_changed = cfg.preferred_codec != new_settings.preferred_codec;
            // Giữ lại saved_peers & audit_logs mới nhất tránh ghi đè lost-update từ các tác vụ đồng thời
            new_settings.saved_peers = cfg.saved_peers.clone();
            new_settings.audit_logs = cfg.audit_logs.clone();
            *cfg = new_settings.clone();
            save_settings_with_secret(&cfg, &enc);
            (
                restart_net,
                hostname_changed,
                hostname_changed || unattended_toggled,
                perms_changed,
                codec_changed,
            )
        };

        if perms_changed || codec_changed {
            for sess in self.host_sessions.read().values() {
                if perms_changed {
                    sess.set_permissions(new_settings.permissions);
                }
                if codec_changed {
                    sess.set_codec(new_settings.preferred_codec);
                }
            }
        }

        self.emit(AppEvent::TraySyncNeeded);
        self.emit(AppEvent::SettingsUpdated(new_settings.clone()));

        if restart_net {
            let st = self.clone();
            tokio::spawn(async move {
                st.start_or_restart_p2p_engine().await;
            });
        } else {
            if hostname_changed {
                if let Some(node) = self.node.read().await.clone() {
                    node.set_hostname(new_settings.device_name.clone());
                }
            }
            if republish_dht {
                self.trigger_dht_republish().await;
            }
        }

        Ok(new_settings)
    }

    /// Thêm mới hoặc cập nhật biệt danh/trạng thái yêu thích mà KHÔNG làm tắt sao yêu thích ngoài ý muốn
    pub fn upsert_saved_peer(
        &self,
        partner_id: &str,
        alias: Option<String>,
        favorite_override: Option<bool>,
    ) -> Result<Vec<SavedPeerEntry>, String> {
        let norm = normalize_partner_id(partner_id).map_err(|e| e.to_string())?;
        let enc = self.encrypted_unattended_b64.read().clone();
        let (out, updated_cfg) = {
            let mut cfg = self.settings.write();
            if let Some(existing) = cfg.saved_peers.iter_mut().find(|p| p.partner_id == norm) {
                if let Some(fav) = favorite_override {
                    existing.is_favorite = fav;
                }
                if let Some(a) = alias {
                    let trimmed = a.trim();
                    if !trimmed.is_empty() {
                        existing.alias = trimmed.to_string();
                    }
                }
            } else {
                let clean_alias = alias
                    .map(|a| a.trim().to_string())
                    .filter(|a| !a.is_empty())
                    .unwrap_or_else(|| format_partner_id(&norm));
                cfg.saved_peers.insert(
                    0,
                    SavedPeerEntry {
                        partner_id: norm.clone(),
                        alias: clean_alias,
                        hostname: "Thiết bị đã lưu".into(),
                        os_name: "Windows".into(),
                        is_favorite: favorite_override.unwrap_or(true),
                        last_connected_unix_ms: 0,
                    },
                );
                if cfg.saved_peers.len() > MAX_SAVED_PEERS {
                    cfg.saved_peers.truncate(MAX_SAVED_PEERS);
                }
            }
            save_settings_with_secret(&cfg, &enc);
            (cfg.saved_peers.clone(), cfg.clone())
        };
        self.emit(AppEvent::SettingsUpdated(updated_cfg));
        Ok(out)
    }

    pub fn toggle_favorite_peer(
        &self,
        partner_id: &str,
        alias: Option<String>,
    ) -> Result<Vec<SavedPeerEntry>, String> {
        let norm = normalize_partner_id(partner_id).map_err(|e| e.to_string())?;
        let enc = self.encrypted_unattended_b64.read().clone();
        let (out, updated_cfg) = {
            let mut cfg = self.settings.write();
            if let Some(existing) = cfg.saved_peers.iter_mut().find(|p| p.partner_id == norm) {
                existing.is_favorite = !existing.is_favorite;
                if let Some(a) = alias {
                    if !a.trim().is_empty() {
                        existing.alias = a.trim().to_string();
                    }
                }
            } else {
                let clean_alias = alias
                    .map(|a| a.trim().to_string())
                    .filter(|a| !a.is_empty())
                    .unwrap_or_else(|| format_partner_id(&norm));
                cfg.saved_peers.insert(
                    0,
                    SavedPeerEntry {
                        partner_id: norm.clone(),
                        alias: clean_alias,
                        hostname: "Thiết bị đã lưu".into(),
                        os_name: "Windows".into(),
                        is_favorite: true,
                        last_connected_unix_ms: 0,
                    },
                );
                if cfg.saved_peers.len() > MAX_SAVED_PEERS {
                    cfg.saved_peers.truncate(MAX_SAVED_PEERS);
                }
            }
            save_settings_with_secret(&cfg, &enc);
            (cfg.saved_peers.clone(), cfg.clone())
        };
        self.emit(AppEvent::SettingsUpdated(updated_cfg));
        Ok(out)
    }

    pub fn remove_saved_peer(&self, partner_id: &str) -> Vec<SavedPeerEntry> {
        let norm = normalize_partner_id(partner_id)
            .unwrap_or_else(|_| partner_id.chars().filter(|c| c.is_ascii_digit()).collect());
        let enc = self.encrypted_unattended_b64.read().clone();
        let (out, updated_cfg) = {
            let mut cfg = self.settings.write();
            cfg.saved_peers
                .retain(|p| p.partner_id != partner_id && p.partner_id != norm);
            save_settings_with_secret(&cfg, &enc);
            (cfg.saved_peers.clone(), cfg.clone())
        };
        self.emit(AppEvent::SettingsUpdated(updated_cfg));
        out
    }

    pub fn clear_audit_logs(&self) {
        let enc = self.encrypted_unattended_b64.read().clone();
        let updated_cfg = {
            let mut cfg = self.settings.write();
            cfg.audit_logs.clear();
            save_settings_with_secret(&cfg, &enc);
            cfg.clone()
        };
        self.emit(AppEvent::SettingsUpdated(updated_cfg));
    }

    pub async fn connect_to_partner(
        self: &Arc<Self>,
        partner_id: &str,
        password: &str,
        mode: SessionMode,
    ) -> Result<ViewerSessionSummary, String> {
        let Some(node) = self.node.read().await.clone() else {
            return Err("Nút mạng P2P chưa khởi tạo xong, vui lòng thử lại sau 1 giây".into());
        };

        let verified = node
            .connect_to_partner(partner_id, password, mode)
            .await
            .map_err(|e| e.to_string())?;

        let updated_cfg = {
            let enc = self.encrypted_unattended_b64.read().clone();
            let mut cfg = self.settings.write();
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let host_id = verified.host_info.partner_id.clone();
            if let Some(pos) = cfg.saved_peers.iter().position(|p| p.partner_id == host_id) {
                let mut entry = cfg.saved_peers.remove(pos);
                entry.hostname = verified.host_info.hostname.clone();
                entry.os_name = verified.host_info.os_version.clone();
                entry.last_connected_unix_ms = now;
                cfg.saved_peers.insert(0, entry);
            } else {
                cfg.saved_peers.insert(
                    0,
                    SavedPeerEntry {
                        partner_id: host_id.clone(),
                        alias: verified.host_info.hostname.clone(),
                        hostname: verified.host_info.hostname.clone(),
                        os_name: verified.host_info.os_version.clone(),
                        is_favorite: false,
                        last_connected_unix_ms: now,
                    },
                );
                if cfg.saved_peers.len() > MAX_SAVED_PEERS {
                    cfg.saved_peers.truncate(MAX_SAVED_PEERS);
                }
            }
            push_audit_log(
                &mut cfg,
                &enc,
                "OUTGOING_CONNECTED",
                &verified.host_info.hostname,
                &format_partner_id(&host_id),
                &format!(
                    "Đã kết nối điều khiển P2P mã hóa E2EE ({})",
                    verified.session_fingerprint
                ),
            );
            cfg.clone()
        };
        self.emit(AppEvent::SettingsUpdated(updated_cfg));

        let viewer_insert = self.viewer_sessions.clone();
        let viewer_remove = self.viewer_sessions.clone();
        let state_end = self.clone();
        let handle = spawn_verified_viewer_session(
            self.events_tx.clone(),
            verified,
            move |h| {
                let sid = h.summary.read().session_id.clone();
                viewer_insert.write().insert(sid, h);
            },
            move |closed_sid| {
                viewer_remove.write().remove(&closed_sid);
                state_end.emit(AppEvent::TraySyncNeeded);
            },
        )
        .await;

        self.emit(AppEvent::TraySyncNeeded);
        let summary = handle.summary.read().clone();
        Ok(summary)
    }

    pub fn send_session_chat(
        &self,
        session_id: &str,
        body: String,
        as_host: bool,
    ) -> Result<ChatPacket, String> {
        let my_name = self.settings.read().device_name.clone();
        if as_host {
            let map = self.host_sessions.read();
            let h = map
                .get(session_id)
                .ok_or_else(|| "Phiên Host đã ngắt kết nối".to_string())?;
            Ok(h.send_chat(my_name, body))
        } else {
            let map = self.viewer_sessions.read();
            let v = map
                .get(session_id)
                .ok_or_else(|| "Phiên Viewer đã ngắt kết nối".to_string())?;
            Ok(v.send_chat(my_name, body))
        }
    }

    pub fn send_session_typing(&self, session_id: &str, is_typing: bool, as_host: bool) {
        if as_host {
            if let Some(h) = self.host_sessions.read().get(session_id) {
                h.send_typing(is_typing);
            }
        } else if let Some(v) = self.viewer_sessions.read().get(session_id) {
            v.send_typing(is_typing);
        }
    }

    pub fn host_pause_screen(&self, session_id: &str, paused: bool) {
        if let Some(h) = self.host_sessions.read().get(session_id) {
            h.set_paused_screen(paused);
        }
    }

    pub fn disconnect_session(&self, session_id: &str, as_host: bool) {
        if as_host {
            if let Some(h) = self.host_sessions.write().remove(session_id) {
                h.disconnect();
            }
        } else if let Some(v) = self.viewer_sessions.write().remove(session_id) {
            v.disconnect();
        }
        self.emit(AppEvent::TraySyncNeeded);
    }

    pub async fn list_local_dir(&self, path: &str) -> Result<DirectoryListingDto, String> {
        let (current_path, parent_path, entries) = list_local_directory(path).await?;
        Ok(DirectoryListingDto {
            current_path,
            parent_path,
            entries,
        })
    }

    pub async fn list_remote_dir(
        &self,
        session_id: &str,
        path: String,
    ) -> Result<DirectoryListingDto, String> {
        let handle = self
            .viewer_sessions
            .read()
            .get(session_id)
            .cloned()
            .ok_or_else(|| "Phiên kết nối không tồn tại".to_string())?;
        let (current_path, parent_path, entries) = handle.list_remote_dir(path).await?;
        Ok(DirectoryListingDto {
            current_path,
            parent_path,
            entries,
        })
    }

    pub async fn create_remote_dir(&self, session_id: &str, path: String) -> Result<(), String> {
        let handle = self
            .viewer_sessions
            .read()
            .get(session_id)
            .cloned()
            .ok_or_else(|| "Phiên kết nối không tồn tại".to_string())?;
        match handle
            .file_rpc_call(FileRpcRequest::CreateDirectory { path })
            .await?
        {
            FileRpcResponse::OperationOk { .. } => Ok(()),
            FileRpcResponse::Error { error, .. } => Err(error),
            _ => Err("Phản hồi không hợp lệ".into()),
        }
    }

    pub async fn delete_remote_entry(&self, session_id: &str, path: String) -> Result<(), String> {
        let handle = self
            .viewer_sessions
            .read()
            .get(session_id)
            .cloned()
            .ok_or_else(|| "Phiên kết nối không tồn tại".to_string())?;
        match handle
            .file_rpc_call(FileRpcRequest::DeleteEntry { path })
            .await?
        {
            FileRpcResponse::OperationOk { .. } => Ok(()),
            FileRpcResponse::Error { error, .. } => Err(error),
            _ => Err("Phản hồi không hợp lệ".into()),
        }
    }

    pub async fn rename_remote_entry(
        &self,
        session_id: &str,
        old_path: String,
        new_path: String,
    ) -> Result<(), String> {
        let handle = self
            .viewer_sessions
            .read()
            .get(session_id)
            .cloned()
            .ok_or_else(|| "Phiên kết nối không tồn tại".to_string())?;
        handle.rename_remote_entry(old_path, new_path).await
    }

    pub async fn manage_uac_service(&self, install: bool) -> Result<SystemServiceState, String> {
        let st_res = tokio::task::spawn_blocking(move || {
            if install {
                if let Ok(cur_exe) = std::env::current_exe() {
                    if !mv_service::is_admin_protected_service_path(&cur_exe) {
                        return Err(
                            "Dịch vụ UAC MinViewerService chỉ hỗ trợ khi MinViewer được cài trong thư mục Program Files (All Users) để đảm bảo an toàn đặc quyền SYSTEM."
                                .to_string(),
                        );
                    }
                }
            }
            if is_process_elevated() {
                if install {
                    mv_service::install_and_start_service()?;
                } else {
                    mv_service::uninstall_service()?;
                }
            } else {
                let flag = if install {
                    "--install-service"
                } else {
                    "--uninstall-service"
                };
                relaunch_as_administrator_and_wait(&[flag])?;
            }
            Ok::<SystemServiceState, String>(query_system_service_state())
        })
        .await
        .map_err(|e| format!("Lỗi tác vụ quản lý dịch vụ: {e}"))??;
        self.emit(AppEvent::ServiceStateChanged);
        Ok(st_res)
    }

    pub fn elevate_current_app(&self) -> Result<(), String> {
        if is_process_elevated() {
            return Ok(());
        }
        // Giải phóng Mutex đơn tiến trình trước khi mở bản Admin để bản mới chiếm khóa ngay
        if let Some(guard) = self.single_instance_guard.lock().take() {
            guard.shutdown_and_release();
        }
        let res = if self.startup_opts.portable_flag {
            relaunch_as_administrator(&["--portable", "--replace-instance"])
        } else {
            relaunch_as_administrator(&["--replace-instance"])
        };
        if let Err(e) = res {
            // Khôi phục lại guard nếu người dùng bấm Cancel ở hộp thoại UAC
            if let single_instance::InstanceAcquireResult::Primary(guard) =
                single_instance::acquire_or_wake_existing(&app_data_dir(), true, false)
            {
                *self.single_instance_guard.lock() = Some(guard);
            }
            return Err(e);
        }
        self.explicit_quit.store(true, Ordering::SeqCst);
        self.skip_service_stop_on_exit.store(true, Ordering::SeqCst);
        self.emit(AppEvent::ExitRequested);
        Ok(())
    }

    /// Bật lại dịch vụ On-Demand `MinViewerService` (không cần UAC) khi mở ứng dụng
    pub fn spawn_on_demand_service_start(self: &Arc<Self>) {
        let st_svc = self.clone();
        tokio::task::spawn_blocking(move || {
            if st_svc.shutting_down.load(Ordering::SeqCst) {
                return;
            }
            if query_system_service_state() == SystemServiceState::Stopped {
                match mv_service::start_service_if_installed() {
                    Ok(true) => {
                        info!("Đã tự động khởi chạy MinViewerService (On-Demand) cho phiên hiện tại");
                        st_svc.emit(AppEvent::ServiceStateChanged);
                    }
                    Ok(false) => {}
                    Err(e) => {
                        warn!("Chưa thể tự khởi chạy MinViewerService: {e}");
                    }
                }
            }
        });
    }

    /// Dọn dẹp gọn gàng toàn bộ phiên P2P, luồng chụp màn hình/âm thanh, cổng mạng UDP/QUIC
    /// và dừng sạch dịch vụ nền `MinViewerService` + `--elevated-agent` khi đóng ứng dụng.
    pub fn shutdown_runtime(&self, rt: &tokio::runtime::Runtime) {
        if self.shutting_down.swap(true, Ordering::SeqCst) {
            return;
        }
        info!("Đang đóng sạch ứng dụng MinViewer và giải phóng toàn bộ tiến trình nền...");

        if let Some(cancel_tx) = self.updater.cancel_tx.read().as_ref() {
            let _ = cancel_tx.send(true);
        }

        let host_handles: Vec<_> = self
            .host_sessions
            .write()
            .drain()
            .map(|(_, h)| h)
            .collect();
        let viewer_handles: Vec<_> = self
            .viewer_sessions
            .write()
            .drain()
            .map(|(_, v)| v)
            .collect();

        let had_sessions = !host_handles.is_empty() || !viewer_handles.is_empty();
        for h in &host_handles {
            h.notify_disconnect();
        }
        for v in &viewer_handles {
            v.notify_disconnect();
        }

        if had_sessions {
            std::thread::sleep(Duration::from_millis(60));
        }
        for h in host_handles {
            h.stop_now();
        }
        for v in viewer_handles {
            v.stop_now();
        }

        if let Some(stop_tx) = self.engine_stop_tx.write().take() {
            let _ = stop_tx.send(true);
        }

        let node_lock = self.node.clone();
        let life_lock = self.engine_lifecycle_lock.clone();
        if tokio::runtime::Handle::try_current().is_err() {
            rt.block_on(async move {
                let _ = tokio::time::timeout(Duration::from_millis(600), async {
                    let _g = life_lock.lock().await;
                    if let Some(node) = node_lock.write().await.take() {
                        node.close().await;
                    }
                })
                .await;
            });
        } else {
            rt.spawn(async move {
                let _g = life_lock.lock().await;
                if let Some(node) = node_lock.write().await.take() {
                    node.close().await;
                }
            });
        }

        if let Some(guard) = self.single_instance_guard.lock().take() {
            guard.shutdown_and_release();
        }

        if !self.skip_service_stop_on_exit.load(Ordering::SeqCst)
            && !mv_service::has_other_gui_instance_for_current_exe()
        {
            if let Err(e) = mv_service::stop_service_if_running() {
                warn!("Không thể dừng MinViewerService trực tiếp khi thoát app: {e}");
            }
        }
    }
}

impl Default for AppSharedState {
    fn default() -> Self {
        Self::new(StartupOptions::default())
    }
}
