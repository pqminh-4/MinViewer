use crate::manifest::{PLATFORM_WINDOWS_X64_PORTABLE, PLATFORM_WINDOWS_X64_SETUP};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const UNINSTALL_REG_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\MinViewer";
const PRODUCT_REG_SUBKEY: &str = r"Software\MinViewer P2P\MinViewer";

/// Phân loại chế độ vận hành thực tế của tiến trình MinViewer hiện tại
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum InstallFlavor {
    Installed {
        install_dir: String,
        exe_path: String,
        per_machine: bool,
    },
    Portable {
        exe_path: String,
        data_dir: Option<String>,
    },
}

impl InstallFlavor {
    pub fn platform_key(&self) -> &'static str {
        match self {
            Self::Installed { .. } => PLATFORM_WINDOWS_X64_SETUP,
            Self::Portable { .. } => PLATFORM_WINDOWS_X64_PORTABLE,
        }
    }

    pub fn label_code(&self) -> &'static str {
        match self {
            Self::Installed { .. } => "Installed",
            Self::Portable { .. } => "Portable",
        }
    }
}

fn normalize_dir_for_cmp(p: &Path) -> String {
    let raw = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = raw.to_string_lossy().replace('/', "\\");
    s.strip_prefix(r"\\?\")
        .unwrap_or(&s)
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

#[cfg(windows)]
fn read_reg_sz(root: windows::Win32::System::Registry::HKEY, subkey: &str, name: &str) -> Option<String> {
    use windows::{
        core::PCWSTR,
        Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, KEY_READ, REG_VALUE_TYPE,
        },
    };
    let wsub: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let wval: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(root, PCWSTR(wsub.as_ptr()), Some(0), KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut buf = vec![0u16; 512];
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
        let s = String::from_utf16_lossy(&buf[..end])
            .trim()
            .trim_matches('"')
            .to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

/// Tự động nhận diện tiến trình hiện tại đang chạy ở Bản Cài đặt (`Installed`) hay Bản Chạy ngay (`Portable`)
pub fn detect_install_flavor() -> InstallFlavor {
    let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("minviewer.exe"));
    let exe_str = exe_path.to_string_lossy().to_string();
    let exe_dir = exe_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let has_portable_flag = std::env::args().any(|a| a == "--portable");
    let custom_data_dir = std::env::var("MINVIEWER_DATA_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty());

    // 1. Nếu có cờ `--portable` tường minh -> luôn ưu tiên chế độ Portable
    if has_portable_flag {
        return InstallFlavor::Portable {
            exe_path: exe_str,
            data_dir: custom_data_dir,
        };
    }

    let companion_uninstaller = exe_dir.join("uninstall.exe").is_file();
    let norm_exe_dir = normalize_dir_for_cmp(&exe_dir);

    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

        let hklm_dir = read_reg_sz(HKEY_LOCAL_MACHINE, UNINSTALL_REG_SUBKEY, "InstallLocation")
            .or_else(|| read_reg_sz(HKEY_LOCAL_MACHINE, PRODUCT_REG_SUBKEY, ""));
        if let Some(ref reg_dir) = hklm_dir {
            if normalize_dir_for_cmp(Path::new(reg_dir)) == norm_exe_dir {
                return InstallFlavor::Installed {
                    install_dir: exe_dir.to_string_lossy().to_string(),
                    exe_path: exe_str,
                    per_machine: true,
                };
            }
        }

        let hkcu_dir = read_reg_sz(HKEY_CURRENT_USER, UNINSTALL_REG_SUBKEY, "InstallLocation")
            .or_else(|| read_reg_sz(HKEY_CURRENT_USER, PRODUCT_REG_SUBKEY, ""));
        if let Some(ref reg_dir) = hkcu_dir {
            if normalize_dir_for_cmp(Path::new(reg_dir)) == norm_exe_dir {
                return InstallFlavor::Installed {
                    install_dir: exe_dir.to_string_lossy().to_string(),
                    exe_path: exe_str,
                    per_machine: false,
                };
            }
        }
    }

    // 2. Nếu có `uninstall.exe` đi kèm ngay trong cùng thư mục chương trình
    if companion_uninstaller {
        let in_prog_files = norm_exe_dir.contains("program files");
        return InstallFlavor::Installed {
            install_dir: exe_dir.to_string_lossy().to_string(),
            exe_path: exe_str,
            per_machine: in_prog_files,
        };
    }

    // 3. Mặc định: chạy độc lập từ tệp `.exe` đơn lẻ (Portable)
    let sibling_portable_data = exe_dir.join("MinViewer-Portable-Data");
    let resolved_data_dir = custom_data_dir.or_else(|| {
        sibling_portable_data
            .is_dir()
            .then(|| sibling_portable_data.to_string_lossy().to_string())
    });

    InstallFlavor::Portable {
        exe_path: exe_str,
        data_dir: resolved_data_dir,
    }
}
