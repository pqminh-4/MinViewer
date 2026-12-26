pub mod agent_ipc;
#[cfg(windows)]
pub mod windows_svc;

pub use agent_ipc::{
    run_headless_elevated_agent, AgentIpcRequest, AgentIpcResponse, BlockingAgentClient,
    ElevatedAgentClient,
};

use serde::{Deserialize, Serialize};
use std::path::Path;

pub const SERVICE_NAME: &str = "MinViewerService";
pub const SERVICE_DISPLAY_NAME: &str = "MinViewer Remote Control System Service";
pub const LEGACY_SERVICE_NAME: &str = "PreViewerService";

/// Kiểm tra đường dẫn tệp thực thi có nằm trong thư mục được bảo vệ bởi Administrator (`Program Files`) hay không.
/// Chống leo thang đặc quyền cục bộ lên `NT AUTHORITY\SYSTEM` khi đăng ký `MinViewerService`.
pub fn is_admin_protected_service_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        windows_svc::is_admin_protected_install_path(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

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

/// Đăng ký `MinViewerService` ở chế độ chạy theo yêu cầu (On-Demand) kèm phân quyền
/// cho phép người dùng tương tác bật/tắt dịch vụ mà không cần hỏi lại UAC, và khởi chạy ngay.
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

/// Chỉ đăng ký (hoặc cập nhật cấu hình) `MinViewerService` ở chế độ On-Demand mà KHÔNG khởi chạy ngầm sẵn.
/// Dùng trong trình cài đặt / sửa chữa để tránh để lại tiến trình nền khi người dùng chưa mở app.
pub fn install_service_only() -> Result<(), String> {
    #[cfg(windows)]
    {
        windows_svc::install_only()
    }
    #[cfg(not(windows))]
    {
        Err("Chỉ hỗ trợ Windows Service trên hệ điều hành Windows".into())
    }
}

/// Tự động khởi chạy `MinViewerService` (không cần UAC) nếu dịch vụ đã được cài cho chính tệp `.exe` hiện tại
/// và đang ở trạng thái `Stopped`. Trả về `Ok(true)` nếu đã gửi lệnh khởi chạy thành công.
pub fn start_service_if_installed() -> Result<bool, String> {
    #[cfg(windows)]
    {
        windows_svc::start_service_if_installed()
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

/// Dừng sạch `MinViewerService` (và tiến trình con `--elevated-agent`) khi tắt ứng dụng giao diện.
/// Chỉ tác động nếu dịch vụ đang trỏ tới chính tệp `.exe` hiện tại. Trả về `Ok(true)` nếu đã dừng.
pub fn stop_service_if_running() -> Result<bool, String> {
    #[cfg(windows)]
    {
        windows_svc::stop_service_if_running()
    }
    #[cfg(not(windows))]
    {
        Ok(false)
    }
}

/// Dừng `MinViewerService` phục vụ nâng cấp nhị phân tại chỗ (không xóa đăng ký dịch vụ để tránh `ERROR_SERVICE_MARKED_FOR_DELETE`).
pub fn stop_service_for_upgrade() -> Result<(), String> {
    #[cfg(windows)]
    {
        windows_svc::stop_service_for_upgrade()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// Kiểm tra xem còn phiên bản giao diện (GUI) khác của cùng tệp `minviewer.exe` đang chạy hay không
/// (loại trừ tiến trình hiện tại, `MinViewerService` Session 0 và `--elevated-agent` SYSTEM).
pub fn has_other_gui_instance_for_current_exe() -> bool {
    #[cfg(windows)]
    {
        windows_svc::has_other_gui_instance_for_current_exe()
    }
    #[cfg(not(windows))]
    {
        false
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
