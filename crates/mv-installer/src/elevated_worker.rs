use crate::{
    decompress_zlib_verified,
    system_ops::{
        apply_firewall_rules, cleanup_legacy_previewer_machine_artifacts,
        cleanup_stale_minviewer_scope_artifacts, create_windows_shortcut, delete_reg_tree,
        desktop_shortcut_path_for_scope, is_registered_or_default_install_dir, is_reparse_point,
        start_menu_shortcut_path_for_scope, terminate_running_app_processes_for_dir, to_wide_nul,
        validate_managed_install_dir, write_uninstall_registry, PRODUCT_REG_SUBKEY,
        UNINSTALL_REG_SUBKEY,
    },
    window_shell::ensure_real_embedded_payloads,
    EmbeddedPayloads,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use mv_service::{
    is_admin_protected_service_path, query_system_service_state, SystemServiceState,
};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path, process::Command};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ElevatedTaskSpec {
    Install {
        target_install_dir: String,
        per_machine_registry: bool,
        #[serde(default)]
        clean_hklm_uninstall: bool,
        install_service: bool,
        configure_firewall: bool,
        #[serde(default)]
        create_desktop_shortcut: bool,
        #[serde(default)]
        create_start_menu_shortcut: bool,
    },
    Repair {
        install_dir: String,
        install_service: bool,
        configure_firewall: bool,
    },
    Uninstall {
        install_dir: String,
        #[serde(default)]
        remove_machine_data: bool,
        #[serde(default)]
        deferred_temp_paths: Vec<String>,
    },
}

