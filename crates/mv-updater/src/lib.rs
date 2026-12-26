pub mod detector;
pub mod manifest;

pub use detector::{detect_install_flavor, InstallFlavor};
pub use manifest::{
    canonical_signing_payload, canonical_signing_payload_v1, compute_manifest_metadata_hash,
    parse_signing_key_hex, parse_verifying_key_hex, preverify_manifest_entry_signature,
    sign_artifact_descriptor, sign_artifact_descriptor_dual, verify_downloaded_artifact_with_key,
    ManifestSigningContext, PlatformArtifact, ReleaseManifest, PLATFORM_WINDOWS_X64_PORTABLE,
    PLATFORM_WINDOWS_X64_SETUP,
};

use semver::Version;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};
use tokio::io::AsyncWriteExt;
use tokio::sync::watch;
use tracing::{info, warn};

/// Kho lưu trữ GitHub mặc định dùng để kiểm tra tệp `latest.json` trên GitHub Releases
pub const DEFAULT_GITHUB_REPO: &str = "pqminh-4/MinViewer";

/// Khóa công khai Ed25519 gắn cứng tại thời điểm biên dịch dùng để xác thực chữ ký mọi bản cập nhật
pub const PINNED_UPDATER_PUBKEY_HEX: &str = include_str!("../updater_pubkey.txt");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateAvailableInfo {
    pub version: String,
    pub current_version: String,
    pub pub_date: String,
    pub notes_vi: String,
    pub notes_en: String,
    pub mandatory: bool,
    pub platform_key: String,
    pub install_flavor: String,
    pub download_url: String,
    pub size_bytes: u64,
    pub blake3: String,
    pub ed25519_sig: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ed25519_sig_v2: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdateProgressPhase {
    Downloading,
    Verifying,
    Applying,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateDownloadProgress {
    pub phase: UpdateProgressPhase,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub speed_mbps: f64,
}

/// Giới hạn dung lượng tối đa cho tệp manifest `latest.json` (chống OOM từ máy chủ lỗi/giả mạo)
const MAX_MANIFEST_BODY_BYTES: usize = 256 * 1024;

fn ensure_rustls_ring_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn build_http_client(timeout: Duration, allow_local_http: bool) -> Result<reqwest::Client, String> {
    ensure_rustls_ring_provider();
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("Quá số lần chuyển hướng HTTP tối đa (5)");
        }
        if let Err(err) = validate_allowed_update_url_with_mode(attempt.url().as_str(), allow_local_http) {
            return attempt.error(err);
        }
        attempt.follow()
    });
    reqwest::Client::builder()
        .user_agent(format!(
            "MinViewer-Updater/{} (Windows; x86_64)",
            env!("CARGO_PKG_VERSION")
        ))
        .redirect(policy)
        .connect_timeout(Duration::from_secs(8))
        .timeout(timeout)
        .build()
        .map_err(|e| format!("Không thể khởi tạo kết nối HTTPS kiểm tra cập nhật: {e}"))
}

pub fn default_github_manifest_url() -> String {
    format!(
        "https://github.com/{DEFAULT_GITHUB_REPO}/releases/latest/download/latest.json"
    )
}

/// Xác định URL `latest.json` hợp lệ (chỉ chấp nhận `https://` hoặc `http://127.0.0.1` / `http://localhost` phục vụ kiểm thử nội bộ)
pub fn resolve_manifest_url(custom_setting_url: Option<&str>) -> Result<String, String> {
    let candidate = std::env::var("MINVIEWER_UPDATE_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            custom_setting_url
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(default_github_manifest_url);

    validate_allowed_update_url(&candidate)?;
    Ok(candidate)
}

fn is_loopback_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    h == "127.0.0.1" || h == "localhost" || h == "[::1]" || h == "::1"
}

