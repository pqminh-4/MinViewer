use crate::{CaptureBackend, CaptureError, CapturedCursor, CapturedFrame, ScreenCapturer};
use mv_protocol::{CursorShapePacket, MonitorDescriptor};
use std::mem::size_of;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::{debug, warn};
use windows::{
    core::Interface,
    Win32::{
        Foundation::{POINT, RECT},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
            Direct3D11::{
                D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
                D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
                D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
            },
            Dxgi::{
                Common::DXGI_FORMAT_B8G8R8A8_UNORM,
                CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1,
                IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST,
                DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
            },
            Gdi::{
                BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
                EnumDisplayDevicesW, EnumDisplaySettingsExW, GetDC, GetDIBits, GetObjectW,
                MonitorFromRect, ReleaseDC, SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
                BI_RGB, CAPTUREBLT, DEVMODEW, DIB_RGB_COLORS, DISPLAY_DEVICEW,
                DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICE_PRIMARY_DEVICE, EDS_RAWMODE,
                ENUM_CURRENT_SETTINGS, MONITOR_DEFAULTTONEAREST, SRCCOPY,
            },
        },
        UI::{
            HiDpi::{
                GetDpiForMonitor, SetProcessDpiAwarenessContext,
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
            },
            WindowsAndMessaging::{
                GetCursorInfo, GetIconInfo, GetSystemMetrics, CURSORINFO, CURSOR_SHOWING,
                ICONINFO, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
                SM_YVIRTUALSCREEN,
            },
        },
    },
};
use xxhash_rust::xxh3::xxh3_64;

fn ensure_dpi_aware() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn now_micros() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}

/// Liệt kê toàn bộ màn hình vật lý đang hoạt động trên Windows kèm độ phân giải gốc & tọa độ Virtual Desktop
pub fn enumerate_windows_monitors() -> Vec<MonitorDescriptor> {
    ensure_dpi_aware();
    let mut list = Vec::new();
    let mut dev_idx = 0u32;

    loop {
        let mut adapter = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        let ok = unsafe { EnumDisplayDevicesW(None, dev_idx, &mut adapter, 0) };
        if !ok.as_bool() {
            break;
        }
        dev_idx += 1;

        if (adapter.StateFlags.0 & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP.0) == 0 {
            continue;
        }

        let mut devmode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let has_mode = unsafe {
            EnumDisplaySettingsExW(
                windows::core::PCWSTR(adapter.DeviceName.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut devmode,
                EDS_RAWMODE,
            )
        };
        if !has_mode.as_bool() || devmode.dmPelsWidth == 0 || devmode.dmPelsHeight == 0 {
            continue;
        }

        let id_name = utf16_nul_to_string(&adapter.DeviceName);
        let raw_friendly = utf16_nul_to_string(&adapter.DeviceString);
        let index = list.len() as u8;
        let pos = unsafe { devmode.Anonymous1.Anonymous2.dmPosition };
        let is_primary = (adapter.StateFlags.0 & DISPLAY_DEVICE_PRIMARY_DEVICE.0) != 0;
        let mon_rect = RECT {
            left: pos.x,
            top: pos.y,
            right: pos.x + devmode.dmPelsWidth as i32,
            bottom: pos.y + devmode.dmPelsHeight as i32,
        };
        let scale_factor = unsafe {
            let hmon = MonitorFromRect(&mon_rect, MONITOR_DEFAULTTONEAREST);
            let mut dpi_x = 0u32;
            let mut dpi_y = 0u32;
            if !hmon.is_invalid()
                && GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
                && dpi_x > 0
            {
                (dpi_x as f32 / 96.0).clamp(1.0, 4.0)
            } else if devmode.dmLogPixels > 0 {
                (devmode.dmLogPixels as f32 / 96.0).clamp(1.0, 4.0)
            } else {
                1.0
            }
        };

        list.push(MonitorDescriptor {
            index,
            id_name: id_name.clone(),
            friendly_name: if raw_friendly.is_empty() {
                format!("Màn hình {}", index + 1)
            } else {
                format!("Màn hình {} ({})", index + 1, raw_friendly)
            },
            width: devmode.dmPelsWidth,
            height: devmode.dmPelsHeight,
            virtual_x: pos.x,
            virtual_y: pos.y,
            scale_factor,
            refresh_hz: (devmode.dmDisplayFrequency as u16).max(30),
            is_primary,
        });
    }

    // Đưa màn hình chính lên đầu (index 0) để đồng nhất hoàn toàn giữa Host và Viewer,
    // hoặc đảm bảo luôn có tối thiểu 1 mục nếu chạy trong môi trường ảo hóa
    if !list.is_empty() {
        list.sort_by_key(|m| !m.is_primary);
        for (i, m) in list.iter_mut().enumerate() {
            m.index = i as u8;
        }
    } else {
        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1280) as u32;
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(720) as u32;
        list.push(MonitorDescriptor {
            index: 0,
            id_name: "\\\\.\\DISPLAY1".into(),
            friendly_name: "Màn hình chính".into(),
            width: vw,
            height: vh,
            virtual_x: vx,
            virtual_y: vy,
            scale_factor: 1.0,
            refresh_hz: 60,
            is_primary: true,
        });
    }

    list
}

