use crate::{SystemServiceState, SERVICE_DISPLAY_NAME, SERVICE_NAME};
use std::ffi::OsString;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tracing::{info, warn};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL, HWND, WAIT_OBJECT_0},
        Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
            DuplicateTokenEx, GetTokenInformation, IsWellKnownSid, SecurityImpersonation,
            SetTokenInformation, TokenPrimary, TokenSessionId, TokenUser, WinLocalSystemSid,
            DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, TOKEN_ALL_ACCESS, TOKEN_DUPLICATE,
            TOKEN_QUERY, TOKEN_USER,
        },
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            Registry::{
                RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
                HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE,
                REG_VALUE_TYPE,
            },
            RemoteDesktop::{ProcessIdToSessionId, WTSGetActiveConsoleSessionId},
            Services::{
                CloseServiceHandle, OpenSCManagerW, OpenServiceW, SetServiceObjectSecurity,
                SC_MANAGER_CONNECT,
            },
            Threading::{
                CreateProcessAsUserW, GetExitCodeProcess, OpenProcess, OpenProcessToken,
                QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
                CREATE_NO_WINDOW, NORMAL_PRIORITY_CLASS, PROCESS_INFORMATION, PROCESS_NAME_FORMAT,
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
        Service, ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl,
        ServiceExitCode, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

/// SDDL bảo mật chuẩn Windows Service: giữ nguyên toàn quyền cho SYSTEM (SY) & Administrators (BA),
/// đồng thời cấp thêm quyền Bật/Tắt (`RP`/`WP`) cho người dùng tương tác cục bộ (`IU`) để ứng dụng
/// giao diện tự khởi động dịch vụ khi mở app và dừng hoàn toàn dịch vụ khi tắt app mà không hỏi UAC.
const INTERACTIVE_ON_DEMAND_SERVICE_SDDL: &str = "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWRPWPLOCRRC;;;IU)(A;;CCLCSWLOCRRC;;;SU)";
const WRITE_DAC_ACCESS: u32 = 0x0004_0000;
const NO_GUI_GRACE_PERIOD: Duration = Duration::from_secs(4);
const SERVICE_POLL_INTERVAL: Duration = Duration::from_millis(1500);

fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn normalize_win_path(p: &Path) -> String {
    let raw = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = raw.to_string_lossy().replace('/', "\\");
    s.strip_prefix(r"\\?\")
        .unwrap_or(&s)
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// Kiểm tra đường dẫn binary có nằm trong thư mục được bảo vệ chỉ cho phép Administrator ghi (`Program Files` / `Program Files (x86)`).
/// Ngăn tuyệt đối lỗ hổng leo thang đặc quyền `SYSTEM` qua việc user thường tráo đổi `minviewer.exe` ở `%LOCALAPPDATA%` hay Portable.
pub fn is_admin_protected_install_path(exe_path: &Path) -> bool {
    let norm = normalize_win_path(exe_path);
    let mut protected_roots: Vec<String> = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Ok(val) = std::env::var(var) {
            let p = normalize_win_path(Path::new(&val));
            if !p.is_empty() && !protected_roots.contains(&p) {
                protected_roots.push(p);
            }
        }
    }
    if protected_roots.is_empty() {
        protected_roots.push(r"c:\program files".into());
        protected_roots.push(r"c:\program files (x86)".into());
    }
    protected_roots
        .iter()
        .any(|root| norm.starts_with(&format!("{root}\\")))
}

/// Bật chính sách Windows `SoftwareSASGeneration = 1` (Services) nếu chưa bật để `SendSAS(FALSE)` (Ctrl+Alt+Del) hoạt động thực tế
fn ensure_software_sas_policy_enabled() {
    unsafe {
        let subkey = to_wide_nul(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System");
        let val_name = to_wide_nul("SoftwareSASGeneration");
        let mut hkey = HKEY::default();
        if RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .is_err()
        {
            return;
        }

        let mut cur_val: u32 = 0;
        let mut size = size_of::<u32>() as u32;
        let mut ty = REG_VALUE_TYPE(0);
        let has_val = RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            Some(&mut ty),
            Some(&mut cur_val as *mut u32 as *mut u8),
            Some(&mut size),
        )
        .is_ok();

        // Giá trị 1 (Services) hoặc 3 (Services + Ease of Access) đều cho phép SendSAS từ SYSTEM
        if !has_val || (cur_val != 1 && cur_val != 3) {
            let new_val: u32 = if cur_val == 2 { 3 } else { 1 };
            let _ = RegSetValueExW(
                hkey,
                PCWSTR(val_name.as_ptr()),
                Some(0),
                REG_DWORD,
                Some(&new_val.to_le_bytes()),
            );
        }
        let _ = RegCloseKey(hkey);
    }
}

fn quote_win_arg(arg: &str) -> String {
    if arg.is_empty()
        || arg
            .chars()
            .any(|c| c.is_whitespace() || c == '"')
    {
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
    } else {
        arg.to_string()
    }
}

fn parse_service_binary_exe_path(raw_cmd: &str) -> PathBuf {
    let trimmed = raw_cmd.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        if let Some(end_quote) = rest.find('"') {
            return PathBuf::from(&rest[..end_quote]);
        }
    }
    if let Some(idx) = trimmed.find(" --") {
        return PathBuf::from(trimmed[..idx].trim());
    }
    PathBuf::from(trimmed)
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
    let joined_args = extra_args
        .iter()
        .map(|a| quote_win_arg(a))
        .collect::<Vec<_>>()
        .join(" ");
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

/// Áp dụng DACL cho phép người dùng tương tác cục bộ (`IU`) bật/tắt `MinViewerService` theo vòng đời ứng dụng
fn apply_interactive_start_stop_dacl(service_name: &str) -> Result<(), String> {
    unsafe {
        let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)
            .map_err(|e| format!("Không thể mở SCM để cấp quyền DACL dịch vụ: {e}"))?;
        let wname = to_wide_nul(service_name);
        let svc_res = OpenServiceW(scm, PCWSTR(wname.as_ptr()), WRITE_DAC_ACCESS);
        let svc = match svc_res {
            Ok(h) => h,
            Err(e) => {
                let _ = CloseServiceHandle(scm);
                return Err(format!("Không thể mở dịch vụ để cập nhật DACL: {e}"));
            }
        };

        let wsddl = to_wide_nul(INTERACTIVE_ON_DEMAND_SERVICE_SDDL);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let parse_res = ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(wsddl.as_ptr()),
            1,
            &mut sd,
            None,
        );
        let set_res = match parse_res {
            Ok(()) => {
                let res = SetServiceObjectSecurity(svc, DACL_SECURITY_INFORMATION, sd);
                let _ = LocalFree(Some(HLOCAL(sd.0)));
                res.map_err(|e| format!("SetServiceObjectSecurity thất bại: {e}"))
            }
            Err(e) => Err(format!("SDDL dịch vụ không hợp lệ: {e}")),
        };

        let _ = CloseServiceHandle(svc);
        let _ = CloseServiceHandle(scm);
        set_res
    }
}

