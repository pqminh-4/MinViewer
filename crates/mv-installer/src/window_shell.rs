use crate::{
    decompress_zlib_verified,
    elevated_worker::{
        remove_installed_minviewer_files_safely, run_spec_with_single_uac_if_needed,
        write_bytes_with_retry, ElevatedTaskSpec,
    },
    get_ui_asset,
    system_ops::{
        cleanup_legacy_previewer_user_artifacts, cleanup_stale_installer_temp_artifacts,
        cleanup_stale_minviewer_scope_artifacts, collect_boot_info, configure_user_autostart,
        create_windows_shortcut, delete_reg_tree, desktop_shortcut_path_for_scope,
        has_hklm_uninstall_entry, inspect_existing_installation_for_upgrade,
        is_current_process_elevated, is_firewall_rule_configured, pick_folder_dialog,
        query_disk_free_bytes, register_deferred_temp_delete, start_menu_shortcut_path_for_scope,
        terminate_running_app_processes_for_dir, user_appdata_minviewer_dir,
        validate_managed_install_dir, wait_for_process_exit, write_personalized_settings_to_dir,
        write_uninstall_registry, PRODUCT_REG_SUBKEY, UNINSTALL_REG_SUBKEY,
    },
    webview_guard::ensure_webview2_runtime,
    AppMode, EmbeddedPayloads, ExecutionSummary, SetupPlanPayload, APP_BUNDLE_ID,
};
use http::{
    header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE},
    Response, StatusCode,
};
use mv_service::is_admin_protected_service_path;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::Deserialize;
use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::WindowBuilder,
};
use wry::{WebContext, WebViewBuilder};

#[derive(Debug)]
pub enum UserLoopEvent {
    EvalJs(String),
    DragWindow,
    MinimizeWindow,
    CloseWindow,
    SetTheme(bool),
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum FrontendIpcCmd {
    WindowDrag,
    WindowMinimize,
    WindowClose,
    SetTheme {
        dark: bool,
    },
    PickFolder {
        #[serde(rename = "currentDir")]
        current_dir: String,
    },
    QueryDiskSpace {
        path: String,
    },
    StartSetup {
        plan: SetupPlanPayload,
    },
    LaunchInstalledApp {},
    StartRepair {
        #[serde(rename = "installService")]
        install_service: bool,
        #[serde(rename = "configureFirewall")]
        configure_firewall: bool,
    },
    StartUninstall {
        #[serde(rename = "removeUserData")]
        remove_user_data: bool,
    },
}

fn dispatch_host_event(proxy: &EventLoopProxy<UserLoopEvent>, payload: serde_json::Value) {
    let script = format!("window.__mvDispatch && window.__mvDispatch({});", payload);
    let _ = proxy.send_event(UserLoopEvent::EvalJs(script));
}

fn emit_progress(
    proxy: &EventLoopProxy<UserLoopEvent>,
    step_index: usize,
    percent: u32,
    vi: &str,
    en: &str,
) {
    dispatch_host_event(
        proxy,
        serde_json::json!({
            "event": "progress",
            "stepIndex": step_index,
            "percent": percent,
            "messageVi": vi,
            "messageEn": en,
        }),
    );
}

#[cfg(windows)]
fn apply_win11_glass_backdrop(window: &tao::window::Window, is_dark: bool) -> &'static str {
    use windows::Win32::{
        Foundation::HWND,
        Graphics::Dwm::{
            DwmEnableBlurBehindWindow, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
            DWMSBT_MAINWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DWM_BB_ENABLE, DWM_BLURBEHIND,
            DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE,
        },
        UI::Controls::MARGINS,
    };
    if let Ok(handle) = window.window_handle() {
        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
            let hwnd = HWND(win32.hwnd.get() as *mut _);
            let pref: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
            let dark_val: u32 = if is_dark { 1 } else { 0 };
            unsafe {
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    &pref as *const _ as *const _,
                    std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
                );
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    &dark_val as *const _ as *const _,
                    std::mem::size_of::<u32>() as u32,
                );
                let disable_bb = DWM_BLURBEHIND {
                    dwFlags: DWM_BB_ENABLE,
                    fEnable: false.into(),
                    ..Default::default()
                };
                let _ = DwmEnableBlurBehindWindow(hwnd, &disable_bb);

                let margins = MARGINS {
                    cxLeftWidth: -1,
                    cxRightWidth: -1,
                    cyTopHeight: -1,
                    cyBottomHeight: -1,
                };
                let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

                let mica: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_MAINWINDOW;
                if DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    &mica as *const _ as *const _,
                    std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
                )
                .is_ok()
                {
                    return "mica";
                }
            }
        }
    }
    "fallback"
}