fn utf16_nul_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

struct DxgiPipeline {
    _device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    staging: Option<ID3D11Texture2D>,
    width: u32,
    height: u32,
}

impl DxgiPipeline {
    fn create_for_rect(target_rect: RECT) -> Result<Self, String> {
        unsafe {
            let factory: IDXGIFactory1 =
                CreateDXGIFactory1().map_err(|e| format!("CreateDXGIFactory1 failed: {e}"))?;

            let mut adapter_idx = 0u32;
            while let Ok(adapter) = factory.EnumAdapters1(adapter_idx) {
                adapter_idx += 1;
                let mut out_idx = 0u32;
                while let Ok(output) = adapter.EnumOutputs(out_idx) {
                    out_idx += 1;
                    let Ok(desc) = output.GetDesc() else {
                        continue;
                    };
                    if desc.DesktopCoordinates == target_rect {
                        return Self::init_on_adapter_output(&adapter, &output.cast().map_err(|e| format!("IDXGIOutput1 cast: {e}"))?);
                    }
                }
            }
            Err("Không tìm thấy đầu ra DXGI khớp tọa độ màn hình".into())
        }
    }

    unsafe fn init_on_adapter_output(
        adapter: &IDXGIAdapter1,
        output1: &IDXGIOutput1,
    ) -> Result<Self, String> {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;

        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            windows::Win32::Foundation::HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;

        let device = device.ok_or("Missing ID3D11Device")?;
        let context = context.ok_or("Missing ID3D11DeviceContext")?;
        let duplication = output1
            .DuplicateOutput(&device)
            .map_err(|e| format!("DuplicateOutput failed: {e}"))?;

        let dupl_desc = duplication.GetDesc();
        let width = dupl_desc.ModeDesc.Width;
        let height = dupl_desc.ModeDesc.Height;

        debug!(width, height, "Đã kích hoạt bộ chụp phần cứng DXGI Desktop Duplication");
        Ok(Self {
            _device: device,
            context,
            duplication,
            staging: None,
            width,
            height,
        })
    }

