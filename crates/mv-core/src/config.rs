use base64::{engine::general_purpose::STANDARD as B64, Engine};
use mv_protocol::{DerivedPasswordMaterial, HostPermissions, VideoCodec};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Một thiết bị đã từng kết nối hoặc lưu trong Danh bạ
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedPeerEntry {
    pub partner_id: String,
    pub alias: String,
    pub hostname: String,
    pub os_name: String,
    pub is_favorite: bool,
    pub last_connected_unix_ms: u64,
}

/// Một dòng nhật ký kiểm toán bảo mật (hiển thị trong mục Nhật ký bảo mật)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityAuditEntry {
    pub id: String,
    pub timestamp_ms: u64,
    pub event_type: String,
    pub peer_name: String,
    pub peer_id: String,
    pub details: String,
}

fn default_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "MinViewer-PC".into())
}

fn default_codec() -> VideoCodec {
    VideoCodec::DirtyTilesJpeg
}

fn default_theme() -> String {
    "dark".into()
}

fn default_language() -> String {
    "vi".into()
}

fn default_auto_check_updates() -> bool {
    true
}

fn default_true() -> bool {
    true
}

fn default_backdrop_material() -> String {
    "mica".into()
}

fn default_performance_mode() -> String {
    "balanced".into()
}

fn default_theme_mode() -> String {
    "vision-glass".into()
}

fn default_backdrop_frost() -> f32 {
    0.24
}

fn default_menu_expanded_frost() -> f32 {
    0.92
}

fn default_backdrop_blur_mode() -> String {
    "acrylic".into()
}

/// Chuẩn hóa chế độ hiệu năng (`full` | `balanced` | `low_spec`)
pub fn normalize_performance_mode(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "full" | "rich" | "quality" => "full",
        "low_spec" | "low-spec" | "lite" | "performance" => "low_spec",
        _ => "balanced",
    }
}

/// Cấu hình giao diện & vận hành gửi qua lại giữa Backend và Frontend (KHÔNG chứa mật khẩu văn bản thuần!)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default = "default_device_name")]
    pub device_name: String,
    #[serde(default = "default_true")]
    pub enable_fallback_relay: bool,
    #[serde(default = "default_true")]
    pub enable_lan_discovery: bool,
    #[serde(default)]
    pub unattended_enabled: bool,
    #[serde(default)]
    pub has_unattended_password: bool,
    #[serde(default)]
    pub permissions: HostPermissions,
    #[serde(default = "default_codec")]
    pub preferred_codec: VideoCodec,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_theme_mode")]
    pub theme_mode: String,
    #[serde(default = "default_backdrop_frost")]
    pub backdrop_frost: f32,
    #[serde(default = "default_menu_expanded_frost")]
    pub menu_expanded_frost: f32,
    #[serde(default = "default_backdrop_blur_mode")]
    pub backdrop_blur_mode: String,
    #[serde(default = "default_backdrop_material")]
    pub backdrop_material: String,
    #[serde(default = "default_performance_mode")]
    pub performance_mode: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_auto_check_updates")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub launch_at_startup: bool,
    #[serde(default = "default_true")]
    pub start_minimized_to_tray: bool,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub skipped_update_version: Option<String>,
    #[serde(default)]
    pub update_manifest_url: Option<String>,
    #[serde(default)]
    pub saved_peers: Vec<SavedPeerEntry>,
    #[serde(default)]
    pub audit_logs: Vec<SecurityAuditEntry>,
}

/// Định dạng lưu trữ nội bộ trên đĩa cứng (`settings.json`), bảo vệ bí mật Unattended bằng Windows DPAPI
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedSettingsDisk {
    #[serde(default = "default_device_name")]
    pub device_name: String,
    #[serde(default = "default_true")]
    pub enable_fallback_relay: bool,
    #[serde(default = "default_true")]
    pub enable_lan_discovery: bool,
    #[serde(default)]
    pub unattended_enabled: bool,
    #[serde(default)]
    pub encrypted_unattended_dpapi_b64: String,
    #[serde(default)]
    pub permissions: HostPermissions,
    #[serde(default = "default_codec")]
    pub preferred_codec: VideoCodec,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_theme_mode")]
    pub theme_mode: String,
    #[serde(default = "default_backdrop_frost")]
    pub backdrop_frost: f32,
    #[serde(default = "default_menu_expanded_frost")]
    pub menu_expanded_frost: f32,
    #[serde(default = "default_backdrop_blur_mode")]
    pub backdrop_blur_mode: String,
    #[serde(default = "default_backdrop_material")]
    pub backdrop_material: String,
    #[serde(default = "default_performance_mode")]
    pub performance_mode: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_auto_check_updates")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub launch_at_startup: bool,
    #[serde(default = "default_true")]
    pub start_minimized_to_tray: bool,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub skipped_update_version: Option<String>,
    #[serde(default)]
    pub update_manifest_url: Option<String>,
    #[serde(default)]
    pub saved_peers: Vec<SavedPeerEntry>,
    #[serde(default)]
    pub audit_logs: Vec<SecurityAuditEntry>,
}

