use crate::{
    AppMode, BootEnvironmentInfo, ExistingUserSettingsSummary, SetupPlanPayload, APP_PRODUCT_NAME,
    APP_PUBLISHER, APP_VERSION, FIREWALL_RULE_NAME, LEGACY_FIREWALL_RULE_NAME,
    LEGACY_PRODUCT_NAME,
};
use mv_protocol::{HostPermissions, VideoCodec};
use mv_service::{detect_os_version_string, query_system_service_state, SystemServiceState};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub const UNINSTALL_REG_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\MinViewer";
pub const PRODUCT_REG_SUBKEY: &str = r"Software\MinViewer P2P\MinViewer";
pub const LEGACY_UNINSTALL_REG_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\PreViewer";
pub const LEGACY_PUBLISHER_REG_SUBKEY: &str = r"Software\PreViewer P2P";
pub const RUN_REG_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const STARTUP_APPROVED_RUN_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// Cấu trúc tương thích 100% với `PersistedSettingsDisk` của `src-tauri/src/config.rs`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedSettingsDiskCompat {
    pub device_name: String,
    pub enable_fallback_relay: bool,
    pub enable_lan_discovery: bool,
    pub unattended_enabled: bool,
    #[serde(default)]
    pub encrypted_unattended_dpapi_b64: String,
    pub permissions: HostPermissions,
    pub preferred_codec: VideoCodec,
    pub theme: String,
    #[serde(default = "default_perf_mode")]
    pub performance_mode: String,
    #[serde(default = "default_lang")]
    pub language: String,
    #[serde(default)]
    pub launch_at_startup: bool,
    #[serde(default = "default_true")]
    pub start_minimized_to_tray: bool,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub saved_peers: Vec<serde_json::Value>,
    #[serde(default)]
    pub audit_logs: Vec<serde_json::Value>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

fn default_lang() -> String {
    "vi".into()
}

fn default_perf_mode() -> String {
    "balanced".into()
}

fn normalize_perf_mode(raw: Option<&str>) -> String {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("full") | Some("rich") | Some("quality") => "full".into(),
        Some("low_spec") | Some("low-spec") | Some("lite") | Some("performance") => {
            "low_spec".into()
        }
        _ => "balanced".into(),
    }
}

fn default_true() -> bool {
    true
}

pub fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub fn is_current_process_elevated() -> bool {
    use std::mem::size_of;
    use windows::Win32::{
        Foundation::{CloseHandle, HANDLE},
        Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elev = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elev as *mut _ as *mut _),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elev.TokenIsElevated != 0
    }
}

#[cfg(not(windows))]
pub fn is_current_process_elevated() -> bool {
    false
}

/// Ngôn ngữ mặc định của bộ cài (ưu tiên Tiếng Việt theo định hướng sản phẩm, cho phép chuyển nhanh VI | EN trên thanh tiêu đề)
pub fn detect_os_ui_language() -> String {
    "vi".into()
}

#[cfg(windows)]
pub fn query_disk_free_bytes(target_path: &Path) -> u64 {
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDiskFreeSpaceExW};

    // Tìm thư mục cha gần nhất đang tồn tại trên ổ đĩa
    let mut probe = target_path.to_path_buf();
    while !probe.exists() {
        if let Some(parent) = probe.parent() {
            if parent.as_os_str().is_empty() {
                break;
            }
            probe = parent.to_path_buf();
        } else {
            break;
        }
    }
    if !probe.exists() {
        if let Some(prefix) = target_path.to_str().and_then(|s| s.get(0..3)) {
            probe = PathBuf::from(prefix);
        }
    }

    let wide = to_wide_nul(&probe.to_string_lossy());
    let mut avail = 0u64;
    unsafe {
        if GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut avail), None, None).is_ok() {
            return avail;
        }
    }
    0
}

#[cfg(not(windows))]
pub fn query_disk_free_bytes(_target_path: &Path) -> u64 {
    0
}