fn is_local_http_update_allowed(using_custom_test_key: bool) -> bool {
    if cfg!(test) {
        return true;
    }
    if cfg!(debug_assertions) {
        return using_custom_test_key
            || std::env::var("MINVIEWER_ALLOW_LOCAL_HTTP_UPDATE")
                .map(|v| v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"))
                .unwrap_or(false);
    }
    false
}

pub fn validate_allowed_update_url(url: &str) -> Result<(), String> {
    validate_allowed_update_url_with_mode(url, false)
}

fn validate_allowed_update_url_with_mode(
    url: &str,
    using_custom_test_key: bool,
) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url.trim())
        .map_err(|e| format!("Đường dẫn cập nhật không hợp lệ: {e}"))?;

    // Chặn tuyệt đối userinfo (vd: http://127.0.0.1:80@evil.com/...)
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Đường dẫn cập nhật không được chứa thông tin xác thực URL (userinfo).".into());
    }

    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| "Đường dẫn cập nhật thiếu tên máy chủ (host).".to_string())?;

    match parsed.scheme() {
        "https" => Ok(()),
        "http" if is_loopback_host(host) && is_local_http_update_allowed(using_custom_test_key) => {
            Ok(())
        }
        _ => Err("Đường dẫn cập nhật bắt buộc sử dụng giao thức bảo mật HTTPS.".into()),
    }
}

pub fn parse_clean_semver(raw: &str) -> Result<Version, String> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    Version::parse(clean).map_err(|e| format!("Định dạng phiên bản SemVer '{raw}' không hợp lệ: {e}"))
}

pub fn is_newer_version(current_ver: &str, candidate_ver: &str) -> Result<bool, String> {
    let cur = parse_clean_semver(current_ver)?;
    let cand = parse_clean_semver(candidate_ver)?;
    Ok(cand > cur)
}

pub fn updates_staging_dir() -> PathBuf {
    #[cfg(windows)]
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let trimmed = local_app_data.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("MinViewer").join("Updates");
        }
    }
    std::env::temp_dir().join("MinViewer-Updates")
}

