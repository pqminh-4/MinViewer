pub mod autostart;
pub mod config;
pub mod hardware;
pub mod session_host;
pub mod session_viewer;
pub mod single_instance;
pub mod tray;
pub mod updater_service;
pub mod window_effects;

use config::{
    app_data_dir, decrypt_unattended_material_dpapi, encrypt_unattended_material_dpapi,
    identity_key_file_path, load_settings_with_secret, normalize_performance_mode, push_audit_log,
    save_settings_with_secret, settings_file_path, AppSettings, SavedPeerEntry,
};
use hardware::{detect_hardware_profile, HardwareProfile};
use parking_lot::RwLock;
use mv_capture::list_system_monitors;
use mv_input::is_process_elevated;
use mv_net::{NetworkDiagnostics, NodeConfig, P2pNode};
use mv_protocol::{
    derive_password_material, format_partner_id, generate_session_password, normalize_partner_id,
    normalize_password, ChatPacket, DerivedPasswordMaterial, FileRpcRequest, FileRpcResponse,
    HostPermissions, HostSystemInfo, InputEvent, LanPeerAnnouncement, QualityPreset,
    RemoteFileEntry, SessionMode, VideoCodec,
};
use mv_service::{
    detect_os_version_string, query_system_service_state, relaunch_as_administrator,
    relaunch_as_administrator_and_wait, SystemServiceState,
};
use mv_transfer::list_local_directory;
use serde::Serialize;
use session_host::{
    spawn_verified_host_session, ActiveHostSessionHandle, IncomingHostSessionInfo,
};
use session_viewer::{
    spawn_verified_viewer_session, ActiveViewerSessionHandle, ViewerSessionSummary,
};
use updater_service::{
    cancel_update_download_cmd, check_for_updates_cmd, download_and_apply_update_cmd,
    get_update_status_cmd, skip_update_version_cmd, spawn_background_update_checker,
    UpdaterRuntimeState,
};
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{
    ipc::{Channel, InvokeResponseBody},
    AppHandle, Emitter, Manager, RunEvent, State, WebviewWindow, WindowEvent,
};
use tokio::sync::{oneshot, watch, Semaphore};
use tracing::{info, warn};

/// Tùy chọn khởi chạy phiên GUI truyền từ `main.rs`
#[derive(Debug, Clone, Default)]
pub struct StartupOptions {
    pub autostart: bool,
    pub start_minimized: bool,
    pub replace_instance: bool,
    pub portable_flag: bool,
}

/// Trạng thái tổng thể của nút MinViewer trả về cho màn hình Dashboard chính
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
    pub autostart_blocked_reason_code: Option<String>,
    pub active_host_sessions: Vec<IncomingHostSessionInfo>,
    pub active_viewer_sessions_count: usize,
}

/// Thông điệp yêu cầu chủ máy Chấp thuận/Từ chối phiên điều khiển đến (30 giây)
#[derive(Debug, Clone, Serialize)]
pub struct IncomingConsentPromptDto {
    pub request_id: String,
    pub viewer_name: String,
    pub viewer_partner_id: String,
    pub formatted_viewer_id: String,
    pub mode: SessionMode,
    pub session_fingerprint: String,
    pub timeout_secs: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct DirectoryListingDto {
    pub current_path: String,
    pub parent_path: Option<String>,
    pub entries: Vec<RemoteFileEntry>,
}

/// Ngữ cảnh kết nối lại tạm thời lưu thuần trong RAM Rust (tự xóa trắng bộ nhớ mật khẩu khi hủy/đóng cửa sổ)
pub struct ReconnectContext {
    pub partner_id: String,
    password_bytes: Vec<u8>,
    pub mode: SessionMode,
    pub window_origin_sid: String,
}

impl ReconnectContext {
    fn new(partner_id: String, password: &str, mode: SessionMode, window_origin_sid: String) -> Self {
        Self {
            partner_id,
            password_bytes: password.as_bytes().to_vec(),
            mode,
            window_origin_sid,
        }
    }

    fn password_str(&self) -> String {
        String::from_utf8_lossy(&self.password_bytes).into_owned()
    }
}

impl Drop for ReconnectContext {
    fn drop(&mut self) {
        for b in &mut self.password_bytes {
            unsafe {
                std::ptr::write_volatile(b, 0);
            }
        }
        std::sync::atomic::compiler_fence(Ordering::SeqCst);
        self.password_bytes.clear();
    }
}

/// Bộ nhớ trạng thái toàn cục an toàn đa luồng của ứng dụng Tauri
pub struct AppSharedState {
    pub os_version: String,
    pub startup_opts: StartupOptions,
    pub settings: Arc<RwLock<AppSettings>>,
    pub active_backdrop: Arc<RwLock<String>>,
    pub hardware_profile: HardwareProfile,
    pub cached_partner_id: Arc<RwLock<Option<String>>>,
    pub autostart_disabled_by_os: Arc<RwLock<bool>>,
    pub autostart_blocked_reason: Arc<RwLock<Option<String>>>,
    pub autostart_blocked_reason_code: Arc<RwLock<Option<String>>>,
    pub cached_service_state: Arc<RwLock<(SystemServiceState, Instant)>>,
    pub encrypted_unattended_b64: Arc<RwLock<String>>,
    pub session_password: Arc<RwLock<String>>,
    pub session_material: Arc<RwLock<Option<DerivedPasswordMaterial>>>,
    pub unattended_material: Arc<RwLock<Option<DerivedPasswordMaterial>>>,
    pub dht_published: Arc<RwLock<bool>>,
    pub diagnostics: Arc<RwLock<Option<NetworkDiagnostics>>>,
    pub node: Arc<tokio::sync::RwLock<Option<P2pNode>>>,
    pub engine_stop_tx: Arc<RwLock<Option<watch::Sender<bool>>>>,
    pub host_sessions: Arc<RwLock<HashMap<String, Arc<ActiveHostSessionHandle>>>>,
    pub viewer_sessions: Arc<RwLock<HashMap<String, Arc<ActiveViewerSessionHandle>>>>,
    pub pending_approvals: Arc<RwLock<HashMap<String, oneshot::Sender<bool>>>>,
    pub reconnect_contexts: Arc<RwLock<HashMap<String, ReconnectContext>>>,
    pub window_session_aliases: Arc<RwLock<HashMap<String, String>>>,
    pub updater: Arc<UpdaterRuntimeState>,
    pub explicit_quit: Arc<AtomicBool>,
    pub shutting_down: Arc<AtomicBool>,
    pub skip_service_stop_on_exit: Arc<AtomicBool>,
    pub single_instance_guard: parking_lot::Mutex<Option<single_instance::SingleInstanceGuard>>,
    pub tray_controller: parking_lot::RwLock<Option<tray::TrayController>>,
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
        Self {
            os_version: detect_os_version_string(),
            startup_opts,
            settings: Arc::new(RwLock::new(cfg)),
            active_backdrop: Arc::new(RwLock::new("fallback".into())),
            hardware_profile,
            cached_partner_id: Arc::new(RwLock::new(None)),
            autostart_disabled_by_os: Arc::new(RwLock::new(auto_status.disabled_by_os)),
            autostart_blocked_reason: Arc::new(RwLock::new(auto_status.blocked_reason)),
            autostart_blocked_reason_code: Arc::new(RwLock::new(auto_status.blocked_reason_code)),
            cached_service_state: Arc::new(RwLock::new((
                query_system_service_state(),
                Instant::now(),
            ))),
            encrypted_unattended_b64: Arc::new(RwLock::new(enc_b64)),
            session_password: Arc::new(RwLock::new(generate_session_password())),
            session_material: Arc::new(RwLock::new(None)),
            unattended_material: Arc::new(RwLock::new(unatt_mat)),
            dht_published: Arc::new(RwLock::new(false)),
            diagnostics: Arc::new(RwLock::new(None)),
            node: Arc::new(tokio::sync::RwLock::new(None)),
            engine_stop_tx: Arc::new(RwLock::new(None)),
            host_sessions: Arc::new(RwLock::new(HashMap::new())),
            viewer_sessions: Arc::new(RwLock::new(HashMap::new())),
            pending_approvals: Arc::new(RwLock::new(HashMap::new())),
            reconnect_contexts: Arc::new(RwLock::new(HashMap::new())),
            window_session_aliases: Arc::new(RwLock::new(HashMap::new())),
            updater: Arc::new(UpdaterRuntimeState::new()),
            explicit_quit: Arc::new(AtomicBool::new(false)),
            shutting_down: Arc::new(AtomicBool::new(false)),
            skip_service_stop_on_exit: Arc::new(AtomicBool::new(false)),
            single_instance_guard: parking_lot::Mutex::new(None),
            tray_controller: parking_lot::RwLock::new(None),
        }
    }