#[cfg(windows)]
pub fn read_reg_string(
    root: windows::Win32::System::Registry::HKEY,
    subkey: &str,
    value_name: &str,
) -> Option<String> {
    use windows::{
        core::PCWSTR,
        Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, KEY_READ, REG_VALUE_TYPE,
        },
    };
    unsafe {
        let wsub = to_wide_nul(subkey);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(root, PCWSTR(wsub.as_ptr()), Some(0), KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let wval = to_wide_nul(value_name);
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
        let text = String::from_utf16_lossy(&buf[..end])
            .trim()
            .trim_matches('"')
            .to_string();
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
}

#[cfg(windows)]
pub fn write_reg_string(
    root: windows::Win32::System::Registry::HKEY,
    subkey: &str,
    value_name: &str,
    value: &str,
) -> Result<(), String> {
    use windows::{
        core::PCWSTR,
        Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, KEY_WRITE, REG_OPTION_NON_VOLATILE,
            REG_SZ,
        },
    };
    unsafe {
        let wsub = to_wide_nul(subkey);
        let mut hkey = HKEY::default();
        RegCreateKeyExW(
            root,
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
        .map_err(|e| format!("Lỗi mở khóa Registry {subkey}: {e}"))?;

        let wname = to_wide_nul(value_name);
        let wdata = to_wide_nul(value);
        let bytes = std::slice::from_raw_parts(wdata.as_ptr() as *const u8, wdata.len() * 2);
        let res = RegSetValueExW(hkey, PCWSTR(wname.as_ptr()), Some(0), REG_SZ, Some(bytes));
        let _ = RegCloseKey(hkey);
        res.ok()
            .map_err(|e| format!("Lỗi ghi giá trị Registry {value_name}: {e}"))
    }
}

#[cfg(windows)]
pub fn write_reg_dword(
    root: windows::Win32::System::Registry::HKEY,
    subkey: &str,
    value_name: &str,
    value: u32,
) -> Result<(), String> {
    use windows::{
        core::PCWSTR,
        Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, KEY_WRITE, REG_DWORD,
            REG_OPTION_NON_VOLATILE,
        },
    };
    unsafe {
        let wsub = to_wide_nul(subkey);
        let mut hkey = HKEY::default();
        RegCreateKeyExW(
            root,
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
        .map_err(|e| format!("Lỗi mở khóa Registry {subkey}: {e}"))?;

        let wname = to_wide_nul(value_name);
        let bytes = value.to_le_bytes();
        let res = RegSetValueExW(
            hkey,
            PCWSTR(wname.as_ptr()),
            Some(0),
            REG_DWORD,
            Some(&bytes),
        );
        let _ = RegCloseKey(hkey);
        res.ok()
            .map_err(|e| format!("Lỗi ghi DWORD Registry {value_name}: {e}"))
    }
}

#[cfg(windows)]
pub fn delete_reg_tree(root: windows::Win32::System::Registry::HKEY, subkey: &str) {
    use windows::{core::PCWSTR, Win32::System::Registry::RegDeleteTreeW};
    unsafe {
        let wsub = to_wide_nul(subkey);
        let _ = RegDeleteTreeW(root, PCWSTR(wsub.as_ptr()));
    }
}

#[cfg(windows)]
pub fn delete_reg_value(
    root: windows::Win32::System::Registry::HKEY,
    subkey: &str,
    value_name: &str,
) {
    use windows::{
        core::PCWSTR,
        Win32::System::Registry::{RegCloseKey, RegDeleteValueW, RegOpenKeyExW, HKEY, KEY_WRITE},
    };
    unsafe {
        let wsub = to_wide_nul(subkey);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(root, PCWSTR(wsub.as_ptr()), Some(0), KEY_WRITE, &mut hkey).is_ok() {
            let wval = to_wide_nul(value_name);
            let _ = RegDeleteValueW(hkey, PCWSTR(wval.as_ptr()));
            let _ = RegCloseKey(hkey);
        }
    }
}

pub fn user_appdata_minviewer_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("MinViewer")
}

pub fn default_user_install_dir() -> PathBuf {
    std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("Programs")
        .join(APP_PRODUCT_NAME)
}

pub fn default_machine_install_dir() -> PathBuf {
    std::env::var("ProgramW6432")
        .or_else(|_| std::env::var("PROGRAMFILES"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"C:\Program Files"))
        .join(APP_PRODUCT_NAME)
}

pub fn detect_existing_install_with_scope(
    explicit_origin: Option<&Path>,
) -> (Option<String>, Option<String>, Option<String>) {
    #[cfg(windows)]
    let (hklm_loc, hklm_ver, hkcu_loc, hkcu_ver) = {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        let lm_loc = read_reg_string(HKEY_LOCAL_MACHINE, UNINSTALL_REG_SUBKEY, "InstallLocation")
            .or_else(|| read_reg_string(HKEY_LOCAL_MACHINE, PRODUCT_REG_SUBKEY, ""));
        let lm_ver = read_reg_string(HKEY_LOCAL_MACHINE, UNINSTALL_REG_SUBKEY, "DisplayVersion");
        let cu_loc = read_reg_string(HKEY_CURRENT_USER, UNINSTALL_REG_SUBKEY, "InstallLocation")
            .or_else(|| read_reg_string(HKEY_CURRENT_USER, PRODUCT_REG_SUBKEY, ""));
        let cu_ver = read_reg_string(HKEY_CURRENT_USER, UNINSTALL_REG_SUBKEY, "DisplayVersion");
        (lm_loc, lm_ver, cu_loc, cu_ver)
    };

    #[cfg(not(windows))]
    let (hklm_loc, hklm_ver, hkcu_loc, hkcu_ver): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = (None, None, None, None);

    if let Some(origin) = explicit_origin {
        if origin.exists() {
            let norm_org = normalize_path_key(origin);
            let is_machine = hklm_loc
                .as_deref()
                .map(|d| normalize_path_key(Path::new(d)) == norm_org)
                .unwrap_or(false)
                || norm_org.contains("program files");
            let ver = if is_machine { hklm_ver } else { hkcu_ver }
                .or_else(|| Some(APP_VERSION.to_string()));
            let scope = if is_machine {
                "perMachine"
            } else {
                "currentUser"
            };
            return (
                Some(origin.to_string_lossy().to_string()),
                ver,
                Some(scope.to_string()),
            );
        }
    }

    // Ưu tiên kiểm tra cài đặt toàn hệ thống (HKLM) trước cài đặt người dùng (HKCU)
    if let Some(dir) = hklm_loc.filter(|d| Path::new(d).exists()) {
        return (Some(dir), hklm_ver, Some("perMachine".into()));
    }
    if let Some(dir) = hkcu_loc.filter(|d| Path::new(d).exists()) {
        return (Some(dir), hkcu_ver, Some("currentUser".into()));
    }

    (None, None, None)
}

