// Ẩn cửa sổ Console đen khi chạy trực tiếp file .exe trên Windows
#![cfg_attr(not(feature = "console"), windows_subsystem = "windows")]

mod app;
mod session_view;
mod tray;

use mv_core::{
    app_data_dir,
    single_instance::{acquire_or_wake_existing, InstanceAcquireResult},
    AppSharedState, StartupOptions,
};
use std::sync::Arc;
use tracing::info;

#[cfg(windows)]
fn wait_for_parent_pid_exit(pid: u32, timeout_ms: u32) {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };
    if pid == 0 || pid == std::process::id() {
        return;
    }
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(h, timeout_ms);
            let _ = CloseHandle(h);
        }
    }
}

#[cfg(not(windows))]
fn wait_for_parent_pid_exit(_pid: u32, _timeout_ms: u32) {}

#[cfg(windows)]
fn show_fatal_error_dialog(title: &str, message: &str) {
    use windows::{
        core::PCWSTR,
        Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK},
    };
    let wt: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let wm: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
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
fn show_fatal_error_dialog(title: &str, message: &str) {
    eprintln!("{title}: {message}");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // 0. Headless Smoke Test (CI & Packaging verification)
    if args.iter().any(|a| a == "--smoke-test") {
        use minstudio_ui::{AppId, LayoutPreset, StudioTheme, ThemeMode};

        let preset = LayoutPreset::default_for_app(AppId::MinViewer);
        assert_eq!(
            preset,
            LayoutPreset::ProWorkstation,
            "MinViewer must lock to MinDesign v3.2 Option 3 — Pro Workstation"
        );
        for mode in ThemeMode::ALL {
            let t = StudioTheme::new(AppId::MinViewer, mode, None);
            assert_eq!(t.palette.app, AppId::MinViewer);
        }
        assert!(
            tray::decode_embedded_icon_rgba().is_ok(),
            "Embedded MinViewer icon failed to decode"
        );
        println!(
            "minviewer v{} smoke-test OK: AppId::MinViewer (Telemetry Cyan) x 5 modes · MinDesign v3.2 Option 3 ({}) + {} embedded fonts + Pure Rust Iced 0.14.",
            env!("CARGO_PKG_VERSION"),
            preset.label_en(),
            minstudio_ui::fonts::ALL_FONT_BYTES.len()
        );
        return;
    }

    // 1. Chế độ Windows Service chạy ở Session 0 (NT AUTHORITY\SYSTEM) — 100% Headless
    if args.iter().any(|a| a == "--service") {
        if let Err(e) = mv_service::run_service_daemon_if_requested() {
            eprintln!("MinViewerService error: {e}");
            std::process::exit(1);
        }
        return;
    }

    // 2. Chế độ Elevated Agent chạy ngầm trong Console Session hỗ trợ UAC & Màn hình khóa — 100% Headless
    if args.iter().any(|a| a == "--elevated-agent") {
        if let Err(e) = mv_service::run_headless_elevated_agent() {
            eprintln!("MinViewer Elevated Agent error: {e}");
            std::process::exit(1);
        }
        return;
    }

    // 3. Lệnh đăng ký dịch vụ (chạy ngắn hạn qua UAC RunAs rồi thoát ngay)
    if args.iter().any(|a| a == "--install-service") {
        let no_start = args.iter().any(|a| a == "--no-start");
        let res = if no_start {
            mv_service::install_service_only()
        } else {
            mv_service::install_and_start_service()
        };
        match res {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("Install service failed: {e}");
                std::process::exit(2);
            }
        }
    }

    // 4. Lệnh gỡ dịch vụ (chạy ngắn hạn qua UAC RunAs rồi thoát ngay)
    if args.iter().any(|a| a == "--uninstall-service") {
        match mv_service::uninstall_service() {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("Uninstall service failed: {e}");
                std::process::exit(3);
            }
        }
    }

    // 5. Chế độ Chạy ngay không cài đặt (Portable / QuickSupport)
    if args.iter().any(|a| a == "--portable") && std::env::var_os("MINVIEWER_DATA_DIR").is_none() {
        let portable_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|p| p.join("MinViewer-Portable-Data")))
            .filter(|dir| std::fs::create_dir_all(dir).is_ok())
            .unwrap_or_else(|| {
                let tmp = std::env::temp_dir()
                    .join("MinViewer-Portable")
                    .join("Data");
                let _ = std::fs::create_dir_all(&tmp);
                tmp
            });
        // SAFETY: gọi một lần duy nhất trên luồng chính trước khi khởi tạo Tokio / Iced threads
        unsafe {
            std::env::set_var("MINVIEWER_DATA_DIR", portable_dir);
        }
    }

    // 5b. Chờ tiến trình Portable cũ thoát hẳn sau tự nâng cấp (`--wait-pid <pid>`)
    if let Some(wait_pid) = args
        .iter()
        .position(|a| a == "--wait-pid")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse::<u32>().ok())
    {
        wait_for_parent_pid_exit(wait_pid, 6000);
    }

    // 6. Dọn dẹp tệp sao lưu `.old` và bộ cài tạm cũ
    mv_updater::cleanup_updater_artifacts_on_startup();

    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                "info,mainline=error,iroh=error,noq=error,netwatch=error,portmapper=error".into()
            }),
        )
        .try_init();

    let startup_opts = StartupOptions {
        autostart: args.iter().any(|a| a == "--autostart"),
        start_minimized: args.iter().any(|a| a == "--minimized" || a == "--tray"),
        replace_instance: args.iter().any(|a| a == "--replace-instance"),
        portable_flag: args.iter().any(|a| a == "--portable"),
    };

    // 7. Bảo vệ Đơn tiến trình (Single-Instance)
    let silent_launch = startup_opts.autostart || startup_opts.start_minimized;
    let instance_guard = match acquire_or_wake_existing(
        &app_data_dir(),
        silent_launch,
        startup_opts.replace_instance,
    ) {
        InstanceAcquireResult::Primary(guard) => guard,
        InstanceAcquireResult::SecondaryExit => {
            info!("Phát hiện phiên MinViewer đang hoạt động — đã gửi tín hiệu đánh thức cửa sổ chính");
            return;
        }
    };

    let state = Arc::new(AppSharedState::new(startup_opts));
    *state.single_instance_guard.lock() = Some(instance_guard);

    // Chế độ Máy yếu (`low_spec`): ưu tiên backend CPU `tiny-skia` siêu nhẹ nếu chưa ép ICED_BACKEND
    if state.settings.read().performance_mode == "low_spec"
        && std::env::var_os("ICED_BACKEND").is_none()
    {
        unsafe {
            std::env::set_var("ICED_BACKEND", "tiny-skia");
        }
    }

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("mv-tokio")
            .build()
            .expect("create tokio runtime"),
    );

    if let Err(e) = app::run_iced_app(state.clone(), rt.clone()) {
        eprintln!("MinViewer Iced GUI error: {e}");
        show_fatal_error_dialog("MinViewer — Lỗi khởi động", &e);
    }

    state.shutdown_runtime(&rt);
}
