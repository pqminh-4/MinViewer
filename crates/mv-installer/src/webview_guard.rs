use std::path::PathBuf;
use std::process::Command;

const WEBVIEW2_CLIENT_GUID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
const BOOTSTRAPPER_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

#[cfg(windows)]
pub fn is_webview2_installed() -> bool {
    use crate::system_ops::read_reg_string;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    let wow64_key = format!(r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{WEBVIEW2_CLIENT_GUID}");
    let native_key = format!(r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{WEBVIEW2_CLIENT_GUID}");

    for (root, sub) in [
        (HKEY_LOCAL_MACHINE, wow64_key.as_str()),
        (HKEY_LOCAL_MACHINE, native_key.as_str()),
        (HKEY_CURRENT_USER, native_key.as_str()),
    ] {
        if let Some(pv) = read_reg_string(root, sub, "pv") {
            if !pv.trim().is_empty() && pv.trim() != "0.0.0.0" {
                return true;
            }
        }
    }
    false
}

#[cfg(not(windows))]
pub fn is_webview2_installed() -> bool {
    true
}

/// Kiểm tra và tự động tải Edge WebView2 Evergreen Bootstrapper trên các máy Windows 10 cũ chưa có sẵn
pub fn ensure_webview2_runtime() -> Result<(), String> {
    if is_webview2_installed() {
        return Ok(());
    }

    let bootstrapper: PathBuf = std::env::temp_dir().join("MicrosoftEdgeWebview2Setup.exe");
    let escaped_out = bootstrapper.to_string_lossy().replace('\'', "''");
    let ps_download = format!(
        "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; Invoke-WebRequest -Uri '{BOOTSTRAPPER_URL}' -OutFile '{escaped_out}' -UseBasicParsing"
    );

    let dl_status = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &ps_download,
        ])
        .status()
        .map_err(|e| format!("Không thể tải thành phần giao diện WebView2: {e}"))?;

    if !dl_status.success() || !bootstrapper.is_file() {
        return Err("Tải Microsoft Edge WebView2 Runtime thất bại. Vui lòng kiểm tra kết nối Internet.".into());
    }

    let install_status = Command::new(&bootstrapper)
        .args(["/silent", "/install"])
        .status()
        .map_err(|e| format!("Không thể khởi chạy trình cài WebView2: {e}"))?;

    let _ = std::fs::remove_file(&bootstrapper);

    if !install_status.success() && !is_webview2_installed() {
        return Err(format!(
            "Cài đặt WebView2 thất bại (mã lỗi {:?}).",
            install_status.code()
        ));
    }

    Ok(())
}