impl Default for AppSettings {
    fn default() -> Self {
        let hostname = std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "MinViewer-PC".into());
        Self {
            device_name: hostname,
            enable_fallback_relay: true, // Mặc định bật hỗ trợ điều phối đục lỗ NAT hai chiều qua Internet
            enable_lan_discovery: true,
            unattended_enabled: false,
            has_unattended_password: false,
            permissions: HostPermissions::default(),
            preferred_codec: VideoCodec::DirtyTilesJpeg,
            theme: "dark".into(),
            theme_mode: default_theme_mode(),
            backdrop_frost: default_backdrop_frost(),
            menu_expanded_frost: default_menu_expanded_frost(),
            backdrop_blur_mode: default_backdrop_blur_mode(),
            backdrop_material: default_backdrop_material(),
            performance_mode: default_performance_mode(),
            language: default_language(),
            auto_check_updates: true,
            launch_at_startup: false,
            start_minimized_to_tray: true,
            minimize_to_tray: true,
            skipped_update_version: None,
            update_manifest_url: None,
            saved_peers: Vec::new(),
            audit_logs: Vec::new(),
        }
    }
}

pub fn app_data_dir() -> PathBuf {
    if let Ok(custom_dir) = std::env::var("MINVIEWER_DATA_DIR") {
        let trimmed = custom_dir.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            let _ = std::fs::create_dir_all(&p);
            return p;
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let p = PathBuf::from(appdata).join("MinViewer");
        let _ = std::fs::create_dir_all(&p);
        return p;
    }
    let fallback = std::env::temp_dir().join("MinViewer");
    let _ = std::fs::create_dir_all(&fallback);
    fallback
}

pub fn settings_file_path() -> PathBuf {
    app_data_dir().join("settings.json")
}

pub fn identity_key_file_path() -> PathBuf {
    app_data_dir().join("identity.key")
}

fn zeroize_vec(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

#[cfg(windows)]
fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{LocalFree, HLOCAL},
            Security::Cryptography::{
                CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
            },
        },
    };
    let entropy = b"MinViewer-Unattended-DPAPI-Entropy-v1";
    unsafe {
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: plaintext.len() as u32,
            pbData: plaintext.as_ptr() as *mut u8,
        };
        let ent_blob = CRYPT_INTEGER_BLOB {
            cbData: entropy.len() as u32,
            pbData: entropy.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        CryptProtectData(
            &in_blob,
            PCWSTR::null(),
            Some(&ent_blob),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| format!("Lỗi mã hóa Windows DPAPI: {e}"))?;
        let out = if out_blob.pbData.is_null() || out_blob.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec()
        };
        if !out_blob.pbData.is_null() {
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData as *mut _)));
        }
        Ok(out)
    }
}

#[cfg(windows)]
fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::{
            CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    let entropy = b"MinViewer-Unattended-DPAPI-Entropy-v1";
    unsafe {
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: ciphertext.len() as u32,
            pbData: ciphertext.as_ptr() as *mut u8,
        };
        let ent_blob = CRYPT_INTEGER_BLOB {
            cbData: entropy.len() as u32,
            pbData: entropy.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(
            &in_blob,
            None,
            Some(&ent_blob),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .map_err(|e| format!("Lỗi giải mã Windows DPAPI: {e}"))?;
        let out = if out_blob.pbData.is_null() || out_blob.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec()
        };
        if !out_blob.pbData.is_null() {
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData as *mut _)));
        }
        Ok(out)
    }
}

#[cfg(not(windows))]
fn dpapi_protect(_plaintext: &[u8]) -> Result<Vec<u8>, String> {
    Err("Lưu mật khẩu truy cập cố định yêu cầu Windows DPAPI".into())
}

#[cfg(not(windows))]
fn dpapi_unprotect(_ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    Err("Giải mã mật khẩu truy cập cố định yêu cầu Windows DPAPI".into())
}

