use crate::system_ops::{
    apply_firewall_rules, cleanup_legacy_previewer_machine_artifacts,
    cleanup_stale_minviewer_scope_artifacts, delete_reg_tree, terminate_running_app_processes,
    to_wide_nul, write_uninstall_registry, PRODUCT_REG_SUBKEY, UNINSTALL_REG_SUBKEY,
};
use mv_service::{query_system_service_state, SystemServiceState};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ElevatedTaskSpec {
    Install {
        staged_main_exe: String,
        staged_uninstall_exe: String,
        target_install_dir: String,
        per_machine_registry: bool,
        #[serde(default)]
        clean_hklm_uninstall: bool,
        install_service: bool,
        configure_firewall: bool,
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

fn copy_file_with_retry(src: &Path, dst: &Path) -> Result<u64, std::io::Error> {
    let mut last_err = None;
    for attempt in 0..8 {
        match fs::copy(src, dst) {
            Ok(n) => return Ok(n),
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

/// Thực thi phía tiến trình con đã nâng quyền Administrator (`--elevated-worker <spec_path>`)
pub fn run_elevated_worker_from_file(spec_path: &Path) -> Result<(), String> {
    let raw = fs::read_to_string(spec_path)
        .map_err(|e| format!("Không đọc được tệp tác vụ nâng quyền: {e}"))?;
    let spec: ElevatedTaskSpec = serde_json::from_str(&raw)
        .map_err(|e| format!("Định dạng tác vụ nâng quyền không hợp lệ: {e}"))?;
    execute_privileged_spec(&spec)
}

pub fn execute_privileged_spec(spec: &ElevatedTaskSpec) -> Result<(), String> {
    match spec {
        ElevatedTaskSpec::Install {
            staged_main_exe,
            staged_uninstall_exe,
            target_install_dir,
            per_machine_registry,
            clean_hklm_uninstall,
            install_service,
            configure_firewall,
        } => {
            let target_dir = PathBuf::from(target_install_dir);

            // 1. Bắt buộc dừng & gỡ MinViewerService TRƯỚC khi quét đóng tiến trình để dịch vụ không tự bật lại --elevated-agent
            if query_system_service_state() != SystemServiceState::NotInstalled {
                let _ = mv_service::uninstall_service();
            }
            cleanup_legacy_previewer_machine_artifacts(&target_dir);
            terminate_running_app_processes();

            if *clean_hklm_uninstall && !*per_machine_registry {
                cleanup_stale_minviewer_scope_artifacts(true, &target_dir);
            }

            fs::create_dir_all(&target_dir).map_err(|e| {
                format!("Không thể tạo thư mục {}: {e}", target_dir.display())
            })?;

            let dest_main = target_dir.join("minviewer.exe");
            let dest_uninst = target_dir.join("uninstall.exe");

            if Path::new(staged_main_exe) != dest_main {
                copy_file_with_retry(Path::new(staged_main_exe), &dest_main).map_err(|e| {
                    format!("Không thể sao chép minviewer.exe vào {}: {e}", dest_main.display())
                })?;
            }
            if Path::new(staged_uninstall_exe) != dest_uninst {
                copy_file_with_retry(Path::new(staged_uninstall_exe), &dest_uninst).map_err(|e| {
                    format!(
                        "Không thể sao chép uninstall.exe vào {}: {e}",
                        dest_uninst.display()
                    )
                })?;
            }

            #[cfg(windows)]
            if *per_machine_registry {
                let total_bytes = fs::metadata(&dest_main).map(|m| m.len()).unwrap_or(0)
                    + fs::metadata(&dest_uninst).map(|m| m.len()).unwrap_or(0);
                write_uninstall_registry(true, &target_dir, total_bytes)?;
            }

            if *configure_firewall {
                apply_firewall_rules(true, Some(&dest_main))?;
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
            let dir = PathBuf::from(install_dir);
            let main_exe = dir.join("minviewer.exe");
            if !main_exe.is_file() {
                return Err(format!(
                    "Không tìm thấy tệp thực thi MinViewer tại {}",
                    main_exe.display()
                ));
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
            Ok(())
        }

        ElevatedTaskSpec::Uninstall { install_dir } => {
            if query_system_service_state() != SystemServiceState::NotInstalled {
                let _ = mv_service::uninstall_service();
            }
            terminate_running_app_processes();
            let _ = apply_firewall_rules(false, None);

            #[cfg(windows)]
            {
                use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
                delete_reg_tree(HKEY_LOCAL_MACHINE, UNINSTALL_REG_SUBKEY);
                delete_reg_tree(HKEY_LOCAL_MACHINE, PRODUCT_REG_SUBKEY);
            }

            let dir = PathBuf::from(install_dir);
            if dir.is_dir() {
                let _ = fs::remove_dir_all(&dir);
            }
            Ok(())
        }
    }
}

/// Nâng quyền UAC 1 lần duy nhất (`ShellExecuteExW` `"runas"`) nếu tiến trình hiện tại chưa có quyền Admin
#[cfg(windows)]
pub fn run_spec_with_single_uac_if_needed(
    spec: &ElevatedTaskSpec,
    already_elevated: bool,
) -> Result<(), String> {
    if already_elevated {
        return execute_privileged_spec(spec);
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
    let params_str = format!("--elevated-worker \"{}\"", spec_file.display());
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
