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

/// Thông tin gói nhị phân theo từng chế độ cài đặt kèm mã băm BLAKE3 & chữ ký số Ed25519 kép (v1 + v2)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformArtifact {
    pub url: String,
    pub size_bytes: u64,
    pub blake3: String,
    /// Chữ ký Ed25519 chuẩn v1 — đảm bảo tương thích ngược 100% cho các máy đang chạy MinViewer v0.2.0
    pub ed25519_sig: String,
    /// Chữ ký Ed25519 chuẩn v2 — ràng buộc toàn diện URL, cờ mandatory, ngày phát hành & ghi chú cho v0.2.1+
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ed25519_sig_v2: Option<String>,
}

/// Ngữ cảnh đầy đủ để ký và xác thực chữ ký số Ed25519 (`MinViewer-Update-v1` & `MinViewer-Update-v2`) trên `latest.json`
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

/// Thông điệp ký chuẩn `MinViewer-Update-v1` (giữ nguyên từng byte để máy khách v0.2.0 xác thực thành công)
pub fn canonical_signing_payload_v1(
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

/// Ký cặp chữ ký kép `(sig_v1, sig_v2)` bằng khóa bí mật Ed25519 (mỗi chữ ký là chuỗi hex 128 ký tự)
pub fn sign_artifact_descriptor_dual(
    signing_key: &SigningKey,
    ctx: &ManifestSigningContext<'_>,
) -> (String, String) {
    let payload_v1 = canonical_signing_payload_v1(
        ctx.version,
        ctx.platform_key,
        ctx.size_bytes,
        ctx.blake3_hex,
    );
    let sig_v1: Signature = signing_key.sign(payload_v1.as_bytes());

    let payload_v2 = canonical_signing_payload(ctx);
    let sig_v2: Signature = signing_key.sign(payload_v2.as_bytes());

    (
        hex::encode(sig_v1.to_bytes()),
        hex::encode(sig_v2.to_bytes()),
    )
}

/// Ký chữ ký mở rộng v2 bằng khóa bí mật Ed25519
pub fn sign_artifact_descriptor(
    signing_key: &SigningKey,
    ctx: &ManifestSigningContext<'_>,
) -> String {
    sign_artifact_descriptor_dual(signing_key, ctx).1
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

fn verify_single_ed25519_sig(
    vk: &VerifyingKey,
    payload: &str,
    signature_hex: &str,
) -> Result<(), String> {
    let sig_raw = hex::decode(signature_hex.trim())
        .map_err(|e| format!("Chữ ký số Ed25519 không đúng định dạng hex: {e}"))?;
    let sig_bytes: [u8; 64] = sig_raw
        .try_into()
        .map_err(|_| "Chữ ký số Ed25519 phải có độ dài 64 byte".to_string())?;
    let signature = Signature::from_bytes(&sig_bytes);
    vk.verify_strict(payload.as_bytes(), &signature).map_err(|_| {
        "Xác thực chữ ký số Ed25519 của bản cập nhật thất bại! Gói cập nhật hoặc thông tin manifest có dấu hiệu bị giả mạo."
            .to_string()
    })
}

/// Kiểm tra nhanh cặp chữ ký Ed25519 (`v1` + `v2`) ngay trên `latest.json` trước khi tải tệp `.exe` dung lượng lớn
pub fn preverify_manifest_entry_signature(
    pubkey_hex: &str,
    ctx: &ManifestSigningContext<'_>,
    signature_v1_hex: &str,
    signature_v2_hex: Option<&str>,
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

    // 1. Xác thực chữ ký nền v1 (ràng buộc phiên bản, nền tảng, dung lượng, BLAKE3)
    let payload_v1 = canonical_signing_payload_v1(
        ctx.version,
        ctx.platform_key,
        ctx.size_bytes,
        ctx.blake3_hex,
    );
    verify_single_ed25519_sig(&vk, &payload_v1, signature_v1_hex)?;

    // 2. Bắt buộc xác thực chữ ký mở rộng v2 trên v0.2.1+ (chống tấn công gỡ bỏ trường ed25519_sig_v2)
    let sig_v2 = signature_v2_hex
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "Tệp thông tin cập nhật (latest.json) thiếu chữ ký bảo mật mở rộng ed25519_sig_v2."
                .to_string()
        })?;
    let payload_v2 = canonical_signing_payload(ctx);
    verify_single_ed25519_sig(&vk, &payload_v2, sig_v2)
}

/// Đối chiếu toàn diện tệp đã tải về trên đĩa: Kích thước thực tế + Băm BLAKE3 + Cặp chữ ký số Ed25519 (v1 + v2)
pub fn verify_downloaded_artifact_with_key(
    pubkey_hex: &str,
    ctx: &ManifestSigningContext<'_>,
    signature_v1_hex: &str,
    signature_v2_hex: Option<&str>,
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

    preverify_manifest_entry_signature(pubkey_hex, ctx, signature_v1_hex, signature_v2_hex)
}
