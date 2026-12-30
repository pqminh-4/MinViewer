#![cfg_attr(not(feature = "console"), windows_subsystem = "windows")]

use mv_installer::{
    elevated_worker::run_elevated_worker_from_b64,
    system_ops::{
        cleanup_stale_installer_temp_artifacts, detect_existing_install, is_reparse_point,
        normalize_path_key, register_deferred_temp_delete,
    },
    window_shell::{execute_uninstall_workflow, run_gui_window, show_native_error_box},
    AppMode,
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

fn is_path_inside_temp(target: &Path) -> bool {
    let norm_target = normalize_path_key(target);
    let norm_temp = normalize_path_key(&std::env::temp_dir());
    norm_target == norm_temp || norm_target.starts_with(&format!("{norm_temp}\\"))
}

fn generate_unpredictable_maint_suffix(attempt: u32, cur_exe: &Path) -> String {
    let mut hasher = blake3::Hasher::new();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let stack_addr = (&attempt as *const u32) as usize;
    hasher.update(&std::process::id().to_le_bytes());
    hasher.update(&nanos.to_le_bytes());
    hasher.update(&attempt.to_le_bytes());
    hasher.update(&stack_addr.to_le_bytes());
    hasher.update(cur_exe.to_string_lossy().as_bytes());
    hasher.update(&Instant::now().elapsed().as_nanos().to_le_bytes());
    let hex = hasher.finalize().to_hex();
    hex[..16].to_string()
}

/// Nếu `uninstall.exe` được gọi trực tiếp từ thư mục cài đặt (`$INSTDIR\uninstall.exe`),
/// tự động nhân bản sang tệp duy nhất khó đoán tại `%TEMP%` bằng `create_new(true)` (O_EXCL)
/// và xác thực toàn vẹn BLAKE3 trước khi chạy để không khóa thư mục gốc và chống đánh tráo `%TEMP%`.
fn relaunch_from_temp_if_needed(args: &[String]) -> Option<PathBuf> {
    if let Some(pos) = args.iter().position(|a| a == "--uninstall-origin") {
        if let Some(origin) = args.get(pos + 1) {
            return Some(PathBuf::from(origin));
        }
    }

    let cur_exe = std::env::current_exe().ok()?;
    if is_reparse_point(&cur_exe) {
        return None;
    }
    let cur_dir = cur_exe.parent()?;

    let temp_root = std::env::temp_dir();
    if is_path_inside_temp(cur_dir) {
        return None;
    }

    let src_bytes = fs::read(&cur_exe).ok()?;
    let src_hash = blake3::hash(&src_bytes);

    for attempt in 0..8u32 {
        let suffix = generate_unpredictable_maint_suffix(attempt, &cur_exe);
        let temp_runner = temp_root.join(format!(
            "MinViewer-Maint-{}-{suffix}.exe",
            std::process::id()
        ));

        let Ok(mut file) = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_runner)
        else {
            continue;
        };

        if file.write_all(&src_bytes).is_err() || file.sync_all().is_err() {
            drop(file);
            let _ = fs::remove_file(&temp_runner);
            continue;
        }
        drop(file);

        if is_reparse_point(&temp_runner) {
            let _ = fs::remove_file(&temp_runner);
            continue;
        }

        let verified = fs::read(&temp_runner)
            .map(|written| blake3::hash(&written) == src_hash)
            .unwrap_or(false);
        if !verified {
            let _ = fs::remove_file(&temp_runner);
            continue;
        }

        let mut cmd = Command::new(&temp_runner);
        cmd.arg("--uninstall-origin")
            .arg(cur_dir.to_string_lossy().to_string());
        for extra in args.iter().skip(1) {
            cmd.arg(extra);
        }
        if cmd.spawn().is_ok() {
            std::process::exit(0);
        }
        let _ = fs::remove_file(&temp_runner);
        break;
    }

    Some(cur_dir.to_path_buf())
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
    let args: Vec<String> = std::env::args().collect();

    // 1. Tiến trình con nâng quyền Administrator chạy ngầm (tuyệt đối KHÔNG dọn %TEMP% của user thường trước nhánh này — P2-12)
    if let Some(pos) = args.iter().position(|a| a == "--elevated-spec-b64") {
        if let Some(encoded) = args.get(pos + 1) {
            match run_elevated_worker_from_b64(encoded, None) {
                Ok(()) => std::process::exit(0),
                Err(e) => {
                    eprintln!("Elevated uninstall worker error: {e}");
                    std::process::exit(2);
                }
            }
        }
        std::process::exit(2);
    }

    cleanup_stale_installer_temp_artifacts();
    let origin_dir = relaunch_from_temp_if_needed(&args);

    // 2. Chế độ gỡ cài đặt im lặng (`--silent` hoặc `/S`)
    if args
        .iter()
        .any(|a| a == "--silent" || a.eq_ignore_ascii_case("/S"))
    {
        let resolved_dir = origin_dir.or_else(|| detect_existing_install(None).0.map(PathBuf::from));
        let exit_code = if let Some(dir) = resolved_dir.as_deref().filter(|d| Path::new(d).exists())
        {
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
