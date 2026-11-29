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

/// Ngữ cảnh đầy đủ để ký và xác thực chữ ký số Ed25519 (`MinViewer-Update-v2`) trên `latest.json`
#[derive(Debug, Clone, Copy)]
pub struct ManifestSigningContext<'a> {
    pub version: &'a str,
    pub pub_date: &'a str,
    pub notes_vi: &'a str,
    pub notes_en: &'a str,
    pub mandatory: bool,
    pub platform_key: &'a str,
    pub download_url: &'a str,
    pub size_bytes: u64,
    pub blake3_hex: &'a str,
}

/// Băm BLAKE3 có tiền tố độ dài cho siêu dữ liệu bản phát hành (`pub_date`, `notes_vi`, `notes_en`),
/// chống tuyệt đối giả mạo nội dung ghi chú hoặc ngày phát hành trên `latest.json`.
pub fn compute_manifest_metadata_hash(pub_date: &str, notes_vi: &str, notes_en: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"MinViewer-Manifest-Meta-v2\n");
    for field in [pub_date.trim(), notes_vi.trim(), notes_en.trim()] {
        let bytes = field.as_bytes();
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    hasher.finalize().to_hex().to_string()
}

/// Tạo thông điệp chuẩn hóa để ký/xác thực Ed25519 (`MinViewer-Update-v2`), ràng buộc chặt chẽ:
/// phiên bản + nền tảng + URL tải + kích thước byte + mã băm BLAKE3 + cờ bắt buộc + băm metadata.
pub fn canonical_signing_payload(ctx: &ManifestSigningContext<'_>) -> String {
    let clean_ver = ctx.version.trim().trim_start_matches(['v', 'V']);
    let meta_hash = compute_manifest_metadata_hash(ctx.pub_date, ctx.notes_vi, ctx.notes_en);
    format!(
        "MinViewer-Update-v2\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        clean_ver,
        ctx.platform_key.trim(),
        ctx.download_url.trim(),
        ctx.size_bytes,
        ctx.blake3_hex.trim().to_ascii_lowercase(),
        if ctx.mandatory { "1" } else { "0" },
        meta_hash
    )
}

/// Ký thông tin gói phát hành bằng khóa bí mật Ed25519 (trả về chuỗi hex 128 ký tự)
pub fn sign_artifact_descriptor(
    signing_key: &SigningKey,
    ctx: &ManifestSigningContext<'_>,
) -> String {
    let payload = canonical_signing_payload(ctx);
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
    ctx: &ManifestSigningContext<'_>,
    signature_hex: &str,
) -> Result<(), String> {
    if ctx.size_bytes == 0 {
        return Err("Kích thước tệp cập nhật trong manifest không hợp lệ (0 byte)".into());
    }
    if ctx.blake3_hex.trim().len() != 64 || hex::decode(ctx.blake3_hex.trim()).is_err() {
        return Err("Mã băm BLAKE3 trong manifest không đúng định dạng 64 ký tự hex".into());
    }
    if ctx.download_url.trim().is_empty() {
        return Err("Đường dẫn tải gói cập nhật trong manifest bị rỗng".into());
    }

    let vk = parse_verifying_key_hex(pubkey_hex)?;
    let sig_raw = hex::decode(signature_hex.trim())
        .map_err(|e| format!("Chữ ký số Ed25519 không đúng định dạng hex: {e}"))?;
    let sig_bytes: [u8; 64] = sig_raw
        .try_into()
        .map_err(|_| "Chữ ký số Ed25519 phải có độ dài 64 byte".to_string())?;
    let signature = Signature::from_bytes(&sig_bytes);

    let payload = canonical_signing_payload(ctx);

    vk.verify_strict(payload.as_bytes(), &signature)
        .map_err(|_| "Xác thực chữ ký số Ed25519 của bản cập nhật thất bại! Gói cập nhật hoặc thông tin manifest có dấu hiệu bị giả mạo.".to_string())
}

/// Đối chiếu toàn diện tệp đã tải về trên đĩa: Kích thước thực tế + Băm BLAKE3 + Chữ ký số Ed25519
pub fn verify_downloaded_artifact_with_key(
    pubkey_hex: &str,
    ctx: &ManifestSigningContext<'_>,
    signature_hex: &str,
    actual_size: u64,
    actual_blake3_hex: &str,
) -> Result<(), String> {
    if actual_size != ctx.size_bytes {
        return Err(format!(
            "Kích thước tệp tải về không khớp (nhận {actual_size} byte, kỳ vọng {} byte)",
            ctx.size_bytes
        ));
    }

    let expected_hash = ctx.blake3_hex.trim().to_ascii_lowercase();
    let actual_hash = actual_blake3_hex.trim().to_ascii_lowercase();
    if actual_hash != expected_hash {
        return Err(
            "Mã kiểm tra toàn vẹn BLAKE3 không khớp! Tệp tải về bị lỗi đường truyền hoặc đã bị thay đổi."
                .into(),
        );
    }

    preverify_manifest_entry_signature(pubkey_hex, ctx, signature_hex)
}
