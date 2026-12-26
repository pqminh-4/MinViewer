#![cfg_attr(not(feature = "console"), windows_subsystem = "windows")]

use mv_installer::{
    elevated_worker::run_elevated_worker_from_b64,
    system_ops::default_user_install_dir,
    window_shell::{
        execute_auto_upgrade_headless, execute_setup_plan_headless_or_gui, run_gui_window,
        show_native_error_box,
    },
    AppMode, EmbeddedPayloads, SetupPlanPayload, EMBEDDED_MAIN_EXE_BLAKE3,
    EMBEDDED_UNINSTALL_EXE_BLAKE3,
};
use std::path::PathBuf;

const COMPRESSED_MAIN_EXE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/minviewer.exe.zz"));
const COMPRESSED_UNINSTALL_EXE: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/mv-uninstall.exe.zz"));

fn main() {
    let args: Vec<String> = std::env::args().collect();

    let payloads = EmbeddedPayloads {
        compressed_main_exe: COMPRESSED_MAIN_EXE,
        main_exe_blake3: EMBEDDED_MAIN_EXE_BLAKE3,
        compressed_uninstall_exe: COMPRESSED_UNINSTALL_EXE,
        uninstall_exe_blake3: EMBEDDED_UNINSTALL_EXE_BLAKE3,
    };

    // 1. Chế độ tiến trình con nâng quyền Administrator chạy ngầm
    //    (đọc spec Base64 từ CLI & giải nén/xác thực BLAKE3 trực tiếp từ payload nhúng trong chính exe đã ký)
    if let Some(pos) = args.iter().position(|a| a == "--elevated-spec-b64") {
        if let Some(encoded) = args.get(pos + 1) {
            match run_elevated_worker_from_b64(encoded, Some(&payloads)) {
                Ok(()) => std::process::exit(0),
                Err(e) => {
                    eprintln!("Elevated worker error: {e}");
                    std::process::exit(2);
                }
            }
        }
        std::process::exit(2);
    }

    // 2. Chế độ nâng cấp tự động từ bên trong ứng dụng (`--auto-upgrade [--relaunch] [--wait-pid <pid>] [--target-dir <dir>]`)
    if args.iter().any(|a| a == "--auto-upgrade") {
        let relaunch = args.iter().any(|a| a == "--relaunch");
        let wait_pid = args
            .iter()
            .position(|a| a == "--wait-pid")
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse::<u32>().ok());
        let explicit_dir = args
            .iter()
            .position(|a| a == "--target-dir")
            .and_then(|i| args.get(i + 1))
            .map(PathBuf::from);

        match execute_auto_upgrade_headless(&payloads, explicit_dir.as_deref(), wait_pid, relaunch)
        {
            Ok(_) => std::process::exit(0),
            Err(err) => {
                #[cfg(windows)]
                show_native_error_box("MinViewer Auto-Update", &err);
                #[cfg(not(windows))]
                eprintln!("MinViewer Auto-Update Error: {err}");
                std::process::exit(1);
            }
        }
    }

    // 3. Hỗ trợ cài đặt im lặng (Silent Mode: `/S` hoặc `--silent`)
    if args
        .iter()
        .any(|a| a == "--silent" || a.eq_ignore_ascii_case("/S"))
    {
        let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "MinViewer-PC".into());
        let plan = SetupPlanPayload {
            mode: "personal".into(),
            install_dir: default_user_install_dir().to_string_lossy().to_string(),
            scope: "currentUser".into(),
            device_name: hostname,
            theme: "dark".into(),
            language: "vi".into(),
            preferred_codec: "DirtyTilesJpeg".into(),
            performance_mode: None,
            install_service: false,
            configure_firewall: false,
            launch_at_startup: false,
            create_desktop_shortcut: true,
            create_start_menu_shortcut: true,
        };
        match execute_setup_plan_headless_or_gui(&plan, &payloads, None) {
            Ok(_) => std::process::exit(0),
            Err(_) => std::process::exit(1),
        }
    }

    // 4. Giao diện Setup Cá nhân hóa Không viền (Frameless Modern UI)
    if let Err(err) = run_gui_window(AppMode::Setup, None, Some(payloads)) {
        #[cfg(windows)]
        show_native_error_box("MinViewer Setup", &err);
        #[cfg(not(windows))]
        eprintln!("MinViewer Setup Error: {err}");
        std::process::exit(1);
    }
}