pub fn write_bytes_with_retry(dst: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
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

/// Xóa an toàn chỉ các tệp nhị phân do MinViewer quản lý rồi xóa thư mục cài đặt nếu đã rỗng
/// (không bao giờ gọi `remove_dir_all` tùy tiện và chặn hoàn toàn Symlink/Junction).
pub fn remove_installed_minviewer_files_safely(dir: &Path) {
    if !dir.is_dir() || is_reparse_point(dir) {
        return;
    }
    for name in ["minviewer.exe", "uninstall.exe", "minviewer.exe.old"] {
        let p = dir.join(name);
        if p.exists() && !is_reparse_point(&p) {
            let _ = fs::remove_file(&p);
        }
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.ends_with(".update.tmp"))
                .unwrap_or(false)
                && !is_reparse_point(&p)
            {
                let _ = fs::remove_file(&p);
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

/// Giải mã `ElevatedTaskSpec` truyền trực tiếp qua tham số dòng lệnh `--elevated-spec-b64`
/// (không đọc tệp JSON từ `%TEMP%`, triệt tiêu hoàn toàn cửa sổ tấn công TOCTOU trên `%TEMP%`).
pub fn run_elevated_worker_from_b64(
    encoded_spec: &str,
    payloads: Option<&EmbeddedPayloads>,
) -> Result<(), String> {
    if encoded_spec.is_empty() || encoded_spec.len() > 8192 {
        return Err("Tham số tác vụ nâng quyền vượt giới hạn an toàn.".into());
    }
    let raw = URL_SAFE_NO_PAD
        .decode(encoded_spec.as_bytes())
        .map_err(|e| format!("Giải mã tham số tác vụ nâng quyền thất bại: {e}"))?;
    let spec: ElevatedTaskSpec = serde_json::from_slice(&raw)
        .map_err(|e| format!("Định dạng tác vụ nâng quyền không hợp lệ: {e}"))?;
    execute_privileged_spec(&spec, payloads)
}

pub fn execute_privileged_spec(
    spec: &ElevatedTaskSpec,
    payloads: Option<&EmbeddedPayloads>,
) -> Result<(), String> {
    match spec {
        ElevatedTaskSpec::Install {
            target_install_dir,
            per_machine_registry,
            clean_hklm_uninstall,
            install_service,
            configure_firewall,
            create_desktop_shortcut,
            create_start_menu_shortcut,
        } => {
            ensure_real_embedded_payloads(crate::HAS_EMBEDDED_RELEASE_PAYLOADS)?;
            let pl = payloads.ok_or_else(|| {
                "Tiến trình cài đặt nâng quyền thiếu dữ liệu nhị phân nhúng nội bộ.".to_string()
            })?;

            let target_dir = validate_managed_install_dir(Path::new(target_install_dir))?;
            let dest_main = target_dir.join("minviewer.exe");
            let dest_uninst = target_dir.join("uninstall.exe");

            if *install_service
                && (!*per_machine_registry || !is_admin_protected_service_path(&dest_main))
            {
                return Err(
                    "Vì lý do bảo mật chống leo thang đặc quyền SYSTEM, Dịch vụ MinViewerService chỉ được phép cài đặt khi chọn phạm vi Toàn máy (Program Files)."
                        .into(),
                );
            }

            // Giải nén và xác thực BLAKE3 trực tiếp từ payload nhúng trong chính binary đã ký (0 tệp trung gian tại %TEMP%)
            let main_bytes = decompress_zlib_verified(pl.compressed_main_exe, pl.main_exe_blake3)?;
            let uninst_bytes =
                decompress_zlib_verified(pl.compressed_uninstall_exe, pl.uninstall_exe_blake3)?;

            // 1. Dừng dịch vụ tại chỗ (nếu giữ lại) để tránh ERROR_SERVICE_MARKED_FOR_DELETE,
            //    hoặc gỡ sạch (nếu không cài dịch vụ) trước khi ghi đè .exe
            if *install_service {
                let _ = mv_service::stop_service_for_upgrade();
            } else if query_system_service_state() != SystemServiceState::NotInstalled {
                let _ = mv_service::uninstall_service();
            }

            cleanup_legacy_previewer_machine_artifacts(&target_dir);
            terminate_running_app_processes_for_dir(Some(&target_dir));

            if *clean_hklm_uninstall && !*per_machine_registry {
                cleanup_stale_minviewer_scope_artifacts(true, &target_dir);
            }

            fs::create_dir_all(&target_dir).map_err(|e| {
                format!("Không thể tạo thư mục {}: {e}", target_dir.display())
            })?;
            if is_reparse_point(&target_dir)
                || is_reparse_point(&dest_main)
                || is_reparse_point(&dest_uninst)
            {
                return Err(
                    "Phát hiện Junction/Symlink tại thư mục hoặc tệp đích — đã hủy cài đặt vì lý do bảo mật."
                        .into(),
                );
            }

            write_bytes_with_retry(&dest_main, &main_bytes).map_err(|e| {
                format!(
                    "Không thể ghi minviewer.exe vào {}: {e}",
                    dest_main.display()
                )
            })?;
            write_bytes_with_retry(&dest_uninst, &uninst_bytes).map_err(|e| {
                format!(
                    "Không thể ghi uninstall.exe vào {}: {e}",
                    dest_uninst.display()
                )
            })?;

            #[cfg(windows)]
            if *per_machine_registry {
                let total_bytes = (main_bytes.len() + uninst_bytes.len()) as u64;
                write_uninstall_registry(true, &target_dir, total_bytes)?;

                let desc = "MinViewer — Điều khiển Máy tính Từ xa P2P";
                if *create_desktop_shortcut {
                    if let Some(desk) = desktop_shortcut_path_for_scope(true) {
                        let _ = create_windows_shortcut(&desk, &dest_main, &target_dir, desc);
                    }
                }
                if *create_start_menu_shortcut {
                    if let Some(sm) = start_menu_shortcut_path_for_scope(true) {
                        let _ = create_windows_shortcut(&sm, &dest_main, &target_dir, desc);
                    }
                }
            }

            if *configure_firewall {
                apply_firewall_rules(true, Some(&dest_main))?;
            } else {
                let _ = apply_firewall_rules(false, None);
            }

            if *install_service {
                let mut cmd = Command::new(&dest_main);
                cmd.args(["--install-service", "--no-start"]);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000);
                }
                let st = cmd
                    .status()
                    .map_err(|e| format!("Không thể khởi chạy --install-service: {e}"))?;
                if !st.success() {
                    return Err(format!(
                        "Đăng ký dịch vụ MinViewerService thất bại (mã {:?})",
                        st.code()
                    ));
                }
            }

            Ok(())
        }

        ElevatedTaskSpec::Repair {
            install_dir,
            install_service,
            configure_firewall,
        } => {
            let dir = validate_managed_install_dir(Path::new(install_dir))?;
            if !is_registered_or_default_install_dir(&dir) {
                return Err(
                    "Thư mục sửa chữa không khớp với vị trí cài đặt MinViewer đã đăng ký trên hệ thống."
                        .into(),
                );
            }
            let main_exe = dir.join("minviewer.exe");
            if !main_exe.is_file() || is_reparse_point(&main_exe) {
                return Err(format!(
                    "Không tìm thấy tệp thực thi MinViewer hợp lệ tại {}",
                    main_exe.display()
                ));
            }
            if *install_service && !is_admin_protected_service_path(&main_exe) {
                return Err(
                    "Dịch vụ MinViewerService chỉ được phép khôi phục cho bản cài đặt trong Program Files (Toàn máy)."
                        .into(),
                );
            }
            if *configure_firewall {
                apply_firewall_rules(true, Some(&main_exe))?;
            }
            if *install_service {
                let mut cmd = Command::new(&main_exe);
                cmd.args(["--install-service", "--no-start"]);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000);
                }
                let st = cmd
                    .status()
                    .map_err(|e| format!("Không thể khởi chạy --install-service: {e}"))?;
                if !st.success() {
                    return Err(format!(
                        "Khôi phục dịch vụ MinViewerService thất bại (mã {:?})",
                        st.code()
                    ));
                }
            }

            #[cfg(windows)]
            if is_admin_protected_service_path(&main_exe) {
                let desc = "MinViewer — Điều khiển Máy tính Từ xa P2P";
                if let Some(desk) = desktop_shortcut_path_for_scope(true) {
                    let _ = create_windows_shortcut(&desk, &main_exe, &dir, desc);
                }
                if let Some(sm) = start_menu_shortcut_path_for_scope(true) {
                    let _ = create_windows_shortcut(&sm, &main_exe, &dir, desc);
                }
            }
            Ok(())
        }

        ElevatedTaskSpec::Uninstall {
            install_dir,
            remove_machine_data,
            deferred_temp_paths,
        } => {
            let dir = validate_managed_install_dir(Path::new(install_dir))?;
            let looks_like_install = is_registered_or_default_install_dir(&dir)
                || dir.join("minviewer.exe").is_file()
                || dir.join("uninstall.exe").is_file();
            if !looks_like_install {
                return Err(
                    "Thư mục yêu cầu gỡ cài đặt không phải là thư mục cài đặt hợp lệ của MinViewer."
                        .into(),
                );
            }

            if query_system_service_state() != SystemServiceState::NotInstalled {
                let _ = mv_service::uninstall_service();
            }
            terminate_running_app_processes_for_dir(Some(&dir));
            let _ = apply_firewall_rules(false, None);

            #[cfg(windows)]
            {
                use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
                delete_reg_tree(HKEY_LOCAL_MACHINE, UNINSTALL_REG_SUBKEY);
                delete_reg_tree(HKEY_LOCAL_MACHINE, PRODUCT_REG_SUBKEY);
                if let Some(desk) = desktop_shortcut_path_for_scope(true) {
                    let _ = fs::remove_file(desk);
                }
                if let Some(sm) = start_menu_shortcut_path_for_scope(true) {
                    let _ = fs::remove_file(sm);
                }
                // Xóa dữ liệu máy (%PROGRAMDATA%\MinViewer) khi người dùng chọn xóa dữ liệu (P2-11)
                if *remove_machine_data {
                    if let Ok(progdata) = std::env::var("PROGRAMDATA") {
                        let pd_dir = std::path::PathBuf::from(progdata).join("MinViewer");
                        if pd_dir.is_dir() && !is_reparse_point(&pd_dir) {
                            let _ = fs::remove_dir_all(&pd_dir);
                        }
                    }
                }
                // Đăng ký MoveFileExW(MOVEFILE_DELAY_UNTIL_REBOOT) ngay trong ngữ cảnh Admin cho Maint-*.exe & WV2 cache (P2-11)
                let temp_norm = std::env::temp_dir()
                    .to_string_lossy()
                    .replace('/', "\\")
                    .trim_end_matches('\\')
                    .to_ascii_lowercase();
                for raw_p in deferred_temp_paths.iter().take(4) {
                    let cand = Path::new(raw_p);
                    if !cand.exists() || is_reparse_point(cand) {
                        continue;
                    }
                    let cand_norm = cand
                        .to_string_lossy()
                        .replace('/', "\\")
                        .to_ascii_lowercase();
                    let name = cand
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default();
                    let allowed_name = (name.starts_with("MinViewer-Maint-")
                        && name.ends_with(".exe"))
                        || name == "MinViewer-Installer-WV2"
                        || cand_norm.contains("\\minviewer-installer-wv2\\");
                    if cand_norm.starts_with(&format!("{temp_norm}\\")) && allowed_name {
                        crate::system_ops::register_deferred_temp_delete(cand);
                    }
                }
            }

            remove_installed_minviewer_files_safely(&dir);
            Ok(())
        }
    }
}

