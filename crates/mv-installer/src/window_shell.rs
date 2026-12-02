use crate::{
    decompress_zlib,
    elevated_worker::{run_spec_with_single_uac_if_needed, ElevatedTaskSpec},
    get_ui_asset,
    system_ops::{
        cleanup_legacy_previewer_user_artifacts, cleanup_stale_installer_temp_artifacts,
        cleanup_stale_minviewer_scope_artifacts, collect_boot_info, configure_user_autostart,
        create_windows_shortcut, delete_reg_tree, desktop_shortcut_path, has_hklm_uninstall_entry,
        inspect_existing_installation_for_upgrade, is_current_process_elevated, pick_folder_dialog,
        query_disk_free_bytes, register_deferred_temp_delete, start_menu_shortcut_path,
        terminate_running_app_processes, user_appdata_minviewer_dir, wait_for_process_exit,
        write_personalized_settings_to_dir, write_uninstall_registry, PRODUCT_REG_SUBKEY,
        UNINSTALL_REG_SUBKEY,
    },
    webview_guard::ensure_webview2_runtime,
    AppMode, EmbeddedPayloads, ExecutionSummary, SetupPlanPayload, APP_BUNDLE_ID,
};
use http::{header::CONTENT_TYPE, Response, StatusCode};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::Deserialize;
use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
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
    LaunchInstalledApp {
        #[serde(rename = "exePath")]
        exe_path: String,
        portable: bool,
        #[serde(rename = "portableDataDir")]
        portable_data_dir: Option<String>,
    },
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
            DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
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

                let acrylic: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW;
                if DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_SYSTEMBACKDROP_TYPE,
                    &acrylic as *const _ as *const _,
                    std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
                )
                .is_ok()
                {
                    return "acrylic";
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

fn write_bytes_with_retry(dst: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    let mut last_err = None;
    for attempt in 0..8 {
        match fs::write(dst, bytes) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 7 {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            }
        }
    }
    Err(last_err.unwrap())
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

fn cleanup_temp_dir_on_exit(dir: &Path) {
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
    let main_bytes = decompress_zlib(payloads.compressed_main_exe)?;
    let uninst_bytes = decompress_zlib(payloads.compressed_uninstall_exe)?;

    terminate_running_app_processes();

    let final_main_exe = snap.target_dir.join("minviewer.exe");
    let final_uninst_exe = snap.target_dir.join("uninstall.exe");
    let needs_admin = snap.per_machine || snap.service_installed || snap.firewall_configured;

    if needs_admin {
        let staging_dir =
            std::env::temp_dir().join(format!("mv_upgrade_stage_{}", std::process::id()));
        fs::create_dir_all(&staging_dir)
            .map_err(|e| format!("Không tạo được thư mục tạm nâng cấp: {e}"))?;
        let staged_main = staging_dir.join("minviewer.exe");
        let staged_uninst = staging_dir.join("uninstall.exe");
        fs::write(&staged_main, &main_bytes)
            .map_err(|e| format!("Lỗi giải nén tạm minviewer.exe: {e}"))?;
        fs::write(&staged_uninst, &uninst_bytes)
            .map_err(|e| format!("Lỗi giải nén tạm uninstall.exe: {e}"))?;

        let spec = ElevatedTaskSpec::Install {
            staged_main_exe: staged_main.to_string_lossy().to_string(),
            staged_uninstall_exe: staged_uninst.to_string_lossy().to_string(),
            target_install_dir: snap.target_dir.to_string_lossy().to_string(),
            per_machine_registry: snap.per_machine,
            clean_hklm_uninstall: false,
            install_service: snap.service_installed,
            configure_firewall: snap.firewall_configured,
        };

        let elevated_res =
            run_spec_with_single_uac_if_needed(&spec, is_current_process_elevated());
        let _ = fs::remove_dir_all(&staging_dir);
        elevated_res?;

        if !snap.per_machine {
            #[cfg(windows)]
            write_uninstall_registry(
                false,
                &snap.target_dir,
                (main_bytes.len() + uninst_bytes.len()) as u64,
            )?;
        }
    } else {
        fs::create_dir_all(&snap.target_dir)
            .map_err(|e| format!("Không thể truy cập thư mục {}: {e}", snap.target_dir.display()))?;
        write_bytes_with_retry(&final_main_exe, &main_bytes)
            .map_err(|e| format!("Không thể cập nhật {}: {e}", final_main_exe.display()))?;
        write_bytes_with_retry(&final_uninst_exe, &uninst_bytes)
            .map_err(|e| format!("Không thể cập nhật {}: {e}", final_uninst_exe.display()))?;

        #[cfg(windows)]
        write_uninstall_registry(
            false,
            &snap.target_dir,
            (main_bytes.len() + uninst_bytes.len()) as u64,
        )?;
    }

    #[cfg(windows)]
    {
        if snap.autostart_enabled {
            let _ = configure_user_autostart(true, &final_main_exe);
        }
        let desc = "MinViewer — Điều khiển Máy tính Từ xa P2P";
        if snap.has_desktop_shortcut {
            if let Some(desk) = desktop_shortcut_path() {
                let _ = create_windows_shortcut(&desk, &final_main_exe, &snap.target_dir, desc);
            }
        }
        if snap.has_start_menu_shortcut {
            if let Some(sm) = start_menu_shortcut_path() {
                let _ = create_windows_shortcut(&sm, &final_main_exe, &snap.target_dir, desc);
            }
        }
    }

    if relaunch {
        let mut c = Command::new(&final_main_exe);
        c.current_dir(&snap.target_dir);
        let _ = c.spawn();
    }

    Ok(ExecutionSummary {
        exe_path: final_main_exe.to_string_lossy().to_string(),
        install_dir: snap.target_dir.to_string_lossy().to_string(),
        portable: false,
        portable_data_dir: None,
        service_installed: snap.service_installed,
        firewall_configured: snap.firewall_configured,
    })
}

pub fn execute_setup_plan_headless_or_gui(
    plan: &SetupPlanPayload,
    payloads: &EmbeddedPayloads,
    proxy: Option<&EventLoopProxy<UserLoopEvent>>,
) -> Result<ExecutionSummary, String> {
    ensure_real_embedded_payloads(crate::HAS_EMBEDDED_RELEASE_PAYLOADS)?;

    if let Some(p) = proxy {
        emit_progress(
            p,
            0,
            15,
            "Đang giải nén nhân MinViewer...",
            "Extracting MinViewer binary...",
        );
    }

    let main_bytes = decompress_zlib(payloads.compressed_main_exe)?;

    // 1. Chế độ Chạy ngay không cần cài (Portable / QuickSupport)
    if plan.mode == "portable" {
        let portable_root = std::env::temp_dir().join("MinViewer-Portable");
        let portable_data = portable_root.join("Data");
        fs::create_dir_all(&portable_data)
            .map_err(|e| format!("Không tạo được thư mục tạm Portable: {e}"))?;

        write_personalized_settings_to_dir(&portable_data, plan)?;

        let portable_exe = portable_root.join("minviewer.exe");
        // Nếu minviewer.exe portable đang chạy sẵn thì ghi sang tệp mới hoặc ghi đè an toàn
        let target_exe = if fs::write(&portable_exe, &main_bytes).is_ok() {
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
    let uninst_bytes = decompress_zlib(payloads.compressed_uninstall_exe)?;
    let target_dir = PathBuf::from(plan.install_dir.trim());
    let per_machine = plan.scope == "perMachine";
    let clean_hklm_uninstall = !per_machine && has_hklm_uninstall_entry();
    let needs_admin =
        per_machine || clean_hklm_uninstall || plan.install_service || plan.configure_firewall;

    if let Some(p) = proxy {
        emit_progress(
            p,
            1,
            38,
            "Đang khởi tạo hồ sơ cá nhân hóa của bạn...",
            "Writing your personalized profile...",
        );
    }

    // Dừng tiến trình đang chạy và dọn sạch tàn dư bản PreViewer cũ hoặc scope HKCU cũ (nếu nâng lên perMachine)
    terminate_running_app_processes();
    cleanup_legacy_previewer_user_artifacts(&target_dir);
    if per_machine {
        cleanup_stale_minviewer_scope_artifacts(false, &target_dir);
    }

    // Luôn ghi cấu hình cá nhân hóa vào %APPDATA%\MinViewer dưới quyền User thực
    let user_data_dir = user_appdata_minviewer_dir();
    write_personalized_settings_to_dir(&user_data_dir, plan)?;

    let final_main_exe = target_dir.join("minviewer.exe");
    let final_uninst_exe = target_dir.join("uninstall.exe");

    if needs_admin {
        if let Some(p) = proxy {
            emit_progress(
                p,
                2,
                62,
                "Đang cấu hình tệp hệ thống, dịch vụ UAC & tường lửa...",
                "Configuring system files, UAC service & firewall...",
            );
        }

        let staging_dir = std::env::temp_dir().join(format!("mv_stage_{}", std::process::id()));
        fs::create_dir_all(&staging_dir)
            .map_err(|e| format!("Không tạo được thư mục tạm staging: {e}"))?;
        let staged_main = staging_dir.join("minviewer.exe");
        let staged_uninst = staging_dir.join("uninstall.exe");
        fs::write(&staged_main, &main_bytes)
            .map_err(|e| format!("Lỗi ghi tệp tạm minviewer.exe: {e}"))?;
        fs::write(&staged_uninst, &uninst_bytes)
            .map_err(|e| format!("Lỗi ghi tệp tạm uninstall.exe: {e}"))?;

        let spec = ElevatedTaskSpec::Install {
            staged_main_exe: staged_main.to_string_lossy().to_string(),
            staged_uninstall_exe: staged_uninst.to_string_lossy().to_string(),
            target_install_dir: target_dir.to_string_lossy().to_string(),
            per_machine_registry: per_machine,
            clean_hklm_uninstall,
            install_service: plan.install_service,
            configure_firewall: plan.configure_firewall,
        };

        let elevated_res =
            run_spec_with_single_uac_if_needed(&spec, is_current_process_elevated());
        let _ = fs::remove_dir_all(&staging_dir);
        elevated_res?;

        if !per_machine {
            #[cfg(windows)]
            write_uninstall_registry(
                false,
                &target_dir,
                (main_bytes.len() + uninst_bytes.len()) as u64,
            )?;
        }
    } else {
        if let Some(p) = proxy {
            emit_progress(
                p,
                2,
                65,
                "Đang sao chép tệp chương trình vào thư mục người dùng...",
                "Installing application binaries...",
            );
        }

        fs::create_dir_all(&target_dir)
            .map_err(|e| format!("Không thể tạo thư mục {}: {e}", target_dir.display()))?;
        fs::write(&final_main_exe, &main_bytes)
            .map_err(|e| format!("Không thể ghi {}: {e}", final_main_exe.display()))?;
        fs::write(&final_uninst_exe, &uninst_bytes)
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
        let desc = "MinViewer — Điều khiển Máy tính Từ xa P2P";
        if plan.create_desktop_shortcut {
            if let Some(desk) = desktop_shortcut_path() {
                let _ = create_windows_shortcut(&desk, &final_main_exe, &target_dir, desc);
            }
        }
        if plan.create_start_menu_shortcut {
            if let Some(sm) = start_menu_shortcut_path() {
                let _ = create_windows_shortcut(&sm, &final_main_exe, &target_dir, desc);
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
    if let Some(p) = proxy {
        emit_progress(
            p,
            0,
            25,
            "Đang dừng tiến trình MinViewer đang hoạt động...",
            "Stopping active MinViewer processes...",
        );
    }

    terminate_running_app_processes();

    // Kiểm tra xem cần quyền Admin không (dịch vụ đang cài hoặc nằm trong Program Files / HKLM)
    let needs_admin = {
        #[cfg(windows)]
        {
            use crate::system_ops::read_reg_string;
            use mv_service::{query_system_service_state, SystemServiceState};
            use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

            let has_hklm =
                read_reg_string(HKEY_LOCAL_MACHINE, UNINSTALL_REG_SUBKEY, "DisplayName").is_some();
            let has_svc = query_system_service_state() != SystemServiceState::NotInstalled;
            let in_progfiles = install_dir
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("program files");
            has_hklm || has_svc || in_progfiles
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
                58,
                "Đang gỡ bỏ dịch vụ MinViewerService, tường lửa & tệp hệ thống...",
                "Removing MinViewerService, firewall rules & system files...",
            );
        }
        let spec = ElevatedTaskSpec::Uninstall {
            install_dir: install_dir.to_string_lossy().to_string(),
        };
        run_spec_with_single_uac_if_needed(&spec, is_current_process_elevated())?;
    } else if install_dir.is_dir() {
        let _ = fs::remove_dir_all(install_dir);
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
        let _ = configure_user_autostart(false, &install_dir.join("minviewer.exe"));
        delete_reg_tree(HKEY_CURRENT_USER, UNINSTALL_REG_SUBKEY);
        delete_reg_tree(HKEY_CURRENT_USER, PRODUCT_REG_SUBKEY);

        if let Some(desk) = desktop_shortcut_path() {
            let _ = fs::remove_file(desk);
        }
        if let Some(sm) = start_menu_shortcut_path() {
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

    let (width, height, title) = match app_mode {
        AppMode::Setup => (860.0, 575.0, "MinViewer — Bộ cài Cá nhân hóa"),
        AppMode::Uninstall => (780.0, 510.0, "MinViewer — Quản lý & Gỡ cài đặt"),
    };

    let window = WindowBuilder::new()
        .with_title(title)
        .with_inner_size(LogicalSize::new(width, height))
        .with_resizable(false)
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
                    .body(Cow::Borrowed(bytes))
                    .unwrap()
            } else {
                Response::builder()
                    .status(StatusCode::NOT_FOUND)
                    .header(CONTENT_TYPE, "text/plain; charset=utf-8")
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
                    std::thread::spawn(move || {
                        match execute_setup_plan_headless_or_gui(&plan, &pl, Some(&p)) {
                            Ok(summary) => {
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
                FrontendIpcCmd::LaunchInstalledApp {
                    exe_path,
                    portable,
                    portable_data_dir,
                } => {
                    let mut c = Command::new(&exe_path);
                    if let Some(dir) = Path::new(&exe_path).parent() {
                        c.current_dir(dir);
                    }
                    if portable {
                        c.arg("--portable");
                        if let Some(data_dir) = portable_data_dir {
                            c.env("MINVIEWER_DATA_DIR", data_dir);
                        }
                    }
                    let _ = c.spawn();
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
                    std::thread::spawn(move || {
                        emit_progress(
                            &p,
                            0,
                            35,
                            "Đang khôi phục lối tắt & quy tắc hệ thống...",
                            "Restoring shortcuts & system rules...",
                        );
                        let main_exe = dir.join("minviewer.exe");
                        #[cfg(windows)]
                        {
                            let desc = "MinViewer — Điều khiển Máy tính Từ xa P2P";
                            if let Some(desk) = desktop_shortcut_path() {
                                let _ = create_windows_shortcut(&desk, &main_exe, &dir, desc);
                            }
                            if let Some(sm) = start_menu_shortcut_path() {
                                let _ = create_windows_shortcut(&sm, &main_exe, &dir, desc);
                            }
                        }
                        let res = if install_service || configure_firewall {
                            let spec = ElevatedTaskSpec::Repair {
                                install_dir: dir.to_string_lossy().to_string(),
                                install_service,
                                configure_firewall,
                            };
                            run_spec_with_single_uac_if_needed(&spec, is_current_process_elevated())
                        } else {
                            Ok(())
                        };

                        match res {
                            Ok(()) => {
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
