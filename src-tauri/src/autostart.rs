use std::path::{Path, PathBuf};

pub const RUN_REG_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const STARTUP_APPROVED_RUN_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
pub const AUTOSTART_VALUE_NAME: &str = "MinViewer";

/// Trạng thái thực tế của mục "Khởi động cùng Windows" trong Windows Registry & Startup Manager
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutostartStatus {
    pub enabled: bool,
    pub disabled_by_os: bool,
    pub blocked_reason: Option<String>,
    pub blocked_reason_code: Option<String>,
}

fn normalize_win_path(p: &Path) -> String {
    let raw = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = raw.to_string_lossy().replace('/', "\\");
    s.strip_prefix(r"\\?\")
        .unwrap_or(&s)
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// Kiểm tra xem tệp thực thi có đang nằm trong thư mục tạm (`%TEMP%`) hay không
/// (ví dụ phiên Portable giải nén tạm từ `mv-setup.exe` tại `%TEMP%\MinViewer-Portable`).
pub fn is_ephemeral_temp_executable(exe_path: &Path) -> bool {
    let norm_exe = normalize_win_path(exe_path);
    let norm_temp = normalize_win_path(&std::env::temp_dir());
    if !norm_temp.is_empty()
        && (norm_exe == norm_temp || norm_exe.starts_with(&format!("{norm_temp}\\")))
    {
        return true;
    }
    norm_exe.contains(r"\temp\minviewer-portable\")
}

/// Dựng chuỗi lệnh ghi vào `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\MinViewer`
pub fn build_autostart_command(exe_path: &Path, preserve_portable_flag: bool) -> String {
    if preserve_portable_flag {
        format!("\"{}\" --portable --autostart", exe_path.display())
    } else {
        format!("\"{}\" --autostart", exe_path.display())
    }
}

/// Tách đường dẫn tệp `.exe` từ chuỗi lệnh Registry Run (hỗ trợ cả có dấu ngoặc kép lẫn không dấu ngoặc kép)
pub fn parse_autostart_exe_path(raw_cmd: &str) -> Option<PathBuf> {
    let trimmed = raw_cmd.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end_quote = rest.find('"')?;
        let path_str = rest[..end_quote].trim();
        if path_str.is_empty() {
            return None;
        }
        return Some(PathBuf::from(path_str));
    }
    if let Some(idx) = trimmed.find(" --") {
        let head = trimmed[..idx].trim();
        return if head.is_empty() {
            None
        } else {
            Some(PathBuf::from(head))
        };
    }
    Some(PathBuf::from(trimmed))
}

/// Trong `StartupApproved\Run`, Windows dùng 12 byte nhị phân:
/// byte đầu tiên chẵn (`0x02`, `0x06`, `0x00`) là đang bật; lẻ (`0x03`, `0x07`, `0x01`) là bị tắt trong Task Manager.
pub fn is_startup_approved_disabled_bytes(bytes: &[u8]) -> bool {
    bytes.first().map(|b| (b & 0x01) == 1).unwrap_or(false)
}

#[cfg(windows)]
fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn read_hkcu_string(subkey: &str, value_name: &str) -> Option<String> {
    use windows::{
        core::PCWSTR,
        Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
            REG_VALUE_TYPE,
        },
    };
    unsafe {
        let wsub = to_wide_nul(subkey);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wsub.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let wval = to_wide_nul(value_name);
        let mut buf = vec![0u16; 1024];
        let mut byte_len = (buf.len() * 2) as u32;
        let mut ty = REG_VALUE_TYPE(0);
        let res = RegQueryValueExW(
            hkey,
            PCWSTR(wval.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut byte_len),
        );
        let _ = RegCloseKey(hkey);
        if res.is_err() {
            return None;
        }
        let u16_len = (byte_len as usize / 2).min(buf.len());
        let end = buf[..u16_len]
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(u16_len);
        let text = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
}

#[cfg(windows)]
fn read_hkcu_binary(subkey: &str, value_name: &str) -> Option<Vec<u8>> {
    use windows::{
        core::PCWSTR,
        Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
            REG_VALUE_TYPE,
        },
    };
    unsafe {
        let wsub = to_wide_nul(subkey);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wsub.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let wval = to_wide_nul(value_name);
        let mut buf = vec![0u8; 64];
        let mut byte_len = buf.len() as u32;
        let mut ty = REG_VALUE_TYPE(0);
        let res = RegQueryValueExW(
            hkey,
            PCWSTR(wval.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr()),
            Some(&mut byte_len),
        );
        let _ = RegCloseKey(hkey);
        if res.is_err() {
            return None;
        }
        buf.truncate((byte_len as usize).min(buf.len()));
        Some(buf)
    }
}

#[cfg(windows)]
fn write_hkcu_string(subkey: &str, value_name: &str, value: &str) -> Result<(), String> {
    use windows::{
        core::PCWSTR,
        Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
            REG_OPTION_NON_VOLATILE, REG_SZ,
        },
    };
    unsafe {
        let wsub = to_wide_nul(subkey);
        let mut hkey = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wsub.as_ptr()),
            Some(0),
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .map_err(|e| format!("Không thể mở khóa Registry khởi động Windows: {e}"))?;

        let wname = to_wide_nul(value_name);
        let wdata = to_wide_nul(value);
        let bytes = std::slice::from_raw_parts(wdata.as_ptr() as *const u8, wdata.len() * 2);
        let res = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), Some(0), REG_SZ, Some(bytes));
        let _ = RegCloseKey(hkey);
        res.ok()
            .map_err(|e| format!("Không thể lưu giá trị khởi động cùng Windows: {e}"))
    }
}