    fn active_unattended_material(&self) -> Option<DerivedPasswordMaterial> {
        if self.settings.read().unattended_enabled {
            self.unattended_material.read().clone()
        } else {
            None
        }
    }

    fn get_cached_service_state(&self, force_refresh: bool) -> SystemServiceState {
        const SERVICE_CACHE_TTL: Duration = Duration::from_secs(30);
        if !force_refresh {
            let guard = self.cached_service_state.read();
            if guard.1.elapsed() < SERVICE_CACHE_TTL {
                return guard.0;
            }
        }
        let fresh = query_system_service_state();
        *self.cached_service_state.write() = (fresh, Instant::now());
        fresh
    }
}

impl Default for AppSharedState {
    fn default() -> Self {
        Self::new(StartupOptions::default())
    }
}

fn sync_tray_state(state: &Arc<AppSharedState>) {
    if let Some(ctrl) = state.tray_controller.read().as_ref() {
        ctrl.sync_from_state(state);
    }
}

pub(crate) async fn start_or_restart_p2p_engine(app: AppHandle, state: Arc<AppSharedState>) {
    // Dừng sạch sẽ phiên bản P2pNode cũ nếu đang khởi động lại nóng (Hot-Reload)
    if let Some(prev_stop) = state.engine_stop_tx.write().take() {
        let _ = prev_stop.send(true);
    }
    if let Some(old_node) = state.node.write().await.take() {
        old_node.close().await;
    }
    *state.dht_published.write() = false;

    let cfg_snapshot = state.settings.read().clone();
    let node_cfg = NodeConfig {
        identity_key_path: Some(identity_key_file_path()),
        hostname: cfg_snapshot.device_name.clone(),
        os_name: state.os_version.clone(),
        enable_fallback_relay: cfg_snapshot.enable_fallback_relay,
        enable_lan_discovery: cfg_snapshot.enable_lan_discovery,
        enable_dht_discovery: cfg_snapshot.enable_dht_discovery,
        enable_stun_probe: cfg_snapshot.enable_stun_probe,
        custom_dht_bootstrap: None,
    };

    let node = match P2pNode::bind(node_cfg).await {
        Ok(n) => n,
        Err(e) => {
            warn!("Lỗi khởi tạo P2pNode: {e}");
            return;
        }
    };

    if state.shutting_down.load(Ordering::SeqCst) {
        node.close().await;
        return;
    }

    let partner_id = node.partner_id().to_string();
    let sess_pw = state.session_password.read().clone();
    if state.session_material.read().is_none() {
        if let Ok(mat) = derive_password_material(&partner_id, &sess_pw) {
            *state.session_material.write() = Some(mat);
        }
    }

    let (stop_tx, stop_rx) = watch::channel(false);
    *state.engine_stop_tx.write() = Some(stop_tx);
    *state.node.write().await = Some(node.clone());
    *state.cached_partner_id.write() = Some(partner_id.clone());
    sync_tray_state(&state);
    let _ = app.emit("node:ready", &partner_id);

    // 1. Chẩn đoán NAT & Xuất bản khe mã hóa lên Mainline DHT với backoff tự động khi khởi động mất mạng (P1-01, P1-14)
    {
        let node_pub = node.clone();
        let state_pub = state.clone();
        let app_pub = app.clone();
        let mut stop_pub = stop_rx.clone();
        tokio::spawn(async move {
            const RETRY_BACKOFF_SECS: &[u64] = &[5, 15, 30, 60];
            let mut fail_streak: usize = 0;
            loop {
                let diag = node_pub.diagnose_network().await;
                *state_pub.diagnostics.write() = Some(diag.clone());
                let _ = app_pub.emit("node:diagnostics", &diag);

                let dht_enabled = state_pub.settings.read().enable_dht_discovery;
                let sess_mat_opt = state_pub.session_material.read().clone();
                let next_wait = if !dht_enabled {
                    *state_pub.dht_published.write() = false;
                    let _ = app_pub.emit("node:dht-status", false);
                    Duration::from_secs(20 * 60)
                } else if let Some(sess_mat) = sess_mat_opt {
                    let unatt_mat = state_pub.active_unattended_material();
                    match node_pub
                        .publish_host_materials(&sess_mat, unatt_mat.as_ref())
                        .await
                    {
                        Ok(()) => {
                            fail_streak = 0;
                            *state_pub.dht_published.write() = true;
                            let _ = app_pub.emit("node:dht-status", true);
                            Duration::from_secs(20 * 60)
                        }
                        Err(e) => {
                            warn!("Chưa xuất bản xong khe DHT (sẽ tự thử lại theo backoff): {e}");
                            let secs = RETRY_BACKOFF_SECS
                                .get(fail_streak)
                                .copied()
                                .unwrap_or(60);
                            fail_streak = fail_streak.saturating_add(1);
                            Duration::from_secs(secs)
                        }
                    }
                } else {
                    Duration::from_secs(5)
                };

                tokio::select! {
                    _ = tokio::time::sleep(next_wait) => {}
                    _ = stop_pub.changed() => break,
                }
            }
        });
    }

    // 2. Vòng lặp lắng nghe kết nối đến ĐỒNG THỜI & đọc trạng thái FRESH (vá P0-01 + hỗ trợ P1-12)
    {
        let node_acc = node;
        let state_acc = state;
        let app_acc = app;
        let mut stop_acc = stop_rx;
        let handshake_sem = Arc::new(Semaphore::new(16));
        tokio::spawn(async move {
            loop {
                let incoming = tokio::select! {
                    inc = node_acc.accept_incoming() => match inc {
                        Some(i) => i,
                        None => break,
                    },
                    _ = stop_acc.changed() => break,
                };

                let Ok(permit) = handshake_sem.clone().try_acquire_owned() else {
                    warn!("Đạt giới hạn 16 bắt tay đồng thời — bỏ qua kết nối đến dư thừa");
                    incoming.ignore();
                    continue;
                };

                let node_h = node_acc.clone();
                let state_h = state_acc.clone();
                let app_h = app_acc.clone();

                tokio::spawn(async move {
                    let _permit = permit;

                    let (
                        accept_incoming_allowed,
                        require_approval,
                        blocked_ids,
                        hostname,
                        perms,
                        codec,
                    ) = {
                        let s = state_h.settings.read();
                        (
                            s.accept_incoming_connections,
                            s.require_interactive_approval,
                            s.blocked_partner_ids.clone(),
                            s.device_name.clone(),
                            s.permissions,
                            s.preferred_codec,
                        )
                    };

                    if !accept_incoming_allowed {
                        incoming.ignore();
                        return;
                    }

                    let mut valid_materials = Vec::with_capacity(2);
                    if let Some(sm) = state_h.session_material.read().clone() {
                        valid_materials.push(sm);
                    }
                    if let Some(um) = state_h.active_unattended_material() {
                        valid_materials.push(um);
                    }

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
                        is_uac_service_running: state_h.get_cached_service_state(false)
                            == SystemServiceState::Running,
                    };

                    let state_for_hook = state_h.clone();
                    let app_for_hook = app_h.clone();
                    let auth_res = node_h
                        .authenticate_incoming_with_approval(
                            incoming,
                            &valid_materials,
                            host_info,
                            move |req| async move {
                                // 1. Kiểm tra danh sách Partner ID bị chặn
                                if blocked_ids.iter().any(|id| {
                                    normalize_partner_id(id)
                                        .map(|n| n == req.viewer_partner_id)
                                        .unwrap_or(false)
                                }) {
                                    return Err(
                                        "Thiết bị này đang nằm trong danh sách chặn của chủ máy"
                                            .into(),
                                    );
                                }

                                // 2. Hộp thoại Chấp thuận 30s (mật khẩu Unattended tự động bỏ qua)
                                if require_approval && !req.used_unattended_slot {
                                    let request_id = uuid::Uuid::new_v4().to_string();
                                    let (tx, rx) = oneshot::channel::<bool>();
                                    state_for_hook
                                        .pending_approvals
                                        .write()
                                        .insert(request_id.clone(), tx);

                                    // Đánh thức cửa sổ chính nếu đang ẩn dưới khay để chủ máy thấy hộp thoại
                                    if let Some(win) = app_for_hook.get_webview_window("main") {
                                        if !win.is_visible().unwrap_or(true) {
                                            tray::restore_main_window(&app_for_hook, &state_for_hook);
                                        }
                                    }

                                    let _ = app_for_hook.emit(
                                        "host:consent-request",
                                        IncomingConsentPromptDto {
                                            request_id: request_id.clone(),
                                            viewer_name: req.viewer_name.clone(),
                                            viewer_partner_id: req.viewer_partner_id.clone(),
                                            formatted_viewer_id: format_partner_id(
                                                &req.viewer_partner_id,
                                            ),
                                            mode: req.mode,
                                            session_fingerprint: req.session_fingerprint.clone(),
                                            timeout_secs: 30,
                                        },
                                    );

                                    let decision =
                                        tokio::time::timeout(Duration::from_secs(30), rx).await;
                                    state_for_hook.pending_approvals.write().remove(&request_id);
                                    let _ = app_for_hook
                                        .emit("host:consent-resolved", &request_id);

                                    match decision {
                                        Ok(Ok(true)) => Ok(()),
                                        Ok(Ok(false)) => {
                                            Err("Chủ máy đã từ chối yêu cầu kết nối".into())
                                        }
                                        _ => Err(
                                            "Chủ máy không xác nhận yêu cầu kết nối trong 30 giây"
                                                .into(),
                                        ),
                                    }
                                } else {
                                    Ok(())
                                }
                            },
                        )
                        .await;

                    match auth_res {
                        Ok(verified) => {
                            let peer_name_log = verified.viewer_name.clone();
                            let peer_id_fmt = format_partner_id(&verified.viewer_partner_id);
                            let fp_log = verified.session_fingerprint.clone();
                            {
                                let enc = state_h.encrypted_unattended_b64.read().clone();
                                let mut cfg = state_h.settings.write();
                                push_audit_log(
                                    &mut cfg,
                                    &enc,
                                    "INCOMING_CONNECTED",
                                    &peer_name_log,
                                    &peer_id_fmt,
                                    &format!("Phiên đến đã xác thực E2EE ({fp_log})"),
                                );
                                let _ = app_h.emit("settings:updated", cfg.clone());
                            }

                            let map_remove = state_h.host_sessions.clone();
                            let state_for_end = state_h.clone();
                            let app_for_end = app_h.clone();
                            let handle = spawn_verified_host_session(
                                app_h.clone(),
                                verified,
                                perms,
                                codec,
                                move |closed_id| {
                                    map_remove.write().remove(&closed_id);
                                    {
                                        let enc =
                                            state_for_end.encrypted_unattended_b64.read().clone();
                                        let mut cfg = state_for_end.settings.write();
                                        push_audit_log(
                                            &mut cfg,
                                            &enc,
                                            "SESSION_ENDED",
                                            &peer_name_log,
                                            &peer_id_fmt,
                                            &format!("Phiên điều khiển đến đã kết thúc ({fp_log})"),
                                        );
                                        let _ = app_for_end.emit("settings:updated", cfg.clone());
                                    }
                                    sync_tray_state(&state_for_end);
                                },
                            );
                            let sid = handle.info.read().session_id.clone();
                            state_h.host_sessions.write().insert(sid, handle);
                            sync_tray_state(&state_h);
                        }
                        Err(failure) => {
                            warn!("Từ chối kết nối đến không hợp lệ: {}", failure.error);
                            let peer_name = failure
                                .viewer_name
                                .unwrap_or_else(|| "Unknown".into());
                            let peer_id = failure
                                .viewer_partner_id
                                .map(|id| format_partner_id(&id))
                                .unwrap_or_else(|| "---------".into());
                            let enc = state_h.encrypted_unattended_b64.read().clone();
                            let mut cfg = state_h.settings.write();
                            push_audit_log(
                                &mut cfg,
                                &enc,
                                "AUTH_FAILED",
                                &peer_name,
                                &peer_id,
                                &failure.error.to_string(),
                            );
                            let _ = app_h.emit("settings:updated", cfg.clone());
                        }
                    }
                });
            }
        });
    }
}

