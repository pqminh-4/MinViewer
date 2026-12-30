use crate::{InputError, InputInjector};
use mv_protocol::{InputEvent, MonitorDescriptor, MouseBtn, SpecialSystemAction};
use std::collections::HashSet;
use std::mem::size_of;
use tracing::debug;
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
    System::{
        Shutdown::LockWorkStation,
        StationsAndDesktops::{
            CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop,
            SetThreadDesktop, DESKTOP_ACCESS_FLAGS, DF_ALLOWOTHERACCOUNTHOOK, UOI_NAME,
        },
        Threading::{GetCurrentProcess, GetCurrentThreadId, OpenProcessToken},
    },
    UI::{
        Input::KeyboardAndMouse::{
            MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
            KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
            KEYEVENTF_UNICODE, MAPVK_VSC_TO_VK_EX, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
            MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
            MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
            MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, VIRTUAL_KEY,
            VK_CONTROL, VK_D, VK_ESCAPE, VK_LWIN, VK_SHIFT,
        },
        WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN, XBUTTON1, XBUTTON2,
        },
    },
};

/// Kiểm tra tiến trình hiện tại có quyền Elevated Administrator / SYSTEM hay không
pub fn check_token_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );
        let _ = CloseHandle(token);
        ok.is_ok() && elevation.TokenIsElevated != 0
    }
}

/// Đọc tên Desktop từ handle `HDESK` qua `GetUserObjectInformationW(UOI_NAME)`
unsafe fn desktop_name(hdesk: windows::Win32::System::StationsAndDesktops::HDESK) -> Option<String> {
    let mut name_buf = [0u16; 128];
    let mut needed = 0u32;
    GetUserObjectInformationW(
        HANDLE(hdesk.0),
        UOI_NAME,
        Some(name_buf.as_mut_ptr() as *mut _),
        (name_buf.len() * 2) as u32,
        Some(&mut needed),
    )
    .ok()?;
    let end = name_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(name_buf.len());
    Some(String::from_utf16_lossy(&name_buf[..end]))
}

/// Kiểm tra Desktop đang hoạt động (`Default` vs `Winlogon` / `Screen-saver`) và chỉ gọi `SetThreadDesktop`
/// khi tên desktop thực sự khác với desktop hiện tại của luồng.
/// Trả về `(is_on_secure_desktop, can_access_active_desktop)`.
pub fn sync_thread_to_active_desktop() -> (bool, bool) {
    unsafe {
        // Yêu cầu quyền tối thiểu cần thiết thay vì DESKTOP_ALL_ACCESS (0x01FF) để tránh ERROR_ACCESS_DENIED trên tài khoản hạn chế
        let desired_rw = DESKTOP_ACCESS_FLAGS(0x01C7);
        let input_desk = match OpenInputDesktop(
            windows::Win32::System::StationsAndDesktops::DESKTOP_CONTROL_FLAGS(0),
            false,
            desired_rw,
        )
        .or_else(|_| OpenInputDesktop(DF_ALLOWOTHERACCOUNTHOOK, false, DESKTOP_ACCESS_FLAGS(0x00C1)))
        {
            Ok(d) => d,
            Err(_) => {
                // OpenInputDesktop thất bại thường do Windows đang hiển thị hộp thoại UAC Winlogon mà tiến trình chưa chạy quyền SYSTEM
                return (true, false);
            }
        };

        let desk_name = desktop_name(input_desk).unwrap_or_default();
        let is_secure = desk_name.eq_ignore_ascii_case("Winlogon")
            || desk_name.eq_ignore_ascii_case("Screen-saver");

        let mut accessible = true;
        if let Ok(cur_desk) = GetThreadDesktop(GetCurrentThreadId()) {
            let cur_name = desktop_name(cur_desk).unwrap_or_default();
            if !cur_name.eq_ignore_ascii_case(&desk_name) {
                match SetThreadDesktop(input_desk) {
                    Ok(()) => {
                        debug!(from = %cur_name, to = %desk_name, "Đã chuyển luồng làm việc sang Desktop hiện hành");
                    }
                    Err(_) => {
                        accessible = false;
                    }
                }
            }
        }

        let _ = CloseDesktop(input_desk);
        (is_secure, accessible)
    }
}

/// Bộ giả lập Chuột & Bàn phím tốc độ cao chuẩn DPI & Đa màn hình cho Windows
pub struct WindowsInputInjector {
    monitors: Vec<MonitorDescriptor>,
    pressed_scancodes: HashSet<(u16, bool)>,
}

impl WindowsInputInjector {
    pub fn new(monitors: Vec<MonitorDescriptor>) -> Self {
        Self {
            monitors,
            pressed_scancodes: HashSet::new(),
        }
    }

