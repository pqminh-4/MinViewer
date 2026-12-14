#![cfg_attr(not(feature = "console"), windows_subsystem = "windows")]

use mv_installer::{
    elevated_worker::run_elevated_worker_from_file,
    system_ops::{
        cleanup_stale_installer_temp_artifacts, detect_existing_install, normalize_path_key,
        register_deferred_temp_delete,
    },
    window_shell::{execute_uninstall_workflow, run_gui_window, show_native_error_box},
    AppMode,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn is_path_inside_temp(target: &Path) -> bool {
    let norm_target = normalize_path_key(target);
    let norm_temp = normalize_path_key(&std::env::temp_dir());
    norm_target == norm_temp || norm_target.starts_with(&format!("{norm_temp}\\"))
}

/// Nếu `uninstall.exe` được gọi trực tiếp từ thư mục cài đặt (`$INSTDIR\uninstall.exe`),
/// tự động nhân bản sang `%TEMP%` rồi chạy từ `%TEMP%` để không khóa thư mục gốc khi xóa.
fn relaunch_from_temp_if_needed(args: &[String]) -> Option<PathBuf> {
    if let Some(pos) = args.iter().position(|a| a == "--uninstall-origin") {
        if let Some(origin) = args.get(pos + 1) {
            return Some(PathBuf::from(origin));
        }
    }

    let cur_exe = std::env::current_exe().ok()?;
    let cur_dir = cur_exe.parent()?;

    let temp_root = std::env::temp_dir();
    let in_temp = is_path_inside_temp(cur_dir);

    if !in_temp {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let temp_runner = temp_root.join(format!("MinViewer-Maint-{}-{ts}.exe", std::process::id()));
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
    if is_path_inside_temp(&cur_exe) {
        register_deferred_temp_delete(&cur_exe);
    }
}

fn main() {
    cleanup_stale_installer_temp_artifacts();
    let args: Vec<String> = std::env::args().collect();

    // 1. Tiến trình con nâng quyền Administrator chạy ngầm
    if let Some(pos) = args.iter().position(|a| a == "--elevated-worker") {
        if let Some(spec_path) = args.get(pos + 1) {
            match run_elevated_worker_from_file(&PathBuf::from(spec_path), None) {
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
        let exit_code = if let Some(dir) = resolved_dir.as_deref().filter(|d| Path::new(d).exists()) {
            let wipe_data = args.iter().any(|a| a == "--purge-data");
            match execute_uninstall_workflow(dir, wipe_data, None) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("Silent uninstall failed: {e}");
                    1
                }
            }
        } else {
            0
        };
        schedule_self_cleanup_if_in_temp();
        std::process::exit(exit_code);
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
