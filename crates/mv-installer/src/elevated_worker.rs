use crate::{
    decompress_zlib,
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
use mv_service::{
    is_admin_protected_service_path, query_system_service_state, SystemServiceState,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::Path,
    process::Command,
};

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

fn quote_win32_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            for _ in 0..(backslashes * 2 + 1) {
                out.push('\\');
            }
            out.push('"');
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                out.push('\\');
            }
            backslashes = 0;
            out.push(ch);
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

/// Xóa an toàn chỉ các tệp nhị phân của MinViewer rồi xóa thư mục cài đặt nếu đã rỗng (không xóa nhầm dữ liệu cá nhân khác)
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

/// Thực thi phía tiến trình con đã nâng quyền Administrator (`--elevated-worker <spec_path>`)
pub fn run_elevated_worker_from_file(
    spec_path: &Path,
    payloads: Option<&EmbeddedPayloads>,
) -> Result<(), String> {
    let raw = fs::read_to_string(spec_path)
        .map_err(|e| format!("Không đọc được tệp tác vụ nâng quyền: {e}"))?;
    let spec: ElevatedTaskSpec = serde_json::from_str(&raw)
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

            // Giải nén trực tiếp từ tệp cài đặt đã ký (0 tệp trung gian tại %TEMP% -> triệt tiêu TOCTOU LPE)
            let main_bytes = decompress_zlib(pl.compressed_main_exe)?;
            let uninst_bytes = decompress_zlib(pl.compressed_uninstall_exe)?;

            // 1. Dừng dịch vụ tại chỗ (nếu giữ lại) hoặc gỡ sạch (nếu không cài dịch vụ) trước khi ghi đè .exe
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
            if is_reparse_point(&target_dir) {
                return Err("Phát hiện Junction/Symlink tại thư mục đích — đã hủy cài đặt.".into());
            }

            write_bytes_with_retry(&dest_main, &main_bytes).map_err(|e| {
                format!("Không thể ghi minviewer.exe vào {}: {e}", dest_main.display())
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

        ElevatedTaskSpec::Uninstall { install_dir } => {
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
            }

            remove_installed_minviewer_files_safely(&dir);
            Ok(())
        }
    }
}

/// Nâng quyền UAC 1 lần duy nhất (`ShellExecuteExW` `"runas"`) nếu tiến trình hiện tại chưa có quyền Admin
#[cfg(windows)]
pub fn run_spec_with_single_uac_if_needed(
    spec: &ElevatedTaskSpec,
    already_elevated: bool,
    payloads: Option<&EmbeddedPayloads>,
) -> Result<(), String> {
    if already_elevated {
        return execute_privileged_spec(spec, payloads);
    }

    use std::mem::size_of;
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

    let spec_file = std::env::temp_dir().join(format!(
        "mv_elevated_spec_{}.json",
        std::process::id()
    ));
    let json = serde_json::to_string_pretty(spec).map_err(|e| e.to_string())?;
    fs::write(&spec_file, json).map_err(|e| format!("Lỗi ghi tệp tạm nâng quyền: {e}"))?;

    let current_exe =
        std::env::current_exe().map_err(|e| format!("Lỗi xác định đường dẫn bộ cài: {e}"))?;
    let verb = to_wide_nul("runas");
    let file = to_wide_nul(&current_exe.to_string_lossy());
    let params_str = format!(
        "--elevated-worker {}",
        quote_win32_arg(&spec_file.to_string_lossy())
    );
    let params = to_wide_nul(&params_str);

    let res = unsafe {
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
    };

    let _ = fs::remove_file(&spec_file);
    res
}

#[cfg(not(windows))]
pub fn run_spec_with_single_uac_if_needed(
    spec: &ElevatedTaskSpec,
    _already_elevated: bool,
    payloads: Option<&EmbeddedPayloads>,
) -> Result<(), String> {
    execute_privileged_spec(spec, payloads)
}