#[cfg(windows)]
fn delete_hkcu_value(subkey: &str, value_name: &str) {
    use windows::{
        core::PCWSTR,
        Win32::System::Registry::{
            RegCloseKey, RegDeleteValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
        },
    };
    unsafe {
        let wsub = to_wide_nul(subkey);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(wsub.as_ptr()),
            Some(0),
            KEY_WRITE,
            &mut hkey,
        )
        .is_ok()
        {
            let wval = to_wide_nul(value_name);
            let _ = RegDeleteValueW(hkey, PCWSTR(wval.as_ptr()));
            let _ = RegCloseKey(hkey);
        }
    }
}

/// Đọc trạng thái thực tế của mục "Khởi động cùng Windows" cho bản `minviewer.exe` hiện tại
pub fn query_autostart_status() -> AutostartStatus {
    let Ok(cur_exe) = std::env::current_exe() else {
        return AutostartStatus {
            enabled: false,
            disabled_by_os: false,
            blocked_reason: Some("Không xác định được đường dẫn tệp thực thi MinViewer.".into()),
            blocked_reason_code: Some("unknown_exe".into()),
        };
    };

    if is_ephemeral_temp_executable(&cur_exe) {
        return AutostartStatus {
            enabled: false,
            disabled_by_os: false,
            blocked_reason: Some(
                "Đang chạy từ thư mục tạm (%TEMP%) — hãy cài đặt MinViewer hoặc chuyển bản Portable sang thư mục cố định để bật tự khởi động."
                    .into(),
            ),
            blocked_reason_code: Some("temp_dir".into()),
        };
    }

    #[cfg(windows)]
    {
        let cur_norm = normalize_win_path(&cur_exe);
        let run_matches = read_hkcu_string(RUN_REG_SUBKEY, AUTOSTART_VALUE_NAME)
            .and_then(|raw| parse_autostart_exe_path(&raw))
            .map(|p| normalize_win_path(&p) == cur_norm)
            .unwrap_or(false);

        if !run_matches {
            return AutostartStatus {
                enabled: false,
                disabled_by_os: false,
                blocked_reason: None,
                blocked_reason_code: None,
            };
        }

        let disabled_by_os = read_hkcu_binary(STARTUP_APPROVED_RUN_SUBKEY, AUTOSTART_VALUE_NAME)
            .map(|b| is_startup_approved_disabled_bytes(&b))
            .unwrap_or(false);

        AutostartStatus {
            enabled: !disabled_by_os,
            disabled_by_os,
            blocked_reason: None,
            blocked_reason_code: None,
        }
    }

    #[cfg(not(windows))]
    {
        AutostartStatus {
            enabled: false,
            disabled_by_os: false,
            blocked_reason: Some("Tính năng khởi động cùng Windows chỉ hỗ trợ trên Windows.".into()),
            blocked_reason_code: Some("unsupported_os".into()),
        }
    }
}