    fn acquire_into(&mut self, frame_buf: &mut Vec<u8>) -> Result<bool, windows::core::Error> {
        unsafe {
            let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            let wait_ms = if frame_buf.is_empty() { 100 } else { 14 };

            match self
                .duplication
                .AcquireNextFrame(wait_ms, &mut frame_info, &mut resource)
            {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                    return Err(e);
                }
                Err(e) => return Err(e),
            }

            // Đảm bảo luôn gọi ReleaseFrame trước khi rời hàm
            struct FrameReleaseGuard<'a>(&'a IDXGIOutputDuplication);
            impl Drop for FrameReleaseGuard<'_> {
                fn drop(&mut self) {
                    unsafe {
                        let _ = self.0.ReleaseFrame();
                    }
                }
            }
            let _guard = FrameReleaseGuard(&self.duplication);

            // Bỏ qua cập nhật chỉ có con trỏ chuột (LastPresentTime == 0) để không tốn GPU->CPU CopyResource vô ích
            if frame_info.LastPresentTime == 0 && !frame_buf.is_empty() {
                return Ok(false);
            }

            let Some(res) = resource else {
                return Ok(false);
            };
            let gpu_tex: ID3D11Texture2D = res.cast()?;
            let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
            gpu_tex.GetDesc(&mut tex_desc);

            // Chặn vỡ màu trên màn hình HDR 16-bit float / 10-bit: tự động rơi về GDI BitBlt 32bpp BGRA chuẩn
            if tex_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                return Err(windows::core::Error::new(
                    windows::Win32::Foundation::E_NOTIMPL,
                    "DXGI surface format is not BGRA8",
                ));
            }

            self.width = tex_desc.Width;
            self.height = tex_desc.Height;

            // Tạo lại Staging Texture đọc từ CPU nếu chưa có hoặc đổi độ phân giải/định dạng
            let recreate_staging = match &self.staging {
                Some(st) => {
                    let mut st_desc = D3D11_TEXTURE2D_DESC::default();
                    st.GetDesc(&mut st_desc);
                    st_desc.Width != tex_desc.Width
                        || st_desc.Height != tex_desc.Height
                        || st_desc.Format != tex_desc.Format
                }
                None => true,
            };

            if recreate_staging {
                let st_desc = D3D11_TEXTURE2D_DESC {
                    Width: tex_desc.Width,
                    Height: tex_desc.Height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: tex_desc.Format,
                    SampleDesc: tex_desc.SampleDesc,
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut new_st: Option<ID3D11Texture2D> = None;
                self._device.CreateTexture2D(&st_desc, None, Some(&mut new_st))?;
                self.staging = new_st;
            }

            let Some(staging) = self.staging.as_ref() else {
                return Err(windows::core::Error::new(
                    windows::Win32::Foundation::E_FAIL,
                    "Missing DXGI staging texture",
                ));
            };
            self.context.CopyResource(staging, &gpu_tex);

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;

            struct UnmapGuard<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
            impl Drop for UnmapGuard<'_> {
                fn drop(&mut self) {
                    unsafe {
                        self.0.Unmap(self.1, 0);
                    }
                }
            }
            let _unmap_guard = UnmapGuard(&self.context, staging);

            let dst_stride = (self.width as usize) * 4;
            let src_pitch = mapped.RowPitch as usize;
            if mapped.pData.is_null() || src_pitch < dst_stride {
                return Err(windows::core::Error::new(
                    windows::Win32::Foundation::E_POINTER,
                    "Invalid mapped DXGI row pitch or pointer",
                ));
            }

            let total_bytes = dst_stride * (self.height as usize);
            if frame_buf.len() != total_bytes {
                frame_buf.resize(total_bytes, 0);
            }

            let src_base = mapped.pData as *const u8;
            if src_pitch == dst_stride {
                std::ptr::copy_nonoverlapping(src_base, frame_buf.as_mut_ptr(), total_bytes);
            } else {
                for row in 0..(self.height as usize) {
                    let s = src_base.add(row * src_pitch);
                    let d = frame_buf.as_mut_ptr().add(row * dst_stride);
                    std::ptr::copy_nonoverlapping(s, d, dst_stride);
                }
            }

            Ok(true)
        }
    }
}

/// Bộ chụp màn hình Windows kết hợp tốc độ cao DXGI Desktop Duplication và độ bền bỉ tuyệt đối của GDI BitBlt
pub struct WindowsScreenCapturer {
    monitors: Vec<MonitorDescriptor>,
    /// `None` = Chế độ ghép chung toàn bộ màn hình (All Monitors Virtual Screen)
    selected_monitor: Option<u8>,
    dxgi: Option<DxgiPipeline>,
    dxgi_cooldown_frames: u32,
    frame_buf: Vec<u8>,
    last_cursor_hash: u64,
    last_hcursor: isize,
}

// Các con trỏ COM bên trong DxgiPipeline chỉ được truy cập tuần tự trên luồng Capture riêng biệt thông qua &mut self
unsafe impl Send for WindowsScreenCapturer {}

