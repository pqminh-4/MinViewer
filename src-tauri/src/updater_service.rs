use crate::{
    config::{push_audit_log, save_settings_with_secret},
    start_or_restart_p2p_engine, AppSharedState,
};
use mv_updater::{
    apply_verified_update, check_for_update, detect_install_flavor, download_and_verify_update,
    preflight_apply_update, InstallFlavor, UpdateAvailableInfo, UpdateDownloadProgress,
    UpdateProgressPhase,
};
use parking_lot::RwLock;
use serde::Serialize;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::watch;
use tracing::{info, warn};

/// Trạng thái hệ thống cập nhật tự động trả về cho Frontend
#[derive(Debug, Clone, Serialize)]
pub struct UpdaterUiSnapshot {
    pub current_version: String,
    pub install_flavor: String,
    pub checking: bool,
    pub downloading: bool,
    pub available: Option<UpdateAvailableInfo>,
    pub is_skipped_by_user: bool,
    pub last_checked_unix_ms: Option<u64>,
    pub last_error: Option<String>,
    pub progress: Option<UpdateDownloadProgress>,
}

pub struct UpdaterRuntimeState {
    pub flavor: InstallFlavor,
    pub snapshot: RwLock<UpdaterUiSnapshot>,
    pub cancel_tx: RwLock<Option<watch::Sender<bool>>>,
    pub check_lock: tokio::sync::Mutex<()>,
    pub download_lock: tokio::sync::Mutex<()>,
}

impl UpdaterRuntimeState {
    pub fn new() -> Self {
        let flavor = detect_install_flavor();
        let flavor_label = flavor.label_code().to_string();
        Self {
            flavor,
            snapshot: RwLock::new(UpdaterUiSnapshot {
                current_version: env!("CARGO_PKG_VERSION").to_string(),
                install_flavor: flavor_label,
                checking: false,
                downloading: false,
                available: None,
                is_skipped_by_user: false,
                last_checked_unix_ms: None,
                last_error: None,
                progress: None,
            }),
            cancel_tx: RwLock::new(None),
            check_lock: tokio::sync::Mutex::new(()),
            download_lock: tokio::sync::Mutex::new(()),
        }
    }
}

impl Default for UpdaterRuntimeState {
    fn default() -> Self {
        Self::new()
    }
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub async fn perform_update_check(
    app: &AppHandle,
    state: &Arc<AppSharedState>,
    manual: bool,
) -> Result<UpdaterUiSnapshot, String> {
    let _guard = state.updater.check_lock.lock().await;

    {
        let mut snap = state.updater.snapshot.write();
        snap.checking = true;
        if manual {
            snap.last_error = None;
        }
        let _ = app.emit("updater:status-changed", snap.clone());
    }

    let (custom_url, skipped_ver) = {
        let cfg = state.settings.read();
        (
            cfg.update_manifest_url.clone(),
            cfg.skipped_update_version.clone(),
        )
    };

    let check_res = check_for_update(
        env!("CARGO_PKG_VERSION"),
        custom_url.as_deref(),
        &state.updater.flavor,
    )
    .await;

    let now_ms = unix_now_ms();

    match check_res {
        Ok(found_opt) => {
            // Bản cập nhật bắt buộc (mandatory) không bao giờ bị ẩn bởi cờ bỏ qua trước đó
            let is_skipped = match (&found_opt, &skipped_ver) {
                (Some(info), Some(skipped)) if !manual && !info.mandatory => {
                    skipped.trim() == info.version.trim()
                }
                _ => false,
            };

            if manual {
                if let (Some(info), Some(skipped)) = (&found_opt, &skipped_ver) {
                    if skipped.trim() == info.version.trim() {
                        let enc = state.encrypted_unattended_b64.read().clone();
                        let mut cfg = state.settings.write();
                        cfg.skipped_update_version = None;
                        save_settings_with_secret(&cfg, &enc);
                    }
                }
            }

            let out = {
                let mut snap = state.updater.snapshot.write();
                snap.checking = false;
                snap.last_checked_unix_ms = Some(now_ms);
                snap.last_error = None;
                snap.available = found_opt;
                snap.is_skipped_by_user = is_skipped;
                snap.clone()
            };
            let _ = app.emit("updater:status-changed", &out);
            Ok(out)
        }
        Err(err) => {
            let out = {
                let mut snap = state.updater.snapshot.write();
                snap.checking = false;
                snap.last_checked_unix_ms = Some(now_ms);
                if manual {
                    snap.last_error = Some(err.clone());
                }
                snap.clone()
            };
            let _ = app.emit("updater:status-changed", &out);
            if manual {
                Err(err)
            } else {
                warn!("Kiểm tra cập nhật định kỳ ngầm chưa thành công: {err}");
                Ok(out)
            }
        }
    }
}

/// Tác vụ nền kiểm tra phiên bản mới sau khi mở App 4 giây và định kỳ mỗi 6 giờ
pub fn spawn_background_update_checker(app: AppHandle, state: Arc<AppSharedState>) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(4)).await;

        let mut ticker = tokio::time::interval(Duration::from_secs(6 * 3600));
        loop {
            ticker.tick().await;
            let enabled = state.settings.read().auto_check_updates;
            if enabled {
                let _ = perform_update_check(&app, &state, false).await;
            }
        }
    });
}