/// Dọn dẹp tệp `<current_exe>.old` (sau khi bản Portable tự nâng cấp) và rác bộ cài cũ (> 2 giờ)
/// trong `%TEMP%\MinViewer-Updates` mà không xóa nhầm gói đang tải/chạy của tiến trình khác.
pub fn cleanup_updater_artifacts_on_startup() {
    if let Ok(exe) = std::env::current_exe() {
        let old_exe = PathBuf::from(format!("{}.old", exe.display()));
        if old_exe.is_file() {
            let _ = std::fs::remove_file(&old_exe);
        }
        if let Some(parent) = exe.parent() {
            if let Ok(entries) = std::fs::read_dir(parent) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.ends_with(".update.tmp"))
                        .unwrap_or(false)
                    {
                        let _ = std::fs::remove_file(p);
                    }
                }
            }
        }
    }

    let temp_root = std::env::temp_dir();
    let stale_threshold = Duration::from_secs(2 * 3600);
    let now = SystemTime::now();

    let staging_dirs = [
        updates_staging_dir(),
        temp_root.join("MinViewer-Updates"),
    ];
    for staging in staging_dirs {
        if staging.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&staging) {
                for entry in entries.flatten() {
                    let is_stale = entry
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|mtime| now.duration_since(mtime).ok())
                        .map(|age| age >= stale_threshold)
                        .unwrap_or(false);
                    if is_stale {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
        }
    }

    // Dọn dẹp nhẹ các tệp tạm cũ của bộ cài / trình gỡ cài đặt trong `%TEMP%` bằng `std::fs` thuần
    let wv2_temp = temp_root.join("MinViewer-Installer-WV2");
    if let Ok(entries) = std::fs::read_dir(&wv2_temp) {
        for entry in entries.flatten() {
            let is_stale = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|mtime| now.duration_since(mtime).ok())
                .map(|age| age >= Duration::from_secs(3600))
                .unwrap_or(false);
            if is_stale {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        let _ = std::fs::remove_dir(&wv2_temp);
    }

    if let Ok(entries) = std::fs::read_dir(&temp_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("MinViewer-Maint-") && n.ends_with(".exe"))
                .unwrap_or(false)
            {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
}

/// Kiểm tra phiên bản mới từ URL manifest với khóa công khai gắn cứng
pub async fn check_for_update(
    current_version: &str,
    custom_manifest_url: Option<&str>,
    flavor: &InstallFlavor,
) -> Result<Option<UpdateAvailableInfo>, String> {
    let url = resolve_manifest_url(custom_manifest_url)?;
    check_for_update_with_pubkey(current_version, &url, flavor, PINNED_UPDATER_PUBKEY_HEX).await
}

pub async fn check_for_update_with_pubkey(
    current_version: &str,
    manifest_url: &str,
    flavor: &InstallFlavor,
    pubkey_hex: &str,
) -> Result<Option<UpdateAvailableInfo>, String> {
    let custom_test_key = pubkey_hex.trim() != PINNED_UPDATER_PUBKEY_HEX.trim();
    validate_allowed_update_url_with_mode(manifest_url, custom_test_key)?;
    let client = build_http_client(Duration::from_secs(12), custom_test_key)?;

    let mut resp = client
        .get(manifest_url)
        .send()
        .await
        .map_err(|e| format!("Không thể kết nối máy chủ kiểm tra cập nhật: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "Máy chủ cập nhật phản hồi mã trạng thái HTTP {}",
            resp.status()
        ));
    }

    if let Some(len) = resp.content_length() {
        if len as usize > MAX_MANIFEST_BODY_BYTES {
            return Err("Tệp thông tin phiên bản (latest.json) vượt quá giới hạn 256 KiB.".into());
        }
    }

    let mut body_buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Lỗi đọc dữ liệu tệp thông tin phiên bản: {e}"))?
    {
        if body_buf.len().saturating_add(chunk.len()) > MAX_MANIFEST_BODY_BYTES {
            return Err("Tệp thông tin phiên bản (latest.json) vượt quá giới hạn 256 KiB.".into());
        }
        body_buf.extend_from_slice(&chunk);
    }

    let manifest: ReleaseManifest = serde_json::from_slice(&body_buf)
        .map_err(|e| format!("Định dạng tệp thông tin phiên bản (latest.json) không hợp lệ: {e}"))?;

    let clean_remote_ver = manifest
        .version
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let clean_current_ver = current_version
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();

    if !is_newer_version(&clean_current_ver, &clean_remote_ver)? {
        return Ok(None);
    }

    let platform_key = flavor.platform_key();
    let artifact = manifest.platforms.get(platform_key).ok_or_else(|| {
        format!("Bản phát hành v{clean_remote_ver} chưa có gói cài đặt cho nền tảng {platform_key}")
    })?;

    validate_allowed_update_url_with_mode(&artifact.url, custom_test_key)?;

    // Xác thực chữ ký số Ed25519 v2 toàn diện ngay từ manifest trước khi thông báo cho người dùng
    let sig_ctx = ManifestSigningContext {
        version: &clean_remote_ver,
        pub_date: &manifest.pub_date,
        notes_vi: &manifest.notes_vi,
        notes_en: &manifest.notes_en,
        mandatory: manifest.mandatory,
        platform_key,
        download_url: &artifact.url,
        size_bytes: artifact.size_bytes,
        blake3_hex: &artifact.blake3,
    };
    preverify_manifest_entry_signature(
        pubkey_hex,
        &sig_ctx,
        &artifact.ed25519_sig,
        artifact.ed25519_sig_v2.as_deref(),
    )?;

    Ok(Some(UpdateAvailableInfo {
        version: clean_remote_ver,
        current_version: clean_current_ver,
        pub_date: manifest.pub_date,
        notes_vi: manifest.notes_vi,
        notes_en: manifest.notes_en,
        mandatory: manifest.mandatory,
        platform_key: platform_key.to_string(),
        install_flavor: flavor.label_code().to_string(),
        download_url: artifact.url.clone(),
        size_bytes: artifact.size_bytes,
        blake3: artifact.blake3.clone(),
        ed25519_sig: artifact.ed25519_sig.clone(),
        ed25519_sig_v2: artifact.ed25519_sig_v2.clone(),
    }))
}