#[cfg(not(windows))]
fn apply_win11_glass_backdrop(_window: &tao::window::Window, _is_dark: bool) -> &'static str {
    "fallback"
}

#[cfg(windows)]
pub fn show_native_error_box(title: &str, message: &str) {
    use crate::system_ops::to_wide_nul;
    use windows::{
        core::PCWSTR,
        Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK},
    };
    let wt = to_wide_nul(title);
    let wm = to_wide_nul(message);
    unsafe {
        let _ = MessageBoxW(None, PCWSTR(wm.as_ptr()), PCWSTR(wt.as_ptr()), MB_OK | MB_ICONERROR);
    }
}

fn format_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

pub fn ensure_real_embedded_payloads(has_real: bool) -> Result<(), String> {
    if !has_real {
        return Err(
            "Bộ cài đang chạy là bản biên dịch thử nghiệm (chưa nhúng gói nhị phân thực tế qua MV_EMBED_PAYLOADS=1). Hãy đóng gói bằng 'pnpm run build:installer'."
                .into(),
        );
    }
    Ok(())
}

const INSTALLER_CSP_HEADER: &str =
    "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; object-src 'none'; base-uri 'none'";

#[derive(Debug, Clone)]
struct ApprovedLaunchTarget {
    exe_path: PathBuf,
    portable: bool,
    portable_data_dir: Option<PathBuf>,
}

fn cleanup_temp_dir_on_exit(dir: &Path) {
    // Chờ ngắn tối đa ~400ms cho tiến trình con WebView2 nhả handle trước khi rơi về MoveFileExW (P2-11)
    for _ in 0..5 {
        if !dir.exists() || fs::remove_dir_all(dir).is_ok() {
            if let Some(parent) = dir.parent() {
                let _ = fs::remove_dir(parent);
            }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(80));
    }
    register_deferred_temp_delete(dir);
}

/// Quy trình nâng cấp tự động không giao diện (`--auto-upgrade`), bảo toàn 100% cấu hình,
/// khóa định danh Partner ID, mật khẩu DPAPI, lối tắt và trạng thái dịch vụ `MinViewerService`.
pub fn execute_auto_upgrade_headless(
    payloads: &EmbeddedPayloads,
    explicit_target_dir: Option<&Path>,
    wait_pid: Option<u32>,
    relaunch: bool,
) -> Result<ExecutionSummary, String> {
    cleanup_stale_installer_temp_artifacts();
    ensure_real_embedded_payloads(crate::HAS_EMBEDDED_RELEASE_PAYLOADS)?;

    if let Some(pid) = wait_pid {
        wait_for_process_exit(pid, 6000);
    }

    let snap = inspect_existing_installation_for_upgrade(explicit_target_dir);
    let target_dir = validate_managed_install_dir(&snap.target_dir)?;

    let final_main_exe = target_dir.join("minviewer.exe");
    let final_uninst_exe = target_dir.join("uninstall.exe");
    let keep_service = snap.service_installed
        && snap.per_machine
        && is_admin_protected_service_path(&final_main_exe);
    let needs_admin = snap.per_machine || snap.service_installed || snap.firewall_configured;

    if needs_admin {
        let spec = ElevatedTaskSpec::Install {
            target_install_dir: target_dir.to_string_lossy().to_string(),
            per_machine_registry: snap.per_machine,
            clean_hklm_uninstall: false,
            install_service: keep_service,
            configure_firewall: snap.firewall_configured,
            create_desktop_shortcut: snap.per_machine && snap.has_desktop_shortcut,
            create_start_menu_shortcut: snap.per_machine && snap.has_start_menu_shortcut,
        };

        // Thực thi nâng quyền trực tiếp bằng payload nhúng trong chính exe đã ký (0 tệp trung gian %TEMP%)
        run_spec_with_single_uac_if_needed(&spec, is_current_process_elevated(), Some(payloads))?;

        if !snap.per_machine {
            let total_bytes = fs::metadata(&final_main_exe).map(|m| m.len()).unwrap_or(0)
                + fs::metadata(&final_uninst_exe).map(|m| m.len()).unwrap_or(0);
            #[cfg(windows)]
            write_uninstall_registry(false, &target_dir, total_bytes)?;
        }
    } else {
        let main_bytes =
            decompress_zlib_verified(payloads.compressed_main_exe, payloads.main_exe_blake3)?;
        let uninst_bytes = decompress_zlib_verified(
            payloads.compressed_uninstall_exe,
            payloads.uninstall_exe_blake3,
        )?;
        terminate_running_app_processes_for_dir(Some(&target_dir));

        fs::create_dir_all(&target_dir).map_err(|e| {
            format!("Không thể truy cập thư mục {}: {e}", target_dir.display())
        })?;
        write_bytes_with_retry(&final_main_exe, &main_bytes)
            .map_err(|e| format!("Không thể cập nhật {}: {e}", final_main_exe.display()))?;
        write_bytes_with_retry(&final_uninst_exe, &uninst_bytes)
            .map_err(|e| format!("Không thể cập nhật {}: {e}", final_uninst_exe.display()))?;

        #[cfg(windows)]
        write_uninstall_registry(
            false,
            &target_dir,
            (main_bytes.len() + uninst_bytes.len()) as u64,
        )?;
    }

    #[cfg(windows)]
    {
        if snap.autostart_enabled {
            let _ = configure_user_autostart(true, &final_main_exe);
        }
        if !snap.per_machine {
            let desc = "MinViewer — Điều khiển Máy tính Từ xa P2P";
            if snap.has_desktop_shortcut {
                if let Some(desk) = desktop_shortcut_path_for_scope(false) {
                    let _ = create_windows_shortcut(&desk, &final_main_exe, &target_dir, desc);
                }
            }
            if snap.has_start_menu_shortcut {
                if let Some(sm) = start_menu_shortcut_path_for_scope(false) {
                    let _ = create_windows_shortcut(&sm, &final_main_exe, &target_dir, desc);
                }
            }
        }
    }

    if relaunch {
        let mut c = Command::new(&final_main_exe);
        c.current_dir(&target_dir);
        let _ = c.spawn();
    }

    Ok(ExecutionSummary {
        exe_path: final_main_exe.to_string_lossy().to_string(),
        install_dir: target_dir.to_string_lossy().to_string(),
        portable: false,
        portable_data_dir: None,
        service_installed: keep_service,
        firewall_configured: snap.firewall_configured,
    })
}