async fn trigger_dht_republish(app: AppHandle, state: Arc<AppSharedState>) {
    let Some(node) = state.node.read().await.clone() else {
        return;
    };
    let Some(sess_mat) = state.session_material.read().clone() else {
        return;
    };
    let unatt_mat = state.active_unattended_material();
    tokio::spawn(async move {
        if node
            .publish_host_materials(&sess_mat, unatt_mat.as_ref())
            .await
            .is_ok()
        {
            *state.dht_published.write() = true;
            let _ = app.emit("node:dht-status", true);
        }
    });
}

// ======================= TAURI IPC COMMANDS =======================

#[tauri::command]
async fn get_node_snapshot(
    state: State<'_, Arc<AppSharedState>>,
) -> Result<NodeStatusSnapshot, String> {
    let node_opt = state.node.read().await.clone();
    let (partner_id, endpoint_id_hex) = match node_opt {
        Some(n) => (
            n.partner_id().to_string(),
            hex::encode(n.endpoint_id().as_bytes()),
        ),
        None => ("---------".into(), String::new()),
    };

    let active_host_sessions = state
        .host_sessions
        .read()
        .values()
        .map(|h| h.info.read().clone())
        .collect();

    let active_viewer_sessions_count = state.viewer_sessions.read().len();

    Ok(NodeStatusSnapshot {
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        install_flavor: state.updater.flavor.label_code().to_string(),
        formatted_partner_id: format_partner_id(&partner_id),
        partner_id,
        session_password: state.session_password.read().clone(),
        endpoint_id_hex,
        dht_published: *state.dht_published.read(),
        is_elevated_admin: is_process_elevated(),
        service_state: state.get_cached_service_state(false),
        diagnostics: state.diagnostics.read().clone(),
        settings: state.settings.read().clone(),
        active_backdrop: state.active_backdrop.read().clone(),
        hardware_profile: state.hardware_profile.clone(),
        autostart_disabled_by_os: *state.autostart_disabled_by_os.read(),
        autostart_blocked_reason: state.autostart_blocked_reason.read().clone(),
        autostart_blocked_reason_code: state.autostart_blocked_reason_code.read().clone(),
        active_host_sessions,
        active_viewer_sessions_count,
    })
}