impl WindowsScreenCapturer {
    pub fn new() -> Result<Self, CaptureError> {
        ensure_dpi_aware();
        let monitors = enumerate_windows_monitors();
        let primary_idx = monitors
            .iter()
            .find(|m| m.is_primary)
            .map(|m| m.index)
            .unwrap_or(0);

        let mut cap = Self {
            monitors,
            selected_monitor: Some(primary_idx),
            dxgi: None,
            dxgi_cooldown_frames: 0,
            frame_buf: Vec::new(),
            last_cursor_hash: 0,
            last_hcursor: 0,
        };
        cap.try_init_dxgi();
        Ok(cap)
    }

    fn active_bounds(&self) -> (i32, i32, u32, u32, u8) {
        if let Some(idx) = self.selected_monitor {
            if let Some(m) = self.monitors.iter().find(|m| m.index == idx) {
                // Đảm bảo kích thước chẵn cho H.264
                let w = (m.width & !1).max(2);
                let h = (m.height & !1).max(2);
                return (m.virtual_x, m.virtual_y, w, h, m.index);
            }
        }
        // Tất cả màn hình trên Virtual Screen
        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = (unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(640) as u32) & !1;
        let vh = (unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(480) as u32) & !1;
        (vx, vy, vw, vh, 255)
    }

    fn try_init_dxgi(&mut self) {
        self.dxgi = None;
        let Some(idx) = self.selected_monitor else {
            // Chế độ ghép nhiều màn hình dùng Virtual Screen GDI thống nhất
            return;
        };
        let Some(mon) = self.monitors.iter().find(|m| m.index == idx) else {
            return;
        };
        let rect = RECT {
            left: mon.virtual_x,
            top: mon.virtual_y,
            right: mon.virtual_x + mon.width as i32,
            bottom: mon.virtual_y + mon.height as i32,
        };
        match DxgiPipeline::create_for_rect(rect) {
            Ok(pipe) => {
                self.dxgi = Some(pipe);
                self.dxgi_cooldown_frames = 0;
            }
            Err(e) => {
                warn!("Chuyển sang chế độ chụp GDI BitBlt tương thích cao: {e}");
                self.dxgi_cooldown_frames = 180; // Thử khởi tạo lại DXGI sau ~3 giây
            }
        }
    }

    fn capture_via_gdi(&mut self, x: i32, y: i32, width: u32, height: u32) -> Result<(), CaptureError> {
        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return Err(CaptureError::SecureDesktopLocked);
            }
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.is_invalid() {
                let _ = ReleaseDC(None, screen_dc);
                return Err(CaptureError::Platform("CreateCompatibleDC failed".into()));
            }
            let bmp = CreateCompatibleBitmap(screen_dc, width as i32, height as i32);
            if bmp.is_invalid() {
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return Err(CaptureError::Platform("CreateCompatibleBitmap failed".into()));
            }

            let old_obj = SelectObject(mem_dc, bmp.into());
            let mut blt_res = BitBlt(
                mem_dc,
                0,
                0,
                width as i32,
                height as i32,
                Some(screen_dc),
                x,
                y,
                SRCCOPY | CAPTUREBLT,
            );
            if blt_res.is_err() {
                // Một số ngữ cảnh DWM / Windows 11 từ chối cờ CAPTUREBLT nhưng cho phép SRCCOPY chuẩn
                blt_res = BitBlt(
                    mem_dc,
                    0,
                    0,
                    width as i32,
                    height as i32,
                    Some(screen_dc),
                    x,
                    y,
                    SRCCOPY,
                );
            }

            if blt_res.is_err() {
                let _ = SelectObject(mem_dc, old_obj);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return Err(CaptureError::SecureDesktopLocked);
            }

            let total_bytes = (width as usize) * (height as usize) * 4;
            if self.frame_buf.len() != total_bytes {
                self.frame_buf.resize(total_bytes, 0);
            }

            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    // Chiều cao âm = Top-Down DIB (không bị lộn ngược ảnh!)
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let lines = GetDIBits(
                mem_dc,
                bmp,
                0,
                height,
                Some(self.frame_buf.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            );

            let _ = SelectObject(mem_dc, old_obj);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);

            if lines == 0 {
                return Err(CaptureError::Platform("GetDIBits returned 0 scanlines".into()));
            }

            Ok(())
        }
    }
}

impl ScreenCapturer for WindowsScreenCapturer {
    fn monitors(&self) -> &[MonitorDescriptor] {
        &self.monitors
    }

