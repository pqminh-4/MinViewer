use crate::{SystemServiceState, SERVICE_DISPLAY_NAME, SERVICE_NAME};
use std::ffi::OsString;
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tracing::{info, warn};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0},
        Security::{
            DuplicateTokenEx, SecurityIdentification, SecurityImpersonation, SetTokenInformation,
            TokenPrimary, TokenSessionId, TOKEN_ALL_ACCESS, TOKEN_DUPLICATE, TOKEN_QUERY,
        },
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            Registry::{
                RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
                REG_VALUE_TYPE,
            },
            RemoteDesktop::WTSGetActiveConsoleSessionId,
            Threading::{
                CreateProcessAsUserW, GetExitCodeProcess, OpenProcess, OpenProcessToken,
                TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW,
                CREATE_UNICODE_ENVIRONMENT, NORMAL_PRIORITY_CLASS, PROCESS_INFORMATION,
                PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
            },
        },
        UI::{
            Shell::{
                ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NO_CONSOLE, SHELLEXECUTEINFOW,
            },
            WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL},
        },
    },
};
use windows_service::{
    define_windows_service,
    service::{
        ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode,
        ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn query_reg_sz(hkey: HKEY, value_name: &str) -> Option<String> {
    unsafe {
        let wname = to_wide_nul(value_name);
        let mut buf = [0u16; 256];
        let mut byte_len = (buf.len() * 2) as u32;
        let mut val_type = REG_VALUE_TYPE(0);
        if RegQueryValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            None,
            Some(&mut val_type),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut byte_len),
        )
        .is_err()
        {
            return None;
        }
        let u16_len = (byte_len as usize / 2).min(buf.len());
        let end = buf[..u16_len]
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(u16_len);
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

/// Đọc phiên bản Windows thực tế từ Registry (phân biệt chính xác Windows 11 khi Build >= 22000)
pub fn read_windows_os_version() -> String {
    unsafe {
        let subkey = to_wide_nul(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return "Windows".into();
        }

        let mut product =
            query_reg_sz(hkey, "ProductName").unwrap_or_else(|| "Windows".to_string());
        let build_num: u32 = query_reg_sz(hkey, "CurrentBuildNumber")
            .and_then(|b| b.parse().ok())
            .unwrap_or(0);
        let display_ver = query_reg_sz(hkey, "DisplayVersion");
        let _ = RegCloseKey(hkey);

        if build_num >= 22000 && product.contains("Windows 10") {
            product = product.replace("Windows 10", "Windows 11");
        }
        match display_ver {
            Some(dv) => format!("{product} ({dv})"),
            None => product,
        }
    }
}

/// Kiểm tra trạng thái hiện hành của dịch vụ `MinViewerService` trong Windows SCM
pub fn query_service_state() -> SystemServiceState {
    let Ok(scm) = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
    else {
        return SystemServiceState::NotInstalled;
    };
    let Ok(svc) = scm.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS) else {
        return SystemServiceState::NotInstalled;
    };
    match svc.query_status() {
        Ok(st) => match st.current_state {
            ServiceState::Running | ServiceState::StartPending => SystemServiceState::Running,
            _ => SystemServiceState::Stopped,
        },
        Err(_) => SystemServiceState::Stopped,
    }
}

/// Hiển thị hộp thoại xin quyền Administrator chuẩn của Windows (UAC RunAs)
pub fn shell_execute_runas(extra_args: &[&str], wait_completion: bool) -> Result<(), String> {
    let exe_path = std::env::current_exe()
        .map_err(|e| format!("Không xác định được đường dẫn thực thi: {e}"))?;
    let verb = to_wide_nul("runas");
    let file = to_wide_nul(&exe_path.to_string_lossy());
    let joined_args = extra_args.join(" ");
    let params = to_wide_nul(&joined_args);

    unsafe {
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: if wait_completion {
                SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NO_CONSOLE
            } else {
                0
            },
            hwnd: HWND::default(),
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: if joined_args.is_empty() {
                PCWSTR::null()
            } else {
                PCWSTR(params.as_ptr())
            },
            lpDirectory: PCWSTR::null(),
            nShow: if wait_completion {
                SW_HIDE.0
            } else {
                SW_SHOWNORMAL.0
            },
            ..Default::default()
        };

        ShellExecuteExW(&mut sei).map_err(|_| {
            "Người dùng đã hủy hộp thoại cấp quyền UAC hoặc hệ thống từ chối".to_string()
        })?;

        if wait_completion {
            if sei.hProcess.is_invalid() {
                return Err("Không lấy được handle tiến trình quản trị dịch vụ".into());
            }
            let wait_res = WaitForSingleObject(sei.hProcess, 25_000);
            let mut exit_code = u32::MAX;
            let got_code = GetExitCodeProcess(sei.hProcess, &mut exit_code).is_ok();
            let _ = CloseHandle(sei.hProcess);
            if wait_res != WAIT_OBJECT_0 {
                return Err("Tác vụ quản trị dịch vụ quá thời gian chờ phản hồi (timeout)".into());
            }
            if !got_code || exit_code != 0 {
                return Err(format!(
                    "Tác vụ quản trị dịch vụ kết thúc với mã lỗi {exit_code}"
                ));
            }
        }
    }
    Ok(())
}