/// Sao chép văn bản nhạy cảm (mật khẩu / chuỗi mời) vào Clipboard OS đồng thời đánh dấu nội bộ
/// để `ClipboardBridge` tuyệt đối không đồng bộ mật khẩu sang máy đối tác (P0-02).
#[tauri::command]
fn copy_sensitive_text_cmd(text: String) -> Result<(), String> {
    mv_transfer::mark_internal_clipboard_text(&text);
    tray::copy_text_to_clipboard(&text)
}

/// Phản hồi hộp thoại Chấp thuận / Từ chối kết nối đến trên máy Chủ (P1-12)
#[tauri::command]
fn respond_incoming_consent_cmd(
    request_id: String,
    allow: bool,
    block_partner_id: Option<String>,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if !allow {
        if let Some(raw_block_id) = block_partner_id {
            if let Ok(norm) = normalize_partner_id(&raw_block_id) {
                let enc = state.encrypted_unattended_b64.read().clone();
                let mut cfg = state.settings.write();
                if !cfg.blocked_partner_ids.iter().any(|x| x == &norm) {
                    cfg.blocked_partner_ids.push(norm);
                    save_settings_with_secret(&cfg, &enc);
                    let _ = app.emit("settings:updated", cfg.clone());
                }
            }
        }
    }
    if let Some(tx) = state.pending_approvals.write().remove(&request_id) {
        let _ = tx.send(allow);
    }
    Ok(())
}

