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
    pub device_name: String,
    pub enable_fallback_relay: bool,
    pub enable_lan_discovery: bool,
    #[serde(default = "default_true")]
    pub enable_dht_discovery: bool,
    #[serde(default = "default_true")]
    pub enable_stun_probe: bool,
    #[serde(default = "default_true")]
    pub accept_incoming_connections: bool,
    #[serde(default)]
    pub require_interactive_approval: bool,
    #[serde(default)]
    pub blocked_partner_ids: Vec<String>,
    pub unattended_enabled: bool,
    #[serde(default)]
    pub has_unattended_password: bool,
    pub permissions: HostPermissions,
    pub preferred_codec: VideoCodec,
    pub theme: String,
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
    pub saved_peers: Vec<SavedPeerEntry>,
    pub audit_logs: Vec<SecurityAuditEntry>,
}

/// Định dạng lưu trữ nội bộ trên đĩa cứng (`settings.json`), bảo vệ bí mật Unattended bằng Windows DPAPI
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedSettingsDisk {
    pub device_name: String,
    pub enable_fallback_relay: bool,
    pub enable_lan_discovery: bool,
    #[serde(default = "default_true")]
    pub enable_dht_discovery: bool,
    #[serde(default = "default_true")]
    pub enable_stun_probe: bool,
    #[serde(default = "default_true")]
    pub accept_incoming_connections: bool,
    #[serde(default)]
    pub require_interactive_approval: bool,
    #[serde(default)]
    pub blocked_partner_ids: Vec<String>,
    pub unattended_enabled: bool,
    #[serde(default)]
    pub encrypted_unattended_dpapi_b64: String,
    pub permissions: HostPermissions,
    pub preferred_codec: VideoCodec,
    pub theme: String,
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
    pub saved_peers: Vec<SavedPeerEntry>,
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
            enable_dht_discovery: true,
            enable_stun_probe: true,
            accept_incoming_connections: true,
            require_interactive_approval: false,
            blocked_partner_ids: Vec::new(),
            unattended_enabled: false,
            has_unattended_password: false,
            permissions: HostPermissions::default(),
            preferred_codec: VideoCodec::DirtyTilesJpeg,
            theme: "dark".into(),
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

#[cfg(windows)]
fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{LocalFree, HLOCAL},
            Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB},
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
            0,
            &mut out_blob,
        )
        .map_err(|e| format!("Lỗi mã hóa Windows DPAPI: {e}"))?;
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let out = slice.to_vec();
        let _ = LocalFree(Some(HLOCAL(out_blob.pbData as *mut _)));
        Ok(out)
    }
}

#[cfg(windows)]
fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    use windows::Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB},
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
        CryptUnprotectData(&in_blob, None, Some(&ent_blob), None, None, 0, &mut out_blob)
            .map_err(|e| format!("Lỗi giải mã Windows DPAPI: {e}"))?;
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let out = slice.to_vec();
        let _ = LocalFree(Some(HLOCAL(out_blob.pbData as *mut _)));
        Ok(out)
    }
}

#[cfg(not(windows))]
fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    Ok(plaintext.to_vec())
}

#[cfg(not(windows))]
fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, String> {
    Ok(ciphertext.to_vec())
}

/// Mã hóa cấu trúc khóa dẫn xuất của mật khẩu cố định bằng Windows DPAPI thành chuỗi Base64
pub fn encrypt_unattended_material_dpapi(mat: &DerivedPasswordMaterial) -> Result<String, String> {
    let raw = postcard::to_allocvec(mat).map_err(|e| e.to_string())?;
    let protected = dpapi_protect(&raw)?;
    Ok(B64.encode(protected))
}

/// Giải mã tài liệu mật mã của mật khẩu cố định từ chuỗi Base64 DPAPI
pub fn decrypt_unattended_material_dpapi(b64: &str) -> Option<DerivedPasswordMaterial> {
    if b64.trim().is_empty() {
        return None;
    }
    let encrypted = B64.decode(b64.trim()).ok()?;
    let raw = dpapi_unprotect(&encrypted).ok()?;
    postcard::from_bytes(&raw).ok()
}