pub fn detect_existing_install(explicit_origin: Option<&Path>) -> (Option<String>, Option<String>) {
    let (dir, ver, _) = detect_existing_install_with_scope(explicit_origin);
    (dir, ver)
}

pub fn has_hklm_uninstall_entry() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
        read_reg_string(HKEY_LOCAL_MACHINE, UNINSTALL_REG_SUBKEY, "DisplayName").is_some()
            || read_reg_string(HKEY_LOCAL_MACHINE, PRODUCT_REG_SUBKEY, "").is_some()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn is_user_autostart_enabled() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::HKEY_CURRENT_USER;
        read_reg_string(HKEY_CURRENT_USER, RUN_REG_SUBKEY, APP_PRODUCT_NAME).is_some()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Dọn khóa Registry Uninstall và thư mục nhị phân cũ khi người dùng chuyển đổi phạm vi cài đặt (`currentUser` <-> `perMachine`)
pub fn cleanup_stale_minviewer_scope_artifacts(clean_hklm: bool, new_target_dir: &Path) {
    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        let root = if clean_hklm {
            HKEY_LOCAL_MACHINE
        } else {
            HKEY_CURRENT_USER
        };
        if let Some(old_loc) = read_reg_string(root, UNINSTALL_REG_SUBKEY, "InstallLocation")
            .or_else(|| read_reg_string(root, PRODUCT_REG_SUBKEY, ""))
        {
            let old_path = Path::new(&old_loc);
            if old_path.is_dir()
                && normalize_path_key(old_path) != normalize_path_key(new_target_dir)
                && old_path.join("minviewer.exe").is_file()
            {
                let _ = fs::remove_file(old_path.join("minviewer.exe"));
                let _ = fs::remove_file(old_path.join("uninstall.exe"));
                let _ = fs::remove_dir(old_path);
            }
        }
        delete_reg_tree(root, UNINSTALL_REG_SUBKEY);
        delete_reg_tree(root, PRODUCT_REG_SUBKEY);
    }
    #[cfg(not(windows))]
    {
        let _ = (clean_hklm, new_target_dir);
    }
}

pub fn read_existing_user_settings() -> Option<ExistingUserSettingsSummary> {
    let settings_path = user_appdata_minviewer_dir().join("settings.json");
    let raw = fs::read_to_string(settings_path).ok()?;
    let parsed: PersistedSettingsDiskCompat = serde_json::from_str(&raw).ok()?;
    let codec = match parsed.preferred_codec {
        VideoCodec::H264AnnexB => "H264AnnexB",
        _ => "DirtyTilesJpeg",
    };
    Some(ExistingUserSettingsSummary {
        device_name: Some(parsed.device_name),
        theme: Some(parsed.theme),
        language: Some(parsed.language),
        preferred_codec: Some(codec.to_string()),
        performance_mode: Some(normalize_perf_mode(Some(&parsed.performance_mode))),
    })
}