/// Tải luồng tệp cập nhật, hỗ trợ hủy giữa chừng, băm BLAKE3 trực tiếp và xác thực chữ ký Ed25519 nghiêm ngặt
pub async fn download_and_verify_update<F>(
    info: &UpdateAvailableInfo,
    cancel_rx: watch::Receiver<bool>,
    on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(UpdateDownloadProgress),
{
    download_and_verify_update_with_pubkey(info, PINNED_UPDATER_PUBKEY_HEX, cancel_rx, on_progress)
        .await
}

pub async fn download_and_verify_update_with_pubkey<F>(
    info: &UpdateAvailableInfo,
    pubkey_hex: &str,
    mut cancel_rx: watch::Receiver<bool>,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(UpdateDownloadProgress),
{
    let custom_test_key = pubkey_hex.trim() != PINNED_UPDATER_PUBKEY_HEX.trim();
    validate_allowed_update_url_with_mode(&info.download_url, custom_test_key)?;

    let sig_ctx = ManifestSigningContext {
        version: &info.version,
        pub_date: &info.pub_date,
        notes_vi: &info.notes_vi,
        notes_en: &info.notes_en,
        mandatory: info.mandatory,
        platform_key: &info.platform_key,
        download_url: &info.download_url,
        size_bytes: info.size_bytes,
        blake3_hex: &info.blake3,
    };
    preverify_manifest_entry_signature(
        pubkey_hex,
        &sig_ctx,
        &info.ed25519_sig,
        info.ed25519_sig_v2.as_deref(),
    )?;

    let staging_dir = updates_staging_dir();
    tokio::fs::create_dir_all(&staging_dir)
        .await
        .map_err(|e| format!("Không thể tạo thư mục tạm cập nhật: {e}"))?;

    let suffix = if info.platform_key == PLATFORM_WINDOWS_X64_SETUP {
        "x64-setup.exe"
    } else {
        "x64_Portable.exe"
    };
    let final_path = staging_dir.join(format!("MinViewer_{}_{}", info.version, suffix));
    let part_path = staging_dir.join(format!(
        "MinViewer_{}_{}.{}.part",
        info.version,
        suffix,
        std::process::id()
    ));

    let _ = tokio::fs::remove_file(&part_path).await;

    // Cho phép thời gian tải tối đa 15 phút trên đường truyền chậm
    let client = build_http_client(Duration::from_secs(15 * 60), custom_test_key)?;
    let mut resp = client
        .get(&info.download_url)
        .send()
        .await
        .map_err(|e| format!("Lỗi tải gói cập nhật: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "Tải gói cập nhật thất bại (mã HTTP {})",
            resp.status()
        ));
    }

    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|e| format!("Không thể tạo tệp tải tạm: {e}"))?;

    let mut hasher = blake3::Hasher::new();
    let mut downloaded: u64 = 0;
    let total = info.size_bytes;
    let started = Instant::now();
    let mut last_emit = started
        .checked_sub(Duration::from_millis(200))
        .unwrap_or(started);

    on_progress(UpdateDownloadProgress {
        phase: UpdateProgressPhase::Downloading,
        downloaded_bytes: 0,
        total_bytes: total,
        percent: 0.0,
        speed_mbps: 0.0,
    });

    loop {
        if *cancel_rx.borrow() {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err("Đã hủy tải bản cập nhật theo yêu cầu người dùng.".into());
        }

        let next_chunk = tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    drop(file);
                    let _ = tokio::fs::remove_file(&part_path).await;
                    return Err("Đã hủy tải bản cập nhật theo yêu cầu người dùng.".into());
                }
                continue;
            }
            ch = resp.chunk() => ch.map_err(|e| format!("Đứt kết nối khi đang tải gói cập nhật: {e}"))?,
        };

        let Some(chunk) = next_chunk else {
            break;
        };

        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if downloaded > total {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(
                "Dung lượng luồng tải vượt quá kích thước đã ký trong manifest — đã ngắt bảo vệ!"
                    .into(),
            );
        }

        hasher.update(&chunk);
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(format!("Lỗi ghi gói cập nhật xuống đĩa: {e}"));
        }

        let now = Instant::now();
        if now.duration_since(last_emit) >= Duration::from_millis(80) || downloaded == total {
            last_emit = now;
            let elapsed_secs = started.elapsed().as_secs_f64().max(0.05);
            let speed_mbps = (downloaded as f64 / (1024.0 * 1024.0)) / elapsed_secs;
            let pct = ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0);
            on_progress(UpdateDownloadProgress {
                phase: UpdateProgressPhase::Downloading,
                downloaded_bytes: downloaded,
                total_bytes: total,
                percent: pct,
                speed_mbps,
            });
        }
    }

    if let Err(e) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(format!("Lỗi đồng bộ tệp cập nhật xuống đĩa: {e}"));
    }
    drop(file);

    on_progress(UpdateDownloadProgress {
        phase: UpdateProgressPhase::Verifying,
        downloaded_bytes: downloaded,
        total_bytes: total,
        percent: 100.0,
        speed_mbps: 0.0,
    });

    let actual_blake3 = hasher.finalize().to_hex().to_string();
    if let Err(verify_err) = verify_downloaded_artifact_with_key(
        pubkey_hex,
        &sig_ctx,
        &info.ed25519_sig,
        info.ed25519_sig_v2.as_deref(),
        downloaded,
        &actual_blake3,
    ) {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(verify_err);
    }

    if final_path.exists() {
        let _ = tokio::fs::remove_file(&final_path).await;
    }
    tokio::fs::rename(&part_path, &final_path)
        .await
        .map_err(|e| format!("Không thể hoàn tất tệp cập nhật {}: {e}", final_path.display()))?;

    info!(
        version = %info.version,
        path = %final_path.display(),
        "Đã tải và xác thực thành công chữ ký Ed25519 + BLAKE3 của bản cập nhật"
    );
    Ok(final_path)
}