    fn refresh_monitors(&mut self) -> Result<Vec<MonitorDescriptor>, CaptureError> {
        self.monitors = enumerate_windows_monitors();
        self.frame_buf.clear();
        self.try_init_dxgi();
        Ok(self.monitors.clone())
    }

    fn select_monitor(&mut self, monitor_index: Option<u8>) -> Result<(), CaptureError> {
        if let Some(idx) = monitor_index {
            if !self.monitors.iter().any(|m| m.index == idx) {
                return Err(CaptureError::MonitorNotFound(idx));
            }
        }
        if self.selected_monitor != monitor_index {
            self.selected_monitor = monitor_index;
            // Xóa bộ đệm cũ để tránh đứng hình khi chuyển sang màn hình cùng độ phân giải
            self.frame_buf.clear();
            self.try_init_dxgi();
        }
        Ok(())
    }

    fn invalidate_frame_cache(&mut self) {
        self.frame_buf.clear();
    }

    fn capture_next_frame(&mut self) -> Result<CapturedFrame<'_>, CaptureError> {
        let (vx, vy, vw, vh, mon_tag) = self.active_bounds();
        let ts = now_micros();

        if self.dxgi.is_none() && self.selected_monitor.is_some() {
            if self.dxgi_cooldown_frames == 0 {
                self.try_init_dxgi();
            } else {
                self.dxgi_cooldown_frames -= 1;
            }
        }

        if let Some(ref mut pipe) = self.dxgi {
            match pipe.acquire_into(&mut self.frame_buf) {
                Ok(changed) => {
                    let w = (pipe.width & !1).max(2);
                    let h = (pipe.height & !1).max(2);
                    let stride = (pipe.width as usize) * 4;
                    return Ok(CapturedFrame {
                        width: w,
                        height: h,
                        stride,
                        bgra: &self.frame_buf,
                        capture_ts_us: ts,
                        monitor_index: mon_tag,
                        backend: CaptureBackend::DxgiDesktopDuplication,
                        has_changes: changed,
                    });
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                    // Giữ nguyên phiên DXGI đang sống! Nếu đã có khung hình trước đó thì báo 0 thay đổi ngay lập tức
                    let expected_len = (pipe.width as usize) * (pipe.height as usize) * 4;
                    if self.frame_buf.len() == expected_len && expected_len > 0 {
                        let w = (pipe.width & !1).max(2);
                        let h = (pipe.height & !1).max(2);
                        let stride = (pipe.width as usize) * 4;
                        return Ok(CapturedFrame {
                            width: w,
                            height: h,
                            stride,
                            bgra: &self.frame_buf,
                            capture_ts_us: ts,
                            monitor_index: mon_tag,
                            backend: CaptureBackend::DxgiDesktopDuplication,
                            has_changes: false,
                        });
                    }
                    // Nếu là khung hình đầu tiên mà màn hình hoàn toàn đứng yên, khởi tạo bộ đệm nền bằng GDI bên dưới nhưng KHÔNG hủy self.dxgi!
                }
                Err(e) => {
                    if e.code() == DXGI_ERROR_ACCESS_LOST {
                        debug!("DXGI Desktop Duplication chuyển trạng thái (UAC / Đổi độ phân giải), khởi tạo lại");
                    }
                    self.dxgi = None;
                    self.dxgi_cooldown_frames = 60;
                }
            }
        }