/// Nâng quyền UAC 1 lần duy nhất (`ShellExecuteExW` `"runas"`) nếu tiến trình hiện tại chưa có quyền Admin.
/// Truyền spec trực tiếp qua `--elevated-spec-b64` (không ghi tệp tạm vào `%TEMP%`) và khóa đọc độc quyền
/// (`FILE_SHARE_READ`) lên tệp thực thi đang chạy suốt thời gian nâng quyền chống đánh tráo file (TOCTOU).
#[cfg(windows)]
pub fn run_spec_with_single_uac_if_needed(
    spec: &ElevatedTaskSpec,
    already_elevated: bool,
    payloads: Option<&EmbeddedPayloads>,
) -> Result<(), String> {
    if already_elevated {
        return execute_privileged_spec(spec, payloads);
    }

    use std::{mem::size_of, os::windows::fs::OpenOptionsExt};
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{CloseHandle, WAIT_OBJECT_0},
            System::Threading::{GetExitCodeProcess, WaitForSingleObject},
            UI::{
                Shell::{
                    ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NO_CONSOLE,
                    SHELLEXECUTEINFOW,
                },
                WindowsAndMessaging::SW_HIDE,
            },
        },
    };

    const FILE_SHARE_READ_ONLY: u32 = 0x0000_0001;

    let json = serde_json::to_vec(spec).map_err(|e| e.to_string())?;
    let encoded_spec = URL_SAFE_NO_PAD.encode(&json);

    let current_exe =
        std::env::current_exe().map_err(|e| format!("Lỗi xác định đường dẫn bộ cài: {e}"))?;
    if is_reparse_point(&current_exe) {
        return Err("Từ chối nâng quyền vì tệp bộ cài là liên kết tượng trưng (Symlink).".into());
    }

    // Giữ handle FILE_SHARE_READ (không cho phép WRITE/DELETE/RENAME) lên binary suốt quá trình UAC
    let _exe_pin_guard = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ_ONLY)
        .open(&current_exe)
        .map_err(|e| format!("Không thể khóa bảo vệ tệp bộ cài trước khi nâng quyền: {e}"))?;

    let verb = to_wide_nul("runas");
    let file = to_wide_nul(&current_exe.to_string_lossy());
    let params_str = format!("--elevated-spec-b64 {encoded_spec}");
    let params = to_wide_nul(&params_str);

    unsafe {
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NO_CONSOLE,
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(params.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };

        if ShellExecuteExW(&mut sei).is_err() {
            Err("Đã hủy xác nhận quyền Administrator (UAC). Hãy chọn chế độ 'Tài khoản hiện tại' nếu bạn muốn cài không cần quyền Admin.".to_string())
        } else if sei.hProcess.is_invalid() {
            Err("Không lấy được handle tiến trình nâng quyền Administrator.".to_string())
        } else {
            let wait_res = WaitForSingleObject(sei.hProcess, 120_000);
            let mut exit_code = u32::MAX;
            let got_code = GetExitCodeProcess(sei.hProcess, &mut exit_code).is_ok();
            let _ = CloseHandle(sei.hProcess);

            if wait_res != WAIT_OBJECT_0 {
                Err("Tác vụ cấu hình hệ thống quá thời gian chờ phản hồi (120 giây).".to_string())
            } else if got_code && exit_code == 0 {
                Ok(())
            } else {
                Err(format!(
                    "Tác vụ cấu hình hệ thống với quyền Administrator thất bại (mã lỗi {exit_code})."
                ))
            }
        }
    }
}