fn service_matches_current_exe(svc: &Service) -> bool {
    let Ok(cur_exe) = std::env::current_exe() else {
        return false;
    };
    let Ok(cfg) = svc.query_config() else {
        return false;
    };
    let configured_raw = cfg.executable_path.to_string_lossy();
    let configured_exe = parse_service_binary_exe_path(&configured_raw);
    normalize_win_path(&configured_exe) == normalize_win_path(&cur_exe)
}

fn query_service_pid() -> Option<u32> {
    let scm = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).ok()?;
    let svc = scm
        .open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS)
        .ok()?;
    svc.query_status()
        .ok()
        .and_then(|st| st.process_id)
        .filter(|&pid| pid != 0)
}

/// Đăng ký và khởi chạy `MinViewerService` ở chế độ chạy theo yêu cầu (On-Demand — chỉ chạy khi mở app)
pub fn install_and_start() -> Result<(), String> {
    install_service_internal(true)
}

/// Chỉ đăng ký hoặc cập nhật `MinViewerService` ở chế độ On-Demand mà không chạy ngầm sẵn
pub fn install_only() -> Result<(), String> {
    install_service_internal(false)
}

fn install_service_internal(start_after_install: bool) -> Result<(), String> {
    let exe_path: PathBuf =
        std::env::current_exe().map_err(|e| format!("Lỗi đọc đường dẫn exe: {e}"))?;

    // Bắt buộc tệp thực thi nằm trong thư mục được bảo vệ bởi Admin (Program Files) chống LPE lên SYSTEM
    if !is_admin_protected_install_path(&exe_path) {
        return Err(format!(
            "Vì lý do bảo mật chống leo thang đặc quyền SYSTEM, Dịch vụ UAC MinViewerService chỉ được phép cài đặt khi MinViewer nằm trong thư mục Program Files (All Users). Đường dẫn hiện tại không hợp lệ: {}",
            exe_path.display()
        ));
    }

    ensure_software_sas_policy_enabled();

    let manager_access = ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE;
    let scm = ServiceManager::local_computer(None::<&str>, manager_access)
        .map_err(|e| format!("Cần quyền Administrator để mở Service Manager: {e}"))?;

    let service_info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(SERVICE_DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::OnDemand,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe_path,
        launch_arguments: vec![OsString::from("--service")],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };

    let access = ServiceAccess::CHANGE_CONFIG
        | ServiceAccess::START
        | ServiceAccess::STOP
        | ServiceAccess::QUERY_STATUS;

    let service = match scm.open_service(SERVICE_NAME, access) {
        Ok(existing) => {
            existing
                .change_config(&service_info)
                .map_err(|e| format!("Không thể cập nhật cấu hình dịch vụ Windows: {e}"))?;
            existing
        }
        Err(_) => scm
            .create_service(&service_info, access)
            .map_err(|e| format!("Không thể tạo dịch vụ Windows: {e}"))?,
    };

    let _ = service.set_description(
        "Dịch vụ nền MinViewer chạy theo yêu cầu khi ứng dụng đang mở để hỗ trợ điều khiển từ xa xuyên hộp thoại UAC và màn hình khóa Windows.",
    );

    if let Err(e) = apply_interactive_start_stop_dacl(SERVICE_NAME) {
        warn!("Không thể cập nhật DACL On-Demand cho MinViewerService: {e}");
    }

    if start_after_install {
        if let Ok(status) = service.query_status() {
            if status.current_state != ServiceState::Running
                && status.current_state != ServiceState::StartPending
            {
                service
                    .start(&[] as &[&std::ffi::OsStr])
                    .map_err(|e| format!("Không thể khởi chạy dịch vụ: {e}"))?;
            }
        }
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            if let Ok(cur) = service.query_status() {
                if cur.current_state == ServiceState::Running {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(120));
        }
    } else if let Ok(status) = service.query_status() {
        if status.current_state != ServiceState::Stopped {
            let _ = service.stop();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(120));
                if let Ok(cur) = service.query_status() {
                    if cur.current_state == ServiceState::Stopped {
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Khởi chạy lại `MinViewerService` (không cần UAC nhờ DACL `IU: RPWP`) khi mở ứng dụng giao diện
pub fn start_service_if_installed() -> Result<bool, String> {
    let scm = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|e| format!("Lỗi kết nối SCM: {e}"))?;
    let svc = match scm.open_service(
        SERVICE_NAME,
        ServiceAccess::QUERY_CONFIG | ServiceAccess::QUERY_STATUS | ServiceAccess::START,
    ) {
        Ok(s) => s,
        Err(_) => return Ok(false),
    };

    if !service_matches_current_exe(&svc) {
        return Ok(false);
    }

    let mut status = svc
        .query_status()
        .map_err(|e| format!("Lỗi đọc trạng thái dịch vụ: {e}"))?;

    if status.current_state == ServiceState::StopPending {
        let wait_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < wait_deadline {
            std::thread::sleep(Duration::from_millis(100));
            if let Ok(cur) = svc.query_status() {
                status = cur;
                if status.current_state == ServiceState::Stopped {
                    break;
                }
            }
        }
    }

    if status.current_state == ServiceState::Running
        || status.current_state == ServiceState::StartPending
    {
        return Ok(false);
    }

    svc.start(&[] as &[&std::ffi::OsStr])
        .map_err(|e| format!("Không thể tự khởi chạy MinViewerService: {e}"))?;

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(cur) = svc.query_status() {
            if cur.current_state == ServiceState::Running {
                return Ok(true);
            }
        }
    }
    Ok(true)
}

/// Dừng `MinViewerService` không cần kiểm tra `current_exe` (dùng trong trình cài đặt/nâng cấp để cập nhật tệp tại chỗ mà không xóa dịch vụ).
pub fn stop_service_for_upgrade() -> Result<(), String> {
    let scm = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|e| format!("Lỗi kết nối SCM: {e}"))?;
    let svc = match scm.open_service(
        SERVICE_NAME,
        ServiceAccess::STOP | ServiceAccess::QUERY_STATUS,
    ) {
        Ok(s) => s,
        Err(_) => return Ok(()),
    };
    if let Ok(status) = svc.query_status() {
        if status.current_state != ServiceState::Stopped {
            let _ = svc.stop();
            let deadline = Instant::now() + Duration::from_secs(6);
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(120));
                if let Ok(cur) = svc.query_status() {
                    if cur.current_state == ServiceState::Stopped {
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Dừng sạch `MinViewerService` và `--elevated-agent` khi đóng cửa sổ ứng dụng cuối cùng
pub fn stop_service_if_running() -> Result<bool, String> {
    let scm = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(|e| format!("Lỗi kết nối SCM: {e}"))?;
    let svc = match scm.open_service(
        SERVICE_NAME,
        ServiceAccess::QUERY_CONFIG | ServiceAccess::QUERY_STATUS | ServiceAccess::STOP,
    ) {
        Ok(s) => s,
        Err(_) => return Ok(false),
    };

    if !service_matches_current_exe(&svc) {
        return Ok(false);
    }

    let status = svc
        .query_status()
        .map_err(|e| format!("Lỗi đọc trạng thái dịch vụ: {e}"))?;
    if status.current_state == ServiceState::Stopped {
        return Ok(false);
    }

    let _ = svc.stop();
    let deadline = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(80));
        if let Ok(cur) = svc.query_status() {
            if cur.current_state == ServiceState::Stopped {
                return Ok(true);
            }
        }
    }
    Ok(true)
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

unsafe fn query_process_image_path(pid: u32) -> Option<PathBuf> {
    let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        proc_handle,
        PROCESS_NAME_FORMAT(0),
        PWSTR(buf.as_mut_ptr()),
        &mut len,
    );
    let _ = CloseHandle(proc_handle);
    ok.ok()?;
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
}

unsafe fn is_process_local_system(pid: u32) -> bool {
    let Ok(hproc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return false;
    };
    let mut token = HANDLE::default();
    let tok_ok = OpenProcessToken(hproc, TOKEN_QUERY, &mut token).is_ok();
    let _ = CloseHandle(hproc);
    if !tok_ok {
        return false;
    }

    let mut needed = 0u32;
    let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
    let mut is_system = false;
    if needed > 0 && needed <= 4096 {
        let mut buf = vec![0u8; needed as usize];
        if GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr() as *mut _),
            needed,
            &mut needed,
        )
        .is_ok()
        {
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            if !user.User.Sid.is_invalid() {
                is_system = IsWellKnownSid(user.User.Sid, WinLocalSystemSid).as_bool();
            }
        }
    }
    let _ = CloseHandle(token);
    is_system
}

/// Tìm danh sách Session ID (khác 0) đang có tiến trình giao diện (GUI) của cùng tệp `minviewer.exe` hoạt động.
/// Tự động loại trừ `MinViewerService` (Session 0), tiến trình con `--elevated-agent` (LocalSystem / con của Service)
/// và các PID trong danh sách `exclude_pids`.
unsafe fn collect_gui_process_sessions(
    exclude_pids: &[u32],
    expected_exe_norm: &str,
    expected_exe_name: &str,
) -> Vec<u32> {
    let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
        return Vec::new();
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    let mut candidates: Vec<(u32, u32, u32)> = Vec::new();
    let mut service_pids: Vec<u32> = Vec::new();
    if let Some(svc_pid) = query_service_pid() {
        service_pids.push(svc_pid);
    }

    if Process32FirstW(snap, &mut entry).is_ok() {
        loop {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if name.eq_ignore_ascii_case(expected_exe_name) {
                let mut sid = 0u32;
                let got_sid = ProcessIdToSessionId(entry.th32ProcessID, &mut sid).is_ok();
                if got_sid && sid == 0 && !service_pids.contains(&entry.th32ProcessID) {
                    service_pids.push(entry.th32ProcessID);
                }
                if got_sid {
                    candidates.push((entry.th32ProcessID, entry.th32ParentProcessID, sid));
                }
            }
            if Process32NextW(snap, &mut entry).is_err() {
                break;
            }
        }
    }
    let _ = CloseHandle(snap);

    let mut sessions = Vec::new();
    for (pid, ppid, sid) in candidates {
        if sid == 0 || exclude_pids.contains(&pid) || service_pids.contains(&ppid) {
            continue;
        }
        if is_process_local_system(pid) {
            continue;
        }
        let Some(img_path) = query_process_image_path(pid) else {
            continue;
        };
        if normalize_win_path(&img_path) == expected_exe_norm && !sessions.contains(&sid) {
            sessions.push(sid);
        }
    }
    sessions
}

pub fn has_other_gui_instance_for_current_exe() -> bool {
    let Ok(self_exe) = std::env::current_exe() else {
        return false;
    };
    let expected_norm = normalize_win_path(&self_exe);
    let expected_name = self_exe
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "minviewer.exe".into());
    let my_pid = std::process::id();
    unsafe { !collect_gui_process_sessions(&[my_pid], &expected_norm, &expected_name).is_empty() }
}