/// Đăng ký và khởi chạy `MinViewerService` ở chế độ tự khởi động cùng Windows
pub fn install_and_start() -> Result<(), String> {
    let exe_path: PathBuf =
        std::env::current_exe().map_err(|e| format!("Lỗi đọc đường dẫn exe: {e}"))?;

    let manager_access = ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE;
    let scm = ServiceManager::local_computer(None::<&str>, manager_access)
        .map_err(|e| format!("Cần quyền Administrator để mở Service Manager: {e}"))?;

    let service_info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(SERVICE_DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe_path,
        launch_arguments: vec![OsString::from("--service")],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };

    let service = match scm.open_service(
        SERVICE_NAME,
        ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS,
    ) {
        Ok(existing) => {
            let _ = existing.change_config(&service_info);
            existing
        }
        Err(_) => scm
            .create_service(
                &service_info,
                ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS,
            )
            .map_err(|e| format!("Không thể tạo dịch vụ Windows: {e}"))?,
    };

    let _ = service.set_description(
        "Dịch vụ nền MinViewer hỗ trợ điều khiển từ xa xuyên hộp thoại bảo mật UAC và màn hình khóa Windows.",
    );

    if let Ok(status) = service.query_status() {
        if status.current_state != ServiceState::Running {
            service
                .start(&[] as &[&std::ffi::OsStr])
                .map_err(|e| format!("Không thể khởi chạy dịch vụ: {e}"))?;
        }
    }
    Ok(())
}

/// Dừng hoàn toàn (chờ trạng thái `Stopped` tối đa 8 giây) và xóa đăng ký `MinViewerService`
pub fn stop_and_uninstall() -> Result<(), String> {
    stop_and_uninstall_by_name(SERVICE_NAME)
}

/// Dừng và xóa đăng ký một dịch vụ Windows theo tên chỉ định
pub fn stop_and_uninstall_by_name(service_name: &str) -> Result<(), String> {
    let scm = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|e| format!("Lỗi mở Service Manager: {e}"))?;
    let svc = scm
        .open_service(
            service_name,
            ServiceAccess::STOP | ServiceAccess::DELETE | ServiceAccess::QUERY_STATUS,
        )
        .map_err(|e| format!("Dịch vụ chưa cài đặt hoặc thiếu quyền Admin: {e}"))?;

    if let Ok(st) = svc.query_status() {
        if st.current_state != ServiceState::Stopped {
            let _ = svc.stop();
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(200));
                if let Ok(cur) = svc.query_status() {
                    if cur.current_state == ServiceState::Stopped {
                        break;
                    }
                }
            }
        }
    }
    svc.delete()
        .map_err(|e| format!("Không thể gỡ dịch vụ: {e}"))?;
    Ok(())
}

define_windows_service!(ffi_service_main, minviewer_service_main);

pub fn run_service_dispatcher() -> Result<(), String> {
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
        .map_err(|e| format!("Lỗi khởi chạy Windows Service Dispatcher: {e}"))
}