pub fn collect_boot_info(app_mode: AppMode, explicit_origin: Option<&Path>) -> BootEnvironmentInfo {
    let hostname = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "MinViewer-PC".into());

    let user_dir = default_user_install_dir();
    let machine_dir = default_machine_install_dir();
    let (existing_dir, existing_ver, existing_scope) =
        detect_existing_install_with_scope(explicit_origin);

    let probe_dir = existing_dir
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| user_dir.clone());
    let free_bytes = query_disk_free_bytes(&probe_dir);

    let svc_str = match query_system_service_state() {
        SystemServiceState::Running => "Running",
        SystemServiceState::Stopped => "Stopped",
        _ => "NotInstalled",
    };

    BootEnvironmentInfo {
        app_mode,
        version: APP_VERSION.to_string(),
        default_device_name: hostname,
        os_version: detect_os_version_string(),
        os_lang: detect_os_ui_language(),
        is_elevated: is_current_process_elevated(),
        user_install_dir: user_dir.to_string_lossy().to_string(),
        machine_install_dir: machine_dir.to_string_lossy().to_string(),
        existing_install_dir: existing_dir,
        existing_version: existing_ver,
        existing_scope,
        existing_settings: read_existing_user_settings(),
        service_state: svc_str.to_string(),
        firewall_configured: is_firewall_rule_configured(),
        autostart_enabled: is_user_autostart_enabled(),
        free_space_bytes: free_bytes,
        estimated_required_bytes: 28 * 1024 * 1024,
    }
}

/// Hợp nhất cấu hình cá nhân hóa của người dùng vào `settings.json` mà bảo toàn 100% danh bạ, nhật ký & khóa DPAPI sẵn có
pub fn write_personalized_settings_to_dir(
    data_dir: &Path,
    plan: &SetupPlanPayload,
) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Không thể tạo thư mục cấu hình {}: {e}", data_dir.display()))?;
    let settings_file = data_dir.join("settings.json");

    let codec = if plan.preferred_codec == "H264AnnexB" {
        VideoCodec::H264AnnexB
    } else {
        VideoCodec::DirtyTilesJpeg
    };

    let merged = if let Ok(existing_raw) = fs::read_to_string(&settings_file) {
        if let Ok(mut disk) = serde_json::from_str::<PersistedSettingsDiskCompat>(&existing_raw) {
            disk.device_name = plan.device_name.trim().to_string();
            disk.theme = plan.theme.clone();
            disk.language = plan.language.clone();
            disk.preferred_codec = codec;
            if let Some(pm) = plan.performance_mode.as_deref() {
                disk.performance_mode = normalize_perf_mode(Some(pm));
            }
            disk.launch_at_startup = plan.launch_at_startup;
            disk
        } else {
            default_persisted_from_plan(plan, codec)
        }
    } else {
        default_persisted_from_plan(plan, codec)
    };

    let json = serde_json::to_string_pretty(&merged)
        .map_err(|e| format!("Lỗi tuần tự hóa cấu hình: {e}"))?;
    fs::write(&settings_file, json)
        .map_err(|e| format!("Lỗi ghi tệp cấu hình {}: {e}", settings_file.display()))
}

fn default_persisted_from_plan(
    plan: &SetupPlanPayload,
    codec: VideoCodec,
) -> PersistedSettingsDiskCompat {
    PersistedSettingsDiskCompat {
        device_name: plan.device_name.trim().to_string(),
        enable_fallback_relay: true,
        enable_lan_discovery: true,
        unattended_enabled: false,
        encrypted_unattended_dpapi_b64: String::new(),
        permissions: HostPermissions::default(),
        preferred_codec: codec,
        theme: plan.theme.clone(),
        performance_mode: normalize_perf_mode(plan.performance_mode.as_deref()),
        language: plan.language.clone(),
        launch_at_startup: plan.launch_at_startup,
        start_minimized_to_tray: true,
        minimize_to_tray: true,
        saved_peers: Vec::new(),
        audit_logs: Vec::new(),
        extra: serde_json::Map::new(),
    }
}

/// Thông tin trạng thái cài đặt hiện có trên máy phục vụ luồng nâng cấp tự động (`--auto-upgrade`)
#[derive(Debug, Clone)]
pub struct ExistingInstallUpgradeSnapshot {
    pub target_dir: PathBuf,
    pub per_machine: bool,
    pub service_installed: bool,
    pub firewall_configured: bool,
    pub autostart_enabled: bool,
    pub has_desktop_shortcut: bool,
    pub has_start_menu_shortcut: bool,
}