        // Chụp liền mạch qua GDI BitBlt (cho khung hình đầu tiên hoặc chế độ Tất cả màn hình / VM)
        self.capture_via_gdi(vx, vy, vw, vh)?;
        let stride = (vw as usize) * 4;
        Ok(CapturedFrame {
            width: vw,
            height: vh,
            stride,
            bgra: &self.frame_buf,
            capture_ts_us: ts,
            monitor_index: mon_tag,
            backend: CaptureBackend::GdiBitBltFallback,
            has_changes: true,
        })
    }

    fn capture_cursor(&mut self) -> Option<CapturedCursor> {
        let (vx, vy, vw, vh, _) = self.active_bounds();
        if vw == 0 || vh == 0 {
            return None;
        }

        unsafe {
            let mut ci = CURSORINFO {
                cbSize: size_of::<CURSORINFO>() as u32,
                ..Default::default()
            };
            if GetCursorInfo(&mut ci).is_err() {
                return None;
            }

            let visible = (ci.flags.0 & CURSOR_SHOWING.0) != 0;
            let pt: POINT = ci.ptScreenPos;
            let in_bounds =
                pt.x >= vx && pt.x < vx + vw as i32 && pt.y >= vy && pt.y < vy + vh as i32;
            let x_norm = ((pt.x - vx) as f32 / (vw as f32)).clamp(0.0, 1.0);
            let y_norm = ((pt.y - vy) as f32 / (vh as f32)).clamp(0.0, 1.0);

            if !visible || !in_bounds || ci.hCursor.is_invalid() {
                return Some(CapturedCursor {
                    x_norm,
                    y_norm,
                    visible: false,
                    shape_hash: self.last_cursor_hash,
                    new_shape: None,
                });
            }

            // Cache hCursor để loại bỏ hoàn toàn 60 FPS GDI GetIconInfo/GetDIBits khi hình dạng con trỏ không đổi
            let raw_hcursor = ci.hCursor.0 as isize;
            if raw_hcursor == self.last_hcursor && self.last_cursor_hash != 0 {
                return Some(CapturedCursor {
                    x_norm,
                    y_norm,
                    visible: true,
                    shape_hash: self.last_cursor_hash,
                    new_shape: None,
                });
            }

            // Trích xuất hình ảnh RGBA của con trỏ khi phát hiện hCursor mới
            let mut ii = ICONINFO::default();
            if GetIconInfo(ci.hCursor.into(), &mut ii).is_err() {
                return Some(CapturedCursor {
                    x_norm,
                    y_norm,
                    visible: true,
                    shape_hash: self.last_cursor_hash,
                    new_shape: None,
                });
            }

            let shape_opt = extract_icon_rgba(&ii);
            if !ii.hbmColor.is_invalid() {
                let _ = DeleteObject(ii.hbmColor.into());
            }
            if !ii.hbmMask.is_invalid() {
                let _ = DeleteObject(ii.hbmMask.into());
            }

            if let Some((w, h, rgba)) = shape_opt {
                self.last_hcursor = raw_hcursor;
                let hash = xxh3_64(&rgba) ^ ((ii.xHotspot as u64) << 16) ^ (ii.yHotspot as u64);
                let new_shape = if hash != self.last_cursor_hash {
                    self.last_cursor_hash = hash;
                    Some(CursorShapePacket {
                        shape_hash: hash,
                        width: w,
                        height: h,
                        hotspot_x: ii.xHotspot as u16,
                        hotspot_y: ii.yHotspot as u16,
                        visible: true,
                        rgba_bytes: rgba,
                    })
                } else {
                    None
                };

                return Some(CapturedCursor {
                    x_norm,
                    y_norm,
                    visible: true,
                    shape_hash: hash,
                    new_shape,
                });
            }

            Some(CapturedCursor {
                x_norm,
                y_norm,
                visible: true,
                shape_hash: self.last_cursor_hash,
                new_shape: None,
            })
        }
    }
}

