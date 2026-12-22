use crate::{
    decompress_zlib,
    elevated_worker::{
        remove_installed_minviewer_files_safely, run_spec_with_single_uac_if_needed,
        write_bytes_with_retry, ElevatedTaskSpec,
    },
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
    AppMode, BootEnvironmentInfo, EmbeddedPayloads, ExecutionSummary, SetupPlanPayload,
    APP_BUNDLE_ID,
};
use iced::futures::SinkExt;
use iced::widget::{
    button, column, container, progress_bar, row, scrollable, stack, text, text_input, Space,
};
use iced::{window, Alignment, Element, Length, Padding, Size, Subscription, Task, Theme};
use minstudio_ui::chrome::{crafted_by_badge, spatial_header, TitlebarProps};
use minstudio_ui::fonts::{DISPLAY_SEMIBOLD, MONO_MEDIUM, UI_MEDIUM, UI_SEMIBOLD};
use minstudio_ui::shaders::vision_backdrop;
use minstudio_ui::theme::{
    badge_pill_style, close_btn_style, ghost_btn_style, glass_card_style, glass_input_style,
    glass_progress_style, glass_scrollable_style, inset_box_style, primary_btn_style,
    window_shell_style, StudioTheme,
};
use minstudio_ui::widgets::{keycap, section_heading};
use minstudio_ui::{
    apply_window_backdrop_with_blur, AppId, BackdropStatus, GlassSettings, ThemeMode,
};
use mv_service::is_admin_protected_service_path;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};
use tokio::sync::mpsc;

pub type ProgressReporter = Arc<dyn Fn(usize, u32, &str, &str) + Send + Sync>;

fn format_gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

