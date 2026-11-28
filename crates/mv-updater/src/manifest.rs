use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const PLATFORM_WINDOWS_X64_SETUP: &str = "windows-x86_64-setup";
pub const PLATFORM_WINDOWS_X64_PORTABLE: &str = "windows-x86_64-portable";

/// Cấu trúc tệp `latest.json` phát hành trên GitHub Releases (hoặc máy chủ tĩnh HTTPS)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub version: String,
    pub pub_date: String,
    #[serde(default)]
    pub notes_vi: String,
    #[serde(default)]
    pub notes_en: String,
    #[serde(default)]
    pub mandatory: bool,
    pub platforms: HashMap<String, PlatformArtifact>,
}

/// Thông tin gói nhị phân theo từng chế độ cài đặt kèm mã băm BLAKE3 & chữ ký số Ed25519
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformArtifact {
    pub url: String,
    pub size_bytes: u64,
    pub blake3: String,
    pub ed25519_sig: String,
}

/// Tạo thông điệp chuẩn hóa để ký/xác thực Ed25519, ràng buộc chặt chẽ:
/// phiên bản + định danh nền tảng + kích thước byte + mã băm BLAKE3 (chống tấn công hạ cấp hoặc tráo gói).
pub fn canonical_signing_payload(
    version: &str,
    platform_key: &str,
    size_bytes: u64,
    blake3_hex: &str,
) -> String {
    let clean_ver = version.trim().trim_start_matches(['v', 'V']);
    format!(
        "MinViewer-Update-v1\n{}\n{}\n{}\n{}",
        clean_ver,
        platform_key.trim(),
        size_bytes,
        blake3_hex.trim().to_ascii_lowercase()
    )
}

/// Ký thông tin gói phát hành bằng khóa bí mật Ed25519 (trả về chuỗi hex 128 ký tự)
pub fn sign_artifact_descriptor(
    signing_key: &SigningKey,
    version: &str,
    platform_key: &str,
    size_bytes: u64,
    blake3_hex: &str,
) -> String {
    let payload = canonical_signing_payload(version, platform_key, size_bytes, blake3_hex);
    let sig: Signature = signing_key.sign(payload.as_bytes());
    hex::encode(sig.to_bytes())
}

pub fn parse_verifying_key_hex(pubkey_hex: &str) -> Result<VerifyingKey, String> {
    let clean = pubkey_hex.trim();
    let raw = hex::decode(clean)
        .map_err(|e| format!("Khóa công khai cập nhật Ed25519 không hợp lệ (hex): {e}"))?;
    let bytes: [u8; 32] = raw
        .try_into()
        .map_err(|_| "Khóa công khai Ed25519 phải dài đúng 32 byte".to_string())?;
    VerifyingKey::from_bytes(&bytes)
        .map_err(|e| format!("Không thể khởi tạo VerifyingKey Ed25519: {e}"))
}

pub fn parse_signing_key_hex(secret_hex: &str) -> Result<SigningKey, String> {
    let clean = secret_hex.trim();
    let raw = hex::decode(clean)
        .map_err(|e| format!("Khóa bí mật ký bản cập nhật không hợp lệ (hex): {e}"))?;
    let bytes: [u8; 32] = raw
        .try_into()
        .map_err(|_| "Khóa bí mật Ed25519 phải dài đúng 32 byte (64 ký tự hex)".to_string())?;
    Ok(SigningKey::from_bytes(&bytes))
}

/// Kiểm tra nhanh chữ ký Ed25519 ngay trên `latest.json` trước khi tải tệp `.exe` dung lượng lớn
pub fn preverify_manifest_entry_signature(
    pubkey_hex: &str,
    version: &str,
    platform_key: &str,
    artifact: &PlatformArtifact,
) -> Result<(), String> {
    if artifact.size_bytes == 0 {
        return Err("Kích thước tệp cập nhật trong manifest không hợp lệ (0 byte)".into());
    }
    if artifact.blake3.trim().len() != 64 || hex::decode(artifact.blake3.trim()).is_err() {
        return Err("Mã băm BLAKE3 trong manifest không đúng định dạng 64 ký tự hex".into());
    }

    let vk = parse_verifying_key_hex(pubkey_hex)?;
    let sig_raw = hex::decode(artifact.ed25519_sig.trim())
        .map_err(|e| format!("Chữ ký số Ed25519 không đúng định dạng hex: {e}"))?;
    let sig_bytes: [u8; 64] = sig_raw
        .try_into()
        .map_err(|_| "Chữ ký số Ed25519 phải có độ dài 64 byte".to_string())?;
    let signature = Signature::from_bytes(&sig_bytes);

    let payload = canonical_signing_payload(
        version,
        platform_key,
        artifact.size_bytes,
        &artifact.blake3,
    );

    vk.verify_strict(payload.as_bytes(), &signature)
        .map_err(|_| "Xác thực chữ ký số Ed25519 của bản cập nhật thất bại! Gói cập nhật có dấu hiệu bị giả mạo hoặc không đúng khóa phát hành.".to_string())
}

/// Đối chiếu toàn diện tệp đã tải về trên đĩa: Kích thước thực tế + Băm BLAKE3 + Chữ ký số Ed25519
pub fn verify_downloaded_artifact_with_key(
    pubkey_hex: &str,
    version: &str,
    platform_key: &str,
    artifact: &PlatformArtifact,
    actual_size: u64,
    actual_blake3_hex: &str,
) -> Result<(), String> {
    if actual_size != artifact.size_bytes {
        return Err(format!(
            "Kích thước tệp tải về không khớp (nhận {actual_size} byte, kỳ vọng {} byte)",
            artifact.size_bytes
        ));
    }

    let expected_hash = artifact.blake3.trim().to_ascii_lowercase();
    let actual_hash = actual_blake3_hex.trim().to_ascii_lowercase();
    if actual_hash != expected_hash {
        return Err(
            "Mã kiểm tra toàn vẹn BLAKE3 không khớp! Tệp tải về bị lỗi đường truyền hoặc đã bị thay đổi."
                .into(),
        );
    }

    preverify_manifest_entry_signature(pubkey_hex, version, platform_key, artifact)
}