fn terminate_agent_child(child_proc_handle: &mut Option<HANDLE>, child_agent_pid: &mut Option<u32>) {
    if let Some(h) = child_proc_handle.take() {
        unsafe {
            let _ = TerminateProcess(h, 0);
            let _ = WaitForSingleObject(h, 3_000);
            let _ = CloseHandle(h);
        }
    }
    *child_agent_pid = None;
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

    let self_pid = std::process::id();
    let self_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("minviewer.exe"));
    if !is_admin_protected_install_path(&self_exe) {
        warn!(
            exe = %self_exe.display(),
            "Từ chối chạy MinViewerService từ thư mục không được bảo vệ bởi Administrator"
        );
        let _ = status_handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: ServiceState::Stopped,
            controls_accepted: ServiceControlAccept::empty(),
            exit_code: ServiceExitCode::Win32(5),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        });
        return;
    }
    let self_exe_norm = normalize_win_path(&self_exe);
    let self_exe_name = self_exe
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "minviewer.exe".into());

    info!("MinViewerService đã khởi động (On-Demand) trong Session 0, giám sát phiên GUI MinViewer...");

    let mut active_session_id: u32 = u32::MAX;
    let mut child_proc_handle: Option<HANDLE> = None;
    let mut child_agent_pid: Option<u32> = None;
    let mut missing_gui_since: Option<Instant> = None;
    let mut last_agent_spawn: Option<Instant> = None;
    let mut first_tick = true;

    loop {
        if first_tick {
            first_tick = false;
            if stop_rx.try_recv().is_ok() {
                break;
            }
        } else if stop_rx.recv_timeout(SERVICE_POLL_INTERVAL).is_ok() {
            break;
        }

        let mut exclude = vec![self_pid];
        if let Some(cpid) = child_agent_pid {
            exclude.push(cpid);
        }
        let gui_sessions =
            unsafe { collect_gui_process_sessions(&exclude, &self_exe_norm, &self_exe_name) };

        if gui_sessions.is_empty() {
            // Không còn bất kỳ cửa sổ GUI MinViewer nào đang mở: dừng ngay --elevated-agent
            if child_proc_handle.is_some() {
                info!("Không còn tiến trình GUI MinViewer — dừng tiến trình nền --elevated-agent");
                terminate_agent_child(&mut child_proc_handle, &mut child_agent_pid);
                active_session_id = u32::MAX;
            }
            let since = missing_gui_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= NO_GUI_GRACE_PERIOD {
                info!(
                    "Ứng dụng MinViewer đã đóng hoàn toàn — tự động dừng MinViewerService để giải phóng tài nguyên"
                );
                break;
            }
            continue;
        }

        missing_gui_since = None;

        let console_sid = unsafe { WTSGetActiveConsoleSessionId() };
        if console_sid == 0xFFFF_FFFF || !gui_sessions.contains(&console_sid) {
            // Phiên Console hiện tại không chạy GUI MinViewer -> không giữ --elevated-agent thừa
            if child_proc_handle.is_some() {
                terminate_agent_child(&mut child_proc_handle, &mut child_agent_pid);
                active_session_id = u32::MAX;
            }
            continue;
        }

        let child_exited = match child_proc_handle {
            Some(h) => unsafe { WaitForSingleObject(h, 0).0 == 0 },
            None => true,
        };

        if console_sid != active_session_id || child_exited {
            let in_crash_backoff = child_exited
                && console_sid == active_session_id
                && last_agent_spawn
                    .map(|t| t.elapsed() < Duration::from_secs(2))
                    .unwrap_or(false);
            if in_crash_backoff {
                continue;
            }
            terminate_agent_child(&mut child_proc_handle, &mut child_agent_pid);
            last_agent_spawn = Some(Instant::now());
            match spawn_elevated_agent_in_console_session(console_sid) {
                Ok((h, pid)) => {
                    active_session_id = console_sid;
                    child_proc_handle = Some(h);
                    child_agent_pid = Some(pid);
                    info!(
                        session_id = console_sid,
                        agent_pid = pid,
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

    terminate_agent_child(&mut child_proc_handle, &mut child_agent_pid);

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

fn spawn_elevated_agent_in_console_session(session_id: u32) -> Result<(HANDLE, u32), String> {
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
            NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW,
            None,
            PCWSTR::null(),
            &si,
            &mut pi,
        );

        let _ = CloseHandle(primary_token);

        create_res.map_err(|e| format!("CreateProcessAsUserW failed: {e}"))?;
        let _ = CloseHandle(pi.hThread);
        Ok((pi.hProcess, pi.dwProcessId))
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
                if ProcessIdToSessionId(entry.th32ProcessID, &mut sid).is_ok()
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

    #[test]
    fn parse_service_binary_exe_path_handles_quoted_and_unquoted_commands() {
        assert_eq!(
            parse_service_binary_exe_path(
                r#""C:\Program Files\MinViewer\minviewer.exe" --service"#
            ),
            PathBuf::from(r"C:\Program Files\MinViewer\minviewer.exe")
        );
        assert_eq!(
            parse_service_binary_exe_path(
                r"C:\Users\daoba\AppData\Local\Programs\MinViewer\minviewer.exe --service"
            ),
            PathBuf::from(r"C:\Users\daoba\AppData\Local\Programs\MinViewer\minviewer.exe")
        );
    }

    #[test]
    fn interactive_on_demand_service_sddl_is_valid() {
        let wsddl = to_wide_nul(INTERACTIVE_ON_DEMAND_SERVICE_SDDL);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let res = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wsddl.as_ptr()),
                1,
                &mut sd,
                None,
            )
        };
        assert!(res.is_ok(), "SDDL must parse cleanly on Windows");
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
    }

    #[test]
    fn admin_protected_service_path_blocks_user_writable_locations() {
        assert!(is_admin_protected_install_path(Path::new(
            r"C:\Program Files\MinViewer\minviewer.exe"
        )));
        assert!(!is_admin_protected_install_path(Path::new(
            r"C:\Users\Alice\AppData\Local\Programs\MinViewer\minviewer.exe"
        )));
        assert!(!is_admin_protected_install_path(Path::new(
            r"C:\Temp\MinViewer_Portable.exe"
        )));
    }
}