/// Mã hóa cấu trúc khóa dẫn xuất của mật khẩu cố định bằng Windows DPAPI thành chuỗi Base64
pub fn encrypt_unattended_material_dpapi(mat: &DerivedPasswordMaterial) -> Result<String, String> {
    let mut raw = postcard::to_allocvec(mat).map_err(|e| e.to_string())?;
    let protected_res = dpapi_protect(&raw);
    zeroize_vec(&mut raw);
    let protected = protected_res?;
    Ok(B64.encode(protected))
}

/// Giải mã tài liệu mật mã của mật khẩu cố định từ chuỗi Base64 DPAPI
pub fn decrypt_unattended_material_dpapi(b64: &str) -> Option<DerivedPasswordMaterial> {
    if b64.trim().is_empty() {
        return None;
    }
    let encrypted = B64.decode(b64.trim()).ok()?;
    let mut raw = dpapi_unprotect(&encrypted).ok()?;
    let decoded = postcard::from_bytes(&raw).ok();
    zeroize_vec(&mut raw);
    decoded
}

/// Tải cấu hình từ đĩa cứng, trả về `(AppSettings an toàn cho UI, chuỗi DPAPI lưu trên đĩa)`
pub fn load_settings_with_secret() -> (AppSettings, String) {
    let p = settings_file_path();
    if let Ok(raw) = std::fs::read_to_string(&p) {
        if let Ok(disk) = serde_json::from_str::<PersistedSettingsDisk>(&raw) {
            let has_pw = decrypt_unattended_material_dpapi(&disk.encrypted_unattended_dpapi_b64)
                .is_some();
            // Nếu blob DPAPI trên đĩa không giải mã được (VD: máy/user khác hoặc hỏng), xóa blob hỏng khỏi bộ nhớ
            // để tránh `update_app_settings` hiểu nhầm là đang có mật khẩu cố định.
            let valid_secret_b64 = if has_pw {
                disk.encrypted_unattended_dpapi_b64
            } else {
                String::new()
            };
            let ui_cfg = AppSettings {
                device_name: disk.device_name,
                enable_fallback_relay: disk.enable_fallback_relay,
                enable_lan_discovery: disk.enable_lan_discovery,
                unattended_enabled: disk.unattended_enabled && has_pw,
                has_unattended_password: has_pw,
                permissions: disk.permissions,
                preferred_codec: disk.preferred_codec,
                theme: disk.theme,
                theme_mode: disk.theme_mode,
                backdrop_frost: disk.backdrop_frost.clamp(0.0, 1.0),
                menu_expanded_frost: disk.menu_expanded_frost.clamp(0.65, 0.98),
                backdrop_blur_mode: disk.backdrop_blur_mode,
                backdrop_material: disk.backdrop_material,
                performance_mode: normalize_performance_mode(&disk.performance_mode).into(),
                language: disk.language,
                auto_check_updates: disk.auto_check_updates,
                launch_at_startup: disk.launch_at_startup,
                start_minimized_to_tray: disk.start_minimized_to_tray,
                minimize_to_tray: disk.minimize_to_tray,
                skipped_update_version: disk.skipped_update_version,
                update_manifest_url: disk.update_manifest_url,
                saved_peers: disk.saved_peers,
                audit_logs: disk.audit_logs,
            };
            return (ui_cfg, valid_secret_b64);
        }
    }
    (AppSettings::default(), String::new())
}

pub fn save_settings_with_secret(cfg: &AppSettings, encrypted_dpapi_b64: &str) {
    let disk = PersistedSettingsDisk {
        device_name: cfg.device_name.clone(),
        enable_fallback_relay: cfg.enable_fallback_relay,
        enable_lan_discovery: cfg.enable_lan_discovery,
        unattended_enabled: cfg.unattended_enabled && !encrypted_dpapi_b64.is_empty(),
        encrypted_unattended_dpapi_b64: encrypted_dpapi_b64.to_string(),
        permissions: cfg.permissions,
        preferred_codec: cfg.preferred_codec,
        theme: cfg.theme.clone(),
        theme_mode: cfg.theme_mode.clone(),
        backdrop_frost: cfg.backdrop_frost.clamp(0.0, 1.0),
        menu_expanded_frost: cfg.menu_expanded_frost.clamp(0.65, 0.98),
        backdrop_blur_mode: cfg.backdrop_blur_mode.clone(),
        backdrop_material: cfg.backdrop_material.clone(),
        performance_mode: normalize_performance_mode(&cfg.performance_mode).into(),
        language: cfg.language.clone(),
        auto_check_updates: cfg.auto_check_updates,
        launch_at_startup: cfg.launch_at_startup,
        start_minimized_to_tray: cfg.start_minimized_to_tray,
        minimize_to_tray: cfg.minimize_to_tray,
        skipped_update_version: cfg.skipped_update_version.clone(),
        update_manifest_url: cfg.update_manifest_url.clone(),
        saved_peers: cfg.saved_peers.clone(),
        audit_logs: cfg.audit_logs.clone(),
    };
    let p = settings_file_path();
    if let Ok(json) = serde_json::to_string_pretty(&disk) {
        // Ghi nguyên tử qua tệp tạm rồi đổi tên để tránh mất trắng settings.json khi cúp điện/crash
        let tmp = p.with_extension(format!("json.{}.tmp", std::process::id()));
        if let Err(e) = std::fs::write(&tmp, &json).and_then(|_| {
            #[cfg(windows)]
            {
                // Trên Windows std::fs::rename có thể thất bại nếu đích đã tồn tại ở một số filesystem;
                // dùng rename trực tiếp trước, fallback remove+rename hoặc write trực tiếp
                if std::fs::rename(&tmp, &p).is_err() {
                    std::fs::write(&p, &json)?;
                    let _ = std::fs::remove_file(&tmp);
                }
                Ok(())
            }
            #[cfg(not(windows))]
            {
                std::fs::rename(&tmp, &p)
            }
        }) {
            let _ = std::fs::remove_file(&tmp);
            tracing::warn!("Không thể lưu cấu hình vào {}: {e}", p.display());
        }
    }
}

