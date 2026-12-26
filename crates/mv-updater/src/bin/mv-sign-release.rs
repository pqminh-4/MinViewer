use ed25519_dalek::SigningKey;
use mv_updater::{
    parse_signing_key_hex, preverify_manifest_entry_signature, sign_artifact_descriptor_dual,
    verify_downloaded_artifact_with_key, ManifestSigningContext, PlatformArtifact, ReleaseManifest,
    DEFAULT_GITHUB_REPO, PINNED_UPDATER_PUBKEY_HEX, PLATFORM_WINDOWS_X64_PORTABLE,
    PLATFORM_WINDOWS_X64_SETUP,
};
use rand::RngCore;
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn compute_file_blake3_and_size(path: &Path) -> Result<(u64, String), String> {
    let mut file = fs::File::open(path)
        .map_err(|e| format!("Không thể mở tệp {}: {e}", path.display()))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Lỗi đọc tệp {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        hasher.update(&buf[..n]);
    }
    Ok((total, hasher.finalize().to_hex().to_string()))
}

fn get_arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|idx| args.get(idx + 1))
        .filter(|val| !val.starts_with("--"))
        .cloned()
}

fn zeroize_slice(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

fn iso8601_utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // Tính ngày tháng UTC gọn nhẹ chuẩn RFC3339 (không cần thêm crate chrono)
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;

    // Thuật toán Howard Hinnant civil_from_days
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

fn run_keygen(args: &[String]) -> Result<(), String> {
    let secret_out = PathBuf::from(
        get_arg_value(args, "--out-secret")
            .unwrap_or_else(|| ".keys/updater-signing.key".to_string()),
    );
    let pub_out = PathBuf::from(
        get_arg_value(args, "--out-pub")
            .unwrap_or_else(|| "crates/mv-updater/updater_pubkey.txt".to_string()),
    );
    let force = args.iter().any(|a| a == "--force");

    if secret_out.exists() && !force {
        let existing_secret = fs::read_to_string(&secret_out)
            .map_err(|e| format!("Không đọc được khóa bí mật hiện có: {e}"))?;
        let sk = parse_signing_key_hex(&existing_secret)?;
        let pk_hex = hex::encode(sk.verifying_key().to_bytes());
        if let Some(parent) = pub_out.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(&pub_out, format!("{pk_hex}\n"))
            .map_err(|e| format!("Lỗi ghi khóa công khai: {e}"))?;
        println!("Đã đồng bộ khóa công khai từ {} -> {}", secret_out.display(), pub_out.display());
        println!("Public Key (Ed25519): {pk_hex}");
        return Ok(());
    }

    let mut secret_bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut secret_bytes);
    let sk = SigningKey::from_bytes(&secret_bytes);
    let mut secret_hex = hex::encode(sk.to_bytes());
    let pub_hex = hex::encode(sk.verifying_key().to_bytes());
    zeroize_slice(&mut secret_bytes);

    if let Some(parent) = secret_out.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Không thể tạo thư mục {}: {e}", parent.display()))?;
    }
    if let Some(parent) = pub_out.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Không thể tạo thư mục {}: {e}", parent.display()))?;
    }

    let write_res = fs::write(&secret_out, format!("{secret_hex}\n"));
    zeroize_slice(unsafe { secret_hex.as_bytes_mut() });
    write_res.map_err(|e| format!("Lỗi lưu khóa bí mật {}: {e}", secret_out.display()))?;
    fs::write(&pub_out, format!("{pub_hex}\n"))
        .map_err(|e| format!("Lỗi lưu khóa công khai {}: {e}", pub_out.display()))?;

    println!("Đã khởi tạo cặp khóa ký bản cập nhật Ed25519 thành công!");
    println!("  - Private Key (BÍ MẬT, đưa vào GitHub Secret MV_UPDATER_SIGNING_KEY): {}", secret_out.display());
    println!("  - Public Key  (Nhúng vào ứng dụng): {} -> {pub_hex}", pub_out.display());
    Ok(())
}

fn load_signing_key(args: &[String]) -> Result<SigningKey, String> {
    if let Ok(env_key) = std::env::var("MV_UPDATER_SIGNING_KEY") {
        if !env_key.trim().is_empty() {
            return parse_signing_key_hex(&env_key);
        }
    }
    let key_file = PathBuf::from(
        get_arg_value(args, "--key-file")
            .unwrap_or_else(|| ".keys/updater-signing.key".to_string()),
    );
    let raw = fs::read_to_string(&key_file).map_err(|e| {
        format!(
            "Không tìm thấy khóa ký bản cập nhật tại {} (hoặc biến môi trường MV_UPDATER_SIGNING_KEY): {e}",
            key_file.display()
        )
    })?;
    parse_signing_key_hex(&raw)
}