/// Tráo tệp nguyên tử ngay tại chỗ cho Bản Portable (có cơ chế tự hoàn tác nếu lỗi)
pub fn replace_portable_binary_on_disk(
    current_exe: &Path,
    verified_staged_exe: &Path,
) -> Result<(), String> {
    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| "Không xác định được thư mục chứa tệp Portable".to_string())?;
    let exe_name = current_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("MinViewer_Portable.exe");

    let same_vol_tmp = exe_dir.join(format!("{exe_name}.update.tmp"));
    let backup_old = PathBuf::from(format!("{}.old", current_exe.display()));

    // 1. Chép tệp mới đã xác thực sang cùng ổ đĩa/thư mục với tệp đang chạy để đảm bảo rename nguyên tử
    std::fs::copy(verified_staged_exe, &same_vol_tmp).map_err(|e| {
        format!(
            "Không có quyền ghi vào thư mục chứa bản Portable ({}): {e}",
            exe_dir.display()
        )
    })?;

    if backup_old.exists() {
        let _ = std::fs::remove_file(&backup_old);
    }

    // 2. Windows cho phép đổi tên tệp .exe đang chạy sang .old
    if let Err(e) = std::fs::rename(current_exe, &backup_old) {
        let _ = std::fs::remove_file(&same_vol_tmp);
        return Err(format!(
            "Không thể chuyển tệp Portable đang chạy sang bản sao lưu tạm: {e}"
        ));
    }

    // 3. Đặt tệp mới vào đúng tên gốc để bảo toàn lối tắt & ghim Taskbar
    if let Err(e) = std::fs::rename(&same_vol_tmp, current_exe) {
        // Hoàn tác ngay lập tức để không bao giờ làm mất tệp gốc của người dùng
        let _ = std::fs::rename(&backup_old, current_exe);
        let _ = std::fs::remove_file(&same_vol_tmp);
        return Err(format!("Không thể kích hoạt tệp Portable mới: {e}"));
    }

    let _ = std::fs::remove_file(verified_staged_exe);
    Ok(())
}

/// Kiểm tra nhanh khả năng ghi/khởi chạy trước khi đóng phiên P2P hiện tại
pub fn preflight_apply_update(staged_exe: &Path, flavor: &InstallFlavor) -> Result<(), String> {
    if !staged_exe.is_file() {
        return Err(format!(
            "Không tìm thấy tệp cập nhật đã xác thực tại {}",
            staged_exe.display()
        ));
    }
    if let InstallFlavor::Portable { exe_path, .. } = flavor {
        let target_exe = PathBuf::from(exe_path);
        let exe_dir = target_exe
            .parent()
            .ok_or_else(|| "Không xác định được thư mục chứa tệp Portable".to_string())?;
        let probe = exe_dir.join(format!(".mv_write_probe_{}.tmp", std::process::id()));
        std::fs::write(&probe, b"ok").map_err(|e| {
            format!(
                "Thư mục chứa bản Portable ({}) hiện không có quyền ghi để tự nâng cấp: {e}",
                exe_dir.display()
            )
        })?;
        let _ = std::fs::remove_file(&probe);
    }
    Ok(())
}