fn parse_persisted_settings_file(path: &std::path::Path) -> Option<(AppSettings, String)> {
    let raw = std::fs::read_to_string(path).ok()?;
    let disk = serde_json::from_str::<PersistedSettingsDisk>(&raw).ok()?;
    let has_pw = decrypt_unattended_material_dpapi(&disk.encrypted_unattended_dpapi_b64).is_some();
    let ui_cfg = AppSettings {
        device_name: disk.device_name,
        enable_fallback_relay: disk.enable_fallback_relay,
        enable_lan_discovery: disk.enable_lan_discovery,
        enable_dht_discovery: disk.enable_dht_discovery,
        enable_stun_probe: disk.enable_stun_probe,
        accept_incoming_connections: disk.accept_incoming_connections,
        require_interactive_approval: disk.require_interactive_approval,
        blocked_partner_ids: disk.blocked_partner_ids,
        unattended_enabled: disk.unattended_enabled && has_pw,
        has_unattended_password: has_pw,
        permissions: disk.permissions,
        preferred_codec: disk.preferred_codec,
        theme: disk.theme,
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
    Some((ui_cfg, disk.encrypted_unattended_dpapi_b64))
}

fn settings_backup_path(primary: &std::path::Path) -> PathBuf {
    primary.with_extension("json.bak")
}

/// Ghi tệp cấu hình nguyên tử (`tmp` + `sync_all` + sao lưu `.bak` + `MoveFileExW` thay thế tức thì) (P1-06)
pub(crate) fn write_file_atomic(target: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let parent = target
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(app_data_dir);
    let _ = std::fs::create_dir_all(&parent);

    let tmp_name = format!(
        ".settings.{}.{}.tmp",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let tmp_path = parent.join(tmp_name);

    {
        let mut f = std::fs::File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }

    // Lưu bản sao dự phòng hợp lệ gần nhất trước khi thay thế (nếu tệp cũ hợp lệ)
    if let Ok(meta) = std::fs::metadata(target) {
        if meta.is_file() && meta.len() > 2 {
            let bak = settings_backup_path(target);
            let _ = std::fs::copy(target, &bak);
        }
    }

    #[cfg(windows)]
    {
        use windows::{
            core::PCWSTR,
            Win32::Storage::FileSystem::{
                MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
            },
        };
        let src_w: Vec<u16> = tmp_path
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let dst_w: Vec<u16> = target
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let moved = unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if moved.is_err() {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        if let Err(e) = std::fs::rename(&tmp_path, target) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e);
        }
        Ok(())
    }
}

/// Tải cấu hình từ đĩa cứng, trả về `(AppSettings an toàn cho UI, chuỗi DPAPI lưu trên đĩa)`.
/// Tự động khôi phục từ `settings.json.bak` nếu tệp chính bị cắt cụt do sập nguồn đột ngột (P1-06).
pub fn load_settings_with_secret() -> (AppSettings, String) {
    let p = settings_file_path();
    if let Some(loaded) = parse_persisted_settings_file(&p) {
        return loaded;
    }
    let bak = settings_backup_path(&p);
    if let Some(recovered) = parse_persisted_settings_file(&bak) {
        return recovered;
    }
    (AppSettings::default(), String::new())
}

pub fn save_settings_with_secret(cfg: &AppSettings, encrypted_dpapi_b64: &str) {
    let disk = PersistedSettingsDisk {
        device_name: cfg.device_name.clone(),
        enable_fallback_relay: cfg.enable_fallback_relay,
        enable_lan_discovery: cfg.enable_lan_discovery,
        enable_dht_discovery: cfg.enable_dht_discovery,
        enable_stun_probe: cfg.enable_stun_probe,
        accept_incoming_connections: cfg.accept_incoming_connections,
        require_interactive_approval: cfg.require_interactive_approval,
        blocked_partner_ids: cfg.blocked_partner_ids.clone(),
        unattended_enabled: cfg.unattended_enabled && !encrypted_dpapi_b64.is_empty(),
        encrypted_unattended_dpapi_b64: encrypted_dpapi_b64.to_string(),
        permissions: cfg.permissions,
        preferred_codec: cfg.preferred_codec,
        theme: cfg.theme.clone(),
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
        let _ = write_file_atomic(&p, json.as_bytes());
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
        assert!(parsed.enable_dht_discovery);
        assert!(parsed.enable_stun_probe);
        assert!(parsed.accept_incoming_connections);
        assert!(!parsed.require_interactive_approval);
        assert!(parsed.blocked_partner_ids.is_empty());
    }

    #[test]
    fn write_file_atomic_creates_backup_and_recovers_corrupted_primary() {
        let dir = std::env::temp_dir().join(format!("mv_atomic_cfg_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("settings.json");

        let v1 = serde_json::to_string_pretty(&PersistedSettingsDisk {
            device_name: "PC-ONE".into(),
            enable_fallback_relay: true,
            enable_lan_discovery: true,
            enable_dht_discovery: true,
            enable_stun_probe: true,
            accept_incoming_connections: true,
            require_interactive_approval: false,
            blocked_partner_ids: vec![],
            unattended_enabled: false,
            encrypted_unattended_dpapi_b64: String::new(),
            permissions: HostPermissions::default(),
            preferred_codec: VideoCodec::DirtyTilesJpeg,
            theme: "dark".into(),
            backdrop_material: "mica".into(),
            performance_mode: "balanced".into(),
            language: "vi".into(),
            auto_check_updates: true,
            launch_at_startup: false,
            start_minimized_to_tray: true,
            minimize_to_tray: true,
            skipped_update_version: None,
            update_manifest_url: None,
            saved_peers: vec![],
            audit_logs: vec![],
        })
        .unwrap();

        write_file_atomic(&target, v1.as_bytes()).expect("write v1");
        write_file_atomic(&target, v1.replace("PC-ONE", "PC-TWO").as_bytes()).expect("write v2");

        let bak = settings_backup_path(&target);
        assert!(bak.is_file());
        let (parsed_primary, _) = parse_persisted_settings_file(&target).expect("primary ok");
        assert_eq!(parsed_primary.device_name, "PC-TWO");

        // Giả lập cắt cụt tệp chính -> bản sao .bak phải còn nguyên vẹn
        std::fs::write(&target, b"").unwrap();
        assert!(parse_persisted_settings_file(&target).is_none());
        let (recovered, _) = parse_persisted_settings_file(&bak).expect("bak ok");
        assert_eq!(recovered.device_name, "PC-ONE");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_performance_mode_handles_aliases() {
        assert_eq!(normalize_performance_mode("full"), "full");
        assert_eq!(normalize_performance_mode("RICH"), "full");
        assert_eq!(normalize_performance_mode("low_spec"), "low_spec");
        assert_eq!(normalize_performance_mode("lite"), "low_spec");
        assert_eq!(normalize_performance_mode("unknown"), "balanced");
    }
}