/// Bật hoặc tắt mục khởi động cùng Windows (`HKCU\...\Run\MinViewer`) và gỡ trạng thái chặn Task Manager nếu có
pub fn set_autostart_enabled(
    enable: bool,
    preserve_portable_flag: bool,
) -> Result<AutostartStatus, String> {
    let cur_exe = std::env::current_exe()
        .map_err(|e| format!("Không xác định được đường dẫn tệp thực thi: {e}"))?;

    if enable && is_ephemeral_temp_executable(&cur_exe) {
        return Err(
            "Không thể đăng ký khởi động cùng Windows từ thư mục tạm (%TEMP%). Hãy cài đặt MinViewer hoặc chuyển bản Portable sang thư mục cố định."
                .into(),
        );
    }

    #[cfg(windows)]
    {
        if enable {
            let cmd = build_autostart_command(&cur_exe, preserve_portable_flag);
            write_hkcu_string(RUN_REG_SUBKEY, AUTOSTART_VALUE_NAME, &cmd)?;
            // Xóa cờ khóa trong StartupApproved (nếu trước đó bị tắt trong Task Manager → Startup Apps)
            delete_hkcu_value(STARTUP_APPROVED_RUN_SUBKEY, AUTOSTART_VALUE_NAME);
        } else {
            delete_hkcu_value(RUN_REG_SUBKEY, AUTOSTART_VALUE_NAME);
            delete_hkcu_value(STARTUP_APPROVED_RUN_SUBKEY, AUTOSTART_VALUE_NAME);
        }
        Ok(query_autostart_status())
    }

    #[cfg(not(windows))]
    {
        let _ = (enable, preserve_portable_flag);
        Err("Tính năng khởi động cùng Windows chỉ hỗ trợ trên Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_command_builder_and_parser_roundtrip() {
        let exe = PathBuf::from(r"C:\Program Files\MinViewer\minviewer.exe");
        let cmd = build_autostart_command(&exe, false);
        assert_eq!(cmd, r#""C:\Program Files\MinViewer\minviewer.exe" --autostart"#);
        assert_eq!(parse_autostart_exe_path(&cmd), Some(exe.clone()));

        let portable_cmd = build_autostart_command(&exe, true);
        assert_eq!(
            portable_cmd,
            r#""C:\Program Files\MinViewer\minviewer.exe" --portable --autostart"#
        );
        assert_eq!(parse_autostart_exe_path(&portable_cmd), Some(exe));

        let legacy_unquoted = r"C:\MinViewer\minviewer.exe --autostart";
        assert_eq!(
            parse_autostart_exe_path(legacy_unquoted),
            Some(PathBuf::from(r"C:\MinViewer\minviewer.exe"))
        );
    }

    #[test]
    fn startup_approved_bytes_detect_disabled_state() {
        assert!(!is_startup_approved_disabled_bytes(&[]));
        assert!(!is_startup_approved_disabled_bytes(&[
            0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
        ]));
        assert!(is_startup_approved_disabled_bytes(&[
            0x03, 0x00, 0x00, 0x00, 0x10, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88
        ]));
        assert!(is_startup_approved_disabled_bytes(&[0x07, 0x00, 0x00, 0x00]));
    }

    #[test]
    fn temp_portable_path_is_detected_as_ephemeral() {
        let temp_portable = std::env::temp_dir()
            .join("MinViewer-Portable")
            .join("minviewer.exe");
        assert!(is_ephemeral_temp_executable(&temp_portable));

        let permanent_portable = PathBuf::from(r"D:\Tools\MinViewer\MinViewer_Portable.exe");
        assert!(!is_ephemeral_temp_executable(&permanent_portable));
    }
}