pub fn execute_setup_plan_headless_or_gui(
    plan: &SetupPlanPayload,
    payloads: &EmbeddedPayloads,
    proxy: Option<&EventLoopProxy<UserLoopEvent>>,
) -> Result<ExecutionSummary, String> {
    ensure_real_embedded_payloads(crate::HAS_EMBEDDED_RELEASE_PAYLOADS)?;

    let clean_device = plan.device_name.trim();
    if clean_device.is_empty() || clean_device.chars().count() > 64 {
        return Err("Tên hiển thị thiết bị không hợp lệ (cần từ 1 đến 64 ký tự).".into());
    }

    // 1. Chế độ Chạy ngay không cần cài (Portable / QuickSupport)
    if plan.mode == "portable" {
        if let Some(p) = proxy {
            emit_progress(
                p,
                0,
                15,
                "Đang giải nén và xác thực BLAKE3 nhân MinViewer...",
                "Extracting & verifying MinViewer binary...",
            );
        }
        let main_bytes =
            decompress_zlib_verified(payloads.compressed_main_exe, payloads.main_exe_blake3)?;
        let portable_root = std::env::temp_dir().join("MinViewer-Portable");
        let portable_data = portable_root.join("Data");
        fs::create_dir_all(&portable_data)
            .map_err(|e| format!("Không tạo được thư mục tạm Portable: {e}"))?;

        write_personalized_settings_to_dir(&portable_data, plan)?;

        let portable_exe = portable_root.join("minviewer.exe");
        let target_exe = if write_bytes_with_retry(&portable_exe, &main_bytes).is_ok() {
            portable_exe
        } else {
            let alt = portable_root.join(format!("minviewer-{}.exe", std::process::id()));
            fs::write(&alt, &main_bytes)
                .map_err(|e| format!("Không thể giải nén bản Portable: {e}"))?;
            alt
        };

        if let Some(p) = proxy {
            emit_progress(
                p,
                3,
                100,
                "Phiên Portable đã sẵn sàng!",
                "Portable session ready!",
            );
        }

        return Ok(ExecutionSummary {
            exe_path: target_exe.to_string_lossy().to_string(),
            install_dir: portable_root.to_string_lossy().to_string(),
            portable: true,
            portable_data_dir: Some(portable_data.to_string_lossy().to_string()),
            service_installed: false,
            firewall_configured: false,
        });
    }

    // 2. Chế độ Cài đặt Cá nhân hóa (Per-User hoặc Per-Machine / Office 24-7)
    let target_dir = validate_managed_install_dir(Path::new(plan.install_dir.trim()))?;
    let per_machine = plan.scope == "perMachine";
    let final_main_exe = target_dir.join("minviewer.exe");
    let final_uninst_exe = target_dir.join("uninstall.exe");

    if plan.install_service && (!per_machine || !is_admin_protected_service_path(&final_main_exe)) {
        return Err(
            "Vì lý do bảo mật chống leo thang đặc quyền SYSTEM, Dịch vụ MinViewerService chỉ được phép cài đặt khi chọn phạm vi Toàn máy (Program Files)."
                .into(),
        );
    }

    const REQUIRED_BYTES: u64 = 32 * 1024 * 1024;
    let free_bytes = query_disk_free_bytes(&target_dir);
    if free_bytes > 0 && free_bytes < REQUIRED_BYTES {
        return Err(format!(
            "Ổ đĩa đích không đủ dung lượng trống (còn {}, cần tối thiểu {}).",
            format_mb(free_bytes),
            format_mb(REQUIRED_BYTES)
        ));
    }

    let clean_hklm_uninstall = !per_machine && has_hklm_uninstall_entry();
    let needs_admin =
        per_machine || clean_hklm_uninstall || plan.install_service || plan.configure_firewall;

    if needs_admin {
        if let Some(p) = proxy {
            emit_progress(
                p,
                1,
                38,
                "Đang xin quyền Administrator và cấu hình tệp hệ thống, dịch vụ UAC & tường lửa...",
                "Requesting elevation and configuring system files, UAC service & firewall...",
            );
        }

        // Chạy tác vụ nâng quyền TRƯỚC mọi thay đổi phía người dùng: hủy UAC không làm hỏng bản cài cũ!
        let spec = ElevatedTaskSpec::Install {
            target_install_dir: target_dir.to_string_lossy().to_string(),
            per_machine_registry: per_machine,
            clean_hklm_uninstall,
            install_service: plan.install_service,
            configure_firewall: plan.configure_firewall,
            create_desktop_shortcut: per_machine && plan.create_desktop_shortcut,
            create_start_menu_shortcut: per_machine && plan.create_start_menu_shortcut,
        };

        run_spec_with_single_uac_if_needed(&spec, is_current_process_elevated(), Some(payloads))?;

        if let Some(p) = proxy {
            emit_progress(
                p,
                2,
                72,
                "Đang khởi tạo hồ sơ cá nhân hóa của bạn...",
                "Writing your personalized profile...",
            );
        }

        cleanup_legacy_previewer_user_artifacts(&target_dir);
        if per_machine {
            cleanup_stale_minviewer_scope_artifacts(false, &target_dir);
        }
        let user_data_dir = user_appdata_minviewer_dir();
        write_personalized_settings_to_dir(&user_data_dir, plan)?;

        if !per_machine {
            let total_bytes = fs::metadata(&final_main_exe).map(|m| m.len()).unwrap_or(0)
                + fs::metadata(&final_uninst_exe).map(|m| m.len()).unwrap_or(0);
            #[cfg(windows)]
            write_uninstall_registry(false, &target_dir, total_bytes)?;
        }
    } else {
        if let Some(p) = proxy {
            emit_progress(
                p,
                0,
                18,
                "Đang giải nén và xác thực BLAKE3 nhân MinViewer...",
                "Extracting & verifying MinViewer binary...",
            );
        }
        let main_bytes =
            decompress_zlib_verified(payloads.compressed_main_exe, payloads.main_exe_blake3)?;
        let uninst_bytes = decompress_zlib_verified(
            payloads.compressed_uninstall_exe,
            payloads.uninstall_exe_blake3,
        )?;

        if let Some(p) = proxy {
            emit_progress(
                p,
                1,
                42,
                "Đang khởi tạo hồ sơ cá nhân hóa của bạn...",
                "Writing your personalized profile...",
            );
        }

        terminate_running_app_processes_for_dir(Some(&target_dir));
        cleanup_legacy_previewer_user_artifacts(&target_dir);
        let user_data_dir = user_appdata_minviewer_dir();
        write_personalized_settings_to_dir(&user_data_dir, plan)?;

        if let Some(p) = proxy {
            emit_progress(
                p,
                2,
                68,
                "Đang sao chép tệp chương trình vào thư mục người dùng...",
                "Installing application binaries...",
            );
        }

        fs::create_dir_all(&target_dir)
            .map_err(|e| format!("Không thể tạo thư mục {}: {e}", target_dir.display()))?;
        write_bytes_with_retry(&final_main_exe, &main_bytes)
            .map_err(|e| format!("Không thể ghi {}: {e}", final_main_exe.display()))?;
        write_bytes_with_retry(&final_uninst_exe, &uninst_bytes)
            .map_err(|e| format!("Không thể ghi {}: {e}", final_uninst_exe.display()))?;

        #[cfg(windows)]
        write_uninstall_registry(
            false,
            &target_dir,
            (main_bytes.len() + uninst_bytes.len()) as u64,
        )?;
    }

    if let Some(p) = proxy {
        emit_progress(
            p,
            3,
            88,
            "Đang tạo lối tắt và cấu hình khởi động...",
            "Creating shortcuts & startup entry...",
        );
    }

    #[cfg(windows)]
    {
        let _ = configure_user_autostart(plan.launch_at_startup, &final_main_exe);
        if !per_machine {
            let desc = "MinViewer — Điều khiển Máy tính Từ xa P2P";
            if plan.create_desktop_shortcut {
                if let Some(desk) = desktop_shortcut_path_for_scope(false) {
                    let _ = create_windows_shortcut(&desk, &final_main_exe, &target_dir, desc);
                }
            }
            if plan.create_start_menu_shortcut {
                if let Some(sm) = start_menu_shortcut_path_for_scope(false) {
                    let _ = create_windows_shortcut(&sm, &final_main_exe, &target_dir, desc);
                }
            }
        }
    }

    if let Some(p) = proxy {
        emit_progress(p, 4, 100, "Cài đặt hoàn tất!", "Installation complete!");
    }

    Ok(ExecutionSummary {
        exe_path: final_main_exe.to_string_lossy().to_string(),
        install_dir: target_dir.to_string_lossy().to_string(),
        portable: false,
        portable_data_dir: None,
        service_installed: plan.install_service,
        firewall_configured: plan.configure_firewall,
    })
}