fn format_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn decode_installer_icon() -> Option<window::Icon> {
    let raw = include_bytes!("../../../assets/icons/32x32.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&raw[..]));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let bytes = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            let (chunks, _) = bytes.as_chunks::<3>();
            for c in chunks {
                out.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
            out
        }
        _ => return None,
    };
    window::icon::from_rgba(rgba, info.width, info.height).ok()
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

#[cfg(not(windows))]
pub fn show_native_error_box(title: &str, message: &str) {
    eprintln!("{title}: {message}");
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

// ============================================================================
// Pure Rust Iced 0.14 VisionOS Setup & Maintenance/Uninstall GUI (Zero Slint)
// ============================================================================

struct InstallerBoot {
    app_mode: AppMode,
    boot: BootEnvironmentInfo,
    explicit_origin: Option<PathBuf>,
    payloads: Option<Arc<EmbeddedPayloads>>,
    prog_tx: mpsc::UnboundedSender<(u32, String)>,
    prog_rx: Mutex<Option<mpsc::UnboundedReceiver<(u32, String)>>>,
}

static INSTALLER_BOOT: OnceLock<InstallerBoot> = OnceLock::new();

#[derive(Debug, Clone)]
enum InstMsg {
    BackdropApplied(BackdropStatus),
    DragWindow,
    MinimizeWindow,
    CloseWindow,
    ToggleLang,
    SelectSetupMode(String),
    InstallDirChanged(String),
    PickFolder,
    FolderPicked(Option<PathBuf>),
    DeviceNameChanged(String),
    SelectCodec(String),
    ToggleService,
    ToggleFirewall,
    ToggleAutostart,
    ToggleDesktopShortcut,
    ToggleStartMenuShortcut,
    StartInstall,
    ProgressTick(u32, String),
    InstallDone(Result<ExecutionSummary, String>),
    LaunchAndExit,
    ToggleRepairService,
    ToggleRepairFirewall,
    ToggleRemoveUserData,
    StartRepair,
    StartUninstall,
    MaintenanceDone(bool, Result<(), String>),
}

struct InstallerApp {
    app_mode: AppMode,
    boot: BootEnvironmentInfo,
    payloads: Option<Arc<EmbeddedPayloads>>,
    target_uninstall_dir: PathBuf,
    is_vi: bool,
    theme_mode: ThemeMode,
    backdrop_status: BackdropStatus,
    glass: GlassSettings,
    started_at: Instant,

    // Setup form state
    mode: String,
    scope: String,
    install_dir: String,
    disk_free_str: String,
    device_name: String,
    preferred_codec: String,
    install_service: bool,
    configure_firewall: bool,
    launch_at_startup: bool,
    create_desktop_shortcut: bool,
    create_start_menu_shortcut: bool,

    // Maintenance / Uninstall state
    repair_service: bool,
    repair_firewall: bool,
    remove_user_data: bool,
    was_repair: bool,

    // Execution status
    running: bool,
    completed: bool,
    progress_pct: u32,
    progress_msg: String,
    error_msg: Option<String>,
    summary: Option<ExecutionSummary>,
}

impl InstallerApp {
    fn boot() -> (Self, Task<InstMsg>) {
        let ctx = INSTALLER_BOOT.get().expect("INSTALLER_BOOT initialized");
        let boot = ctx.boot.clone();
        let is_vi = boot
            .existing_settings
            .as_ref()
            .and_then(|s| s.language.as_deref())
            .map(|l| !l.eq_ignore_ascii_case("en"))
            .unwrap_or_else(|| boot.os_lang.to_ascii_lowercase().starts_with("vi"));

        let is_existing_machine = boot.existing_scope.as_deref() == Some("perMachine");
        let has_existing_service = boot.service_state != "NotInstalled";
        let (mode, scope, install_service) = if is_existing_machine {
            (
                "office247".to_string(),
                "perMachine".to_string(),
                has_existing_service,
            )
        } else {
            ("personal".to_string(), "currentUser".to_string(), false)
        };
        let install_dir = boot
            .existing_install_dir
            .clone()
            .unwrap_or_else(|| boot.user_install_dir.clone());
        let target_uninstall_dir = ctx
            .explicit_origin
            .clone()
            .or_else(|| boot.existing_install_dir.as_ref().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from(&boot.user_install_dir));

        let device_name = boot
            .existing_settings
            .as_ref()
            .and_then(|s| s.device_name.clone())
            .unwrap_or_else(|| boot.default_device_name.clone());
        let preferred_codec = boot
            .existing_settings
            .as_ref()
            .and_then(|s| s.preferred_codec.clone())
            .unwrap_or_else(|| "DirtyTilesJpeg".into());
        let disk_free_str = format_gb(boot.free_space_bytes);

        let theme_mode = ThemeMode::VisionGlass;
        let glass = GlassSettings::balanced();
        let app = Self {
            app_mode: ctx.app_mode,
            boot: boot.clone(),
            payloads: ctx.payloads.clone(),
            target_uninstall_dir,
            is_vi,
            theme_mode,
            backdrop_status: BackdropStatus::AcrylicActive,
            glass,
            started_at: Instant::now(),
            mode,
            scope,
            install_dir,
            disk_free_str,
            device_name,
            preferred_codec,
            install_service,
            configure_firewall: boot.firewall_configured,
            launch_at_startup: boot.autostart_enabled,
            create_desktop_shortcut: true,
            create_start_menu_shortcut: true,
            repair_service: has_existing_service,
            repair_firewall: boot.firewall_configured,
            remove_user_data: false,
            was_repair: false,
            running: false,
            completed: false,
            progress_pct: 0,
            progress_msg: String::new(),
            error_msg: None,
            summary: None,
        };

        let task = apply_window_backdrop_with_blur(
            theme_mode,
            glass.blur_mode,
            InstMsg::BackdropApplied,
        );
        (app, task)
    }

    fn studio_theme(&self) -> StudioTheme {
        StudioTheme::with_glass(
            AppId::MinViewer,
            self.theme_mode,
            None,
            self.backdrop_status,
            self.glass,
        )
    }

    fn title(&self) -> String {
        match self.app_mode {
            AppMode::Setup => format!("MinViewer v{} Setup", self.boot.version),
            AppMode::Uninstall => format!("MinViewer v{} Maintenance", self.boot.version),
        }
    }

    fn theme(&self) -> Theme {
        self.studio_theme().iced_theme()
    }

    fn style(&self, _theme: &Theme) -> iced::theme::Style {
        self.studio_theme().application_style()
    }

    fn subscription(&self) -> Subscription<InstMsg> {
        Subscription::run(installer_progress_stream)
    }

    fn update(&mut self, msg: InstMsg) -> Task<InstMsg> {
        match msg {
            InstMsg::BackdropApplied(st) => {
                self.backdrop_status = st;
                Task::none()
            }
            InstMsg::DragWindow => window::oldest().and_then(window::drag),
            InstMsg::MinimizeWindow => {
                window::oldest().and_then(|id| window::minimize(id, true))
            }
            InstMsg::CloseWindow => {
                if self.running {
                    return Task::none();
                }
                iced::exit()
            }
            InstMsg::ToggleLang => {
                self.is_vi = !self.is_vi;
                Task::none()
            }
            InstMsg::SelectSetupMode(m) => {
                self.mode = m.clone();
                match m.as_str() {
                    "office247" => {
                        self.scope = "perMachine".into();
                        self.install_dir = self.boot.machine_install_dir.clone();
                        self.install_service = true;
                        self.configure_firewall = true;
                        self.launch_at_startup = true;
                    }
                    "portable" => {
                        self.scope = "currentUser".into();
                        self.install_service = false;
                        self.configure_firewall = false;
                        self.launch_at_startup = false;
                    }
                    _ => {
                        self.scope = "currentUser".into();
                        self.install_dir = self.boot.user_install_dir.clone();
                        self.install_service = false;
                    }
                }
                let free = query_disk_free_bytes(Path::new(&self.install_dir));
                self.disk_free_str = format_gb(free);
                Task::none()
            }
            InstMsg::InstallDirChanged(d) => {
                self.install_dir = d;
                let free = query_disk_free_bytes(Path::new(&self.install_dir));
                self.disk_free_str = format_gb(free);
                Task::none()
            }
            InstMsg::PickFolder => {
                let cur = self.install_dir.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            #[cfg(windows)]
                            {
                                pick_folder_dialog(&cur)
                            }
                            #[cfg(not(windows))]
                            {
                                let _ = cur;
                                None
                            }
                        })
                        .await
                        .ok()
                        .flatten()
                    },
                    InstMsg::FolderPicked,
                )
            }
            InstMsg::FolderPicked(Some(chosen)) => {
                let target = if chosen
                    .file_name()
                    .map(|n| n.eq_ignore_ascii_case("MinViewer"))
                    .unwrap_or(false)
                {
                    chosen
                } else {
                    chosen.join("MinViewer")
                };
                self.install_dir = target.to_string_lossy().to_string();
                self.disk_free_str = format_gb(query_disk_free_bytes(&target));
                Task::none()
            }
            InstMsg::FolderPicked(None) => Task::none(),
            InstMsg::DeviceNameChanged(v) => {
                self.device_name = v;
                Task::none()
            }
            InstMsg::SelectCodec(c) => {
                self.preferred_codec = c;
                Task::none()
            }
            InstMsg::ToggleService => {
                if self.scope == "perMachine" {
                    self.install_service = !self.install_service;
                }
                Task::none()
            }
            InstMsg::ToggleFirewall => {
                self.configure_firewall = !self.configure_firewall;
                Task::none()
            }
            InstMsg::ToggleAutostart => {
                self.launch_at_startup = !self.launch_at_startup;
                Task::none()
            }
            InstMsg::ToggleDesktopShortcut => {
                self.create_desktop_shortcut = !self.create_desktop_shortcut;
                Task::none()
            }
            InstMsg::ToggleStartMenuShortcut => {
                self.create_start_menu_shortcut = !self.create_start_menu_shortcut;
                Task::none()
            }
            InstMsg::StartInstall => {
                if self.running {
                    return Task::none();
                }
                let Some(payloads) = self.payloads.clone() else {
                    self.error_msg = Some(
                        "Không có dữ liệu gói cài đặt nhúng (MV_EMBED_PAYLOADS=1).".into(),
                    );
                    return Task::none();
                };
                self.running = true;
                self.completed = false;
                self.error_msg = None;
                self.progress_pct = 8;
                self.progress_msg = if self.is_vi {
                    "Đang chuẩn bị cài đặt MinViewer...".into()
                } else {
                    "Preparing MinViewer installation...".into()
                };

                let plan = SetupPlanPayload {
                    mode: self.mode.clone(),
                    install_dir: self.install_dir.clone(),
                    scope: self.scope.clone(),
                    device_name: self.device_name.clone(),
                    theme: "dark".into(),
                    language: if self.is_vi { "vi".into() } else { "en".into() },
                    preferred_codec: self.preferred_codec.clone(),
                    performance_mode: Some("balanced".into()),
                    install_service: self.install_service,
                    configure_firewall: self.configure_firewall,
                    launch_at_startup: self.launch_at_startup,
                    create_desktop_shortcut: self.create_desktop_shortcut,
                    create_start_menu_shortcut: self.create_start_menu_shortcut,
                };
                let is_vi = self.is_vi;
                let tx = INSTALLER_BOOT.get().map(|b| b.prog_tx.clone());
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let reporter: ProgressReporter =
                                Arc::new(move |_step, pct, vi, en| {
                                    if let Some(ref sender) = tx {
                                        let _ = sender.send((
                                            pct,
                                            if is_vi { vi } else { en }.to_string(),
                                        ));
                                    }
                                });
                            execute_setup_plan_headless_or_gui(&plan, &payloads, Some(&reporter))
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    InstMsg::InstallDone,
                )
            }
            InstMsg::ProgressTick(pct, label) => {
                self.progress_pct = pct;
                self.progress_msg = label;
                Task::none()
            }
            InstMsg::InstallDone(res) => {
                self.running = false;
                match res {
                    Ok(sum) => {
                        self.completed = true;
                        self.progress_pct = 100;
                        self.progress_msg = if self.is_vi {
                            "Cài đặt MinViewer hoàn tất!".into()
                        } else {
                            "MinViewer installation completed!".into()
                        };
                        self.summary = Some(sum);
                    }
                    Err(err) => {
                        self.error_msg = Some(err);
                    }
                }
                Task::none()
            }
            InstMsg::LaunchAndExit => {
                if let Some(ref sum) = self.summary {
                    let mut cmd = Command::new(&sum.exe_path);
                    cmd.current_dir(&sum.install_dir);
                    if sum.portable {
                        cmd.arg("--portable");
                        if let Some(ref pdata) = sum.portable_data_dir {
                            cmd.env("MINVIEWER_DATA_DIR", pdata);
                        }
                    }
                    let _ = cmd.spawn();
                }
                iced::exit()
            }
            InstMsg::ToggleRepairService => {
                self.repair_service = !self.repair_service;
                Task::none()
            }
            InstMsg::ToggleRepairFirewall => {
                self.repair_firewall = !self.repair_firewall;
                Task::none()
            }
            InstMsg::ToggleRemoveUserData => {
                self.remove_user_data = !self.remove_user_data;
                Task::none()
            }
            InstMsg::StartRepair => {
                if self.running {
                    return Task::none();
                }
                self.running = true;
                self.was_repair = true;
                self.completed = false;
                self.error_msg = None;
                self.progress_pct = 35;
                self.progress_msg = if self.is_vi {
                    "Đang khôi phục lối tắt, dịch vụ & quy tắc tường lửa...".into()
                } else {
                    "Restoring shortcuts, service & firewall rules...".into()
                };
                let dir = self.target_uninstall_dir.clone();
                let can_svc = is_admin_protected_service_path(&dir.join("minviewer.exe"));
                let install_service = can_svc && self.repair_service;
                let configure_firewall = self.repair_firewall;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let main_exe = dir.join("minviewer.exe");
                            if install_service || configure_firewall {
                                let spec = ElevatedTaskSpec::Repair {
                                    install_dir: dir.to_string_lossy().to_string(),
                                    install_service,
                                    configure_firewall,
                                };
                                run_spec_with_single_uac_if_needed(
                                    &spec,
                                    is_current_process_elevated(),
                                    None,
                                )?;
                            }
                            #[cfg(windows)]
                            if !is_admin_protected_service_path(&main_exe) {
                                let desc = "MinViewer — Điều khiển Máy tính Từ xa P2P";
                                if let Some(desk) = desktop_shortcut_path_for_scope(false) {
                                    let _ = create_windows_shortcut(&desk, &main_exe, &dir, desc);
                                }
                                if let Some(sm) = start_menu_shortcut_path_for_scope(false) {
                                    let _ = create_windows_shortcut(&sm, &main_exe, &dir, desc);
                                }
                            }
                            Ok::<(), String>(())
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    |res| InstMsg::MaintenanceDone(true, res),
                )
            }
            InstMsg::StartUninstall => {
                if self.running {
                    return Task::none();
                }
                self.running = true;
                self.was_repair = false;
                self.completed = false;
                self.error_msg = None;
                self.progress_pct = 15;
                self.progress_msg = if self.is_vi {
                    "Đang gỡ cài đặt MinViewer...".into()
                } else {
                    "Uninstalling MinViewer...".into()
                };
                let dir = self.target_uninstall_dir.clone();
                let remove_data = self.remove_user_data;
                let is_vi = self.is_vi;
                let tx = INSTALLER_BOOT.get().map(|b| b.prog_tx.clone());
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let reporter: ProgressReporter =
                                Arc::new(move |_step, pct, vi, en| {
                                    if let Some(ref sender) = tx {
                                        let _ = sender.send((
                                            pct,
                                            if is_vi { vi } else { en }.to_string(),
                                        ));
                                    }
                                });
                            execute_uninstall_workflow(&dir, remove_data, Some(&reporter))
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    |res| InstMsg::MaintenanceDone(false, res),
                )
            }
            InstMsg::MaintenanceDone(was_repair, res) => {
                self.running = false;
                self.was_repair = was_repair;
                match res {
                    Ok(()) => {
                        self.completed = true;
                        self.progress_pct = 100;
                        self.progress_msg = if was_repair {
                            if self.is_vi {
                                "Khôi phục MinViewer hoàn tất!".into()
                            } else {
                                "Repair completed cleanly!".into()
                            }
                        } else if self.is_vi {
                            "Đã gỡ cài đặt MinViewer sạch sẽ!".into()
                        } else {
                            "MinViewer uninstalled cleanly!".into()
                        };
                    }
                    Err(e) => {
                        self.error_msg = Some(e);
                    }
                }
                Task::none()
            }
        }
    }

    fn view(&self) -> Element<'_, InstMsg> {
        let t = self.studio_theme();
        let subtitle = match self.app_mode {
            AppMode::Setup => {
                if self.is_vi {
                    "Trình cài đặt Pure Rust VisionOS"
                } else {
                    "Pure Rust VisionOS Setup"
                }
            }
            AppMode::Uninstall => {
                if self.is_vi {
                    "Sửa chữa & Gỡ cài đặt"
                } else {
                    "Maintenance & Uninstall"
                }
            }
        };

        let header = spatial_header(TitlebarProps {
            theme: t,
            subtitle,
            version: concat!("v", env!("CARGO_PKG_VERSION")),
            is_vi: self.is_vi,
            on_toggle_mode: None,
            on_toggle_lang: InstMsg::ToggleLang,
            on_open_palette: None,
            on_minimize: Some(InstMsg::MinimizeWindow),
            on_maximize: None,
            on_close: Some(InstMsg::CloseWindow),
            on_drag: Some(InstMsg::DragWindow),
        });

        let body: Element<'_, InstMsg> = match self.app_mode {
            AppMode::Setup => self.view_setup_body(t),
            AppMode::Uninstall => self.view_uninstall_body(t),
        };

        let content = column![
            header,
            scrollable(container(body).padding(Padding::from([8, 22])).width(Length::Fill))
                .height(Length::Fill)
                .style(glass_scrollable_style(t)),
            container(crafted_by_badge(t, self.is_vi))
                .width(Length::Fill)
                .padding(Padding::from([6, 16]))
                .align_x(iced::alignment::Horizontal::Center),
        ]
        .width(Length::Fill)
        .height(Length::Fill);

        stack![
            vision_backdrop(t, self.started_at.elapsed().as_secs_f32(), [-1.0, -1.0]),
            container(content)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(window_shell_style(t)),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    fn view_setup_body(&self, t: StudioTheme) -> Element<'_, InstMsg> {
        let modes = [
            (
                "personal",
                if self.is_vi {
                    "Cá nhân (Không cần UAC)"
                } else {
                    "Personal (Zero-UAC)"
                },
            ),
            (
                "office247",
                if self.is_vi {
                    "Văn phòng 24/7 (Service UAC)"
                } else {
                    "Office 24/7 (Session 0 UAC)"
                },
            ),
            (
                "portable",
                if self.is_vi {
                    "Chạy ngay Portable"
                } else {
                    "Run Portable Now"
                },
            ),
        ];
        let mut mode_row = row![].spacing(8);
        for (code, lbl) in modes {
            mode_row = mode_row.push(
                button(text(lbl).font(UI_SEMIBOLD).size(11.5))
                    .width(Length::Fill)
                    .padding(Padding::from([9, 10]))
                    .style(ghost_btn_style(t, self.mode == code, 10.0))
                    .on_press(InstMsg::SelectSetupMode(code.into())),
            );
        }

        let mut col = column![
            section_heading(
                t,
                if self.is_vi {
                    "CHỌN CHẾ ĐỘ CÀI ĐẶT MINVIEWER (PURE RUST ICED 0.14)"
                } else {
                    "SELECT MINVIEWER INSTALL MODE (PURE RUST ICED 0.14)"
                },
            ),
            mode_row,
            container(
                column![
                    row![
                        text(if self.is_vi { "Tên thiết bị:" } else { "Device Name:" })
                            .font(UI_MEDIUM)
                            .size(12.0)
                            .color(t.text_secondary)
                            .width(Length::Fixed(110.0)),
                        text_input("MinViewer-PC", &self.device_name)
                            .on_input(InstMsg::DeviceNameChanged)
                            .padding(Padding::from([7, 10]))
                            .style(glass_input_style(t)),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    row![
                        text(if self.is_vi { "Thư mục:" } else { "Install Dir:" })
                            .font(UI_MEDIUM)
                            .size(12.0)
                            .color(t.text_secondary)
                            .width(Length::Fixed(110.0)),
                        text_input("Install directory...", &self.install_dir)
                            .on_input(InstMsg::InstallDirChanged)
                            .padding(Padding::from([7, 10]))
                            .style(glass_input_style(t)),
                        button(text(if self.is_vi { "Chọn..." } else { "Browse..." }).size(11.5))
                            .padding(Padding::from([7, 12]))
                            .style(ghost_btn_style(t, false, 8.0))
                            .on_press(InstMsg::PickFolder),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    row![
                        keycap(t, &self.boot.os_version),
                        keycap(
                            t,
                            if self.scope == "perMachine" {
                                "Program Files (All Users)"
                            } else {
                                "Current User"
                            }
                        ),
                        Space::new().width(Length::Fill),
                        text(format!(
                            "Free: {} · Need: {}",
                            self.disk_free_str,
                            format_mb(self.boot.estimated_required_bytes)
                        ))
                        .font(MONO_MEDIUM)
                        .size(10.5)
                        .color(t.accent_text),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                ]
                .spacing(10),
            )
            .width(Length::Fill)
            .padding(14)
            .style(inset_box_style(t)),
            row![
                button(text("4:4:4 Dirty-Tiles").font(MONO_MEDIUM).size(10.5))
                    .padding(Padding::from([6, 10]))
                    .style(ghost_btn_style(t, self.preferred_codec == "DirtyTilesJpeg", 8.0))
                    .on_press(InstMsg::SelectCodec("DirtyTilesJpeg".into())),
                button(text("H.264 Annex-B").font(MONO_MEDIUM).size(10.5))
                    .padding(Padding::from([6, 10]))
                    .style(ghost_btn_style(t, self.preferred_codec == "H264AnnexB", 8.0))
                    .on_press(InstMsg::SelectCodec("H264AnnexB".into())),
                button(
                    text(if self.install_service {
                        "UAC Service: ON"
                    } else {
                        "UAC Service: OFF"
                    })
                    .size(10.5),
                )
                .padding(Padding::from([6, 10]))
                .style(ghost_btn_style(t, self.install_service, 8.0))
                .on_press(InstMsg::ToggleService),
                button(
                    text(if self.configure_firewall {
                        "Firewall: ON"
                    } else {
                        "Firewall: OFF"
                    })
                    .size(10.5),
                )
                .padding(Padding::from([6, 10]))
                .style(ghost_btn_style(t, self.configure_firewall, 8.0))
                .on_press(InstMsg::ToggleFirewall),
            ]
            .spacing(6),
            row![
                button(
                    text(if self.launch_at_startup {
                        "Startup: ON"
                    } else {
                        "Startup: OFF"
                    })
                    .size(10.5),
                )
                .padding(Padding::from([6, 10]))
                .style(ghost_btn_style(t, self.launch_at_startup, 8.0))
                .on_press(InstMsg::ToggleAutostart),
                button(
                    text(if self.create_desktop_shortcut {
                        "Desktop Shortcut: ON"
                    } else {
                        "Desktop Shortcut: OFF"
                    })
                    .size(10.5),
                )
                .padding(Padding::from([6, 10]))
                .style(ghost_btn_style(t, self.create_desktop_shortcut, 8.0))
                .on_press(InstMsg::ToggleDesktopShortcut),
                button(
                    text(if self.create_start_menu_shortcut {
                        "Start Menu: ON"
                    } else {
                        "Start Menu: OFF"
                    })
                    .size(10.5),
                )
                .padding(Padding::from([6, 10]))
                .style(ghost_btn_style(t, self.create_start_menu_shortcut, 8.0))
                .on_press(InstMsg::ToggleStartMenuShortcut),
            ]
            .spacing(6),
        ]
        .spacing(12);

        if self.running || self.completed {
            col = col.push(
                column![
                    text(format!("{} ({}%)", self.progress_msg, self.progress_pct))
                        .font(MONO_MEDIUM)
                        .size(11.0)
                        .color(if self.completed { t.ok_text } else { t.accent_text }),
                    progress_bar(0.0..=100.0, self.progress_pct as f32)
                        .girth(7)
                        .style(glass_progress_style(t)),
                ]
                .spacing(5),
            );
        }

        if let Some(ref err) = self.error_msg {
            col = col.push(
                container(text(err).size(11.5).color(t.danger_text))
                    .width(Length::Fill)
                    .padding(10)
                    .style(badge_pill_style(t.danger_bg, t.danger, t.danger_text)),
            );
        }

        let cta = if self.completed {
            button(
                container(
                    text(if self.is_vi {
                        "Mở MinViewer ngay →"
                    } else {
                        "Launch MinViewer Now →"
                    })
                    .font(UI_SEMIBOLD)
                    .size(13.0),
                )
                .width(Length::Fill)
                .align_x(iced::alignment::Horizontal::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([11, 18]))
            .style(primary_btn_style(t))
            .on_press(InstMsg::LaunchAndExit)
        } else {
            button(
                container(
                    text(if self.running {
                        if self.is_vi {
                            "Đang cài đặt..."
                        } else {
                            "Installing..."
                        }
                    } else if self.mode == "portable" {
                        if self.is_vi {
                            "Giải nén & Chạy Portable ngay →"
                        } else {
                            "Extract & Launch Portable →"
                        }
                    } else if self.is_vi {
                        "Cài đặt MinViewer ngay →"
                    } else {
                        "Install MinViewer Now →"
                    })
                    .font(UI_SEMIBOLD)
                    .size(13.0),
                )
                .width(Length::Fill)
                .align_x(iced::alignment::Horizontal::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([11, 18]))
            .style(primary_btn_style(t))
            .on_press(InstMsg::StartInstall)
        };
        col = col.push(cta);

        container(col)
            .width(Length::Fill)
            .padding(18)
            .style(glass_card_style(t))
            .into()
    }

    fn view_uninstall_body(&self, t: StudioTheme) -> Element<'_, InstMsg> {
        let mut col = column![
            text(if self.is_vi {
                "Quản lý, Sửa chữa & Gỡ cài đặt MinViewer"
            } else {
                "MinViewer Maintenance, Repair & Uninstall"
            })
            .font(DISPLAY_SEMIBOLD)
            .size(16.0)
            .color(t.text_primary),
            container(
                column![
                    text(format!("Location: {}", self.target_uninstall_dir.display()))
                        .font(MONO_MEDIUM)
                        .size(11.0)
                        .color(t.accent_text),
                    text(format!("Service: {}", self.boot.service_state))
                        .font(MONO_MEDIUM)
                        .size(11.0)
                        .color(t.text_secondary),
                ]
                .spacing(4),
            )
            .width(Length::Fill)
            .padding(12)
            .style(inset_box_style(t)),
            row![
                button(
                    text(if self.repair_service {
                        "Repair UAC Service: ON"
                    } else {
                        "Repair UAC Service: OFF"
                    })
                    .size(11.0),
                )
                .padding(Padding::from([6, 11]))
                .style(ghost_btn_style(t, self.repair_service, 8.0))
                .on_press(InstMsg::ToggleRepairService),
                button(
                    text(if self.repair_firewall {
                        "Repair Firewall: ON"
                    } else {
                        "Repair Firewall: OFF"
                    })
                    .size(11.0),
                )
                .padding(Padding::from([6, 11]))
                .style(ghost_btn_style(t, self.repair_firewall, 8.0))
                .on_press(InstMsg::ToggleRepairFirewall),
                button(
                    text(if self.remove_user_data {
                        if self.is_vi {
                            "Xóa dữ liệu người dùng: BẬT"
                        } else {
                            "Purge User Data: ON"
                        }
                    } else if self.is_vi {
                        "Giữ lại ID & Cấu hình"
                    } else {
                        "Keep ID & Settings"
                    })
                    .size(11.0),
                )
                .padding(Padding::from([6, 11]))
                .style(ghost_btn_style(t, self.remove_user_data, 8.0))
                .on_press(InstMsg::ToggleRemoveUserData),
            ]
            .spacing(8),
        ]
        .spacing(12);

        if self.running || self.completed {
            col = col.push(
                column![
                    text(format!("{} ({}%)", self.progress_msg, self.progress_pct))
                        .font(MONO_MEDIUM)
                        .size(11.0)
                        .color(if self.completed { t.ok_text } else { t.accent_text }),
                    progress_bar(0.0..=100.0, self.progress_pct as f32)
                        .girth(7)
                        .style(glass_progress_style(t)),
                ]
                .spacing(5),
            );
        }

        if let Some(ref err) = self.error_msg {
            col = col.push(
                container(text(err).size(11.5).color(t.danger_text))
                    .width(Length::Fill)
                    .padding(10)
                    .style(badge_pill_style(t.danger_bg, t.danger, t.danger_text)),
            );
        }

        let actions = if self.completed {
            row![button(
                text(if self.is_vi { "Đóng" } else { "Close" })
                    .font(UI_SEMIBOLD)
                    .size(12.5),
            )
            .width(Length::Fill)
            .padding(Padding::from([10, 16]))
            .style(primary_btn_style(t))
            .on_press(InstMsg::CloseWindow)]
        } else {
            row![
                button(
                    text(if self.is_vi {
                        "Khôi phục & Sửa lỗi"
                    } else {
                        "Repair Installation"
                    })
                    .font(UI_SEMIBOLD)
                    .size(12.0),
                )
                .width(Length::Fill)
                .padding(Padding::from([10, 14]))
                .style(primary_btn_style(t))
                .on_press(InstMsg::StartRepair),
                button(
                    text(if self.is_vi {
                        "Gỡ cài đặt MinViewer"
                    } else {
                        "Uninstall MinViewer"
                    })
                    .font(UI_SEMIBOLD)
                    .size(12.0),
                )
                .width(Length::Fill)
                .padding(Padding::from([10, 14]))
                .style(close_btn_style(t))
                .on_press(InstMsg::StartUninstall),
            ]
            .spacing(10)
        };
        col = col.push(actions);

        container(col)
            .width(Length::Fill)
            .padding(18)
            .style(glass_card_style(t))
            .into()
    }
}

fn installer_progress_stream() -> impl iced::futures::Stream<Item = InstMsg> {
    iced::stream::channel(32, |mut out: iced::futures::channel::mpsc::Sender<InstMsg>| async move {
        let rx_opt = INSTALLER_BOOT
            .get()
            .and_then(|ctx| ctx.prog_rx.lock().ok()?.take());
        if let Some(mut rx) = rx_opt {
            while let Some((pct, msg)) = rx.recv().await {
                let _ = out.send(InstMsg::ProgressTick(pct, msg)).await;
            }
        }
        std::future::pending::<()>().await;
    })
}

/// Khởi chạy giao diện Bộ cài / Gỡ cài đặt thuần Rust Iced 0.14 (VisionOS Telemetry Cyan, 0% Slint / 0% WebView2)
pub fn run_gui_window(
    app_mode: AppMode,
    explicit_origin: Option<PathBuf>,
    payloads: Option<EmbeddedPayloads>,
) -> Result<(), String> {
    cleanup_stale_installer_temp_artifacts();

    let boot = collect_boot_info(app_mode, explicit_origin.as_deref());
    let (prog_tx, prog_rx) = mpsc::unbounded_channel();
    let _ = INSTALLER_BOOT.set(InstallerBoot {
        app_mode,
        boot,
        explicit_origin,
        payloads: payloads.map(Arc::new),
        prog_tx,
        prog_rx: Mutex::new(Some(prog_rx)),
    });

    let mut win_settings = window::Settings {
        size: match app_mode {
            AppMode::Setup => Size::new(760.0, 580.0),
            AppMode::Uninstall => Size::new(680.0, 440.0),
        },
        position: window::Position::Centered,
        decorations: false,
        resizable: false,
        transparent: true,
        icon: decode_installer_icon(),
        ..Default::default()
    };
    #[cfg(target_os = "windows")]
    {
        win_settings.platform_specific.undecorated_shadow = true;
        win_settings.platform_specific.corner_preference =
            window::settings::platform::CornerPreference::Round;
    }

    let mut app_builder =
        iced::application(InstallerApp::boot, InstallerApp::update, InstallerApp::view)
            .title(InstallerApp::title)
            .theme(InstallerApp::theme)
            .style(InstallerApp::style)
            .subscription(InstallerApp::subscription)
            .window(win_settings)
            .default_font(minstudio_ui::fonts::UI_REGULAR)
            .antialiasing(true);

    for font_bytes in minstudio_ui::fonts::ALL_FONT_BYTES {
        app_builder = app_builder.font(*font_bytes);
    }

    app_builder
        .run()
        .map_err(|e| format!("Installer Iced GUI exited with error: {e}"))
}