    /// Quy đổi tọa độ chuẩn hóa `0.0..=1.0` trên một màn hình (hoặc toàn bộ Virtual Desktop)
    /// sang hệ tọa độ tuyệt đối `0..=65535` của `MOUSEEVENTF_VIRTUALDESK`.
    fn normalized_to_virtual_abs(
        &self,
        x_norm: f32,
        y_norm: f32,
        monitor_index: Option<u8>,
    ) -> (i32, i32) {
        let xn = if x_norm.is_finite() {
            x_norm.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let yn = if y_norm.is_finite() {
            y_norm.clamp(0.0, 1.0)
        } else {
            0.0
        };

        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);

        let (px, py) = if let Some(idx) = monitor_index {
            if let Some(m) = self.monitors.iter().find(|m| m.index == idx) {
                let target_x = m.virtual_x as f32 + xn * (m.width.saturating_sub(1) as f32);
                let target_y = m.virtual_y as f32 + yn * (m.height.saturating_sub(1) as f32);
                (target_x, target_y)
            } else {
                (
                    vx as f32 + xn * (vw.saturating_sub(1) as f32),
                    vy as f32 + yn * (vh.saturating_sub(1) as f32),
                )
            }
        } else {
            (
                vx as f32 + xn * (vw.saturating_sub(1) as f32),
                vy as f32 + yn * (vh.saturating_sub(1) as f32),
            )
        };

        let abs_x = (((px - vx as f32) * 65535.0) / (vw.saturating_sub(1).max(1) as f32)).round() as i32;
        let abs_y = (((py - vy as f32) * 65535.0) / (vh.saturating_sub(1).max(1) as f32)).round() as i32;
        (abs_x.clamp(0, 65535), abs_y.clamp(0, 65535))
    }

    fn send_inputs(inputs: &[INPUT]) -> Result<(), InputError> {
        if inputs.is_empty() {
            return Ok(());
        }
        let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
        if sent == 0 {
            return Err(InputError::SecureDesktopBlocked);
        }
        Ok(())
    }