pub fn execute_uninstall_workflow(
    install_dir: &Path,
    remove_user_data: bool,
    proxy: Option<&EventLoopProxy<UserLoopEvent>>,
) -> Result<(), String> {
    let validated_dir = validate_managed_install_dir(install_dir)?;

    let needs_admin = {
        #[cfg(windows)]
        {
            use crate::system_ops::read_reg_string;
            use mv_service::{query_system_service_state, SystemServiceState};
            use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

            let has_hklm =
                read_reg_string(HKEY_LOCAL_MACHINE, UNINSTALL_REG_SUBKEY, "DisplayName").is_some();
            let has_svc = query_system_service_state() != SystemServiceState::NotInstalled;
            let has_fw = is_firewall_rule_configured();
            let in_progfiles =
                is_admin_protected_service_path(&validated_dir.join("minviewer.exe"));
            has_hklm || has_svc || has_fw || in_progfiles
        }
        #[cfg(not(windows))]
        {
            false
        }
    };

    if needs_admin {
        if let Some(p) = proxy {
            emit_progress(
                p,
                1,
                48,
                "Đang gỡ bỏ dịch vụ MinViewerService, tường lửa & tệp hệ thống...",
                "Removing MinViewerService, firewall rules & system files...",
            );
        }
        let mut deferred_temp_paths = Vec::new();
        if let Ok(cur_exe) = std::env::current_exe() {
            let temp_norm = std::env::temp_dir()
                .to_string_lossy()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_ascii_lowercase();
            let cur_norm = cur_exe.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
            if cur_norm.starts_with(&format!("{temp_norm}\\")) {
                deferred_temp_paths.push(cur_exe.to_string_lossy().to_string());
            }
        }
        let wv2_dir = std::env::temp_dir()
            .join("MinViewer-Installer-WV2")
            .join(format!("uninstall-{}", std::process::id()));
        if wv2_dir.exists() {
            deferred_temp_paths.push(wv2_dir.to_string_lossy().to_string());
        }
        let spec = ElevatedTaskSpec::Uninstall {
            install_dir: validated_dir.to_string_lossy().to_string(),
            remove_machine_data: remove_user_data,
            deferred_temp_paths,
        };
        run_spec_with_single_uac_if_needed(&spec, is_current_process_elevated(), None)?;
    } else {
        if let Some(p) = proxy {
            emit_progress(
                p,
                0,
                25,
                "Đang dừng tiến trình MinViewer đang hoạt động...",
                "Stopping active MinViewer processes...",
            );
        }
        terminate_running_app_processes_for_dir(Some(&validated_dir));
        remove_installed_minviewer_files_safely(&validated_dir);
    }

    if let Some(p) = proxy {
        emit_progress(
            p,
            2,
            85,
            "Đang dọn dẹp lối tắt và khóa đăng ký...",
            "Cleaning up shortcuts and registry keys...",
        );
    }

    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::HKEY_CURRENT_USER;
        let _ = configure_user_autostart(false, &validated_dir.join("minviewer.exe"));
        delete_reg_tree(HKEY_CURRENT_USER, UNINSTALL_REG_SUBKEY);
        delete_reg_tree(HKEY_CURRENT_USER, PRODUCT_REG_SUBKEY);

        if let Some(desk) = desktop_shortcut_path_for_scope(false) {
            let _ = fs::remove_file(desk);
        }
        if let Some(sm) = start_menu_shortcut_path_for_scope(false) {
            let _ = fs::remove_file(sm);
        }

        if remove_user_data {
            let _ = fs::remove_dir_all(user_appdata_minviewer_dir());
            if let Ok(appdata) = std::env::var("APPDATA") {
                let _ = fs::remove_dir_all(PathBuf::from(appdata).join(APP_BUNDLE_ID));
            }
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                let local_p = PathBuf::from(&local);
                // Xóa cả thư mục tải gói OTA (%LOCALAPPDATA%\MinViewer) lẫn WebView2 data (P2-11)
                let _ = fs::remove_dir_all(local_p.join("MinViewer"));
                let _ = fs::remove_dir_all(local_p.join(APP_BUNDLE_ID));
            }
            if let Ok(progdata) = std::env::var("PROGRAMDATA") {
                let _ = fs::remove_dir_all(PathBuf::from(progdata).join("MinViewer"));
            }
        }
    }

    if let Some(p) = proxy {
        emit_progress(p, 3, 100, "Đã gỡ cài đặt hoàn tất!", "Uninstalled cleanly!");
    }

    Ok(())
}