pub fn normalize_path_key(p: &Path) -> String {
    let raw = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = raw.to_string_lossy().replace('/', "\\");
    s.strip_prefix(r"\\?\")
        .unwrap_or(&s)
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

pub fn is_firewall_rule_configured() -> bool {
    let mut cmd = Command::new("netsh");
    cmd.args([
        "advfirewall",
        "firewall",
        "show",
        "rule",
        &format!("name={FIREWALL_RULE_NAME}"),
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.output().map(|o| o.status.success()).unwrap_or(false)
}

pub fn inspect_existing_installation_for_upgrade(
    explicit_target_dir: Option<&Path>,
) -> ExistingInstallUpgradeSnapshot {
    #[cfg(windows)]
    let (hklm_loc, hkcu_loc, autostart_enabled) = {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        let lm = read_reg_string(HKEY_LOCAL_MACHINE, UNINSTALL_REG_SUBKEY, "InstallLocation")
            .or_else(|| read_reg_string(HKEY_LOCAL_MACHINE, PRODUCT_REG_SUBKEY, ""));
        let cu = read_reg_string(HKEY_CURRENT_USER, UNINSTALL_REG_SUBKEY, "InstallLocation")
            .or_else(|| read_reg_string(HKEY_CURRENT_USER, PRODUCT_REG_SUBKEY, ""));
        let auto = read_reg_string(HKEY_CURRENT_USER, RUN_REG_SUBKEY, APP_PRODUCT_NAME).is_some();
        (lm, cu, auto)
    };

    #[cfg(not(windows))]
    let (hklm_loc, hkcu_loc, autostart_enabled): (Option<String>, Option<String>, bool) =
        (None, None, false);

    let (target_dir, per_machine) = if let Some(exp) = explicit_target_dir {
        let norm_exp = normalize_path_key(exp);
        let matches_hklm = hklm_loc
            .as_deref()
            .map(|d| normalize_path_key(Path::new(d)) == norm_exp)
            .unwrap_or(false);
        let in_prog_files = norm_exp.contains("program files");
        (exp.to_path_buf(), matches_hklm || in_prog_files)
    } else if let Some(lm_dir) = hklm_loc.filter(|d| Path::new(d).exists()) {
        (PathBuf::from(lm_dir), true)
    } else if let Some(cu_dir) = hkcu_loc.filter(|d| Path::new(d).exists()) {
        (PathBuf::from(cu_dir), false)
    } else {
        (default_user_install_dir(), false)
    };

    ExistingInstallUpgradeSnapshot {
        target_dir,
        per_machine,
        service_installed: query_system_service_state() != SystemServiceState::NotInstalled,
        firewall_configured: is_firewall_rule_configured(),
        autostart_enabled,
        has_desktop_shortcut: desktop_shortcut_path().map(|p| p.is_file()).unwrap_or(false),
        has_start_menu_shortcut: start_menu_shortcut_path()
            .map(|p| p.is_file())
            .unwrap_or(false),
    }
}

/// Chờ tiến trình gọi cập nhật thoát hẳn trước khi ghi đè tệp `.exe`
#[cfg(windows)]
pub fn wait_for_process_exit(pid: u32, timeout_ms: u32) {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };
    if pid == 0 || pid == std::process::id() {
        return;
    }
    unsafe {
        if let Ok(hproc) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(hproc, timeout_ms);
            let _ = CloseHandle(hproc);
        }
    }
}

#[cfg(not(windows))]
pub fn wait_for_process_exit(_pid: u32, _timeout_ms: u32) {}

/// Đóng các tiến trình `minviewer.exe` (và `previewer.exe` cũ nếu có) đang chạy để giải phóng khóa tệp
#[cfg(windows)]
pub fn terminate_running_app_processes() {
    use std::mem::size_of;
    use windows::Win32::{
        Foundation::CloseHandle,
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
                PROCESS_TERMINATE,
            },
        },
    };

    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        let my_pid = std::process::id();
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe_name = String::from_utf16_lossy(&entry.szExeFile[..end]);
                if entry.th32ProcessID != my_pid
                    && (exe_name.eq_ignore_ascii_case("minviewer.exe")
                        || exe_name.eq_ignore_ascii_case("previewer.exe"))
                {
                    if let Ok(hproc) = OpenProcess(
                        PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                        false,
                        entry.th32ProcessID,
                    ) {
                        let _ = TerminateProcess(hproc, 0);
                        let _ = WaitForSingleObject(hproc, 2500);
                        let _ = CloseHandle(hproc);
                    }
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
}

#[cfg(not(windows))]
pub fn terminate_running_app_processes() {}

fn remove_legacy_program_dir_if_safe(candidate: &Path, new_target_dir: &Path) {
    if candidate == new_target_dir || !candidate.is_dir() {
        return;
    }
    let has_legacy_exe = candidate.join("previewer.exe").is_file();
    let ends_with_legacy = candidate
        .file_name()
        .map(|n| n.eq_ignore_ascii_case(LEGACY_PRODUCT_NAME))
        .unwrap_or(false);
    if has_legacy_exe && ends_with_legacy {
        let _ = fs::remove_dir_all(candidate);
    }
}

/// Dọn dẹp lối tắt, khóa Registry cấp User và thư mục cài đặt Per-User của bản `PreViewer` cũ (giữ nguyên `%APPDATA%\PreViewer`)
pub fn cleanup_legacy_previewer_user_artifacts(new_target_dir: &Path) {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let _ = fs::remove_file(PathBuf::from(profile).join("Desktop").join("PreViewer.lnk"));
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let _ = fs::remove_file(
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("PreViewer.lnk"),
        );
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let legacy_user_dir = PathBuf::from(local)
            .join("Programs")
            .join(LEGACY_PRODUCT_NAME);
        remove_legacy_program_dir_if_safe(&legacy_user_dir, new_target_dir);
    }

    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::HKEY_CURRENT_USER;
        if let Some(old_loc) =
            read_reg_string(HKEY_CURRENT_USER, LEGACY_UNINSTALL_REG_SUBKEY, "InstallLocation")
        {
            remove_legacy_program_dir_if_safe(Path::new(&old_loc), new_target_dir);
        }
        delete_reg_value(HKEY_CURRENT_USER, RUN_REG_SUBKEY, LEGACY_PRODUCT_NAME);
        delete_reg_tree(HKEY_CURRENT_USER, LEGACY_UNINSTALL_REG_SUBKEY);
        delete_reg_tree(HKEY_CURRENT_USER, LEGACY_PUBLISHER_REG_SUBKEY);
    }
}

