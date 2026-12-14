#[cfg(windows)]
pub mod windows;

use mv_protocol::{CursorShapePacket, MonitorDescriptor};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("Không tìm thấy màn hình hiển thị số {0}")]
    MonitorNotFound(u8),

    #[error("Màn hình đang ở chế độ bảo mật UAC / Khóa máy cần quyền Dịch vụ Hệ thống")]
    SecureDesktopLocked,

    #[error("Lỗi thu nhận hình ảnh hệ thống: {0}")]
    Platform(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureBackend {
    DxgiDesktopDuplication,
    GdiBitBltFallback,
}

/// Khung hình BGRA nguyên bản thu từ GPU / Màn hình
pub struct CapturedFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub bgra: &'a [u8],
    pub capture_ts_us: u64,
    pub monitor_index: u8,
    pub backend: CaptureBackend,
    /// `false` nếu DXGI báo timeout 0 thay đổi (cho phép bỏ qua bước nén hoàn toàn)
    pub has_changes: bool,
}

/// Trạng thái con trỏ chuột thu được ở thời điểm hiện tại
#[derive(Debug, Clone)]
pub struct CapturedCursor {
    pub x_norm: f32,
    pub y_norm: f32,
    pub visible: bool,
    pub shape_hash: u64,
    /// Chỉ khác `None` khi hình dạng con trỏ vừa thay đổi so với lần chụp trước
    pub new_shape: Option<CursorShapePacket>,
}

/// Giao diện trừu tượng đa nền tảng cho bộ chụp màn hình (hiện tối ưu sâu cho Windows, sẵn sàng mở rộng macOS/Linux)
pub trait ScreenCapturer: Send {
    fn monitors(&self) -> &[MonitorDescriptor];
    fn refresh_monitors(&mut self) -> Result<Vec<MonitorDescriptor>, CaptureError>;
    fn select_monitor(&mut self, monitor_index: Option<u8>) -> Result<(), CaptureError>;
    fn capture_next_frame(&mut self) -> Result<CapturedFrame<'_>, CaptureError>;
    fn capture_cursor(&mut self) -> Option<CapturedCursor>;
    /// Xóa bộ đệm khung trước đó để ép lần chụp kế tiếp luôn trả về khung hình mới nhất (khi đổi màn hình / RequestKeyframe)
    fn invalidate_frame_cache(&mut self) {}
}

/// Khởi tạo bộ chụp màn hình tối ưu theo hệ điều hành hiện tại
pub fn create_platform_capturer() -> Result<Box<dyn ScreenCapturer>, CaptureError> {
    #[cfg(windows)]
    {
        let cap = windows::WindowsScreenCapturer::new()?;
        Ok(Box::new(cap))
    }
    #[cfg(not(windows))]
    {
        Err(CaptureError::Platform(
            "Nền tảng hiện tại chưa kích hoạt backend chụp màn hình".into(),
        ))
    }
}

/// Liệt kê nhanh danh sách màn hình hiện có trên hệ thống
pub fn list_system_monitors() -> Vec<MonitorDescriptor> {
    #[cfg(windows)]
    {
        windows::enumerate_windows_monitors()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}
