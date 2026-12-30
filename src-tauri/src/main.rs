// Ẩn cửa sổ Console đen khi chạy trực tiếp file .exe trên Windows
#![cfg_attr(not(feature = "console"), windows_subsystem = "windows")]

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // 1. Chế độ Windows Service chạy ở Session 0 (NT AUTHORITY\SYSTEM) — 100% Headless, không dùng WebView2
    if args.iter().any(|a| a == "--service") {
        if let Err(e) = mv_service::run_service_daemon_if_requested() {
            eprintln!("MinViewerService error: {e}");
            std::process::exit(1);
        }
        return;
    }

    // 2. Chế độ Elevated Agent chạy ngầm trong Console Session hỗ trợ UAC & Màn hình khóa — 100% Headless, KHÔNG khởi tạo Tauri/WebView2!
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

    // 5. Chế độ Chạy ngay không cài đặt (Portable / QuickSupport): lưu trữ cấu hình biệt lập nếu chưa chỉ định thư mục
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
        // SAFETY: gọi một lần duy nhất trên luồng chính trước khi khởi tạo Tokio / Tauri threads
        unsafe {
            std::env::set_var("MINVIEWER_DATA_DIR", portable_dir);
        }
    }

    // 5.5 Chờ tiến trình cũ thoát hẳn nếu được khởi chạy lại sau tự nâng cấp Portable (`--wait-pid <pid>`)
    if let Some(pid) = parse_wait_pid_arg(&args) {
        wait_for_previous_process_exit(pid, 8_000);
    }

    // 6. Dọn dẹp tệp sao lưu `.old` (sau khi bản Portable tự nâng cấp) và bộ cài tạm cũ
    mv_updater::cleanup_updater_artifacts_on_startup();

    // 7. Phòng vệ đa lớp cho chế độ Giao diện (GUI): nếu biến môi trường của máy trỏ vào `systemprofile`
    // (không cho phép sandbox của Edge WebView2 ghi dữ liệu), tự động chuyển sang thư mục ProgramData hợp lệ.
    ensure_writable_webview2_data_dir();

    let startup_opts = minviewer_lib::StartupOptions {
        autostart: args.iter().any(|a| a == "--autostart"),
        start_minimized: args.iter().any(|a| a == "--minimized" || a == "--tray"),
        replace_instance: args.iter().any(|a| a == "--replace-instance"),
        portable_flag: args.iter().any(|a| a == "--portable"),
    };

    minviewer_lib::run(startup_opts);
}

fn ensure_writable_webview2_data_dir() {
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_some() {
        return;
    }
    let local_app_data = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let is_system_profile = local_app_data.is_empty()
        || local_app_data
            .to_ascii_lowercase()
            .contains("systemprofile");

    if is_system_profile {
        let fallback: PathBuf = std::env::var("PROGRAMDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("MinViewer")
            .join("WebView2Data");
        let _ = std::fs::create_dir_all(&fallback);
        // SAFETY: gọi một lần duy nhất trên luồng chính trước khi khởi tạo Tokio / Tauri threads
        unsafe {
            std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", fallback);
        }
    }
}

fn parse_wait_pid_arg(args: &[String]) -> Option<u32> {
    args.iter()
        .position(|a| a == "--wait-pid")
        .and_then(|idx| args.get(idx + 1))
        .and_then(|raw| raw.parse::<u32>().ok())
        .filter(|&pid| pid > 0 && pid != std::process::id())
}

#[cfg(windows)]
fn wait_for_previous_process_exit(pid: u32, timeout_ms: u32) {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(handle, timeout_ms);
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(not(windows))]
fn wait_for_previous_process_exit(_pid: u32, _timeout_ms: u32) {}