fn run_sync_pubkey(args: &[String]) -> Result<(), String> {
    let sk = load_signing_key(args)?;
    let pub_out = PathBuf::from(
        get_arg_value(args, "--out-pub")
            .unwrap_or_else(|| "crates/mv-updater/updater_pubkey.txt".to_string()),
    );
    let pk_hex = hex::encode(sk.verifying_key().to_bytes());
    if let Some(parent) = pub_out.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(&pub_out, format!("{pk_hex}\n"))
        .map_err(|e| format!("Lỗi ghi khóa công khai {}: {e}", pub_out.display()))?;
    println!(
        "Đã đồng bộ khóa công khai Ed25519 -> {} ({pk_hex})",
        pub_out.display()
    );
    Ok(())
}

fn run_sign(args: &[String]) -> Result<(), String> {
    let sk = load_signing_key(args)?;
    let pk_hex = hex::encode(sk.verifying_key().to_bytes());
    let version_raw = get_arg_value(args, "--version")
        .ok_or_else(|| "Thiếu tham số bắt buộc --version <x.y.z>".to_string())?;
    let parsed_ver = mv_updater::parse_clean_semver(&version_raw)?;
    let version = parsed_ver.to_string();

    let setup_path = PathBuf::from(
        get_arg_value(args, "--setup")
            .ok_or_else(|| "Thiếu tham số --setup <đường_dẫn_setup.exe>".to_string())?,
    );
    let portable_path = PathBuf::from(
        get_arg_value(args, "--portable")
            .ok_or_else(|| "Thiếu tham số --portable <đường_dẫn_portable.exe>".to_string())?,
    );
    let out_manifest = PathBuf::from(
        get_arg_value(args, "--out").unwrap_or_else(|| "release/latest.json".to_string()),
    );

    let base_url = if let Some(custom_base) = get_arg_value(args, "--base-url") {
        let trimmed = custom_base.trim().trim_end_matches('/').to_string();
        mv_updater::validate_allowed_update_url(&trimmed)?;
        trimmed
    } else {
        let repo = get_arg_value(args, "--repo")
            .or_else(|| std::env::var("MV_GITHUB_REPO").ok())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_GITHUB_REPO.to_string());
        format!("https://github.com/{repo}/releases/download/v{version}")
    };

    let pub_date = iso8601_utc_now();
    let notes_vi = get_arg_value(args, "--notes-vi")
        .or_else(|| std::env::var("MV_RELEASE_NOTES_VI").ok())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            format!(
                "• Nâng cấp hiệu năng truyền hình ảnh và độ ổn định kết nối P2P trên MinViewer v{version}.\n• Cải thiện bảo mật chữ ký số Ed25519 v2 và sửa các lỗi hệ thống."
            )
        });
    let notes_en = get_arg_value(args, "--notes-en")
        .or_else(|| std::env::var("MV_RELEASE_NOTES_EN").ok())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            format!(
                "• Improved P2P streaming stability and connection performance in MinViewer v{version}.\n• Ed25519 v2 manifest signature hardening and system bug fixes."
            )
        });
    let mandatory = args.iter().any(|a| a == "--mandatory");

    let setup_filename = setup_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Tên tệp setup không hợp lệ".to_string())?;
    let portable_filename = portable_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "Tên tệp portable không hợp lệ".to_string())?;

    let setup_url = format!("{base_url}/{setup_filename}");
    let portable_url = format!("{base_url}/{portable_filename}");

    let (setup_size, setup_b3) = compute_file_blake3_and_size(&setup_path)?;
    let setup_ctx = ManifestSigningContext {
        version: &version,
        pub_date: &pub_date,
        notes_vi: &notes_vi,
        notes_en: &notes_en,
        mandatory,
        platform_key: PLATFORM_WINDOWS_X64_SETUP,
        download_url: &setup_url,
        size_bytes: setup_size,
        blake3_hex: &setup_b3,
    };
    let (setup_sig_v1, setup_sig_v2) = sign_artifact_descriptor_dual(&sk, &setup_ctx);
    preverify_manifest_entry_signature(
        &pk_hex,
        &setup_ctx,
        &setup_sig_v1,
        Some(&setup_sig_v2),
    )?;

    let (port_size, port_b3) = compute_file_blake3_and_size(&portable_path)?;
    let port_ctx = ManifestSigningContext {
        version: &version,
        pub_date: &pub_date,
        notes_vi: &notes_vi,
        notes_en: &notes_en,
        mandatory,
        platform_key: PLATFORM_WINDOWS_X64_PORTABLE,
        download_url: &portable_url,
        size_bytes: port_size,
        blake3_hex: &port_b3,
    };
    let (port_sig_v1, port_sig_v2) = sign_artifact_descriptor_dual(&sk, &port_ctx);
    preverify_manifest_entry_signature(&pk_hex, &port_ctx, &port_sig_v1, Some(&port_sig_v2))?;

    let mut platforms = HashMap::new();
    platforms.insert(
        PLATFORM_WINDOWS_X64_SETUP.to_string(),
        PlatformArtifact {
            url: setup_url,
            size_bytes: setup_size,
            blake3: setup_b3,
            ed25519_sig: setup_sig_v1,
            ed25519_sig_v2: Some(setup_sig_v2),
        },
    );
    platforms.insert(
        PLATFORM_WINDOWS_X64_PORTABLE.to_string(),
        PlatformArtifact {
            url: portable_url,
            size_bytes: port_size,
            blake3: port_b3,
            ed25519_sig: port_sig_v1,
            ed25519_sig_v2: Some(port_sig_v2),
        },
    );

    let manifest = ReleaseManifest {
        version: version.clone(),
        pub_date,
        notes_vi,
        notes_en,
        mandatory,
        platforms,
    };

    if let Some(parent) = out_manifest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("Lỗi tạo JSON manifest: {e}"))?;
    fs::write(&out_manifest, format!("{json}\n"))
        .map_err(|e| format!("Lỗi ghi {}: {e}", out_manifest.display()))?;

    println!(
        "Đã ký số Ed25519 v2 + BLAKE3 và xuất bản {} cho v{version} (Public Key: {pk_hex})",
        out_manifest.display(),
    );
    Ok(())
}

