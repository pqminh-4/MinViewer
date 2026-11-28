pub mod agent_ipc;
#[cfg(windows)]
pub mod windows_svc;

pub use agent_ipc::{
    run_headless_elevated_agent, AgentIpcRequest, AgentIpcResponse, BlockingAgentClient,
    ElevatedAgentClient,
};

use serde::{Deserialize, Serialize};

pub const SERVICE_NAME: &str = "MinViewerService";
pub const SERVICE_DISPLAY_NAME: &str = "MinViewer Remote Control System Service";
pub const LEGACY_SERVICE_NAME: &str = "PreViewerService";

/// Trạng thái cài đặt & vận hành của Dịch vụ Hệ thống Windows (hỗ trợ UAC & Màn hình khóa)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SystemServiceState {
    NotInstalled,
    Stopped,
    Running,
    UnsupportedPlatform,
}

/// Đọc tên phiên bản hệ điều hành thực tế (phân biệt chính xác Windows 10 và Windows 11 theo Build Number)
pub fn detect_os_version_string() -> String {
    #[cfg(windows)]
    {
        windows_svc::read_windows_os_version()
    }
    #[cfg(not(windows))]
    {
        std::env::consts::OS.to_string()
    }
}

/// Kiểm tra trạng thái hiện tại của `MinViewerService`
pub fn query_system_service_state() -> SystemServiceState {
    #[cfg(windows)]
    {
        windows_svc::query_service_state()
    }
    #[cfg(not(windows))]
    {
        SystemServiceState::UnsupportedPlatform
    }
}

/// Khởi chạy lại ứng dụng với hộp thoại xin cấp quyền Administrator (UAC RunAs) không chờ kết thúc
pub fn relaunch_as_administrator(extra_args: &[&str]) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows_svc::shell_execute_runas(extra_args, false)
    }
    #[cfg(not(windows))]
    {
        let _ = extra_args;
        Err("Chỉ hỗ trợ nâng quyền UAC trên Windows".into())
    }
}

/// Thực thi lệnh cài đặt/gỡ dịch vụ với hộp thoại UAC RunAs và chờ tới khi hoàn tất
pub fn relaunch_as_administrator_and_wait(extra_args: &[&str]) -> Result<(), String> {
    #[cfg(windows)]
    {
        windows_svc::shell_execute_runas(extra_args, true)
    }
    #[cfg(not(windows))]
    {
        let _ = extra_args;
        Err("Chỉ hỗ trợ nâng quyền UAC trên Windows".into())
    }
}

/// Cài đặt và khởi động `MinViewerService` (yêu cầu tiến trình gọi đã có quyền Administrator)
pub fn install_and_start_service() -> Result<(), String> {
    #[cfg(windows)]
    {
        windows_svc::install_and_start()
    }
    #[cfg(not(windows))]
    {
        Err("Chỉ hỗ trợ Windows Service trên hệ điều hành Windows".into())
    }
}

/// Dừng và gỡ cài đặt `MinViewerService`
pub fn uninstall_service() -> Result<(), String> {
    #[cfg(windows)]
    {
        windows_svc::stop_and_uninstall()
    }
    #[cfg(not(windows))]
    {
        Err("Chỉ hỗ trợ Windows Service trên hệ điều hành Windows".into())
    }
}

/// Tự động dừng và gỡ bỏ dịch vụ `PreViewerService` của bản cũ (nếu tồn tại trên hệ thống)
pub fn uninstall_legacy_service_if_present() {
    #[cfg(windows)]
    {
        let _ = windows_svc::stop_and_uninstall_by_name(LEGACY_SERVICE_NAME);
    }
}

/// Điểm vào chính khi thực thi với cờ `--service` từ Windows Service Control Manager (`Session 0`)
pub fn run_service_daemon_if_requested() -> Result<(), String> {
    #[cfg(windows)]
    {
        windows_svc::run_service_dispatcher()
    }
    #[cfg(not(windows))]
    {
        Err("Không hỗ trợ trên nền tảng này".into())
    }
}