#[cfg(not(windows))]
pub fn run_spec_with_single_uac_if_needed(
    spec: &ElevatedTaskSpec,
    _already_elevated: bool,
    payloads: Option<&EmbeddedPayloads>,
) -> Result<(), String> {
    execute_privileged_spec(spec, payloads)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64_worker_rejects_empty_oversized_or_malformed_specs() {
        assert!(run_elevated_worker_from_b64("", None).is_err());
        assert!(run_elevated_worker_from_b64(&"A".repeat(9000), None).is_err());
        assert!(run_elevated_worker_from_b64("!!!not-base64!!!", None).is_err());
        let bad_json = URL_SAFE_NO_PAD.encode(br#"{"kind":"unknown"}"#);
        assert!(run_elevated_worker_from_b64(&bad_json, None).is_err());
    }

    #[test]
    fn uninstall_spec_rejects_system_and_non_minviewer_directories() {
        let win_spec = ElevatedTaskSpec::Uninstall {
            install_dir: r"C:\Windows\System32".into(),
            remove_machine_data: false,
            deferred_temp_paths: vec![],
        };
        assert!(execute_privileged_spec(&win_spec, None).is_err());

        let temp_other = std::env::temp_dir().join(format!(
            "mv_unrelated_dir_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_other);
        fs::create_dir_all(&temp_other).unwrap();
        fs::write(temp_other.join("important.txt"), b"keep").unwrap();

        let other_spec = ElevatedTaskSpec::Uninstall {
            install_dir: temp_other.to_string_lossy().to_string(),
            remove_machine_data: false,
            deferred_temp_paths: vec![],
        };
        assert!(execute_privileged_spec(&other_spec, None).is_err());
        assert!(temp_other.join("important.txt").is_file());
        let _ = fs::remove_dir_all(&temp_other);
    }

    #[test]
    fn safe_removal_only_deletes_minviewer_binaries_and_preserves_user_files() {
        let dir = std::env::temp_dir().join(format!(
            "mv_safe_rm_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("minviewer.exe"), b"bin").unwrap();
        fs::write(dir.join("uninstall.exe"), b"uninst").unwrap();
        fs::write(dir.join("old.update.tmp"), b"tmp").unwrap();
        fs::write(dir.join("user_notes.txt"), b"precious").unwrap();

        remove_installed_minviewer_files_safely(&dir);

        assert!(!dir.join("minviewer.exe").exists());
        assert!(!dir.join("uninstall.exe").exists());
        assert!(!dir.join("old.update.tmp").exists());
        assert!(dir.join("user_notes.txt").is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn repair_spec_rejects_unregistered_path() {
        let spec = ElevatedTaskSpec::Repair {
            install_dir: r"C:\Temp\EvilMinViewer".into(),
            install_service: true,
            configure_firewall: false,
        };
        assert!(execute_privileged_spec(&spec, None).is_err());
    }
}