fn run_verify(args: &[String]) -> Result<(), String> {
    let manifest_path = PathBuf::from(
        get_arg_value(args, "--manifest").unwrap_or_else(|| "release/latest.json".to_string()),
    );
    let setup_path = PathBuf::from(
        get_arg_value(args, "--setup").ok_or_else(|| "Thiếu tham số --setup <file>".to_string())?,
    );
    let portable_path = PathBuf::from(
        get_arg_value(args, "--portable")
            .ok_or_else(|| "Thiếu tham số --portable <file>".to_string())?,
    );
    let pubkey_hex = if let Some(pub_file) = get_arg_value(args, "--pubkey-file") {
        fs::read_to_string(pub_file)
            .map_err(|e| format!("Không đọc được tệp khóa công khai: {e}"))?
    } else {
        PINNED_UPDATER_PUBKEY_HEX.to_string()
    };

    let raw = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Không đọc được {}: {e}", manifest_path.display()))?;
    let manifest: ReleaseManifest = serde_json::from_str(&raw)
        .map_err(|e| format!("Định dạng JSON của {} không hợp lệ: {e}", manifest_path.display()))?;

    let clean_ver = manifest.version.trim().trim_start_matches(['v', 'V']);

    for (plat_key, disk_path) in [
        (PLATFORM_WINDOWS_X64_SETUP, &setup_path),
        (PLATFORM_WINDOWS_X64_PORTABLE, &portable_path),
    ] {
        let entry = manifest
            .platforms
            .get(plat_key)
            .ok_or_else(|| format!("Manifest thiếu mục nền tảng '{plat_key}'"))?;
        let (actual_size, actual_b3) = compute_file_blake3_and_size(disk_path)?;
        let ctx = ManifestSigningContext {
            version: clean_ver,
            pub_date: &manifest.pub_date,
            notes_vi: &manifest.notes_vi,
            notes_en: &manifest.notes_en,
            mandatory: manifest.mandatory,
            platform_key: plat_key,
            download_url: &entry.url,
            size_bytes: entry.size_bytes,
            blake3_hex: &entry.blake3,
        };
        verify_downloaded_artifact_with_key(
            pubkey_hex.trim(),
            &ctx,
            &entry.ed25519_sig,
            entry.ed25519_sig_v2.as_deref(),
            actual_size,
            &actual_b3,
        )?;
    }

    println!(
        "OK v{clean_ver} (Setup={} B, Portable={} B, Ed25519+BLAKE3 khớp 100%)",
        manifest.platforms[PLATFORM_WINDOWS_X64_SETUP].size_bytes,
        manifest.platforms[PLATFORM_WINDOWS_X64_PORTABLE].size_bytes
    );
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let subcmd = args.get(1).map(String::as_str).unwrap_or("");
    let res = match subcmd {
        "keygen" => run_keygen(&args[2..]),
        "sync-pubkey" => run_sync_pubkey(&args[2..]),
        "sign" => run_sign(&args[2..]),
        "verify" => run_verify(&args[2..]),
        _ => Err(
            "Cách dùng:\n  mv-sign-release keygen [--out-secret .keys/updater-signing.key] [--out-pub crates/mv-updater/updater_pubkey.txt]\n  mv-sign-release sync-pubkey [--out-pub crates/mv-updater/updater_pubkey.txt]\n  mv-sign-release sign --version <x.y.z> --setup <file> --portable <file> [--repo owner/repo] [--base-url url] [--out release/latest.json]\n  mv-sign-release verify --manifest <latest.json> --setup <file> --portable <file> [--pubkey-file path]"
                .to_string(),
        ),
    };

    if let Err(e) = res {
        eprintln!("Lỗi mv-sign-release: {e}");
        std::process::exit(1);
    }
}