#[tauri::command]
async fn regenerate_password(
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<String, String> {
    let new_pw = generate_session_password();
    *state.session_password.write() = new_pw.clone();

    if let Some(node) = state.node.read().await.clone() {
        let pid = node.partner_id().to_string();
        let new_pw_clone = new_pw.clone();
        let mat = tokio::task::spawn_blocking(move || derive_password_material(&pid, &new_pw_clone))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        *state.session_material.write() = Some(mat);
        trigger_dht_republish(app, state.inner().clone()).await;
    }

    Ok(new_pw)
}

#[tauri::command]
async fn set_unattended_password_cmd(
    password: Option<String>,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<AppSettings, String> {
    let Some(node) = state.node.read().await.clone() else {
        return Err("Nút mạng P2P đang khởi động, vui lòng thử lại sau giây lát".into());
    };
    let partner_id = node.partner_id().to_string();

    match password {
        Some(raw_pw) if !raw_pw.trim().is_empty() => {
            let norm_pw = normalize_password(&raw_pw).map_err(|e| e.to_string())?;
            if norm_pw.len() < 6 {
                return Err("Mật khẩu truy cập cố định phải có tối thiểu 6 ký tự".into());
            }
            let mat = tokio::task::spawn_blocking(move || {
                derive_password_material(&partner_id, &norm_pw)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;

            let encrypted_b64 = encrypt_unattended_material_dpapi(&mat)?;
            *state.unattended_material.write() = Some(mat);
            *state.encrypted_unattended_b64.write() = encrypted_b64.clone();

            let out_cfg = {
                let mut cfg = state.settings.write();
                cfg.has_unattended_password = true;
                cfg.unattended_enabled = true;
                save_settings_with_secret(&cfg, &encrypted_b64);
                cfg.clone()
            };

            trigger_dht_republish(app, state.inner().clone()).await;
            Ok(out_cfg)
        }
        _ => {
            *state.unattended_material.write() = None;
            *state.encrypted_unattended_b64.write() = String::new();
            let out_cfg = {
                let mut cfg = state.settings.write();
                cfg.has_unattended_password = false;
                cfg.unattended_enabled = false;
                save_settings_with_secret(&cfg, "");
                cfg.clone()
            };
            trigger_dht_republish(app, state.inner().clone()).await;
            Ok(out_cfg)
        }
    }
}

#[tauri::command]
async fn list_lan_devices(
    state: State<'_, Arc<AppSharedState>>,
) -> Result<Vec<LanPeerAnnouncement>, String> {
    let Some(node) = state.node.read().await.clone() else {
        return Ok(Vec::new());
    };
    Ok(node.list_lan_peers())
}

#[tauri::command]
async fn refresh_network_diagnostics(
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<NetworkDiagnostics, String> {
    let Some(node) = state.node.read().await.clone() else {
        return Err("Nút mạng P2P đang khởi động, vui lòng đợi giây lát".into());
    };
    let diag = node.diagnose_network().await;
    *state.diagnostics.write() = Some(diag.clone());
    // Nếu DHT đang bật, thử xuất bản lại ngay để phục hồi nhanh sau khi mạng khôi phục (P1-01)
    if state.settings.read().enable_dht_discovery {
        trigger_dht_republish(app, state.inner().clone()).await;
    }
    Ok(diag)
}

#[tauri::command]
async fn update_host_permissions(
    permissions: HostPermissions,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    // Cập nhật quyền mặc định cho các phiên mới mà không ghi đè quyền riêng của từng phiên đang chạy
    let enc = state.encrypted_unattended_b64.read().clone();
    let mut cfg = state.settings.write();
    cfg.permissions = permissions;
    save_settings_with_secret(&cfg, &enc);
    Ok(())
}

#[tauri::command]
async fn update_host_session_permissions(
    session_id: String,
    permissions: HostPermissions,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<IncomingHostSessionInfo, String> {
    let handle = state
        .host_sessions
        .read()
        .get(&session_id)
        .cloned()
        .ok_or_else(|| "Phiên kết nối đối tác không còn hoạt động".to_string())?;
    let updated = handle.set_permissions(permissions);
    let _ = app.emit("host:session-updated", &updated);
    Ok(updated)
}

#[tauri::command]
async fn clear_audit_logs_cmd(
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    let updated_cfg = {
        let enc = state.encrypted_unattended_b64.read().clone();
        let mut cfg = state.settings.write();
        cfg.audit_logs.clear();
        save_settings_with_secret(&cfg, &enc);
        cfg.clone()
    };
    let _ = app.emit("settings:updated", &updated_cfg);
    Ok(())
}

#[tauri::command]
async fn update_app_settings(
    mut new_settings: AppSettings,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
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

    let prev_autostart = state.settings.read().launch_at_startup;
    if prev_autostart != new_settings.launch_at_startup {
        let status = autostart::set_autostart_enabled(
            new_settings.launch_at_startup,
            state.startup_opts.portable_flag,
        )?;
        *state.autostart_disabled_by_os.write() = status.disabled_by_os;
        *state.autostart_blocked_reason.write() = status.blocked_reason;
        *state.autostart_blocked_reason_code.write() = status.blocked_reason_code;
        new_settings.launch_at_startup = status.enabled;
    }

    let (restart_net, hostname_changed, republish_dht, appearance_changed, merged_cfg) = {
        let enc = state.encrypted_unattended_b64.read().clone();
        let has_pw = !enc.is_empty();
        new_settings.has_unattended_password = has_pw;
        if !has_pw {
            new_settings.unattended_enabled = false;
        }

        let mut cfg = state.settings.write();
        let restart_net = cfg.enable_fallback_relay != new_settings.enable_fallback_relay
            || cfg.enable_lan_discovery != new_settings.enable_lan_discovery
            || cfg.enable_dht_discovery != new_settings.enable_dht_discovery
            || cfg.enable_stun_probe != new_settings.enable_stun_probe;
        let hostname_changed = cfg.device_name != new_settings.device_name;
        let unattended_toggled = cfg.unattended_enabled != new_settings.unattended_enabled;
        let appearance_changed = cfg.theme != new_settings.theme
            || cfg.backdrop_material != new_settings.backdrop_material
            || cfg.performance_mode != new_settings.performance_mode;

        // Bảo toàn các tập dữ liệu do Backend quản lý để không bao giờ bị ghi đè mất khi có race condition (P1-05)
        let preserved_peers = cfg.saved_peers.clone();
        let preserved_logs = cfg.audit_logs.clone();
        let preserved_skipped = cfg.skipped_update_version.clone();
        *cfg = new_settings.clone();
        cfg.saved_peers = preserved_peers;
        cfg.audit_logs = preserved_logs;
        cfg.skipped_update_version = preserved_skipped;
        save_settings_with_secret(&cfg, &enc);
        (
            restart_net,
            hostname_changed,
            hostname_changed || unattended_toggled,
            appearance_changed,
            cfg.clone(),
        )
    };

    if appearance_changed {
        if let Some(main_win) = app.get_webview_window("main") {
            let effective_mat = window_effects::resolve_effective_backdrop(
                &merged_cfg.performance_mode,
                &merged_cfg.backdrop_material,
            );
            let applied = window_effects::apply_native_backdrop(
                &main_win,
                &merged_cfg.theme,
                effective_mat,
            );
            *state.active_backdrop.write() = applied.clone();
            let _ = app.emit("window:backdrop-changed", &applied);
        }
    }

    sync_tray_state(state.inner());
    let _ = app.emit("settings:updated", &merged_cfg);

    if restart_net {
        let st = state.inner().clone();
        let app_clone = app.clone();
        tokio::spawn(async move {
            start_or_restart_p2p_engine(app_clone, st).await;
        });
    } else {
        if hostname_changed {
            if let Some(node) = state.node.read().await.clone() {
                node.set_hostname(merged_cfg.device_name);
            }
        }
        if republish_dht && merged_cfg.enable_dht_discovery {
            trigger_dht_republish(app, state.inner().clone()).await;
        }
    }

    Ok(())
}

/// Thêm mới thiết bị hoặc đổi tên gợi nhớ (Alias) trong Danh bạ mà không đảo nhầm trạng thái Yêu thích (P2-09)
#[tauri::command]
async fn upsert_saved_peer_cmd(
    partner_id: String,
    alias: String,
    is_favorite: Option<bool>,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<Vec<SavedPeerEntry>, String> {
    let norm = normalize_partner_id(&partner_id).map_err(|e| e.to_string())?;
    let cleaned_alias = alias.trim().chars().take(64).collect::<String>();
    let enc = state.encrypted_unattended_b64.read().clone();
    let updated_cfg = {
        let mut cfg = state.settings.write();
        if let Some(existing) = cfg.saved_peers.iter_mut().find(|p| p.partner_id == norm) {
            if !cleaned_alias.is_empty() {
                existing.alias = cleaned_alias;
            }
            if let Some(fav) = is_favorite {
                existing.is_favorite = fav;
            }
        } else {
            cfg.saved_peers.insert(
                0,
                SavedPeerEntry {
                    partner_id: norm.clone(),
                    alias: if cleaned_alias.is_empty() {
                        format_partner_id(&norm)
                    } else {
                        cleaned_alias
                    },
                    hostname: format_partner_id(&norm),
                    os_name: "Windows".into(),
                    is_favorite: is_favorite.unwrap_or(false),
                    last_connected_unix_ms: 0,
                },
            );
        }
        save_settings_with_secret(&cfg, &enc);
        cfg.clone()
    };
    let _ = app.emit("settings:updated", &updated_cfg);
    Ok(updated_cfg.saved_peers)
}

#[tauri::command]
async fn toggle_favorite_peer(
    partner_id: String,
    alias: Option<String>,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<Vec<SavedPeerEntry>, String> {
    let norm = normalize_partner_id(&partner_id).map_err(|e| e.to_string())?;
    let enc = state.encrypted_unattended_b64.read().clone();
    let mut cfg = state.settings.write();
    if let Some(existing) = cfg.saved_peers.iter_mut().find(|p| p.partner_id == norm) {
        existing.is_favorite = !existing.is_favorite;
        if let Some(a) = alias {
            if !a.trim().is_empty() {
                existing.alias = a;
            }
        }
    } else {
        cfg.saved_peers.insert(
            0,
            SavedPeerEntry {
                partner_id: norm.clone(),
                alias: alias.unwrap_or_else(|| format_partner_id(&norm)),
                hostname: "Thiết bị đã lưu".into(),
                os_name: "Windows".into(),
                is_favorite: true,
                last_connected_unix_ms: 0,
            },
        );
    }
    save_settings_with_secret(&cfg, &enc);
    Ok(cfg.saved_peers.clone())
}

#[tauri::command]
async fn remove_saved_peer(
    partner_id: String,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<Vec<SavedPeerEntry>, String> {
    let enc = state.encrypted_unattended_b64.read().clone();
    let mut cfg = state.settings.write();
    cfg.saved_peers.retain(|p| p.partner_id != partner_id);
    save_settings_with_secret(&cfg, &enc);
    Ok(cfg.saved_peers.clone())
}

#[tauri::command]
async fn connect_to_partner_cmd(
    partner_id: String,
    password: String,
    mode: SessionMode,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<ViewerSessionSummary, String> {
    let Some(node) = state.node.read().await.clone() else {
        return Err("Nút mạng P2P chưa khởi tạo xong, vui lòng thử lại sau 1 giây".into());
    };

    let verified = node
        .connect_to_partner(&partner_id, &password, mode)
        .await
        .map_err(|e| e.to_string())?;

    {
        let enc = state.encrypted_unattended_b64.read().clone();
        let mut cfg = state.settings.write();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let host_id = verified.host_info.partner_id.clone();
        if let Some(entry) = cfg.saved_peers.iter_mut().find(|p| p.partner_id == host_id) {
            entry.hostname = verified.host_info.hostname.clone();
            entry.os_name = verified.host_info.os_version.clone();
            entry.last_connected_unix_ms = now;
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
    }

    let viewer_map = state.viewer_sessions.clone();
    let handle = spawn_verified_viewer_session(app, verified, move |closed_sid| {
        viewer_map.write().remove(&closed_sid);
    })
    .await;

    let summary = handle.summary.read().clone();
    state
        .viewer_sessions
        .write()
        .insert(summary.session_id.clone(), handle);
    state.reconnect_contexts.write().insert(
        summary.session_id.clone(),
        ReconnectContext::new(
            partner_id,
            &password,
            mode,
            summary.session_id.clone(),
        ),
    );
    state
        .window_session_aliases
        .write()
        .insert(summary.session_id.clone(), summary.session_id.clone());
    Ok(summary)
}

#[tauri::command]
async fn reconnect_viewer_session_cmd(
    session_id: String,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<ViewerSessionSummary, String> {
    let Some(node) = state.node.read().await.clone() else {
        return Err("Nút mạng P2P chưa sẵn sàng, vui lòng thử lại sau giây lát".into());
    };

    let (partner_id, password, mode, window_origin_sid) = {
        let map = state.reconnect_contexts.read();
        let ctx = map
            .get(&session_id)
            .ok_or_else(|| "Không còn thông tin phiên để kết nối lại (hãy kết nối mới từ trang chính)".to_string())?;
        (
            ctx.partner_id.clone(),
            ctx.password_str(),
            ctx.mode,
            ctx.window_origin_sid.clone(),
        )
    };

    // Đảm bảo đóng sạch phiên cũ nếu còn tồn tại
    if let Some(old_handle) = state.viewer_sessions.write().remove(&session_id) {
        old_handle.stop_now();
    }

    let verified = node
        .connect_to_partner(&partner_id, &password, mode)
        .await
        .map_err(|e| e.to_string())?;

    {
        let enc = state.encrypted_unattended_b64.read().clone();
        let mut cfg = state.settings.write();
        let host_id = verified.host_info.partner_id.clone();
        push_audit_log(
            &mut cfg,
            &enc,
            "OUTGOING_CONNECTED",
            &verified.host_info.hostname,
            &format_partner_id(&host_id),
            &format!(
                "Kết nối lại 1 chạm P2P mã hóa E2EE ({})",
                verified.session_fingerprint
            ),
        );
    }

    let viewer_map = state.viewer_sessions.clone();
    let handle = spawn_verified_viewer_session(app, verified, move |closed_sid| {
        viewer_map.write().remove(&closed_sid);
    })
    .await;

    let summary = handle.summary.read().clone();
    state
        .viewer_sessions
        .write()
        .insert(summary.session_id.clone(), handle);

    {
        let mut ctx_map = state.reconnect_contexts.write();
        ctx_map.remove(&session_id);
        ctx_map.insert(
            summary.session_id.clone(),
            ReconnectContext::new(
                partner_id,
                &password,
                mode,
                window_origin_sid.clone(),
            ),
        );
    }
    state
        .window_session_aliases
        .write()
        .insert(window_origin_sid, summary.session_id.clone());

    Ok(summary)
}

#[tauri::command]
fn get_viewer_session_info(
    session_id: String,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<ViewerSessionSummary, String> {
    let map = state.viewer_sessions.read();
    let handle = map
        .get(&session_id)
        .ok_or_else(|| "Phiên làm việc không tồn tại hoặc đã đóng".to_string())?;
    let summary = handle.summary.read().clone();
    Ok(summary)
}

#[tauri::command]
fn attach_session_streams(
    session_id: String,
    video_channel: Channel<InvokeResponseBody>,
    audio_channel: Channel<InvokeResponseBody>,
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    let map = state.viewer_sessions.read();
    let handle = map
        .get(&session_id)
        .ok_or_else(|| "Không tìm thấy phiên điều khiển".to_string())?;
    handle.set_window_label(window.label().to_string());
    handle.attach_video_channel(video_channel, &app);
    handle.attach_audio_channel(audio_channel);
    Ok(())
}

#[tauri::command]
fn send_remote_input(
    session_id: String,
    event: InputEvent,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if let Some(handle) = state.viewer_sessions.read().get(&session_id) {
        handle.send_input(event);
    }
    Ok(())
}

#[tauri::command]
fn viewer_select_monitor(
    session_id: String,
    monitor_index: Option<u8>,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if let Some(handle) = state.viewer_sessions.read().get(&session_id) {
        handle.select_monitor(monitor_index);
    }
    Ok(())
}

#[tauri::command]
fn viewer_set_quality(
    session_id: String,
    preset: QualityPreset,
    target_fps: u8,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if let Some(handle) = state.viewer_sessions.read().get(&session_id) {
        handle.set_quality(preset, target_fps);
    }
    Ok(())
}

#[tauri::command]
fn viewer_set_codec(
    session_id: String,
    codec: VideoCodec,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if let Some(handle) = state.viewer_sessions.read().get(&session_id) {
        handle.set_codec(codec);
    }
    Ok(())
}

#[tauri::command]
fn viewer_request_keyframe(
    session_id: String,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if let Some(handle) = state.viewer_sessions.read().get(&session_id) {
        handle.request_keyframe();
    }
    Ok(())
}

#[tauri::command]
fn viewer_set_audio_muted(
    session_id: String,
    muted: bool,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if let Some(handle) = state.viewer_sessions.read().get(&session_id) {
        handle.set_audio_muted(muted);
    }
    Ok(())
}

#[tauri::command]
fn viewer_set_clipboard_sync(
    session_id: String,
    enabled: bool,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if let Some(handle) = state.viewer_sessions.read().get(&session_id) {
        handle.set_clipboard_sync(enabled);
    }
    Ok(())
}

#[tauri::command]
fn send_session_chat(
    session_id: String,
    body: String,
    as_host: bool,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<ChatPacket, String> {
    let my_name = state.settings.read().device_name.clone();
    if as_host {
        let map = state.host_sessions.read();
        let h = map
            .get(&session_id)
            .ok_or_else(|| "Phiên Host đã ngắt kết nối".to_string())?;
        Ok(h.send_chat(my_name, body))
    } else {
        let map = state.viewer_sessions.read();
        let v = map
            .get(&session_id)
            .ok_or_else(|| "Phiên Viewer đã ngắt kết nối".to_string())?;
        Ok(v.send_chat(my_name, body))
    }
}

#[tauri::command]
fn send_session_typing(
    session_id: String,
    typing: bool,
    as_host: bool,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if as_host {
        if let Some(h) = state.host_sessions.read().get(&session_id) {
            h.send_typing(typing);
        }
    } else if let Some(v) = state.viewer_sessions.read().get(&session_id) {
        v.send_typing(typing);
    }
    Ok(())
}

#[tauri::command]
fn host_pause_screen(
    session_id: String,
    paused: bool,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if let Some(h) = state.host_sessions.read().get(&session_id) {
        h.set_paused_screen(paused);
    }
    Ok(())
}

#[tauri::command]
fn disconnect_session_cmd(
    session_id: String,
    as_host: bool,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if as_host {
        if let Some(h) = state.host_sessions.write().remove(&session_id) {
            h.disconnect();
        }
    } else {
        if let Some(ctx) = state.reconnect_contexts.write().remove(&session_id) {
            state
                .window_session_aliases
                .write()
                .remove(&ctx.window_origin_sid);
        }
        if let Some(v) = state.viewer_sessions.write().remove(&session_id) {
            v.disconnect();
        }
    }
    Ok(())
}

#[tauri::command]
async fn list_local_dir_cmd(path: String) -> Result<DirectoryListingDto, String> {
    let (current_path, parent_path, entries) = list_local_directory(&path).await?;
    Ok(DirectoryListingDto {
        current_path,
        parent_path,
        entries,
    })
}

#[tauri::command]
async fn list_remote_dir_cmd(
    session_id: String,
    path: String,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<DirectoryListingDto, String> {
    let handle = state
        .viewer_sessions
        .read()
        .get(&session_id)
        .cloned()
        .ok_or_else(|| "Phiên kết nối không tồn tại".to_string())?;
    let (current_path, parent_path, entries) = handle.list_remote_dir(path).await?;
    Ok(DirectoryListingDto {
        current_path,
        parent_path,
        entries,
    })
}

#[tauri::command]
async fn create_remote_dir_cmd(
    session_id: String,
    path: String,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    let handle = state
        .viewer_sessions
        .read()
        .get(&session_id)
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

#[tauri::command]
async fn delete_remote_entry_cmd(
    session_id: String,
    path: String,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    let handle = state
        .viewer_sessions
        .read()
        .get(&session_id)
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

#[tauri::command]
async fn rename_remote_entry_cmd(
    session_id: String,
    old_path: String,
    new_path: String,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    let handle = state
        .viewer_sessions
        .read()
        .get(&session_id)
        .cloned()
        .ok_or_else(|| "Phiên kết nối không tồn tại".to_string())?;
    match handle
        .file_rpc_call(FileRpcRequest::RenameEntry { old_path, new_path })
        .await?
    {
        FileRpcResponse::OperationOk { .. } => Ok(()),
        FileRpcResponse::Error { error, .. } => Err(error),
        _ => Err("Phản hồi đổi tên không hợp lệ".into()),
    }
}

#[tauri::command]
async fn upload_file_to_remote_cmd(
    session_id: String,
    local_path: String,
    remote_dir: String,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<String, String> {
    let handle = state
        .viewer_sessions
        .read()
        .get(&session_id)
        .cloned()
        .ok_or_else(|| "Phiên kết nối không tồn tại".to_string())?;
    handle.upload_file(app, local_path, remote_dir).await
}

#[tauri::command]
async fn upload_path_to_remote_cmd(
    session_id: String,
    local_path: String,
    remote_dir: String,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<u32, String> {
    let handle = state
        .viewer_sessions
        .read()
        .get(&session_id)
        .cloned()
        .ok_or_else(|| "Phiên kết nối không tồn tại".to_string())?;
    handle
        .upload_path_recursive(app, local_path, remote_dir)
        .await
}

#[tauri::command]
async fn download_file_from_remote_cmd(
    session_id: String,
    remote_path: String,
    local_dir: String,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<String, String> {
    let handle = state
        .viewer_sessions
        .read()
        .get(&session_id)
        .cloned()
        .ok_or_else(|| "Phiên kết nối không tồn tại".to_string())?;
    handle.download_file(app, remote_path, local_dir).await
}

#[tauri::command]
async fn download_dir_from_remote_cmd(
    session_id: String,
    remote_dir: String,
    local_dir: String,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<u32, String> {
    let handle = state
        .viewer_sessions
        .read()
        .get(&session_id)
        .cloned()
        .ok_or_else(|| "Phiên kết nối không tồn tại".to_string())?;
    handle
        .download_dir_recursive(app, remote_dir, local_dir)
        .await
}

#[tauri::command]
fn cancel_file_transfer_cmd(
    session_id: String,
    transfer_id: String,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if let Some(handle) = state.viewer_sessions.read().get(&session_id) {
        handle.cancel_transfer(&transfer_id);
    }
    Ok(())
}

#[tauri::command]
async fn manage_uac_service_cmd(
    install: bool,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<SystemServiceState, String> {
    let fresh = tokio::task::spawn_blocking(move || {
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
    *state.cached_service_state.write() = (fresh, Instant::now());
    Ok(fresh)
}

#[tauri::command]
fn elevate_current_app_cmd(
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    if is_process_elevated() {
        return Ok(());
    }
    relaunch_as_administrator(&["--replace-instance"])?;
    // Nhả Mutex đơn tiến trình ngay để bản Administrator vừa gọi có thể tiếp quản suôn sẻ
    *state.single_instance_guard.lock() = None;
    state.explicit_quit.store(true, Ordering::SeqCst);
    // Phiên bản Administrator vừa được khởi chạy kế tiếp — không dừng MinViewerService khi thoát tiến trình cũ
    state
        .skip_service_stop_on_exit
        .store(true, Ordering::SeqCst);
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn hide_to_tray_cmd(app: AppHandle) -> Result<(), String> {
    tray::hide_main_window_to_tray(&app);
    Ok(())
}

#[tauri::command]
fn quit_application_cmd(app: AppHandle, state: State<'_, Arc<AppSharedState>>) -> Result<(), String> {
    tray::request_explicit_quit(&app, state.inner());
    Ok(())
}

/// Dọn dẹp gọn gàng toàn bộ phiên P2P, luồng chụp màn hình/âm thanh, cổng mạng UDP/QUIC
/// và dừng sạch dịch vụ nền `MinViewerService` + `--elevated-agent` khi đóng ứng dụng.
fn shutdown_app_runtime(state: &Arc<AppSharedState>) {
    if state.shutting_down.swap(true, Ordering::SeqCst) {
        return;
    }
    info!("Đang đóng sạch ứng dụng MinViewer và giải phóng toàn bộ tiến trình nền...");

    if let Some(cancel_tx) = state.updater.cancel_tx.read().as_ref() {
        let _ = cancel_tx.send(true);
    }

    let host_handles: Vec<_> = state
        .host_sessions
        .write()
        .drain()
        .map(|(_, h)| h)
        .collect();
    let viewer_handles: Vec<_> = state
        .viewer_sessions
        .write()
        .drain()
        .map(|(_, v)| v)
        .collect();
    state.reconnect_contexts.write().clear();
    state.window_session_aliases.write().clear();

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

    if let Some(stop_tx) = state.engine_stop_tx.write().take() {
        let _ = stop_tx.send(true);
    }

    let node_lock = state.node.clone();
    tauri::async_runtime::block_on(async move {
        let _ = tokio::time::timeout(Duration::from_millis(450), async {
            if let Some(node) = node_lock.write().await.take() {
                node.close().await;
            }
        })
        .await;
    });

    if let Some(guard) = state.single_instance_guard.lock().take() {
        guard.shutdown_and_release();
    }
    *state.tray_controller.write() = None;

    if !state.skip_service_stop_on_exit.load(Ordering::SeqCst)
        && !mv_service::has_other_gui_instance_for_current_exe()
    {
        if let Err(e) = mv_service::stop_service_if_running() {
            warn!("Không thể dừng MinViewerService trực tiếp khi thoát app: {e}");
        }
    }
}

pub fn run(startup_opts: StartupOptions) {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                "info,mainline=error,iroh=error,noq=error,netwatch=error,portmapper=error".into()
            }),
        )
        .try_init();

    // Bảo vệ Đơn tiến trình: nếu MinViewer đã chạy (kể cả đang ẩn dưới khay hệ thống), đánh thức cửa sổ cũ rồi thoát
    let silent_launch = startup_opts.autostart || startup_opts.start_minimized;
    let instance_guard = match single_instance::acquire_or_wake_existing(
        &app_data_dir(),
        silent_launch,
        startup_opts.replace_instance,
    ) {
        single_instance::InstanceAcquireResult::Primary(guard) => guard,
        single_instance::InstanceAcquireResult::SecondaryExit => {
            info!("Phát hiện phiên MinViewer đang hoạt động — đã gửi tín hiệu đánh thức cửa sổ chính");
            return;
        }
    };

    let shared_state = Arc::new(AppSharedState::new(startup_opts.clone()));
    *shared_state.single_instance_guard.lock() = Some(instance_guard);
    let state_for_setup = shared_state.clone();
    let state_for_exit = shared_state.clone();

    let app = tauri::Builder::default()
        .manage(shared_state)
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } if window.label() == "main" => {
                let st = window.app_handle().state::<Arc<AppSharedState>>();
                let should_hide = !st.explicit_quit.load(Ordering::SeqCst)
                    && st.settings.read().minimize_to_tray;
                if should_hide {
                    api.prevent_close();
                    let _ = window.hide();
                    let _ = window.app_handle().emit("tray:minimized", ());
                } else {
                    // Đóng cửa sổ chính khi tắt chế độ ẩn khay (hoặc Thoát hoàn toàn) sẽ đóng mọi cửa sổ phiên phụ
                    let app_handle = window.app_handle();
                    for (lbl, win) in app_handle.webview_windows() {
                        if lbl != "main" {
                            let _ = win.destroy();
                        }
                    }
                }
            }
            WindowEvent::Destroyed => {
                // Tự động ngắt sạch phiên điều khiển P2P (kể cả sau khi Kết nối lại) & xóa trắng mật khẩu RAM
                let label = window.label().to_string();
                if let Some(origin_sid) = label.strip_prefix("session-") {
                    let st = window.app_handle().state::<Arc<AppSharedState>>();
                    let active_sid = st
                        .window_session_aliases
                        .write()
                        .remove(origin_sid)
                        .unwrap_or_else(|| origin_sid.to_string());
                    st.reconnect_contexts.write().remove(&active_sid);
                    st.reconnect_contexts.write().remove(origin_sid);
                    let removed = st.viewer_sessions.write().remove(&active_sid);
                    if let Some(handle) = removed {
                        handle.disconnect();
                    }
                }
            }
            _ => {}
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            let st = state_for_setup.clone();

            // 1. Dựng biểu tượng & menu chuột phải dưới khay hệ thống Windows
            match tray::setup_tray(app, st.clone()) {
                Ok(ctrl) => {
                    *st.tray_controller.write() = Some(ctrl);
                }
                Err(e) => {
                    warn!("Không thể khởi tạo biểu tượng khay hệ thống: {e}");
                }
            }

            // 2. Lắng nghe tín hiệu đánh thức cửa sổ chính khi người dùng mở lại lối tắt Desktop/Start Menu
            {
                let wake_handle = handle.clone();
                let wake_state = st.clone();
                if let Some(guard) = st.single_instance_guard.lock().as_ref() {
                    guard.start_wake_listener(move || {
                        tray::restore_main_window(&wake_handle, &wake_state);
                    });
                }
            }

            // 3. Áp dụng kính mờ DWM bản địa trước khi hiển thị & kẹp kích thước HiDPI 150%-200% (P1-13)
            let start_hidden = st.startup_opts.start_minimized
                || (st.startup_opts.autostart && st.settings.read().start_minimized_to_tray);
            if let Some(main_win) = app.get_webview_window("main") {
                if let Ok(Some(mon)) = main_win.current_monitor() {
                    let scale = mon.scale_factor().max(1.0);
                    let work = mon.work_area();
                    let avail_w = (work.size.width as f64 / scale).floor();
                    let avail_h = (work.size.height as f64 / scale).floor();
                    let clamped_w = (1080.0_f64).min((avail_w * 0.92).max(780.0));
                    let clamped_h = (710.0_f64).min((avail_h * 0.92).max(500.0));
                    if clamped_w < 1080.0 || clamped_h < 710.0 {
                        let _ = main_win.set_size(tauri::LogicalSize::new(clamped_w, clamped_h));
                        let _ = main_win.center();
                    }
                }
                let (theme, material, perf_mode) = {
                    let s = st.settings.read();
                    (
                        s.theme.clone(),
                        s.backdrop_material.clone(),
                        s.performance_mode.clone(),
                    )
                };
                let effective_mat =
                    window_effects::resolve_effective_backdrop(&perf_mode, &material);
                let applied =
                    window_effects::apply_native_backdrop(&main_win, &theme, effective_mat);
                *st.active_backdrop.write() = applied.clone();
                let _ = handle.emit("window:backdrop-changed", &applied);

                if !start_hidden {
                    let _ = main_win.show();
                    let _ = main_win.set_focus();
                } else {
                    info!("MinViewer khởi động ẩn dưới khay hệ thống (Chế độ Tự khởi động / --minimized)");
                }
            }

            // 4. Tự động bật lại MinViewerService (chế độ On-Demand, không cần UAC) khi mở ứng dụng
            {
                let handle_svc = handle.clone();
                let st_svc = st.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if st_svc.shutting_down.load(Ordering::SeqCst) {
                        return;
                    }
                    if st_svc.get_cached_service_state(true) == SystemServiceState::Stopped {
                        match mv_service::start_service_if_installed() {
                            Ok(true) => {
                                *st_svc.cached_service_state.write() =
                                    (SystemServiceState::Running, Instant::now());
                                info!("Đã tự động khởi chạy MinViewerService (On-Demand) cho phiên hiện tại");
                                let _ = handle_svc.emit("service:state-changed", ());
                            }
                            Ok(false) => {}
                            Err(e) => {
                                warn!("Chưa thể tự khởi chạy MinViewerService (có thể cần cập nhật lại dịch vụ UAC một lần): {e}");
                            }
                        }
                    }
                });
            }

            spawn_background_update_checker(handle.clone(), st.clone());
            tauri::async_runtime::spawn(async move {
                start_or_restart_p2p_engine(handle, st).await;
            });
            info!("Ứng dụng MinViewer đã khởi chạy giao diện chính");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_node_snapshot,
            copy_sensitive_text_cmd,
            respond_incoming_consent_cmd,
            regenerate_password,
            set_unattended_password_cmd,
            list_lan_devices,
            refresh_network_diagnostics,
            update_host_permissions,
            update_host_session_permissions,
            clear_audit_logs_cmd,
            update_app_settings,
            toggle_favorite_peer,
            upsert_saved_peer_cmd,
            remove_saved_peer,
            connect_to_partner_cmd,
            reconnect_viewer_session_cmd,
            get_viewer_session_info,
            attach_session_streams,
            send_remote_input,
            viewer_select_monitor,
            viewer_set_quality,
            viewer_set_codec,
            viewer_request_keyframe,
            viewer_set_audio_muted,
            viewer_set_clipboard_sync,
            send_session_chat,
            send_session_typing,
            host_pause_screen,
            disconnect_session_cmd,
            list_local_dir_cmd,
            list_remote_dir_cmd,
            create_remote_dir_cmd,
            delete_remote_entry_cmd,
            rename_remote_entry_cmd,
            upload_file_to_remote_cmd,
            upload_path_to_remote_cmd,
            download_file_from_remote_cmd,
            download_dir_from_remote_cmd,
            cancel_file_transfer_cmd,
            manage_uac_service_cmd,
            elevate_current_app_cmd,
            hide_to_tray_cmd,
            quit_application_cmd,
            get_update_status_cmd,
            check_for_updates_cmd,
            skip_update_version_cmd,
            cancel_update_download_cmd,
            download_and_apply_update_cmd,
        ])
        .build(tauri::generate_context!())
        .expect("error while building MinViewer Tauri application");

    app.run(move |_app_handle, event| match event {
        RunEvent::ExitRequested { api, code, .. } => {
            if code.is_none()
                && !state_for_exit.explicit_quit.load(Ordering::SeqCst)
                && state_for_exit.settings.read().minimize_to_tray
            {
                api.prevent_exit();
            }
        }
        RunEvent::Exit => {
            shutdown_app_runtime(&state_for_exit);
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_context_stores_and_exposes_credentials_in_memory() {
        let ctx = ReconnectContext::new(
            "842915307".into(),
            "k9p4x2",
            SessionMode::RemoteControl,
            "orig-sid".into(),
        );
        assert_eq!(ctx.partner_id, "842915307");
        assert_eq!(ctx.password_str(), "k9p4x2");
        assert_eq!(ctx.mode, SessionMode::RemoteControl);
        assert_eq!(ctx.window_origin_sid, "orig-sid");
    }
}