unsafe fn extract_icon_rgba(ii: &ICONINFO) -> Option<(u16, u16, Vec<u8>)> {
    let screen_dc = GetDC(None);
    if screen_dc.is_invalid() {
        return None;
    }
    let mem_dc = CreateCompatibleDC(Some(screen_dc));
    if mem_dc.is_invalid() {
        let _ = ReleaseDC(None, screen_dc);
        return None;
    }

    let result = if !ii.hbmColor.is_invalid() {
        // Con trỏ màu 32-bit (mũi tên hiện đại, bàn tay, xoay tròn...)
        let mut bm = BITMAP::default();
        if GetObjectW(
            ii.hbmColor.into(),
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut _),
        ) > 0
            && bm.bmWidth > 0
            && bm.bmHeight > 0
        {
            let w = bm.bmWidth as usize;
            let h = bm.bmHeight as usize;
            let Some(byte_len) = w.checked_mul(h).and_then(|px| px.checked_mul(4)) else {
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return None;
            };
            let mut bgra = vec![0u8; byte_len];
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            if GetDIBits(
                mem_dc,
                ii.hbmColor,
                0,
                h as u32,
                Some(bgra.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            ) > 0
            {
                let has_alpha = bgra.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
                // Với con trỏ màu cũ không có kênh alpha, dùng hbmMask để giữ nguyên viền đen đục
                let mask_opt = if !has_alpha && !ii.hbmMask.is_invalid() {
                    let mut m_buf = vec![0u8; byte_len];
                    if GetDIBits(
                        mem_dc,
                        ii.hbmMask,
                        0,
                        h as u32,
                        Some(m_buf.as_mut_ptr() as *mut _),
                        &mut bmi,
                        DIB_RGB_COLORS,
                    ) > 0
                    {
                        Some(m_buf)
                    } else {
                        None
                    }
                } else {
                    None
                };
                for (idx, px) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    px.swap(0, 2); // BGRA -> RGBA
                    if !has_alpha {
                        let opaque = match &mask_opt {
                            Some(m) => m[idx * 4] < 128 || px[0] != 0 || px[1] != 0 || px[2] != 0,
                            None => px[0] != 0 || px[1] != 0 || px[2] != 0,
                        };
                        px[3] = if opaque { 255 } else { 0 };
                    }
                }
                Some((w as u16, h as u16, bgra))
            } else {
                None
            }
        } else {
            None
        }
    } else if !ii.hbmMask.is_invalid() {
        // Con trỏ đơn sắc AND/XOR (như con trỏ soạn thảo văn bản I-Beam!)
        let mut bm = BITMAP::default();
        if GetObjectW(
            ii.hbmMask.into(),
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut _),
        ) > 0
            && bm.bmWidth > 0
            && bm.bmHeight >= 2
        {
            let w = bm.bmWidth as u32;
            let full_h = bm.bmHeight as u32;
            let h = full_h / 2;
            let mut mask_bgra = vec![0u8; (w * full_h * 4) as usize];
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(full_h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            if GetDIBits(
                mem_dc,
                ii.hbmMask,
                0,
                full_h,
                Some(mask_bgra.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            ) > 0
            {
                let mut rgba = vec![0u8; (w * h * 4) as usize];
                let half_pixels = (w * h) as usize;
                for i in 0..half_pixels {
                    let and_bit = mask_bgra[i * 4];
                    let xor_bit = mask_bgra[(half_pixels + i) * 4];
                    let out = &mut rgba[i * 4..i * 4 + 4];
                    match (and_bit > 128, xor_bit > 128) {
                        (true, false) => {
                            // Trong suốt
                            out.copy_from_slice(&[0, 0, 0, 0]);
                        }
                        (false, false) => {
                            // Đen đặc
                            out.copy_from_slice(&[0, 0, 0, 255]);
                        }
                        (false, true) => {
                            // Trắng đặc
                            out.copy_from_slice(&[255, 255, 255, 255]);
                        }
                        (true, true) => {
                            // Đảo màu nền theo mẫu bàn cờ (x + y) % 2 để nét dọc 1px của con trỏ I-Beam luôn nổi bật trên cả nền sáng & tối
                            let cx = i % (w as usize);
                            let cy = i / (w as usize);
                            if (cx + cy).is_multiple_of(2) {
                                out.copy_from_slice(&[15, 23, 42, 235]);
                            } else {
                                out.copy_from_slice(&[255, 255, 255, 235]);
                            }
                        }
                    }
                }
                Some((w as u16, h as u16, rgba))
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let _ = DeleteDC(mem_dc);
    let _ = ReleaseDC(None, screen_dc);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_monitor_enumeration_and_single_frame_capture_works() {
        let monitors = enumerate_windows_monitors();
        assert!(!monitors.is_empty());
        assert!(monitors[0].width >= 320 && monitors[0].height >= 240);

        let mut cap = WindowsScreenCapturer::new().expect("init capturer");
        match cap.capture_next_frame() {
            Ok(frame) => {
                assert!(frame.width >= 320 && frame.height >= 240);
                assert!(frame.bgra.len() >= frame.stride * frame.height as usize);
            }
            Err(CaptureError::SecureDesktopLocked) => {
                // Cho phép pass sạch nếu chạy bên trong môi trường sandbox không gắn Interactive WinStation
            }
            Err(other) => panic!("unexpected capture error: {other}"),
        }
    }
}