/// Dọn dẹp dịch vụ `PreViewerService`, quy tắc tường lửa, khóa Registry HKLM và thư mục cài đặt hệ thống của bản `PreViewer` cũ
pub fn cleanup_legacy_previewer_machine_artifacts(new_target_dir: &Path) {
    mv_service::uninstall_legacy_service_if_present();
    let _ = Command::new("netsh")
        .args([
            "advfirewall",
            "firewall",
            "delete",
            "rule",
            &format!("name={LEGACY_FIREWALL_RULE_NAME}"),
        ])
        .output();

    if let Ok(pf) = std::env::var("ProgramW6432").or_else(|_| std::env::var("PROGRAMFILES")) {
        let legacy_pf_dir = PathBuf::from(pf).join(LEGACY_PRODUCT_NAME);
        remove_legacy_program_dir_if_safe(&legacy_pf_dir, new_target_dir);
    }

    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
        if let Some(old_loc) =
            read_reg_string(HKEY_LOCAL_MACHINE, LEGACY_UNINSTALL_REG_SUBKEY, "InstallLocation")
        {
            remove_legacy_program_dir_if_safe(Path::new(&old_loc), new_target_dir);
        }
        delete_reg_tree(HKEY_LOCAL_MACHINE, LEGACY_UNINSTALL_REG_SUBKEY);
        delete_reg_tree(HKEY_LOCAL_MACHINE, LEGACY_PUBLISHER_REG_SUBKEY);
    }
}

#[cfg(windows)]
pub fn create_windows_shortcut(
    lnk_path: &Path,
    target_exe: &Path,
    working_dir: &Path,
    description: &str,
) -> Result<(), String> {
    use windows::{
        core::{Interface, PCWSTR},
        Win32::{
            System::Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile,
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
            },
            UI::Shell::{IShellLinkW, ShellLink},
        },
    };

    if let Some(parent) = lnk_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result = (|| -> Result<(), String> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("Không thể khởi tạo IShellLinkW: {e}"))?;
            let wtarget = to_wide_nul(&target_exe.to_string_lossy());
            let wwork = to_wide_nul(&working_dir.to_string_lossy());
            let wdesc = to_wide_nul(description);

            link.SetPath(PCWSTR(wtarget.as_ptr()))
                .map_err(|e| e.to_string())?;
            link.SetWorkingDirectory(PCWSTR(wwork.as_ptr()))
                .map_err(|e| e.to_string())?;
            link.SetDescription(PCWSTR(wdesc.as_ptr()))
                .map_err(|e| e.to_string())?;
            link.SetIconLocation(PCWSTR(wtarget.as_ptr()), 0)
                .map_err(|e| e.to_string())?;

            let persist: IPersistFile = link.cast().map_err(|e| e.to_string())?;
            let wlnk = to_wide_nul(&lnk_path.to_string_lossy());
            persist
                .Save(PCWSTR(wlnk.as_ptr()), true)
                .map_err(|e| format!("Lỗi lưu Shortcut {}: {e}", lnk_path.display()))
        })();
        CoUninitialize();
        result
    }
}

pub fn desktop_shortcut_path() -> Option<PathBuf> {
    std::env::var("USERPROFILE")
        .ok()
        .map(|p| PathBuf::from(p).join("Desktop").join("MinViewer.lnk"))
}

pub fn start_menu_shortcut_path() -> Option<PathBuf> {
    std::env::var("APPDATA").ok().map(|p| {
        PathBuf::from(p)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("MinViewer.lnk")
    })
}

#[cfg(windows)]
pub fn configure_user_autostart(enable: bool, exe_path: &Path) -> Result<(), String> {
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;
    if enable {
        let cmd = format!("\"{}\" --autostart", exe_path.display());
        write_reg_string(HKEY_CURRENT_USER, RUN_REG_SUBKEY, APP_PRODUCT_NAME, &cmd)?;
        delete_reg_value(
            HKEY_CURRENT_USER,
            STARTUP_APPROVED_RUN_SUBKEY,
            APP_PRODUCT_NAME,
        );
        Ok(())
    } else {
        delete_reg_value(HKEY_CURRENT_USER, RUN_REG_SUBKEY, APP_PRODUCT_NAME);
        delete_reg_value(
            HKEY_CURRENT_USER,
            STARTUP_APPROVED_RUN_SUBKEY,
            APP_PRODUCT_NAME,
        );
        Ok(())
    }
}

