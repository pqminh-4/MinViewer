#[cfg(windows)]
pub mod windows;

use mv_protocol::{InputEvent, MonitorDescriptor};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum InputError {
    #[error("Không thể gửi thao tác điều khiển vào màn hình UAC / Khóa máy khi chưa bật Dịch vụ Hệ thống")]
    SecureDesktopBlocked,

    #[error("Lỗi giả lập chuột/bàn phím hệ điều hành: {0}")]
    Platform(String),
}

/// Giao diện giả lập điều khiển Chuột & Bàn phím đa nền tảng
pub trait InputInjector: Send {
    fn update_monitors(&mut self, monitors: Vec<MonitorDescriptor>);
    fn apply_event(&mut self, event: &InputEvent) -> Result<(), InputError>;
    fn release_all_pressed_keys(&mut self);
}

/// Kiểm tra và đồng bộ luồng hiện tại vào Desktop đang nhận đầu vào (hỗ trợ chuyển qua lại `"Default"` <-> `"Winlogon"` UAC)
pub fn sync_current_thread_desktop() -> (bool, bool) {
    #[cfg(windows)]
    {
        windows::sync_thread_to_active_desktop()
    }
    #[cfg(not(windows))]
    {
        (false, true)
    }
}

/// Kiểm tra tiến trình hiện tại có đang chạy với quyền Administrator / SYSTEM hay không
pub fn is_process_elevated() -> bool {
    #[cfg(windows)]
    {
        windows::check_token_elevated()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn create_platform_injector(monitors: Vec<MonitorDescriptor>) -> Box<dyn InputInjector> {
    #[cfg(windows)]
    {
        Box::new(windows::WindowsInputInjector::new(monitors))
    }
    #[cfg(not(windows))]
    {
        struct NoopInjector;
        impl InputInjector for NoopInjector {
            fn update_monitors(&mut self, _: Vec<MonitorDescriptor>) {}
            fn apply_event(&mut self, _: &InputEvent) -> Result<(), InputError> {
                Ok(())
            }
            fn release_all_pressed_keys(&mut self) {}
        }
        Box::new(NoopInjector)
    }
}