/// Kích hoạt nâng cấp tự động và mở lại ứng dụng mới (sau khi hàm này trả về `Ok(())`, tiến trình hiện tại cần gọi `app.exit(0)`)
pub fn apply_verified_update(staged_exe: &Path, flavor: &InstallFlavor) -> Result<(), String> {
    match flavor {
        InstallFlavor::Installed { install_dir, .. } => {
            let my_pid = std::process::id().to_string();
            let mut cmd = Command::new(staged_exe);
            cmd.args([
                "--auto-upgrade",
                "--relaunch",
                "--wait-pid",
                &my_pid,
                "--target-dir",
                install_dir,
            ]);
            cmd.spawn().map_err(|e| {
                format!(
                    "Không thể khởi chạy trình nâng cấp tự động ({}): {e}",
                    staged_exe.display()
                )
            })?;
            info!(
                installer = %staged_exe.display(),
                install_dir = %install_dir,
                "Đã bàn giao quy trình --auto-upgrade cho mv-setup"
            );
            Ok(())
        }
        InstallFlavor::Portable { exe_path, data_dir } => {
            let target_exe = PathBuf::from(exe_path);
            replace_portable_binary_on_disk(&target_exe, staged_exe)?;

            let my_pid = std::process::id().to_string();
            let mut relaunch = Command::new(&target_exe);
            if let Some(parent) = target_exe.parent() {
                relaunch.current_dir(parent);
            }
            relaunch.args(["--replace-instance", "--wait-pid", &my_pid]);
            if std::env::args().any(|a| a == "--portable") {
                relaunch.arg("--portable");
            }
            if let Some(dir) = data_dir {
                relaunch.env("MINVIEWER_DATA_DIR", dir);
            }
            if let Err(e) = relaunch.spawn() {
                warn!("Đã cập nhật tệp Portable nhưng không thể tự mở lại: {e}");
                return Err(format!(
                    "Đã cập nhật thành công tệp Portable nhưng lỗi khi mở lại tự động: {e}"
                ));
            }
            info!(exe = %target_exe.display(), "Đã tráo tệp Portable nguyên tử và mở lại phiên bản mới");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;
    use std::collections::HashMap;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn make_test_keypair() -> (SigningKey, String) {
        let sk = SigningKey::from_bytes(&[42u8; 32]);
        let pk_hex = hex::encode(sk.verifying_key().to_bytes());
        (sk, pk_hex)
    }

    #[test]
    fn manifest_signature_roundtrip_and_tamper_rejection() {
        let (sk, pk_hex) = make_test_keypair();
        let fake_payload = b"MinViewer 0.3.0 Fake Binary Content";
        let hash = blake3::hash(fake_payload).to_hex().to_string();
        let size = fake_payload.len() as u64;
        let url = "https://github.com/pqminh-4/MinViewer/releases/download/v0.3.0/setup.exe";

        let base_ctx = ManifestSigningContext {
            version: "0.3.0",
            pub_date: "2026-11-29T00:00:00Z",
            notes_vi: "Bản cập nhật bảo mật",
            notes_en: "Security update",
            mandatory: false,
            platform_key: PLATFORM_WINDOWS_X64_SETUP,
            download_url: url,
            size_bytes: size,
            blake3_hex: &hash,
        };

        let (sig_v1, sig_v2) = sign_artifact_descriptor_dual(&sk, &base_ctx);

        // 0. Tương thích ngược 100% với bộ xác thực của MinViewer v0.2.0 (`MinViewer-Update-v1`)
        let vk = parse_verifying_key_hex(&pk_hex).unwrap();
        let v020_payload =
            canonical_signing_payload_v1("0.3.0", PLATFORM_WINDOWS_X64_SETUP, size, &hash);
        let v1_bytes: [u8; 64] = hex::decode(&sig_v1).unwrap().try_into().unwrap();
        let v1_sig = ed25519_dalek::Signature::from_bytes(&v1_bytes);
        vk.verify_strict(v020_payload.as_bytes(), &v1_sig)
            .expect("v0.2.0 client must accept ed25519_sig (v1) seamlessly");

        // 1. Hợp lệ hoàn toàn trên v0.2.1+
        verify_downloaded_artifact_with_key(
            &pk_hex,
            &base_ctx,
            &sig_v1,
            Some(&sig_v2),
            size,
            &hash,
        )
        .expect("valid dual v1+v2 signature must pass");

        // 1b. Tấn công xóa trường ed25519_sig_v2 (downgrade stripping) -> phải bị chặn trên v0.2.1+!
        assert!(verify_downloaded_artifact_with_key(
            &pk_hex,
            &base_ctx,
            &sig_v1,
            None,
            size,
            &hash,
        )
        .is_err());

        // 2. Giả mạo phiên bản -> phải bị chặn!
        let bad_ver = ManifestSigningContext {
            version: "0.4.0",
            ..base_ctx
        };
        assert!(verify_downloaded_artifact_with_key(
            &pk_hex,
            &bad_ver,
            &sig_v1,
            Some(&sig_v2),
            size,
            &hash
        )
        .is_err());

        // 3. Đánh tráo nền tảng -> phải bị chặn!
        let bad_plat = ManifestSigningContext {
            platform_key: PLATFORM_WINDOWS_X64_PORTABLE,
            ..base_ctx
        };
        assert!(verify_downloaded_artifact_with_key(
            &pk_hex,
            &bad_plat,
            &sig_v1,
            Some(&sig_v2),
            size,
            &hash
        )
        .is_err());

        // 4. Đánh tráo URL tải về (tấn công SSRF / chuyển hướng máy chủ lạ) -> phải bị chặn!
        let bad_url = ManifestSigningContext {
            download_url: "https://evil.example.com/setup.exe",
            ..base_ctx
        };
        assert!(verify_downloaded_artifact_with_key(
            &pk_hex,
            &bad_url,
            &sig_v1,
            Some(&sig_v2),
            size,
            &hash
        )
        .is_err());

        // 5. Giả mạo cờ bắt buộc (mandatory: false -> true) hoặc ghi chú phát hành -> phải bị chặn!
        let bad_mandatory = ManifestSigningContext {
            mandatory: true,
            ..base_ctx
        };
        assert!(verify_downloaded_artifact_with_key(
            &pk_hex,
            &bad_mandatory,
            &sig_v1,
            Some(&sig_v2),
            size,
            &hash
        )
        .is_err());

        let bad_notes = ManifestSigningContext {
            notes_vi: "Nhấn vào đường dẫn lừa đảo tại đây",
            ..base_ctx
        };
        assert!(verify_downloaded_artifact_with_key(
            &pk_hex,
            &bad_notes,
            &sig_v1,
            Some(&sig_v2),
            size,
            &hash
        )
        .is_err());

        // 6. Thay đổi 1 byte nội dung tải về -> phải bị chặn!
        let tampered_hash = blake3::hash(b"MinViewer 0.3.0 Fake Binary ContenX")
            .to_hex()
            .to_string();
        assert!(verify_downloaded_artifact_with_key(
            &pk_hex,
            &base_ctx,
            &sig_v1,
            Some(&sig_v2),
            size,
            &tampered_hash,
        )
        .is_err());
    }

    #[test]
    fn url_validation_blocks_userinfo_and_non_loopback_http() {
        assert!(validate_allowed_update_url("https://github.com/pqminh-4/MinViewer/releases/latest/download/latest.json").is_ok());
        assert!(validate_allowed_update_url("http://127.0.0.1:80@evil.example/latest.json").is_err());
        assert!(validate_allowed_update_url("http://localhost:8080@evil.example/latest.json").is_err());
        assert!(validate_allowed_update_url("https://user:pass@github.com/latest.json").is_err());
        assert!(validate_allowed_update_url("http://example.com/latest.json").is_err());
        assert!(validate_allowed_update_url("file:///C:/Windows/win.ini").is_err());
    }

    #[test]
    fn semver_comparison_handles_prefixes_accurately() {
        assert!(is_newer_version("0.2.0", "0.2.1").unwrap());
        assert!(is_newer_version("v0.2.0", "v0.3.0").unwrap());
        assert!(!is_newer_version("0.2.0", "0.2.0").unwrap());
        assert!(!is_newer_version("0.3.0", "0.2.9").unwrap());
        assert!(is_newer_version("0.3.0-rc.1", "0.3.0").unwrap());
    }

    #[test]
    fn portable_atomic_self_replace_preserves_target_and_creates_old_backup() {
        let dir = std::env::temp_dir().join(format!("mv_portable_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let current_exe = dir.join("MinViewer_Portable.exe");
        let staged_new = dir.join("staged_v030.exe");
        std::fs::write(&current_exe, b"OLD_BINARY_V020").unwrap();
        std::fs::write(&staged_new, b"NEW_BINARY_V030").unwrap();

        replace_portable_binary_on_disk(&current_exe, &staged_new).expect("atomic replace");

        assert_eq!(std::fs::read(&current_exe).unwrap(), b"NEW_BINARY_V030");
        let old_backup = dir.join("MinViewer_Portable.exe.old");
        assert_eq!(std::fs::read(&old_backup).unwrap(), b"OLD_BINARY_V020");
        assert!(!staged_new.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn end_to_end_local_http_check_and_verified_streaming_download() {
        let (sk, pk_hex) = make_test_keypair();
        let binary_payload: Vec<u8> = (0..128_000).map(|i| (i % 251) as u8).collect();
        let b3 = blake3::hash(&binary_payload).to_hex().to_string();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let bin_url = format!("http://127.0.0.1:{}/MinViewer_0.3.0_x64_Portable.exe", addr.port());
        let manifest_url = format!("http://127.0.0.1:{}/latest.json", addr.port());

        let pub_date = "2026-11-29T00:00:00Z";
        let notes_vi = "Bản cập nhật thử nghiệm";
        let notes_en = "Test update";
        let (sig_v1, sig_v2) = sign_artifact_descriptor_dual(
            &sk,
            &ManifestSigningContext {
                version: "0.3.0",
                pub_date,
                notes_vi,
                notes_en,
                mandatory: false,
                platform_key: PLATFORM_WINDOWS_X64_PORTABLE,
                download_url: &bin_url,
                size_bytes: binary_payload.len() as u64,
                blake3_hex: &b3,
            },
        );

        let mut platforms = HashMap::new();
        platforms.insert(
            PLATFORM_WINDOWS_X64_PORTABLE.to_string(),
            PlatformArtifact {
                url: bin_url,
                size_bytes: binary_payload.len() as u64,
                blake3: b3.clone(),
                ed25519_sig: sig_v1,
                ed25519_sig_v2: Some(sig_v2),
            },
        );
        let manifest = ReleaseManifest {
            version: "0.3.0".into(),
            pub_date: pub_date.into(),
            notes_vi: notes_vi.into(),
            notes_en: notes_en.into(),
            mandatory: false,
            platforms,
        };
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        let bin_clone = binary_payload.clone();

        tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).await.unwrap_or(0);
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                if req_str.contains("GET /latest.json") {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        manifest_bytes.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes()).await;
                    let _ = stream.write_all(&manifest_bytes).await;
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        bin_clone.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes()).await;
                    let _ = stream.write_all(&bin_clone).await;
                }
            }
        });

        let flavor = InstallFlavor::Portable {
            exe_path: "C:\\Temp\\MinViewer_Portable.exe".into(),
            data_dir: None,
        };

        let found = check_for_update_with_pubkey("0.2.0", &manifest_url, &flavor, &pk_hex)
            .await
            .expect("check_for_update ok")
            .expect("must detect 0.3.0");
        assert_eq!(found.version, "0.3.0");

        let (_tx, rx) = watch::channel(false);
        let mut saw_verifying = false;
        let downloaded_path = download_and_verify_update_with_pubkey(&found, &pk_hex, rx, |prog| {
            if prog.phase == UpdateProgressPhase::Verifying {
                saw_verifying = true;
            }
        })
        .await
        .expect("download_and_verify ok");

        assert!(saw_verifying);
        let on_disk = tokio::fs::read(&downloaded_path).await.unwrap();
        assert_eq!(on_disk, binary_payload);
        let _ = tokio::fs::remove_file(&downloaded_path).await;
    }
}
