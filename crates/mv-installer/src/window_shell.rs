use crate::{
    decompress_zlib,
    elevated_worker::{
        remove_installed_minviewer_files_safely, run_spec_with_single_uac_if_needed,
        write_bytes_with_retry, ElevatedTaskSpec,
    },
    slint_ui::{InstTheme, SetupWindow, UninstallWindow},
    system_ops::{
        cleanup_legacy_previewer_user_artifacts, cleanup_stale_installer_temp_artifacts,
        cleanup_stale_minviewer_scope_artifacts, collect_boot_info, configure_user_autostart,
        create_windows_shortcut, delete_reg_tree, desktop_shortcut_path_for_scope,
        has_hklm_uninstall_entry, inspect_existing_installation_for_upgrade,
        is_current_process_elevated, is_firewall_rule_configured, pick_folder_dialog,
        query_disk_free_bytes, start_menu_shortcut_path_for_scope,
        terminate_running_app_processes_for_dir, user_appdata_minviewer_dir,
        validate_managed_install_dir, wait_for_process_exit, write_personalized_settings_to_dir,
        write_uninstall_registry, PRODUCT_REG_SUBKEY, UNINSTALL_REG_SUBKEY,
    },
    AppMode, EmbeddedPayloads, ExecutionSummary, SetupPlanPayload, APP_BUNDLE_ID,
};
use mv_service::is_admin_protected_service_path;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::{
    winit::event::WindowEvent as WinitWindowEvent, EventResult, WinitWindowAccessor,
};
use slint::{ComponentHandle, SharedString};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};

pub type ProgressReporter = Arc<dyn Fn(usize, u32, &str, &str) + Send + Sync>;

fn format_gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

fn format_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn select_installer_slint_backend() {
    if std::env::var_os("SLINT_BACKEND").is_some() {
        return;
    }
    // Bộ cài đặt & Gỡ cài đặt sử dụng CPU Software (~8 MB RAM, khởi động tức thì, không cần OpenGL driver)
    if slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()
        .is_err()
    {
        let _ = slint::BackendSelector::new()
            .backend_name("winit".into())
            .renderer_name("femtovg".into())
            .select();
    }
}

#[cfg(windows)]
fn apply_win11_round_frame_hwnd(hwnd_raw: isize, is_dark: bool) {
    use windows::Win32::{
        Foundation::HWND,
        Graphics::Dwm::{
            DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
            DWMWCP_ROUND, DWM_WINDOW_CORNER_PREFERENCE,
        },
    };
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut _);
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
    }
}

#[cfg(not(windows))]
fn apply_win11_round_frame_hwnd(_hwnd_raw: isize, _is_dark: bool) {}