pub fn push_audit_log(
    cfg: &mut AppSettings,
    encrypted_dpapi_b64: &str,
    event_type: &str,
    peer_name: &str,
    peer_id: &str,
    details: &str,
) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    cfg.audit_logs.insert(
        0,
        SecurityAuditEntry {
            id: uuid::Uuid::new_v4().to_string(),
            timestamp_ms: now,
            event_type: event_type.into(),
            peer_name: peer_name.into(),
            peer_id: peer_id.into(),
            details: details.into(),
        },
    );
    if cfg.audit_logs.len() > 200 {
        cfg.audit_logs.truncate(200);
    }
    save_settings_with_secret(cfg, encrypted_dpapi_b64);
}

#[cfg(test)]
mod tests {
    use super::*;
    use mv_protocol::derive_password_material;

    #[test]
    fn windows_dpapi_unattended_material_roundtrip_works() {
        let mat = derive_password_material("842915307", "StrongFixedPw2026!").unwrap();
        let b64 = encrypt_unattended_material_dpapi(&mat).expect("dpapi encrypt");
        assert!(!b64.contains("StrongFixedPw2026"));

        let recovered = decrypt_unattended_material_dpapi(&b64).expect("dpapi decrypt");
        assert_eq!(recovered, mat);
    }

    #[test]
    fn legacy_settings_json_without_language_defaults_to_vietnamese() {
        let legacy_json = r#"{
            "device_name": "OFFICE-PC",
            "enable_fallback_relay": true,
            "enable_lan_discovery": true,
            "unattended_enabled": false,
            "encrypted_unattended_dpapi_b64": "",
            "permissions": {
                "allow_input": true,
                "allow_clipboard": true,
                "allow_file_transfer": true,
                "allow_audio": true,
                "allow_system_actions": false
            },
            "preferred_codec": "DirtyTilesJpeg",
            "theme": "light",
            "saved_peers": [],
            "audit_logs": []
        }"#;
        let parsed: PersistedSettingsDisk = serde_json::from_str(legacy_json).expect("parse legacy");
        assert_eq!(parsed.language, "vi");
        assert_eq!(parsed.theme, "light");
        assert_eq!(parsed.backdrop_material, "mica");
        assert_eq!(parsed.performance_mode, "balanced");
        assert!(parsed.auto_check_updates);
        assert!(!parsed.launch_at_startup);
        assert!(parsed.start_minimized_to_tray);
        assert!(parsed.minimize_to_tray);
        assert!(parsed.skipped_update_version.is_none());
    }

    #[test]
    fn normalize_performance_mode_handles_aliases() {
        assert_eq!(normalize_performance_mode("full"), "full");
        assert_eq!(normalize_performance_mode("RICH"), "full");
        assert_eq!(normalize_performance_mode("low_spec"), "low_spec");
        assert_eq!(normalize_performance_mode("lite"), "low_spec");
        assert_eq!(normalize_performance_mode("unknown"), "balanced");
    }

    #[test]
    fn corrupt_dpapi_blob_returns_none_safely() {
        assert!(decrypt_unattended_material_dpapi("").is_none());
        assert!(decrypt_unattended_material_dpapi("!!!not-valid-base64!!!").is_none());
        assert!(decrypt_unattended_material_dpapi("AAAA").is_none());
    }
}
