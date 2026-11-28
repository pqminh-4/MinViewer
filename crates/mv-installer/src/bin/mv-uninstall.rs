#![cfg_attr(not(feature = "console"), windows_subsystem = "windows")]

use mv_installer::{
    elevated_worker::run_elevated_worker_from_file,
    system_ops::detect_existing_install,
    window_shell::{execute_uninstall_workflow, run_gui_window, show_native_error_box},
    AppMode,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Nếu `uninstall.exe` được gọi trực tiếp từ thư mục cài đặt (`$INSTDIR\uninstall.exe`),
/// tự động nhân bản sang `%TEMP%` rồi chạy từ `%TEMP%` để không khóa thư mục gốc khi xóa.
fn relaunch_from_temp_if_needed(args: &[String]) -> Option<PathBuf> {
    if let Some(pos) = args.iter().position(|a| a == "--uninstall-origin") {
        if let Some(origin) = args.get(pos + 1) {
            return Some(PathBuf::from(origin));
        }
    }

    let Ok(cur_exe) = std::env::current_exe() else {
        return None;
    };
    let Some(cur_dir) = cur_exe.parent() else {
        return None;
    };

    let temp_root = std::env::temp_dir();
    let in_temp = cur_dir
        .to_string_lossy()
        .to_ascii_lowercase()
        .starts_with(&temp_root.to_string_lossy().to_ascii_lowercase());

    if !in_temp && cur_dir.join("minviewer.exe").exists() {
        let temp_runner = temp_root.join(format!("MinViewer-Maint-{}.exe", std::process::id()));
        if fs::copy(&cur_exe, &temp_runner).is_ok() {
            let mut cmd = Command::new(&temp_runner);
            cmd.arg("--uninstall-origin")
                .arg(cur_dir.to_string_lossy().to_string());
            for extra in args.iter().skip(1) {
                cmd.arg(extra);
            }
            if cmd.spawn().is_ok() {
                std::process::exit(0);
            }
        }
        return Some(cur_dir.to_path_buf());
    }

    None
}

fn schedule_self_cleanup_if_in_temp() {
    let Ok(cur_exe) = std::env::current_exe() else {
        return;
    };
    let temp_root = std::env::temp_dir();
    if cur_exe
        .to_string_lossy()
        .to_ascii_lowercase()
        .starts_with(&temp_root.to_string_lossy().to_ascii_lowercase())
    {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x08000000;
            let script = format!(
                "ping 127.0.0.1 -n 2 > nul & del /f /q \"{}\"",
                cur_exe.display()
            );
            let _ = Command::new("cmd")
                .args(["/C", &script])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // 1. Tiến trình con nâng quyền Administrator chạy ngầm
    if let Some(pos) = args.iter().position(|a| a == "--elevated-worker") {
        if let Some(spec_path) = args.get(pos + 1) {
            match run_elevated_worker_from_file(&PathBuf::from(spec_path)) {
                Ok(()) => std::process::exit(0),
                Err(e) => {
                    eprintln!("Elevated uninstall worker error: {e}");
                    std::process::exit(2);
                }
            }
        }
        std::process::exit(2);
    }

    let origin_dir = relaunch_from_temp_if_needed(&args);

    // 2. Chế độ gỡ cài đặt im lặng (`--silent` hoặc `/S`)
    if args.iter().any(|a| a == "--silent" || a.eq_ignore_ascii_case("/S")) {
        let resolved_dir = origin_dir.or_else(|| {
            detect_existing_install(None)
                .0
                .map(PathBuf::from)
        });
        if let Some(dir) = resolved_dir.as_deref().filter(|d| Path::new(d).exists()) {
            let wipe_data = args.iter().any(|a| a == "--purge-data");
            let _ = execute_uninstall_workflow(dir, wipe_data, None);
        }
        schedule_self_cleanup_if_in_temp();
        std::process::exit(0);
    }

    // 3. Giao diện Quản lý, Sửa chữa & Gỡ cài đặt Hiện đại Không viền
    let gui_res = run_gui_window(AppMode::Uninstall, origin_dir, None);
    schedule_self_cleanup_if_in_temp();

    if let Err(err) = gui_res {
        #[cfg(windows)]
        show_native_error_box("MinViewer Uninstaller", &err);
        #[cfg(not(windows))]
        eprintln!("MinViewer Uninstall Error: {err}");
        std::process::exit(1);
    }
}
