pub mod elevated_worker;
pub mod system_ops;
pub mod webview_guard;
pub mod window_shell;

include!(concat!(env!("OUT_DIR"), "/ui_assets.rs"));
include!(concat!(env!("OUT_DIR"), "/payload_meta.rs"));

use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};
use std::io::Read;

pub const APP_PRODUCT_NAME: &str = "MinViewer";
pub const APP_PUBLISHER: &str = "MinViewer P2P";
pub const APP_BUNDLE_ID: &str = "com.minviewer.remotedesktop";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const FIREWALL_RULE_NAME: &str = "MinViewer P2P Engine";

pub const LEGACY_PRODUCT_NAME: &str = "PreViewer";
pub const LEGACY_FIREWALL_RULE_NAME: &str = "PreViewer P2P Engine";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppMode {
    Setup,
    Uninstall,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingUserSettingsSummary {
    pub device_name: Option<String>,
    pub theme: Option<String>,
    pub language: Option<String>,
    pub preferred_codec: Option<String>,
    #[serde(default)]
    pub performance_mode: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootEnvironmentInfo {
    pub app_mode: AppMode,
    pub version: String,
    pub default_device_name: String,
    pub os_version: String,
    pub os_lang: String,
    pub is_elevated: bool,
    pub user_install_dir: String,
    pub machine_install_dir: String,
    pub existing_install_dir: Option<String>,
    pub existing_version: Option<String>,
    pub existing_scope: Option<String>,
    pub existing_settings: Option<ExistingUserSettingsSummary>,
    pub service_state: String,
    pub firewall_configured: bool,
    pub autostart_enabled: bool,
    pub free_space_bytes: u64,
    pub estimated_required_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupPlanPayload {
    pub mode: String, // "personal" | "office247" | "portable"
    pub install_dir: String,
    pub scope: String, // "currentUser" | "perMachine"
    pub device_name: String,
    pub theme: String, // "dark" | "light"
    pub language: String, // "vi" | "en"
    pub preferred_codec: String, // "DirtyTilesJpeg" | "H264AnnexB"
    #[serde(default)]
    pub performance_mode: Option<String>, // "full" | "balanced" | "low_spec"
    pub install_service: bool,
    pub configure_firewall: bool,
    pub launch_at_startup: bool,
    pub create_desktop_shortcut: bool,
    pub create_start_menu_shortcut: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionSummary {
    pub exe_path: String,
    pub install_dir: String,
    pub portable: bool,
    pub portable_data_dir: Option<String>,
    pub service_installed: bool,
    pub firewall_configured: bool,
}

pub struct EmbeddedPayloads {
    pub compressed_main_exe: &'static [u8],
    pub main_exe_blake3: &'static str,
    pub compressed_uninstall_exe: &'static [u8],
    pub uninstall_exe_blake3: &'static str,
}

pub fn decompress_zlib(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut decoder = ZlibDecoder::new(data);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|e| format!("Giải nén tệp cài đặt thất bại: {e}"))?;
    Ok(out)
}

/// Giải nén payload nhúng và đối chiếu mã băm toàn vẹn BLAKE3 biên dịch cứng bên trong binary đã ký
pub fn decompress_zlib_verified(data: &[u8], expected_blake3_hex: &str) -> Result<Vec<u8>, String> {
    let out = decompress_zlib(data)?;
    let actual = blake3::hash(&out).to_hex();
    if actual.as_str() != expected_blake3_hex {
        return Err(
            "Xác thực toàn vẹn BLAKE3 gói cài đặt nhúng thất bại — tệp có thể đã bị hỏng hoặc bị can thiệp."
                .into(),
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::ZlibEncoder, Compression};
    use std::io::Write;

    #[test]
    fn zlib_roundtrip_and_blake3_verification() {
        let sample = b"MinViewer Setup Payload Integrity Check 2026";
        let expected = blake3::hash(sample).to_hex().to_string();
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
        enc.write_all(sample).unwrap();
        let compressed = enc.finish().unwrap();

        let restored = decompress_zlib_verified(&compressed, &expected).unwrap();
        assert_eq!(restored, sample);

        assert!(
            decompress_zlib_verified(&compressed, "0000000000000000000000000000000000000000000000000000000000000000")
                .is_err()
        );
    }

    #[test]
    fn embedded_ui_html_is_present() {
        let asset = get_ui_asset("/");
        assert!(asset.is_some());
        let (mime, bytes) = asset.unwrap();
        assert!(mime.starts_with("text/html"));
        assert!(!bytes.is_empty());
    }
}