pub fn run_gui_window(
    app_mode: AppMode,
    explicit_origin: Option<PathBuf>,
    payloads: Option<EmbeddedPayloads>,
) -> Result<(), String> {
    cleanup_stale_installer_temp_artifacts();
    ensure_webview2_runtime()?;

    let boot = collect_boot_info(app_mode, explicit_origin.as_deref());
    let initial_is_dark = boot
        .existing_settings
        .as_ref()
        .and_then(|s| s.theme.as_deref())
        .map(|t| !t.eq_ignore_ascii_case("light"))
        .unwrap_or(true);
    let boot_json = serde_json::to_string(&boot).map_err(|e| e.to_string())?;

    let event_loop = EventLoopBuilder::<UserLoopEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let (base_width, base_height, title) = match app_mode {
        AppMode::Setup => (860.0_f64, 575.0_f64, "MinViewer — Bộ cài Cá nhân hóa"),
        AppMode::Uninstall => (780.0_f64, 510.0_f64, "MinViewer — Quản lý & Gỡ cài đặt"),
    };

    // Tự động kẹp kích thước theo vùng làm việc HiDPI (150%-200%) & cho phép thu phóng nhẹ để không bao giờ cắt mất nút đáy (P1-13)
    let (init_w, init_h) = event_loop
        .primary_monitor()
        .map(|m| {
            let scale = m.scale_factor().max(1.0);
            let sz = m.size();
            let logical_w = (sz.width as f64 / scale).floor();
            let logical_h = ((sz.height as f64 / scale) - 56.0).max(440.0).floor();
            (
                base_width.min((logical_w - 24.0).max(640.0)),
                base_height.min((logical_h - 16.0).max(440.0)),
            )
        })
        .unwrap_or((base_width, base_height));

    let window = WindowBuilder::new()
        .with_title(title)
        .with_inner_size(LogicalSize::new(init_w, init_h))
        .with_min_inner_size(LogicalSize::new(640.0, 440.0))
        .with_max_inner_size(LogicalSize::new(1040.0, 760.0))
        .with_resizable(true)
        .with_decorations(false)
        .with_transparent(true)
        .build(&event_loop)
        .map_err(|e| format!("Không thể khởi tạo cửa sổ giao diện: {e}"))?;

    let active_backdrop = apply_win11_glass_backdrop(&window, initial_is_dark);
    let init_script = format!(
        "window.__MV_INSTALLER_BOOT__ = {boot_json}; window.__MV_INSTALLER_BACKDROP__ = \"{active_backdrop}\";"
    );

    let mode_slug = match app_mode {
        AppMode::Setup => "setup",
        AppMode::Uninstall => "uninstall",
    };
    let wv2_data_dir = std::env::temp_dir()
        .join("MinViewer-Installer-WV2")
        .join(format!("{mode_slug}-{}", std::process::id()));
    let _ = fs::create_dir_all(&wv2_data_dir);
    let wv2_cleanup_dir = wv2_data_dir.clone();
    let mut web_context = WebContext::new(Some(wv2_data_dir));

    let shared_payloads = payloads.map(Arc::new);
    let install_origin_for_ipc = boot
        .existing_install_dir
        .clone()
        .map(PathBuf::from)
        .or(explicit_origin);
    let approved_launch_target: Arc<Mutex<Option<ApprovedLaunchTarget>>> =
        Arc::new(Mutex::new(None));
    let approved_for_ipc = approved_launch_target.clone();
    let proxy_for_ipc = proxy.clone();

    let webview = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_transparent(true)
        .with_initialization_script(&init_script)
        .with_custom_protocol("mvsetup".to_string(), move |_wv_id, request| {
            let uri_path = request.uri().path();
            if let Some((mime, bytes)) = get_ui_asset(uri_path) {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(CONTENT_TYPE, mime)
                    .header(CONTENT_SECURITY_POLICY, INSTALLER_CSP_HEADER)
                    .body(Cow::Borrowed(bytes))
                    .unwrap()
            } else {
                Response::builder()
                    .status(StatusCode::NOT_FOUND)
                    .header(CONTENT_TYPE, "text/plain; charset=utf-8")
                    .header(CONTENT_SECURITY_POLICY, INSTALLER_CSP_HEADER)
                    .body(Cow::Borrowed(&b"Not Found"[..]))
                    .unwrap()
            }
        })
        .with_ipc_handler(move |req| {
            let Ok(cmd) = serde_json::from_str::<FrontendIpcCmd>(req.body()) else {
                return;
            };
            match cmd {
                FrontendIpcCmd::WindowDrag => {
                    let _ = proxy_for_ipc.send_event(UserLoopEvent::DragWindow);
                }
                FrontendIpcCmd::WindowMinimize => {
                    let _ = proxy_for_ipc.send_event(UserLoopEvent::MinimizeWindow);
                }
                FrontendIpcCmd::WindowClose => {
                    let _ = proxy_for_ipc.send_event(UserLoopEvent::CloseWindow);
                }
                FrontendIpcCmd::SetTheme { dark } => {
                    let _ = proxy_for_ipc.send_event(UserLoopEvent::SetTheme(dark));
                }
                FrontendIpcCmd::PickFolder { current_dir } => {
                    let p = proxy_for_ipc.clone();
                    std::thread::spawn(move || {
                        #[cfg(windows)]
                        if let Some(chosen) = pick_folder_dialog(&current_dir) {
                            let target = if chosen
                                .file_name()
                                .map(|n| n.eq_ignore_ascii_case("MinViewer"))
                                .unwrap_or(false)
                            {
                                chosen
                            } else {
                                chosen.join("MinViewer")
                            };
                            let free = query_disk_free_bytes(&target);
                            dispatch_host_event(
                                &p,
                                serde_json::json!({
                                    "event": "folderPicked",
                                    "path": target.to_string_lossy(),
                                    "freeSpaceBytes": free,
                                }),
                            );
                        }
                    });
                }
                FrontendIpcCmd::QueryDiskSpace { path } => {
                    let free = query_disk_free_bytes(Path::new(&path));
                    dispatch_host_event(
                        &proxy_for_ipc,
                        serde_json::json!({
                            "event": "diskSpaceUpdated",
                            "path": path,
                            "freeSpaceBytes": free,
                        }),
                    );
                }
                FrontendIpcCmd::StartSetup { plan } => {
                    let Some(pl) = shared_payloads.clone() else {
                        return;
                    };
                    let p = proxy_for_ipc.clone();
                    let approved_slot = approved_for_ipc.clone();
                    std::thread::spawn(move || {
                        match execute_setup_plan_headless_or_gui(&plan, &pl, Some(&p)) {
                            Ok(summary) => {
                                *approved_slot.lock().unwrap_or_else(|e| e.into_inner()) =
                                    Some(ApprovedLaunchTarget {
                                        exe_path: PathBuf::from(&summary.exe_path),
                                        portable: summary.portable,
                                        portable_data_dir: summary
                                            .portable_data_dir
                                            .clone()
                                            .map(PathBuf::from),
                                    });
                                dispatch_host_event(
                                    &p,
                                    serde_json::json!({
                                        "event": "completed",
                                        "summary": summary,
                                    }),
                                );
                            }
                            Err(err) => {
                                dispatch_host_event(
                                    &p,
                                    serde_json::json!({
                                        "event": "error",
                                        "message": err,
                                    }),
                                );
                            }
                        }
                    });
                }
                FrontendIpcCmd::LaunchInstalledApp { .. } => {
                    // Chỉ thực thi đúng đích đã được Rust xác nhận sau khi Cài đặt/Sửa chữa hoàn tất — không tin đường dẫn từ JS IPC (P2-12)
                    let target = approved_for_ipc
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    if let Some(t) = target {
                        if t.exe_path.is_file() {
                            let mut c = Command::new(&t.exe_path);
                            if let Some(dir) = t.exe_path.parent() {
                                c.current_dir(dir);
                            }
                            if t.portable {
                                c.arg("--portable");
                                if let Some(data_dir) = t.portable_data_dir {
                                    c.env("MINVIEWER_DATA_DIR", data_dir);
                                }
                            }
                            let _ = c.spawn();
                        }
                    }
                    let _ = proxy_for_ipc.send_event(UserLoopEvent::CloseWindow);
                }
                FrontendIpcCmd::StartRepair {
                    install_service,
                    configure_firewall,
                } => {
                    let Some(dir) = install_origin_for_ipc.clone() else {
                        return;
                    };
                    let p = proxy_for_ipc.clone();
                    let approved_slot = approved_for_ipc.clone();
                    std::thread::spawn(move || {
                        emit_progress(
                            &p,
                            0,
                            35,
                            "Đang khôi phục lối tắt & quy tắc hệ thống...",
                            "Restoring shortcuts & system rules...",
                        );
                        let validated_dir = match validate_managed_install_dir(&dir) {
                            Ok(d) => d,
                            Err(err) => {
                                dispatch_host_event(
                                    &p,
                                    serde_json::json!({
                                        "event": "error",
                                        "message": err,
                                    }),
                                );
                                return;
                            }
                        };
                        let main_exe = validated_dir.join("minviewer.exe");
                        let is_machine = is_admin_protected_service_path(&main_exe);
                        let effective_service = install_service && is_machine;

                        #[cfg(windows)]
                        if !is_machine {
                            let desc = "MinViewer — Điều khiển Máy tính Từ xa P2P";
                            if let Some(desk) = desktop_shortcut_path_for_scope(false) {
                                let _ = create_windows_shortcut(
                                    &desk,
                                    &main_exe,
                                    &validated_dir,
                                    desc,
                                );
                            }
                            if let Some(sm) = start_menu_shortcut_path_for_scope(false) {
                                let _ = create_windows_shortcut(
                                    &sm,
                                    &main_exe,
                                    &validated_dir,
                                    desc,
                                );
                            }
                        }

                        let res = if effective_service || configure_firewall || is_machine {
                            let spec = ElevatedTaskSpec::Repair {
                                install_dir: validated_dir.to_string_lossy().to_string(),
                                install_service: effective_service,
                                configure_firewall,
                            };
                            run_spec_with_single_uac_if_needed(
                                &spec,
                                is_current_process_elevated(),
                                None,
                            )
                        } else {
                            Ok(())
                        };

                        match res {
                            Ok(()) => {
                                *approved_slot.lock().unwrap_or_else(|e| e.into_inner()) =
                                    Some(ApprovedLaunchTarget {
                                        exe_path: main_exe.clone(),
                                        portable: false,
                                        portable_data_dir: None,
                                    });
                                dispatch_host_event(
                                    &p,
                                    serde_json::json!({
                                        "event": "maintenanceCompleted",
                                        "action": "repair",
                                        "exePath": main_exe.to_string_lossy(),
                                    }),
                                );
                            }
                            Err(err) => {
                                dispatch_host_event(
                                    &p,
                                    serde_json::json!({
                                        "event": "error",
                                        "message": err,
                                    }),
                                );
                            }
                        }
                    });
                }
                FrontendIpcCmd::StartUninstall { remove_user_data } => {
                    let Some(dir) = install_origin_for_ipc.clone() else {
                        return;
                    };
                    let p = proxy_for_ipc.clone();
                    std::thread::spawn(move || {
                        match execute_uninstall_workflow(&dir, remove_user_data, Some(&p)) {
                            Ok(()) => {
                                dispatch_host_event(
                                    &p,
                                    serde_json::json!({
                                        "event": "maintenanceCompleted",
                                        "action": "uninstall",
                                        "exePath": null,
                                    }),
                                );
                            }
                            Err(err) => {
                                dispatch_host_event(
                                    &p,
                                    serde_json::json!({
                                        "event": "error",
                                        "message": err,
                                    }),
                                );
                            }
                        }
                    });
                }
            }
        })
        .with_url("http://mvsetup.localhost/installer.html")
        .build(&window)
        .map_err(|e| format!("Không thể khởi tạo WebView bộ cài: {e}"))?;

    let mut webview_opt = Some(webview);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                let _ = webview_opt.take();
                cleanup_temp_dir_on_exit(&wv2_cleanup_dir);
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(ue) => match ue {
                UserLoopEvent::EvalJs(js) => {
                    if let Some(wv) = webview_opt.as_ref() {
                        let _ = wv.evaluate_script(&js);
                    }
                }
                UserLoopEvent::DragWindow => {
                    let _ = window.drag_window();
                }
                UserLoopEvent::MinimizeWindow => {
                    window.set_minimized(true);
                }
                UserLoopEvent::CloseWindow => {
                    let _ = webview_opt.take();
                    cleanup_temp_dir_on_exit(&wv2_cleanup_dir);
                    *control_flow = ControlFlow::Exit;
                }
                UserLoopEvent::SetTheme(dark) => {
                    let _ = apply_win11_glass_backdrop(&window, dark);
                }
            },
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_payload_guard_blocks_unbundled_builds() {
        assert!(ensure_real_embedded_payloads(false).is_err());
        assert!(ensure_real_embedded_payloads(true).is_ok());
    }
}