// ======================= TAURI IPC COMMANDS =======================

#[tauri::command]
pub fn get_update_status_cmd(
    state: State<'_, Arc<AppSharedState>>,
) -> Result<UpdaterUiSnapshot, String> {
    Ok(state.updater.snapshot.read().clone())
}

#[tauri::command]
pub async fn check_for_updates_cmd(
    manual: bool,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<UpdaterUiSnapshot, String> {
    perform_update_check(&app, state.inner(), manual).await
}

#[tauri::command]
pub fn skip_update_version_cmd(
    version: Option<String>,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<UpdaterUiSnapshot, String> {
    if let Some(avail) = state.updater.snapshot.read().available.as_ref() {
        if avail.mandatory && version.is_some() {
            return Err("Bản cập nhật bảo mật bắt buộc không thể bỏ qua.".into());
        }
    }

    let clean_ver = version
        .map(|v| v.trim().trim_start_matches(['v', 'V']).to_string())
        .filter(|v| !v.is_empty());

    {
        let enc = state.encrypted_unattended_b64.read().clone();
        let mut cfg = state.settings.write();
        cfg.skipped_update_version = clean_ver.clone();
        save_settings_with_secret(&cfg, &enc);
    }

    let out = {
        let mut snap = state.updater.snapshot.write();
        snap.is_skipped_by_user = match (&snap.available, &clean_ver) {
            (Some(avail), Some(sk)) if !avail.mandatory => avail.version == *sk,
            _ => false,
        };
        snap.clone()
    };
    let _ = app.emit("updater:status-changed", &out);
    Ok(out)
}

#[tauri::command]
pub fn cancel_update_download_cmd(state: State<'_, Arc<AppSharedState>>) -> Result<(), String> {
    if let Some(tx) = state.updater.cancel_tx.read().as_ref() {
        let _ = tx.send(true);
    }
    Ok(())
}

#[tauri::command]
pub async fn download_and_apply_update_cmd(
    force_disconnect_sessions: bool,
    app: AppHandle,
    state: State<'_, Arc<AppSharedState>>,
) -> Result<(), String> {
    let Ok(_dl_guard) = state.updater.download_lock.try_lock() else {
        return Err("Một tiến trình tải cập nhật khác đang diễn ra.".into());
    };

    let active_host_count = state.host_sessions.read().len();
    let active_viewer_count = state.viewer_sessions.read().len();
    let total_active = active_host_count + active_viewer_count;

    if total_active > 0 && !force_disconnect_sessions {
        return Err(format!(
            "Đang có {total_active} phiên điều khiển từ xa hoạt động. Vui lòng xác nhận ngắt kết nối trước khi cập nhật."
        ));
    }

    let update_info = state
        .updater
        .snapshot
        .read()
        .available
        .clone()
        .ok_or_else(|| "Hiện không có gói cập nhật mới nào sẵn sàng để tải.".to_string())?;

    let (cancel_tx, cancel_rx) = watch::channel(false);
    *state.updater.cancel_tx.write() = Some(cancel_tx);

    {
        let mut snap = state.updater.snapshot.write();
        snap.downloading = true;
        snap.last_error = None;
        snap.progress = Some(UpdateDownloadProgress {
            phase: UpdateProgressPhase::Downloading,
            downloaded_bytes: 0,
            total_bytes: update_info.size_bytes,
            percent: 0.0,
            speed_mbps: 0.0,
        });
        let _ = app.emit("updater:status-changed", snap.clone());
    }

    let app_for_prog = app.clone();
    let st_for_prog = state.inner().clone();

    let download_res = download_and_verify_update(&update_info, cancel_rx, move |prog| {
        st_for_prog.updater.snapshot.write().progress = Some(prog.clone());
        let _ = app_for_prog.emit("updater:download-progress", &prog);
    })
    .await;

    *state.updater.cancel_tx.write() = None;

    let staged_exe_path = match download_res {
        Ok(path) => path,
        Err(err) => {
            let mut snap = state.updater.snapshot.write();
            snap.downloading = false;
            snap.progress = None;
            snap.last_error = Some(err.clone());
            let _ = app.emit("updater:status-changed", snap.clone());
            return Err(err);
        }
    };

    // Kiểm tra quyền ghi/tệp đích trước khi ngắt các kết nối P2P hiện tại
    if let Err(err) = preflight_apply_update(&staged_exe_path, &state.updater.flavor) {
        let mut snap = state.updater.snapshot.write();
        snap.downloading = false;
        snap.progress = None;
        snap.last_error = Some(err.clone());
        let _ = app.emit("updater:status-changed", snap.clone());
        return Err(err);
    }

    // Báo giao diện chuyển sang bước kích hoạt nâng cấp
    let apply_prog = UpdateDownloadProgress {
        phase: UpdateProgressPhase::Applying,
        downloaded_bytes: update_info.size_bytes,
        total_bytes: update_info.size_bytes,
        percent: 100.0,
        speed_mbps: 0.0,
    };
    state.updater.snapshot.write().progress = Some(apply_prog.clone());
    let _ = app.emit("updater:download-progress", &apply_prog);

    // Đóng gọn gàng mọi phiên P2P đang kết nối và giải phóng cổng mạng trước khi nâng cấp
    {
        let host_handles: Vec<_> = state
            .host_sessions
            .write()
            .drain()
            .map(|(_, h)| h)
            .collect();
        for h in host_handles {
            h.disconnect();
        }

        let viewer_handles: Vec<_> = state
            .viewer_sessions
            .write()
            .drain()
            .map(|(_, v)| v)
            .collect();
        for v in viewer_handles {
            v.disconnect();
        }
    }

    if let Some(stop_tx) = state.engine_stop_tx.write().take() {
        let _ = stop_tx.send(true);
    }
    if let Some(node) = state.node.write().await.take() {
        node.close().await;
    }

    if let Err(err) = apply_verified_update(&staged_exe_path, &state.updater.flavor) {
        {
            let mut snap = state.updater.snapshot.write();
            snap.downloading = false;
            snap.progress = None;
            snap.last_error = Some(err.clone());
            let _ = app.emit("updater:status-changed", snap.clone());
        }
        // Tự động khôi phục lại nút mạng P2P nếu bước kích hoạt nâng cấp gặp sự cố
        let recover_app = app.clone();
        let recover_state = state.inner().clone();
        tokio::spawn(async move {
            start_or_restart_p2p_engine(recover_app, recover_state).await;
        });
        return Err(err);
    }

    {
        let enc = state.encrypted_unattended_b64.read().clone();
        let mut cfg = state.settings.write();
        push_audit_log(
            &mut cfg,
            &enc,
            "SOFTWARE_UPDATE",
            "MinViewer Updater",
            &format!("v{}", update_info.version),
            &format!(
                "Đã xác thực Ed25519 v2 + BLAKE3 và nâng cấp từ v{} lên v{}",
                env!("CARGO_PKG_VERSION"),
                update_info.version
            ),
        );
    }

    info!(
        new_version = %update_info.version,
        "Đang thoát tiến trình hiện tại để hoàn tất nâng cấp lên phiên bản mới"
    );
    state
        .explicit_quit
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let app_exit = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        app_exit.exit(0);
    });

    Ok(())
}