#[cfg(windows)]
pub fn write_uninstall_registry(
    per_machine: bool,
    install_dir: &Path,
    installed_bytes: u64,
) -> Result<(), String> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let root = if per_machine {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    };

    let main_exe = install_dir.join("minviewer.exe");
    let uninst_exe = install_dir.join("uninstall.exe");
    let dir_str = install_dir.to_string_lossy().to_string();

    write_reg_string(root, PRODUCT_REG_SUBKEY, "", &dir_str)?;
    write_reg_string(root, UNINSTALL_REG_SUBKEY, "DisplayName", APP_PRODUCT_NAME)?;
    write_reg_string(
        root,
        UNINSTALL_REG_SUBKEY,
        "DisplayIcon",
        &format!("\"{}\"", main_exe.display()),
    )?;
    write_reg_string(root, UNINSTALL_REG_SUBKEY, "DisplayVersion", APP_VERSION)?;
    write_reg_string(root, UNINSTALL_REG_SUBKEY, "Publisher", APP_PUBLISHER)?;
    write_reg_string(root, UNINSTALL_REG_SUBKEY, "InstallLocation", &dir_str)?;
    write_reg_string(
        root,
        UNINSTALL_REG_SUBKEY,
        "UninstallString",
        &format!("\"{}\"", uninst_exe.display()),
    )?;
    write_reg_string(
        root,
        UNINSTALL_REG_SUBKEY,
        "QuietUninstallString",
        &format!("\"{}\" --silent", uninst_exe.display()),
    )?;
    write_reg_dword(root, UNINSTALL_REG_SUBKEY, "NoModify", 1)?;
    write_reg_dword(root, UNINSTALL_REG_SUBKEY, "NoRepair", 0)?;
    let size_kb = ((installed_bytes / 1024).max(1024)) as u32;
    write_reg_dword(root, UNINSTALL_REG_SUBKEY, "EstimatedSize", size_kb)?;
    Ok(())
}

pub fn apply_firewall_rules(enable: bool, exe_path: Option<&Path>) -> Result<(), String> {
    // Luôn xóa rule cũ (bao gồm cả rule PreViewer cũ) để tránh trùng lặp khi nâng cấp hoặc sửa chữa
    for rule_name in [FIREWALL_RULE_NAME, LEGACY_FIREWALL_RULE_NAME] {
        let _ = Command::new("netsh")
            .args([
                "advfirewall",
                "firewall",
                "delete",
                "rule",
                &format!("name={rule_name}"),
            ])
            .output();
    }

    if enable {
        let Some(exe) = exe_path else {
            return Ok(());
        };
        let prog_arg = format!("program={}", exe.display());
        for dir in ["in", "out"] {
            let out = Command::new("netsh")
                .args([
                    "advfirewall",
                    "firewall",
                    "add",
                    "rule",
                    &format!("name={FIREWALL_RULE_NAME}"),
                    &format!("dir={dir}"),
                    "action=allow",
                    &prog_arg,
                    "enable=yes",
                    "profile=any",
                ])
                .output()
                .map_err(|e| format!("Không thể gọi netsh advfirewall: {e}"))?;
            if !out.status.success() {
                return Err(format!(
                    "Cấu hình Windows Firewall ({dir}) thất bại (mã {:?})",
                    out.status.code()
                ));
            }
        }
    }
    Ok(())
}

/// Dọn dẹp an toàn các tệp tạm cũ của bộ cài (`%TEMP%\MinViewer-Installer-WV2\*` và `%TEMP%\MinViewer-Maint-*.exe`)
/// bằng Rust `std::fs` thuần mà KHÔNG gọi tiến trình ẩn `cmd.exe /C ping ... & del` (tránh false-positive trên Microsoft ISG / Smart App Control).
pub fn cleanup_stale_installer_temp_artifacts() {
    let temp_root = std::env::temp_dir();
    let my_pid_str = std::process::id().to_string();

    let wv2_root = temp_root.join("MinViewer-Installer-WV2");
    if let Ok(entries) = fs::read_dir(&wv2_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            if !name.ends_with(&format!("-{my_pid_str}")) && p.is_dir() {
                let _ = fs::remove_dir_all(&p);
            }
        }
        let _ = fs::remove_dir(&wv2_root);
    }

    if let Ok(entries) = fs::read_dir(&temp_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                let is_maint = name.starts_with("MinViewer-Maint-") && name.ends_with(".exe");
                let is_me = name == format!("MinViewer-Maint-{my_pid_str}.exe");
                if is_maint && !is_me {
                    let _ = fs::remove_file(&p);
                }
            }
        }
    }
}

