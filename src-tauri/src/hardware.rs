use serde::Serialize;

/// Hồ sơ cấu hình phần cứng cục bộ dùng để đề xuất Chế độ Hiệu năng phù hợp
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct HardwareProfile {
    pub cpu_cores: usize,
    pub total_ram_mb: u64,
    pub windows_transparency_enabled: bool,
    pub recommended_mode: String,
    pub low_spec_reason: Option<String>,
    pub low_spec_reason_codes: Vec<String>,
}

/// Đề xuất mức hiệu năng tối ưu dựa trên nhân CPU, RAM vật lý và tùy chọn Transparency của Windows
pub fn evaluate_hardware_recommendation(
    cpu_cores: usize,
    total_ram_mb: u64,
    windows_transparency_enabled: bool,
) -> (String, Option<String>) {
    let (mode, reason, _) =
        evaluate_hardware_recommendation_detailed(cpu_cores, total_ram_mb, windows_transparency_enabled);
    (mode, reason)
}

pub fn evaluate_hardware_recommendation_detailed(
    cpu_cores: usize,
    total_ram_mb: u64,
    windows_transparency_enabled: bool,
) -> (String, Option<String>, Vec<String>) {
    let mut reasons: Vec<String> = Vec::new();
    let mut codes: Vec<String> = Vec::new();
    if total_ram_mb > 0 && total_ram_mb <= 4096 {
        reasons.push(format!("RAM hệ thống {:.1} GB (≤ 4 GB)", total_ram_mb as f64 / 1024.0));
        codes.push("low_ram".into());
    }
    if cpu_cores > 0 && cpu_cores <= 2 {
        reasons.push(format!("CPU {cpu_cores} luồng xử lý"));
        codes.push("low_cpu".into());
    }
    if !windows_transparency_enabled {
        reasons.push("Windows đang tắt Hiệu ứng Trong suốt (Transparency Effects)".into());
        codes.push("transparency_off".into());
    }

    if !reasons.is_empty() {
        (
            "low_spec".into(),
            Some(format!("Đề xuất Chế độ máy yếu do: {}.", reasons.join(" • "))),
            codes,
        )
    } else {
        ("balanced".into(), None, codes)
    }
}

#[cfg(windows)]
fn read_total_ram_mb() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut status).is_ok() {
            status.ullTotalPhys / (1024 * 1024)
        } else {
            0
        }
    }
}

#[cfg(not(windows))]
fn read_total_ram_mb() -> u64 {
    0
}

#[cfg(windows)]
fn read_windows_transparency_enabled() -> bool {
    use windows::{
        core::PCWSTR,
        Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
            REG_DWORD, REG_VALUE_TYPE,
        },
    };
    let subkey: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let val_name: Vec<u16> = "EnableTransparency"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return true;
        }
        let mut data: u32 = 1;
        let mut byte_len = std::mem::size_of::<u32>() as u32;
        let mut ty = REG_VALUE_TYPE(0);
        let res = RegQueryValueExW(
            hkey,
            PCWSTR(val_name.as_ptr()),
            None,
            Some(&mut ty),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut byte_len),
        );
        let _ = RegCloseKey(hkey);
        if res.is_ok() && ty == REG_DWORD {
            data != 0
        } else {
            true
        }
    }
}

#[cfg(not(windows))]
fn read_windows_transparency_enabled() -> bool {
    true
}

/// Khảo sát nhanh phần cứng cục bộ một lần duy nhất khi khởi động ứng dụng
pub fn detect_hardware_profile() -> HardwareProfile {
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let total_ram_mb = read_total_ram_mb();
    let windows_transparency_enabled = read_windows_transparency_enabled();
    let (recommended_mode, low_spec_reason, low_spec_reason_codes) =
        evaluate_hardware_recommendation_detailed(
            cpu_cores,
            total_ram_mb,
            windows_transparency_enabled,
        );

    HardwareProfile {
        cpu_cores,
        total_ram_mb,
        windows_transparency_enabled,
        recommended_mode,
        low_spec_reason,
        low_spec_reason_codes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_ram_recommends_low_spec() {
        let (mode, reason) = evaluate_hardware_recommendation(4, 4096, true);
        assert_eq!(mode, "low_spec");
        assert!(reason.is_some());
    }

    #[test]
    fn dual_core_cpu_recommends_low_spec() {
        let (mode, reason) = evaluate_hardware_recommendation(2, 8192, true);
        assert_eq!(mode, "low_spec");
        assert!(reason.is_some());
    }

    #[test]
    fn disabled_windows_transparency_recommends_low_spec() {
        let (mode, reason) = evaluate_hardware_recommendation(8, 16384, false);
        assert_eq!(mode, "low_spec");
        assert!(reason.is_some());
    }

    #[test]
    fn modern_workstation_recommends_balanced() {
        let (mode, reason) = evaluate_hardware_recommendation(8, 16384, true);
        assert_eq!(mode, "balanced");
        assert!(reason.is_none());
    }
}