fn style_slint_window(win: &slint::Window, is_dark: bool) {
    let _ = win.with_winit_window(|w| {
        if let Ok(wh) = w.window_handle() {
            if let RawWindowHandle::Win32(h) = wh.as_raw() {
                apply_win11_round_frame_hwnd(h.hwnd.get(), is_dark);
            }
        }
    });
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
        let _ = MessageBoxW(
            None,
            PCWSTR(wm.as_ptr()),
            PCWSTR(wt.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub fn ensure_real_embedded_payloads(has_real: bool) -> Result<(), String> {
    if !has_real {
        return Err(
            "Bộ cài đang chạy là bản biên dịch thử nghiệm (chưa nhúng gói nhị phân thực tế qua MV_EMBED_PAYLOADS=1). Hãy đóng gói bằng 'scripts/build-release.ps1'."
                .into(),
        );
    }
    Ok(())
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
        let main_bytes = decompress_zlib(payloads.compressed_main_exe)?;
        let uninst_bytes = decompress_zlib(payloads.compressed_uninstall_exe)?;
        terminate_running_app_processes_for_dir(Some(&target_dir));

        fs::create_dir_all(&target_dir)
            .map_err(|e| format!("Không thể truy cập thư mục {}: {e}", target_dir.display()))?;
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
    reporter: Option<&ProgressReporter>,
) -> Result<ExecutionSummary, String> {
    ensure_real_embedded_payloads(crate::HAS_EMBEDDED_RELEASE_PAYLOADS)?;

    let clean_device = plan.device_name.trim();
    if clean_device.is_empty() || clean_device.chars().count() > 64 {
        return Err("Tên hiển thị thiết bị không hợp lệ (cần từ 1 đến 64 ký tự).".into());
    }

    // 1. Chế độ Chạy ngay không cần cài (Portable / QuickSupport)
    if plan.mode == "portable" {
        if let Some(r) = reporter {
            r(
                0,
                15,
                "Đang giải nén nhân MinViewer thuần Rust...",
                "Extracting native MinViewer binary...",
            );
        }
        let main_bytes = decompress_zlib(payloads.compressed_main_exe)?;
        let portable_root = std::env::temp_dir().join("MinViewer-Portable");
        let portable_data = portable_root.join("MinViewer-Portable-Data");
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

        if let Some(r) = reporter {
            r(3, 100, "Phiên Portable đã sẵn sàng!", "Portable session ready!");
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

    // Kiểm tra dung lượng đĩa trống trước khi bắt đầu ghi tệp (tối thiểu 65 MB)
    const REQUIRED_BYTES: u64 = 65 * 1024 * 1024;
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
        if let Some(r) = reporter {
            r(
                1,
                38,
                "Đang xin quyền Administrator và cấu hình tệp hệ thống, dịch vụ UAC & tường lửa...",
                "Requesting elevation and configuring system files, UAC service & firewall...",
            );
        }

        // Chạy tác vụ nâng quyền TRƯỚC mọi thay đổi phía người dùng: nếu người dùng bấm Hủy UAC sẽ không làm hỏng bản cài cũ!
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

        if let Some(r) = reporter {
            r(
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
        if let Some(r) = reporter {
            r(
                0,
                18,
                "Đang giải nén nhân MinViewer thuần Rust...",
                "Extracting native MinViewer binary...",
            );
        }
        let main_bytes = decompress_zlib(payloads.compressed_main_exe)?;
        let uninst_bytes = decompress_zlib(payloads.compressed_uninstall_exe)?;

        if let Some(r) = reporter {
            r(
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

        if let Some(r) = reporter {
            r(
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

    if let Some(r) = reporter {
        r(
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

    if let Some(r) = reporter {
        r(4, 100, "Cài đặt hoàn tất!", "Installation complete!");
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
    reporter: Option<&ProgressReporter>,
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
            let in_progfiles = is_admin_protected_service_path(&validated_dir.join("minviewer.exe"));
            has_hklm || has_svc || has_fw || in_progfiles
        }
        #[cfg(not(windows))]
        {
            false
        }
    };

    if needs_admin {
        if let Some(r) = reporter {
            r(
                1,
                45,
                "Đang gỡ bỏ dịch vụ MinViewerService, tường lửa & tệp hệ thống...",
                "Removing MinViewerService, firewall rules & system files...",
            );
        }
        let spec = ElevatedTaskSpec::Uninstall {
            install_dir: validated_dir.to_string_lossy().to_string(),
        };
        run_spec_with_single_uac_if_needed(&spec, is_current_process_elevated(), None)?;
    } else {
        if let Some(r) = reporter {
            r(
                0,
                25,
                "Đang dừng tiến trình MinViewer đang hoạt động...",
                "Stopping active MinViewer processes...",
            );
        }
        terminate_running_app_processes_for_dir(Some(&validated_dir));
        remove_installed_minviewer_files_safely(&validated_dir);
    }

    if let Some(r) = reporter {
        r(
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
                let _ = fs::remove_dir_all(PathBuf::from(local).join(APP_BUNDLE_ID));
            }
        }
    }

    if let Some(r) = reporter {
        r(3, 100, "Đã gỡ cài đặt hoàn tất!", "Uninstalled cleanly!");
    }

    Ok(())
}

/// Khởi chạy giao diện Bộ cài / Gỡ cài đặt thuần Rust Slint 1.19 (0% WebView2)
pub fn run_gui_window(
    app_mode: AppMode,
    explicit_origin: Option<PathBuf>,
    payloads: Option<EmbeddedPayloads>,
) -> Result<(), String> {
    cleanup_stale_installer_temp_artifacts();
    select_installer_slint_backend();

    let boot = collect_boot_info(app_mode, explicit_origin.as_deref());
    let initial_is_dark = boot
        .existing_settings
        .as_ref()
        .and_then(|s| s.theme.as_deref())
        .map(|t| !t.eq_ignore_ascii_case("light"))
        .unwrap_or(true);
    let initial_is_en = boot
        .existing_settings
        .as_ref()
        .and_then(|s| s.language.as_deref())
        .map(|l| l.eq_ignore_ascii_case("en"))
        .unwrap_or_else(|| !boot.os_lang.to_ascii_lowercase().starts_with("vi"));

    match app_mode {
        AppMode::Setup => run_setup_slint(boot, payloads, initial_is_dark, initial_is_en),
        AppMode::Uninstall => {
            run_uninstall_slint(boot, explicit_origin, initial_is_dark, initial_is_en)
        }
    }
}

fn run_setup_slint(
    boot: crate::BootEnvironmentInfo,
    payloads: Option<EmbeddedPayloads>,
    initial_is_dark: bool,
    initial_is_en: bool,
) -> Result<(), String> {
    let win = SetupWindow::new().map_err(|e| format!("Không thể mở giao diện Setup: {e}"))?;
    {
        let th = win.global::<InstTheme>();
        th.set_dark(initial_is_dark);
        th.set_is_en(initial_is_en);
    }

    win.set_version_label(SharedString::from(format!("v{}", boot.version)));
    win.set_user_install_dir(SharedString::from(&boot.user_install_dir));
    win.set_machine_install_dir(SharedString::from(&boot.machine_install_dir));

    let init_dir = boot
        .existing_install_dir
        .clone()
        .unwrap_or_else(|| boot.user_install_dir.clone());
    win.set_install_dir(SharedString::from(&init_dir));

    let is_existing_machine = boot.existing_scope.as_deref() == Some("perMachine");
    let has_existing_service = boot.service_state != "NotInstalled";
    if is_existing_machine {
        win.set_mode(SharedString::from("office247"));
        win.set_scope(SharedString::from("perMachine"));
        win.set_install_service(has_existing_service);
        win.set_configure_firewall(boot.firewall_configured);
    } else {
        win.set_mode(SharedString::from("personal"));
        win.set_scope(SharedString::from("currentUser"));
        win.set_install_service(false);
        win.set_configure_firewall(boot.firewall_configured);
    }
    if let Some(ex_ver) = boot.existing_version.as_ref() {
        win.set_existing_version_num(SharedString::from(ex_ver));
    }

    let dev_name = boot
        .existing_settings
        .as_ref()
        .and_then(|s| s.device_name.clone())
        .unwrap_or_else(|| boot.default_device_name.clone());
    win.set_device_name(SharedString::from(dev_name));

    if let Some(perf) = boot
        .existing_settings
        .as_ref()
        .and_then(|s| s.performance_mode.clone())
    {
        win.set_performance_mode(SharedString::from(perf));
    }
    if let Some(codec) = boot
        .existing_settings
        .as_ref()
        .and_then(|s| s.preferred_codec.clone())
    {
        win.set_preferred_codec(SharedString::from(codec));
    }

    win.set_disk_req_str(SharedString::from(format_mb(boot.estimated_required_bytes)));
    win.set_disk_free_str(SharedString::from(format_gb(boot.free_space_bytes)));
    win.set_launch_at_startup(boot.autostart_enabled);

    let finished_portable_data: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    {
        let ww = win.as_weak();
        win.on_drag_window(move || {
            if let Some(w) = ww.upgrade() {
                let _ = w.window().with_winit_window(|wwin| {
                    let _ = wwin.drag_window();
                });
            }
        });
    }
    {
        let ww = win.as_weak();
        win.on_minimize_window(move || {
            if let Some(w) = ww.upgrade() {
                let _ = w.window().with_winit_window(|wwin| wwin.set_minimized(true));
            }
        });
    }
    {
        let ww = win.as_weak();
        win.on_close_window(move || {
            if let Some(w) = ww.upgrade() {
                if w.get_running() {
                    return;
                }
                let _ = w.hide();
            }
            let _ = slint::quit_event_loop();
        });
    }
    {
        let ww = win.as_weak();
        win.window().on_winit_window_event(move |_wwin, ev| {
            if matches!(ev, WinitWindowEvent::CloseRequested) {
                if let Some(w) = ww.upgrade() {
                    if w.get_running() {
                        return EventResult::PreventDefault;
                    }
                }
            }
            EventResult::Propagate
        });
    }
    {
        let ww = win.as_weak();
        win.on_theme_toggled(move |dark| {
            if let Some(w) = ww.upgrade() {
                style_slint_window(w.window(), dark);
            }
        });
    }
    {
        let ww = win.as_weak();
        win.on_install_dir_changed(move |dir_str| {
            if let Some(w) = ww.upgrade() {
                let free = query_disk_free_bytes(Path::new(dir_str.as_str()));
                w.set_disk_free_str(SharedString::from(format_gb(free)));
            }
        });
    }
    {
        let ww = win.as_weak();
        win.on_pick_folder(move || {
            let Some(w) = ww.upgrade() else { return };
            let cur = w.get_install_dir().to_string();
            let ww2 = ww.clone();
            std::thread::spawn(move || {
                #[cfg(windows)]
                if let Some(chosen) = pick_folder_dialog(&cur) {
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
                    let path_str = target.to_string_lossy().to_string();
                    let free_label = format_gb(free);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w2) = ww2.upgrade() {
                            w2.set_install_dir(SharedString::from(path_str));
                            w2.set_disk_free_str(SharedString::from(free_label));
                        }
                    });
                }
            });
        });
    }

    let shared_payloads = payloads.map(Arc::new);
    {
        let ww = win.as_weak();
        let pl = shared_payloads.clone();
        let pdata = finished_portable_data.clone();
        win.on_start_install(move || {
            let Some(w) = ww.upgrade() else { return };
            let Some(pl_ref) = pl.clone() else {
                w.set_error_message(SharedString::from(
                    "Không có dữ liệu gói cài đặt nhúng (MV_EMBED_PAYLOADS=1).",
                ));
                return;
            };
            let th = w.global::<InstTheme>();
            let plan = SetupPlanPayload {
                mode: w.get_mode().to_string(),
                install_dir: w.get_install_dir().to_string(),
                scope: w.get_scope().to_string(),
                device_name: w.get_device_name().to_string(),
                theme: if th.get_dark() { "dark".into() } else { "light".into() },
                language: if th.get_is_en() { "en".into() } else { "vi".into() },
                preferred_codec: w.get_preferred_codec().to_string(),
                performance_mode: Some(w.get_performance_mode().to_string()),
                install_service: w.get_install_service(),
                configure_firewall: w.get_configure_firewall(),
                launch_at_startup: w.get_launch_at_startup(),
                create_desktop_shortcut: w.get_create_desktop_shortcut(),
                create_start_menu_shortcut: w.get_create_start_menu_shortcut(),
            };
            let is_en = th.get_is_en();

            w.set_running(true);
            w.set_completed(false);
            w.set_error_message(SharedString::new());
            w.set_progress_percent(8);

            let ww2 = ww.clone();
            let pdata2 = pdata.clone();
            std::thread::spawn(move || {
                let ww_prog = ww2.clone();
                let reporter: ProgressReporter = Arc::new(move |_step, pct, vi, en| {
                    let msg = if is_en { en } else { vi }.to_string();
                    let wwp = ww_prog.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = wwp.upgrade() {
                            w.set_progress_percent(pct as i32);
                            w.set_progress_message(SharedString::from(msg));
                        }
                    });
                });

                match execute_setup_plan_headless_or_gui(&plan, &pl_ref, Some(&reporter)) {
                    Ok(summary) => {
                        if let Ok(mut guard) = pdata2.lock() {
                            *guard = summary.portable_data_dir.clone();
                        }
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = ww2.upgrade() {
                                w.set_running(false);
                                w.set_completed(true);
                                w.set_progress_percent(100);
                                w.set_finished_exe_path(SharedString::from(summary.exe_path));
                                w.set_finished_install_dir(SharedString::from(summary.install_dir));
                                w.set_finished_portable(summary.portable);
                            }
                        });
                    }
                    Err(err) => {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = ww2.upgrade() {
                                w.set_running(false);
                                w.set_error_message(SharedString::from(err));
                            }
                        });
                    }
                }
            });
        });
    }

    {
        let ww = win.as_weak();
        let pdata = finished_portable_data;
        win.on_launch_installed(move || {
            if let Some(w) = ww.upgrade() {
                let exe_path = w.get_finished_exe_path().to_string();
                let portable = w.get_finished_portable();
                if !exe_path.is_empty() {
                    let mut c = Command::new(&exe_path);
                    if let Some(dir) = Path::new(&exe_path).parent() {
                        c.current_dir(dir);
                    }
                    if portable {
                        c.arg("--portable");
                        if let Ok(guard) = pdata.lock() {
                            if let Some(data_dir) = guard.as_ref() {
                                c.env("MINVIEWER_DATA_DIR", data_dir);
                            }
                        }
                    }
                    let _ = c.spawn();
                }
                let _ = w.hide();
            }
            let _ = slint::quit_event_loop();
        });
    }

    win.show()
        .map_err(|e| format!("Không thể hiển thị cửa sổ Setup: {e}"))?;
    style_slint_window(win.window(), initial_is_dark);
    win.run()
        .map_err(|e| format!("Vòng lặp giao diện Setup lỗi: {e}"))?;
    Ok(())
}

fn run_uninstall_slint(
    boot: crate::BootEnvironmentInfo,
    explicit_origin: Option<PathBuf>,
    initial_is_dark: bool,
    initial_is_en: bool,
) -> Result<(), String> {
    let win =
        UninstallWindow::new().map_err(|e| format!("Không thể mở giao diện Gỡ cài đặt: {e}"))?;
    {
        let th = win.global::<InstTheme>();
        th.set_dark(initial_is_dark);
        th.set_is_en(initial_is_en);
    }

    let install_dir = boot
        .existing_install_dir
        .clone()
        .map(PathBuf::from)
        .or(explicit_origin)
        .unwrap_or_else(|| PathBuf::from(&boot.user_install_dir));

    let can_repair_service = is_admin_protected_service_path(&install_dir.join("minviewer.exe"));
    win.set_version_label(SharedString::from(format!("v{}", boot.version)));
    win.set_install_dir(SharedString::from(install_dir.to_string_lossy().to_string()));
    win.set_service_state_code(SharedString::from(&boot.service_state));
    win.set_firewall_configured(boot.firewall_configured);
    win.set_autostart_enabled(boot.autostart_enabled);
    win.set_can_repair_service(can_repair_service);
    win.set_repair_service(can_repair_service && boot.service_state != "NotInstalled");
    win.set_repair_firewall(boot.firewall_configured);

    {
        let ww = win.as_weak();
        win.on_drag_window(move || {
            if let Some(w) = ww.upgrade() {
                let _ = w.window().with_winit_window(|wwin| {
                    let _ = wwin.drag_window();
                });
            }
        });
    }
    {
        let ww = win.as_weak();
        win.on_minimize_window(move || {
            if let Some(w) = ww.upgrade() {
                let _ = w.window().with_winit_window(|wwin| wwin.set_minimized(true));
            }
        });
    }
    {
        let ww = win.as_weak();
        win.on_close_window(move || {
            if let Some(w) = ww.upgrade() {
                if w.get_running() {
                    return;
                }
                let _ = w.hide();
            }
            let _ = slint::quit_event_loop();
        });
    }
    {
        let ww = win.as_weak();
        win.window().on_winit_window_event(move |_wwin, ev| {
            if matches!(ev, WinitWindowEvent::CloseRequested) {
                if let Some(w) = ww.upgrade() {
                    if w.get_running() {
                        return EventResult::PreventDefault;
                    }
                }
            }
            EventResult::Propagate
        });
    }
    {
        let ww = win.as_weak();
        win.on_theme_toggled(move |dark| {
            if let Some(w) = ww.upgrade() {
                style_slint_window(w.window(), dark);
            }
        });
    }
    {
        let ww = win.as_weak();
        let dir = install_dir.clone();
        win.on_start_repair(move || {
            let Some(w) = ww.upgrade() else { return };
            if w.get_running() {
                return;
            }
            let install_service = w.get_can_repair_service() && w.get_repair_service();
            let configure_firewall = w.get_repair_firewall();
            let is_en = w.global::<InstTheme>().get_is_en();
            w.set_running(true);
            w.set_was_repair(true);
            w.set_completed(false);
            w.set_error_message(SharedString::new());
            w.set_progress_percent(30);
            w.set_progress_message(SharedString::from(if is_en {
                "Restoring shortcuts & system rules..."
            } else {
                "Đang khôi phục lối tắt & quy tắc hệ thống..."
            }));

            let ww2 = ww.clone();
            let dir2 = dir.clone();
            std::thread::spawn(move || {
                let main_exe = dir2.join("minviewer.exe");
                let res = if install_service || configure_firewall {
                    let spec = ElevatedTaskSpec::Repair {
                        install_dir: dir2.to_string_lossy().to_string(),
                        install_service,
                        configure_firewall,
                    };
                    run_spec_with_single_uac_if_needed(&spec, is_current_process_elevated(), None)
                } else {
                    Ok(())
                };

                #[cfg(windows)]
                if res.is_ok() && !is_admin_protected_service_path(&main_exe) {
                    let desc = "MinViewer — Điều khiển Máy tính Từ xa P2P";
                    if let Some(desk) = desktop_shortcut_path_for_scope(false) {
                        let _ = create_windows_shortcut(&desk, &main_exe, &dir2, desc);
                    }
                    if let Some(sm) = start_menu_shortcut_path_for_scope(false) {
                        let _ = create_windows_shortcut(&sm, &main_exe, &dir2, desc);
                    }
                }

                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww2.upgrade() {
                        w.set_running(false);
                        match res {
                            Ok(()) => {
                                w.set_progress_percent(100);
                                w.set_completed(true);
                                w.set_progress_message(SharedString::from(if is_en {
                                    "Repair finished cleanly!"
                                } else {
                                    "Khôi phục hoàn tất!"
                                }));
                            }
                            Err(err) => {
                                w.set_error_message(SharedString::from(err));
                            }
                        }
                    }
                });
            });
        });
    }
    {
        let ww = win.as_weak();
        let dir = install_dir.clone();
        win.on_start_uninstall(move || {
            let Some(w) = ww.upgrade() else { return };
            if w.get_running() {
                return;
            }
            let remove_user_data = w.get_remove_user_data();
            let is_en = w.global::<InstTheme>().get_is_en();
            w.set_running(true);
            w.set_was_repair(false);
            w.set_completed(false);
            w.set_error_message(SharedString::new());
            w.set_progress_percent(15);

            let ww2 = ww.clone();
            let dir2 = dir.clone();
            std::thread::spawn(move || {
                let ww_p = ww2.clone();
                let reporter: ProgressReporter = Arc::new(move |_step, pct, vi, en| {
                    let msg = if is_en { en } else { vi }.to_string();
                    let wwp = ww_p.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = wwp.upgrade() {
                            w.set_progress_percent(pct as i32);
                            w.set_progress_message(SharedString::from(msg));
                        }
                    });
                });

                let res = execute_uninstall_workflow(&dir2, remove_user_data, Some(&reporter));
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww2.upgrade() {
                        w.set_running(false);
                        match res {
                            Ok(()) => {
                                w.set_progress_percent(100);
                                w.set_completed(true);
                            }
                            Err(err) => {
                                w.set_error_message(SharedString::from(err));
                            }
                        }
                    }
                });
            });
        });
    }
    {
        let ww = win.as_weak();
        let dir = install_dir;
        win.on_launch_repaired(move || {
            let exe = dir.join("minviewer.exe");
            if exe.is_file() {
                let mut c = Command::new(&exe);
                c.current_dir(&dir);
                let _ = c.spawn();
            }
            if let Some(w) = ww.upgrade() {
                let _ = w.hide();
            }
            let _ = slint::quit_event_loop();
        });
    }

    win.show()
        .map_err(|e| format!("Không thể hiển thị cửa sổ Gỡ cài đặt: {e}"))?;
    style_slint_window(win.window(), initial_is_dark);
    win.run()
        .map_err(|e| format!("Vòng lặp giao diện Gỡ cài đặt lỗi: {e}"))?;
    Ok(())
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
