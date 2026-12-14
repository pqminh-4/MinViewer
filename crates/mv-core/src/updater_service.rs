use crate::{
    config::{app_data_dir, push_audit_log, save_settings_with_secret},
    events::AppEvent,
    single_instance::{acquire_or_wake_existing, InstanceAcquireResult},
    AppSharedState,
};
use mv_updater::{
    apply_verified_update, check_for_update, detect_install_flavor, download_and_verify_update,
    preflight_apply_update, InstallFlavor, UpdateAvailableInfo, UpdateDownloadProgress,
    UpdateProgressPhase,
};
use parking_lot::RwLock;
use serde::Serialize;
use std::sync::{atomic::Ordering, Arc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;
use tracing::{info, warn};

/// Trạng thái hệ thống cập nhật tự động trả về cho lớp Giao diện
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
    state: &Arc<AppSharedState>,
    manual: bool,
) -> Result<UpdaterUiSnapshot, String> {
    let _guard = state.updater.check_lock.lock().await;

    let checking_snap = {
        let mut snap = state.updater.snapshot.write();
        snap.checking = true;
        if manual {
            snap.last_error = None;
        }
        snap.clone()
    };
    state.emit(AppEvent::UpdaterStatusChanged(checking_snap));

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
            let is_skipped = match (&found_opt, &skipped_ver) {
                (Some(info), Some(skipped)) if !manual && !info.mandatory => {
                    skipped.trim() == info.version.trim()
                }
                _ => false,
            };

            if manual {
                if let (Some(info), Some(skipped)) = (&found_opt, &skipped_ver) {
                    if skipped.trim() == info.version.trim() {
                        let updated_cfg = {
                            let enc = state.encrypted_unattended_b64.read().clone();
                            let mut cfg = state.settings.write();
                            cfg.skipped_update_version = None;
                            save_settings_with_secret(&cfg, &enc);
                            cfg.clone()
                        };
                        state.emit(AppEvent::SettingsUpdated(updated_cfg));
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
            state.emit(AppEvent::UpdaterStatusChanged(out.clone()));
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
            state.emit(AppEvent::UpdaterStatusChanged(out.clone()));
            if manual {
                Err(err)
            } else {
                warn!("Kiểm tra cập nhật định kỳ ngầm chưa thành công: {err}");
                Ok(out)
            }
        }
    }
}

/// Tác vụ nền kiểm tra phiên bản mới sau khi mở App 4 giây và định kỳ mỗi 6 giờ (tự thoát nhanh khi shutdown)
pub fn spawn_background_update_checker(state: Arc<AppSharedState>) {
    tokio::spawn(async move {
        for _ in 0..8 {
            if state.shutting_down.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }

        let mut last_check: Option<Instant> = None;
        loop {
            if state.shutting_down.load(Ordering::SeqCst) {
                break;
            }
            let due = last_check
                .map(|t| t.elapsed() >= Duration::from_secs(6 * 3600))
                .unwrap_or(true);
            if due {
                last_check = Some(Instant::now());
                if state.settings.read().auto_check_updates {
                    let _ = perform_update_check(&state, false).await;
                }
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}

pub fn skip_update_version(
    state: &Arc<AppSharedState>,
    version: Option<String>,
) -> Result<UpdaterUiSnapshot, String> {
    if let Some(avail) = state.updater.snapshot.read().available.as_ref() {
        if avail.mandatory && version.is_some() {
            return Err("Bản cập nhật bảo mật bắt buộc không thể bỏ qua.".into());
        }
    }

    let clean_ver = version
        .map(|v| v.trim().trim_start_matches(['v', 'V']).to_string())
        .filter(|v| !v.is_empty());

    let updated_cfg = {
        let enc = state.encrypted_unattended_b64.read().clone();
        let mut cfg = state.settings.write();
        cfg.skipped_update_version = clean_ver.clone();
        save_settings_with_secret(&cfg, &enc);
        cfg.clone()
    };
    state.emit(AppEvent::SettingsUpdated(updated_cfg));

    let out = {
        let mut snap = state.updater.snapshot.write();
        snap.is_skipped_by_user = match (&snap.available, &clean_ver) {
            (Some(avail), Some(sk)) if !avail.mandatory => avail.version == *sk,
            _ => false,
        };
        snap.clone()
    };
    state.emit(AppEvent::UpdaterStatusChanged(out.clone()));
    Ok(out)
}

pub fn cancel_update_download(state: &Arc<AppSharedState>) {
    if let Some(tx) = state.updater.cancel_tx.read().as_ref() {
        let _ = tx.send(true);
    }
}

pub async fn download_and_apply_update(
    state: &Arc<AppSharedState>,
    force_disconnect_sessions: bool,
) -> Result<(), String> {
    let Ok(_dl_guard) = state.updater.download_lock.try_lock() else {
        return Err("Một tiến trình tải cập nhật khác đang diễn ra.".into());
    };

    let active_total = state.host_sessions.read().len() + state.viewer_sessions.read().len();
    if active_total > 0 && !force_disconnect_sessions {
        return Err(format!(
            "Đang có {active_total} phiên điều khiển từ xa hoạt động. Vui lòng xác nhận ngắt kết nối trước khi cập nhật."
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

    let dl_start_snap = {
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
        snap.clone()
    };
    state.emit(AppEvent::UpdaterStatusChanged(dl_start_snap));

    let st_for_prog = state.clone();
    let download_res = download_and_verify_update(&update_info, cancel_rx, move |prog| {
        st_for_prog.updater.snapshot.write().progress = Some(prog.clone());
        st_for_prog.emit(AppEvent::UpdaterDownloadProgress(prog));
    })
    .await;

    *state.updater.cancel_tx.write() = None;

    let staged_exe_path = match download_res {
        Ok(path) => path,
        Err(err) => {
            let err_snap = {
                let mut snap = state.updater.snapshot.write();
                snap.downloading = false;
                snap.progress = None;
                snap.last_error = Some(err.clone());
                snap.clone()
            };
            state.emit(AppEvent::UpdaterStatusChanged(err_snap));
            return Err(err);
        }
    };

    // Kiểm tra lại số phiên hoạt động SAU KHI tải xong (chống TOCTOU nếu có phiên mới mở trong lúc tải)
    let active_after = state.host_sessions.read().len() + state.viewer_sessions.read().len();
    if active_after > 0 && !force_disconnect_sessions {
        let err = format!(
            "Có {active_after} phiên điều khiển vừa mở trong lúc tải bản cập nhật. Hãy xác nhận ngắt kết nối rồi bấm cập nhật lại."
        );
        let err_snap = {
            let mut snap = state.updater.snapshot.write();
            snap.downloading = false;
            snap.progress = None;
            snap.last_error = Some(err.clone());
            snap.clone()
        };
        state.emit(AppEvent::UpdaterStatusChanged(err_snap));
        return Err(err);
    }

    if let Err(err) = preflight_apply_update(&staged_exe_path, &state.updater.flavor) {
        let err_snap = {
            let mut snap = state.updater.snapshot.write();
            snap.downloading = false;
            snap.progress = None;
            snap.last_error = Some(err.clone());
            snap.clone()
        };
        state.emit(AppEvent::UpdaterStatusChanged(err_snap));
        return Err(err);
    }

    let apply_prog = UpdateDownloadProgress {
        phase: UpdateProgressPhase::Applying,
        downloaded_bytes: update_info.size_bytes,
        total_bytes: update_info.size_bytes,
        percent: 100.0,
        speed_mbps: 0.0,
    };
    state.updater.snapshot.write().progress = Some(apply_prog.clone());
    state.emit(AppEvent::UpdaterDownloadProgress(apply_prog));

    {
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
        let had = !host_handles.is_empty() || !viewer_handles.is_empty();
        for h in &host_handles {
            h.notify_disconnect();
        }
        for v in &viewer_handles {
            v.notify_disconnect();
        }
        if had {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        for h in host_handles {
            h.stop_now();
        }
        for v in viewer_handles {
            v.stop_now();
        }
    }

    if let Some(stop_tx) = state.engine_stop_tx.write().take() {
        let _ = stop_tx.send(true);
    }
    if let Some(node) = state.node.write().await.take() {
        node.close().await;
    }

    // BẮT BUỘC đóng SingleInstanceGuard (Mutex + Event) TRƯỚC khi khởi chạy bản Portable/Setup mới
    // để phiên bản mới vừa mở không bị SecondaryExit tự thoát!
    if let Some(guard) = state.single_instance_guard.lock().take() {
        guard.shutdown_and_release();
    }

    let staged_for_apply = staged_exe_path.clone();
    let flavor_for_apply = state.updater.flavor.clone();
    let expected_blake3_hex = update_info.blake3.clone();
    let apply_res = tokio::task::spawn_blocking(move || {
        // Kiểm chứng lại BLAKE3 từ đĩa ngay trước thời điểm chạy / tráo tệp (chống TOCTOU)
        let bytes = std::fs::read(&staged_for_apply)
            .map_err(|e| format!("Không đọc lại được tệp cập nhật để kiểm chứng trước khi cài: {e}"))?;
        let actual_hex = blake3::hash(&bytes).to_hex().to_string();
        if !actual_hex.eq_ignore_ascii_case(expected_blake3_hex.trim()) {
            let _ = std::fs::remove_file(&staged_for_apply);
            return Err("Cảnh báo bảo mật: Tệp cập nhật đã bị thay đổi sau khi xác thực — đã hủy nâng cấp!".into());
        }
        apply_verified_update(&staged_for_apply, &flavor_for_apply)
    })
    .await
    .map_err(|e| format!("Lỗi tác vụ áp dụng bản cập nhật: {e}"))?;

    if let Err(err) = apply_res {
        // Khôi phục lại SingleInstanceGuard và P2P engine nếu áp dụng thất bại
        if let InstanceAcquireResult::Primary(guard) =
            acquire_or_wake_existing(&app_data_dir(), true, false)
        {
            *state.single_instance_guard.lock() = Some(guard);
        }
        let err_snap = {
            let mut snap = state.updater.snapshot.write();
            snap.downloading = false;
            snap.progress = None;
            snap.last_error = Some(err.clone());
            snap.clone()
        };
        state.emit(AppEvent::UpdaterStatusChanged(err_snap));
        let recover_state = state.clone();
        tokio::spawn(async move {
            recover_state.start_or_restart_p2p_engine().await;
        });
        return Err(err);
    }

    let updated_cfg = {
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
        cfg.clone()
    };
    state.emit(AppEvent::SettingsUpdated(updated_cfg));

    info!(
        new_version = %update_info.version,
        "Đang thoát tiến trình hiện tại để hoàn tất nâng cấp lên phiên bản mới"
    );
    state.explicit_quit.store(true, Ordering::SeqCst);
    let st_exit = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(120)).await;
        st_exit.emit(AppEvent::ExitRequested);
    });

    Ok(())
}