/// Thử xóa trực tiếp tệp/thư mục tạm bằng `std::fs`, và nếu còn khóa handle (ví dụ tệp `.exe` đang chạy ở `%TEMP%`)
/// thì đăng ký dọn qua Win32 API chuẩn `MoveFileExW(..., MOVEFILE_DELAY_UNTIL_REBOOT)` (nếu tiến trình có quyền Admin).
pub fn register_deferred_temp_delete(target: &Path) {
    if target.is_dir() {
        if fs::remove_dir_all(target).is_ok() {
            return;
        }
    } else if target.is_file() && fs::remove_file(target).is_ok() {
        return;
    }

    #[cfg(windows)]
    unsafe {
        use windows::{
            core::PCWSTR,
            Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT},
        };
        let wtarget = to_wide_nul(&target.to_string_lossy());
        let _ = MoveFileExW(
            PCWSTR(wtarget.as_ptr()),
            PCWSTR::null(),
            MOVEFILE_DELAY_UNTIL_REBOOT,
        );
    }
}

#[cfg(windows)]
pub fn pick_folder_dialog(initial_dir: &str) -> Option<PathBuf> {
    use windows::{
        core::PCWSTR,
        Win32::{
            System::Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
                COINIT_APARTMENTTHREADED,
            },
            UI::Shell::{
                FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
                FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
            },
        },
    };

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let picked = (|| -> Option<PathBuf> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dialog.GetOptions().ok()?;
            dialog
                .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
                .ok()?;

            let probe = Path::new(initial_dir);
            let existing = if probe.is_dir() {
                Some(probe.to_path_buf())
            } else {
                probe.parent().filter(|p| p.is_dir()).map(Path::to_path_buf)
            };
            if let Some(folder) = existing {
                let wfolder = to_wide_nul(&folder.to_string_lossy());
                if let Ok(item) =
                    SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wfolder.as_ptr()), None)
                {
                    let _ = dialog.SetFolder(&item);
                }
            }

            dialog.Show(None).ok()?;
            let result_item = dialog.GetResult().ok()?;
            let pwstr = result_item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let s = pwstr.to_string().ok()?;
            windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as *const _));
            Some(PathBuf::from(s))
        })();
        CoUninitialize();
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personalized_settings_merge_preserves_peers_and_dpapi_secret() {
        let temp_dir = std::env::temp_dir().join(format!("mv_inst_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();

        let existing = serde_json::json!({
            "device_name": "OLD-PC",
            "enable_fallback_relay": true,
            "enable_lan_discovery": true,
            "unattended_enabled": true,
            "encrypted_unattended_dpapi_b64": "SECRET_DPAPI_BLOB_B64",
            "permissions": {
                "allow_input": true,
                "allow_clipboard": true,
                "allow_file_transfer": true,
                "allow_audio": true,
                "allow_system_actions": false
            },
            "preferred_codec": "DirtyTilesJpeg",
            "theme": "dark",
            "saved_peers": [{"partner_id": "123456782", "alias": "Office"}],
            "audit_logs": []
        });
        fs::write(
            temp_dir.join("settings.json"),
            serde_json::to_string_pretty(&existing).unwrap(),
        )
        .unwrap();

        let plan = SetupPlanPayload {
            mode: "personal".into(),
            install_dir: "C:\\Test".into(),
            scope: "currentUser".into(),
            device_name: "Laptop-Cua-Minh".into(),
            theme: "light".into(),
            language: "en".into(),
            preferred_codec: "H264AnnexB".into(),
            performance_mode: Some("low_spec".into()),
            install_service: false,
            configure_firewall: false,
            launch_at_startup: false,
            create_desktop_shortcut: true,
            create_start_menu_shortcut: true,
        };

        write_personalized_settings_to_dir(&temp_dir, &plan).unwrap();

        let updated_raw = fs::read_to_string(temp_dir.join("settings.json")).unwrap();
        let updated: PersistedSettingsDiskCompat = serde_json::from_str(&updated_raw).unwrap();
        assert_eq!(updated.device_name, "Laptop-Cua-Minh");
        assert_eq!(updated.theme, "light");
        assert_eq!(updated.language, "en");
        assert_eq!(updated.preferred_codec, VideoCodec::H264AnnexB);
        assert_eq!(updated.performance_mode, "low_spec");
        assert!(!updated.launch_at_startup);
        assert!(updated.start_minimized_to_tray);
        assert!(updated.minimize_to_tray);
        assert_eq!(
            updated.encrypted_unattended_dpapi_b64,
            "SECRET_DPAPI_BLOB_B64"
        );
        assert_eq!(updated.saved_peers.len(), 1);

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