    fn vk_tap_combo(vks: &[VIRTUAL_KEY]) -> Result<(), InputError> {
        let mut seq = Vec::with_capacity(vks.len() * 2);
        for &vk in vks {
            seq.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: KEYBD_EVENT_FLAGS(0),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        for &vk in vks.iter().rev() {
            seq.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        Self::send_inputs(&seq)
    }
}

impl InputInjector for WindowsInputInjector {
    fn update_monitors(&mut self, monitors: Vec<MonitorDescriptor>) {
        self.monitors = monitors;
    }

    fn apply_event(&mut self, event: &InputEvent) -> Result<(), InputError> {
        let _ = sync_thread_to_active_desktop();

        match event {
            InputEvent::MouseMove {
                x_norm,
                y_norm,
                monitor_index,
            } => {
                let (dx, dy) = self.normalized_to_virtual_abs(*x_norm, *y_norm, *monitor_index);
                let inp = INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx,
                            dy,
                            mouseData: 0,
                            dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                };
                Self::send_inputs(&[inp])
            }
            InputEvent::MouseButton {
                button,
                pressed,
                x_norm,
                y_norm,
                monitor_index,
            } => {
                let (dx, dy) = self.normalized_to_virtual_abs(*x_norm, *y_norm, *monitor_index);
                let (btn_flag, mouse_data) = match (button, pressed) {
                    (MouseBtn::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0u32),
                    (MouseBtn::Left, false) => (MOUSEEVENTF_LEFTUP, 0u32),
                    (MouseBtn::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0u32),
                    (MouseBtn::Right, false) => (MOUSEEVENTF_RIGHTUP, 0u32),
                    (MouseBtn::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0u32),
                    (MouseBtn::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0u32),
                    (MouseBtn::Back, true) => (MOUSEEVENTF_XDOWN, XBUTTON1 as u32),
                    (MouseBtn::Back, false) => (MOUSEEVENTF_XUP, XBUTTON1 as u32),
                    (MouseBtn::Forward, true) => (MOUSEEVENTF_XDOWN, XBUTTON2 as u32),
                    (MouseBtn::Forward, false) => (MOUSEEVENTF_XUP, XBUTTON2 as u32),
                };
                let inp = INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx,
                            dy,
                            mouseData: mouse_data,
                            dwFlags: MOUSEEVENTF_MOVE
                                | MOUSEEVENTF_ABSOLUTE
                                | MOUSEEVENTF_VIRTUALDESK
                                | btn_flag,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                };
                Self::send_inputs(&[inp])
            }
            InputEvent::MouseWheel { delta_x, delta_y } => {
                let mut inputs = Vec::with_capacity(2);
                if *delta_y != 0 {
                    inputs.push(INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: 0,
                                dy: 0,
                                mouseData: (*delta_y as i32) as u32,
                                dwFlags: MOUSEEVENTF_WHEEL,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
                if *delta_x != 0 {
                    inputs.push(INPUT {
                        r#type: INPUT_MOUSE,
                        Anonymous: INPUT_0 {
                            mi: MOUSEINPUT {
                                dx: 0,
                                dy: 0,
                                mouseData: (*delta_x as i32) as u32,
                                dwFlags: MOUSEEVENTF_HWHEEL,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
                Self::send_inputs(&inputs)
            }
            InputEvent::KeyScancode {
                scancode,
                extended,
                pressed,
            } => {
                let mut flags = KEYEVENTF_SCANCODE;
                if *extended {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                if !*pressed {
                    flags |= KEYEVENTF_KEYUP;
                    self.pressed_scancodes.remove(&(*scancode, *extended));
                } else {
                    self.pressed_scancodes.insert((*scancode, *extended));
                }
                let vsc = if *extended {
                    0xE000u32 | (*scancode as u32)
                } else {
                    *scancode as u32
                };
                let mapped_vk = unsafe { MapVirtualKeyW(vsc, MAPVK_VSC_TO_VK_EX) } as u16;
                let inp = INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: VIRTUAL_KEY(mapped_vk),
                            wScan: *scancode,
                            dwFlags: flags,
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                };
                Self::send_inputs(&[inp])
            }
            InputEvent::UnicodeText { text } => {
                let mut inputs = Vec::with_capacity(text.encode_utf16().count() * 2);
                for u16_unit in text.encode_utf16() {
                    inputs.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0),
                                wScan: u16_unit,
                                dwFlags: KEYEVENTF_UNICODE,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                    inputs.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0),
                                wScan: u16_unit,
                                dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
                Self::send_inputs(&inputs)
            }
            InputEvent::ReleaseAllModifiers => {
                self.release_all_pressed_keys();
                Ok(())
            }
            InputEvent::SpecialAction(action) => {
                // Nhả toàn bộ phím modifier đang giữ để không làm sai lệch tổ hợp phím hệ thống
                self.release_all_pressed_keys();
                match action {
                    SpecialSystemAction::ShowDesktop => Self::vk_tap_combo(&[VK_LWIN, VK_D]),
                    SpecialSystemAction::OpenTaskManager => {
                        Self::vk_tap_combo(&[VK_CONTROL, VK_SHIFT, VK_ESCAPE])
                    }
                    SpecialSystemAction::ToggleStartMenu => Self::vk_tap_combo(&[VK_LWIN]),
                    SpecialSystemAction::LockWorkstation => {
                        unsafe {
                            let _ = LockWorkStation();
                        }
                        Ok(())
                    }
                    SpecialSystemAction::CtrlAltDelete => {
                        // Tải động sas.dll!SendSAS(FALSE) (không gắn static PE import)
                        trigger_software_sas();
                        Ok(())
                    }
                }
            }
        }
    }

    fn release_all_pressed_keys(&mut self) {
        if self.pressed_scancodes.is_empty() {
            return;
        }
        let mut ups = Vec::with_capacity(self.pressed_scancodes.len());
        for (scancode, extended) in self.pressed_scancodes.drain() {
            let mut flags = KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP;
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            let vsc = if extended {
                0xE000u32 | (scancode as u32)
            } else {
                scancode as u32
            };
            let mapped_vk = unsafe { MapVirtualKeyW(vsc, MAPVK_VSC_TO_VK_EX) } as u16;
            ups.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(mapped_vk),
                        wScan: scancode,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        let _ = Self::send_inputs(&ups);
    }
}

fn trigger_software_sas() {
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(
            lpLibFileName: *const u16,
            hFile: *mut std::ffi::c_void,
            dwFlags: u32,
        ) -> *mut std::ffi::c_void;
        fn GetProcAddress(
            hModule: *mut std::ffi::c_void,
            lpProcName: *const std::ffi::c_char,
        ) -> *mut std::ffi::c_void;
        fn FreeLibrary(hLibModule: *mut std::ffi::c_void) -> i32;
    }
    type SendSasFn = unsafe extern "system" fn(i32);

    let dll_name: Vec<u16> = "sas.dll\0".encode_utf16().collect();
    unsafe {
        // Chỉ nạp tuyệt đối từ System32 để triệt tiêu lỗ hổng DLL Search Order Hijacking (P0-07)
        let module = LoadLibraryExW(
            dll_name.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if module.is_null() {
            return;
        }
        let proc = GetProcAddress(module, c"SendSAS".as_ptr());
        if !proc.is_null() {
            let func: SendSasFn = std::mem::transmute(proc);
            func(0);
        }
        let _ = FreeLibrary(module);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinate_mapping_and_desktop_check_work() {
        let (_secure, accessible) = sync_thread_to_active_desktop();
        assert!(accessible);

        let mon = MonitorDescriptor {
            index: 0,
            id_name: "DISPLAY1".into(),
            friendly_name: "Primary".into(),
            width: 1920,
            height: 1080,
            virtual_x: 0,
            virtual_y: 0,
            scale_factor: 1.0,
            refresh_hz: 60,
            is_primary: true,
        };
        let inj = WindowsInputInjector::new(vec![mon]);
        let (ax, ay) = inj.normalized_to_virtual_abs(0.5, 0.5, Some(0));
        assert!((0..=65535).contains(&ax));
        assert!((0..=65535).contains(&ay));
    }
}