fn minviewer_service_main(_arguments: Vec<OsString>) {
    let (stop_tx, stop_rx) = mpsc::channel::<()>();

    let event_handler = move |control_event| -> ServiceControlHandlerResult {
        match control_event {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                let _ = stop_tx.send(());
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    };

    let Ok(status_handle) = service_control_handler::register(SERVICE_NAME, event_handler) else {
        return;
    };

    let _ = status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Running,
        controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    });

    info!("MinViewerService đã khởi động trong Session 0, giám sát Console Session...");

    let mut active_session_id: u32 = u32::MAX;
    let mut child_proc_handle: Option<HANDLE> = None;

    loop {
        if stop_rx.recv_timeout(Duration::from_secs(2)).is_ok() {
            break;
        }

        let console_sid = unsafe { WTSGetActiveConsoleSessionId() };
        if console_sid == 0xFFFF_FFFF {
            continue;
        }

        let child_exited = match child_proc_handle {
            Some(h) => unsafe { WaitForSingleObject(h, 0).0 == 0 },
            None => true,
        };

        if console_sid != active_session_id || child_exited {
            if let Some(old_h) = child_proc_handle.take() {
                unsafe {
                    let _ = TerminateProcess(old_h, 0);
                    let _ = WaitForSingleObject(old_h, 3_000);
                    let _ = CloseHandle(old_h);
                }
            }
            match spawn_elevated_agent_in_console_session(console_sid) {
                Ok(h) => {
                    active_session_id = console_sid;
                    child_proc_handle = Some(h);
                    info!(
                        session_id = console_sid,
                        "Đã khởi chạy Agent SYSTEM vào Console Session"
                    );
                }
                Err(e) => {
                    warn!(
                        session_id = console_sid,
                        "Chưa thể khởi chạy Agent trong session: {e}"
                    );
                }
            }
        }
    }

    if let Some(h) = child_proc_handle.take() {
        unsafe {
            let _ = TerminateProcess(h, 0);
            let _ = WaitForSingleObject(h, 3_000);
            let _ = CloseHandle(h);
        }
    }

    let _ = status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    });
}

fn spawn_elevated_agent_in_console_session(session_id: u32) -> Result<HANDLE, String> {
    unsafe {
        let winlogon_pid = find_winlogon_pid_for_session(session_id)
            .ok_or_else(|| format!("Không tìm thấy winlogon.exe cho session {session_id}"))?;

        let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, winlogon_pid)
            .map_err(|e| format!("OpenProcess winlogon failed: {e}"))?;

        let mut proc_token = HANDLE::default();
        let tok_res = OpenProcessToken(
            proc_handle,
            TOKEN_DUPLICATE | TOKEN_QUERY,
            &mut proc_token,
        );
        let _ = CloseHandle(proc_handle);
        tok_res.map_err(|e| format!("OpenProcessToken winlogon failed: {e}"))?;

        let mut primary_token = HANDLE::default();
        let dup_res = DuplicateTokenEx(
            proc_token,
            TOKEN_ALL_ACCESS,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut primary_token,
        );
        let _ = CloseHandle(proc_token);
        dup_res.map_err(|e| format!("DuplicateTokenEx failed: {e}"))?;

        let _ = SetTokenInformation(
            primary_token,
            TokenSessionId,
            &session_id as *const _ as *const _,
            size_of::<u32>() as u32,
        );

        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut cmd_line = to_wide_nul(&format!("\"{}\" --elevated-agent", exe.display()));
        let mut desktop = to_wide_nul("winsta0\\default");

        let si = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: PWSTR(desktop.as_mut_ptr()),
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();

        let create_res = CreateProcessAsUserW(
            Some(primary_token),
            PCWSTR::null(),
            Some(PWSTR(cmd_line.as_mut_ptr())),
            None,
            None,
            false,
            NORMAL_PRIORITY_CLASS | CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
            None,
            PCWSTR::null(),
            &si,
            &mut pi,
        );

        let _ = CloseHandle(primary_token);
        let _ = SecurityIdentification;

        create_res.map_err(|e| format!("CreateProcessAsUserW failed: {e}"))?;
        let _ = CloseHandle(pi.hThread);
        Ok(pi.hProcess)
    }
}

unsafe fn find_winlogon_pid_for_session(target_session_id: u32) -> Option<u32> {
    let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    let mut found_pid = None;
    if Process32FirstW(snap, &mut entry).is_ok() {
        loop {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if name.eq_ignore_ascii_case("winlogon.exe") {
                let mut sid = 0u32;
                if windows::Win32::System::RemoteDesktop::ProcessIdToSessionId(
                    entry.th32ProcessID,
                    &mut sid,
                )
                .is_ok()
                    && sid == target_session_id
                {
                    found_pid = Some(entry.th32ProcessID);
                    break;
                }
            }
            if Process32NextW(snap, &mut entry).is_err() {
                break;
            }
        }
    }
    let _ = CloseHandle(snap);
    found_pid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_state_and_os_version_queries_work() {
        let st = query_service_state();
        assert!(matches!(
            st,
            SystemServiceState::NotInstalled
                | SystemServiceState::Stopped
                | SystemServiceState::Running
        ));
        let os_ver = read_windows_os_version();
        assert!(os_ver.contains("Windows"));
    }
}
