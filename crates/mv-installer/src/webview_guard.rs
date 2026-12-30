use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const WEBVIEW2_CLIENT_GUID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
const BOOTSTRAPPER_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

#[cfg(windows)]
pub fn is_webview2_installed() -> bool {
    use crate::system_ops::read_reg_string;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    let wow64_key =
        format!(r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{WEBVIEW2_CLIENT_GUID}");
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

/// Tạo thư mục con mới nguyên tử (ngẫu nhiên theo PID + nanosecond) để tránh chiếm chỗ/symlink TOCTOU (P0-05)
fn create_private_download_dir() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(|v| PathBuf::from(v).join("Temp"))
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir);

    for attempt in 0..8u32 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = base.join(format!(
            "MinViewer-WV2Boot-{}-{nanos}-{attempt}",
            std::process::id()
        ));
        if fs::create_dir(&dir).is_ok() {
            return Ok(dir);
        }
    }
    Err("Không thể tạo thư mục tạm riêng biệt để tải WebView2 Runtime.".into())
}

/// Xác minh chữ ký Authenticode hợp lệ bằng Win32 `WinVerifyTrust` và kiểm tra danh tính người ký `Microsoft Corporation` (P0-05)
#[cfg(windows)]
fn verify_microsoft_authenticode(file_path: &Path) -> Result<(), String> {
    use crate::system_ops::{is_reparse_point, to_wide_nul};
    use std::mem::size_of;
    use windows::{
        core::{GUID, PCWSTR},
        Win32::{
            Foundation::{HWND, INVALID_HANDLE_VALUE},
            Security::{
                Cryptography::{
                    CertCloseStore, CertEnumCertificatesInStore, CertFreeCertificateContext,
                    CertGetNameStringW, CryptMsgClose, CryptQueryObject, CERT_NAME_SIMPLE_DISPLAY_TYPE,
                    CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED, CERT_QUERY_FORMAT_FLAG_BINARY,
                    CERT_QUERY_OBJECT_FILE, HCERTSTORE,
                },
                WinTrust::{
                    WinVerifyTrust, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_DATA_UICONTEXT,
                    WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
                    WTD_STATEACTION_VERIFY, WTD_UI_NONE,
                },
            },
        },
    };

    if is_reparse_point(file_path) {
        return Err("Từ chối tệp WebView2 là liên kết tượng trưng (Symlink).".into());
    }

    // WINTRUST_ACTION_GENERIC_VERIFY_V2 = {00AAC56B-CD44-11d0-8CC2-00C04FC295EE}
    let mut action_guid = GUID::from_u128(0x00aa_c56b_cd44_11d0_8cc2_00c0_4fc2_95ee);
    let wpath = to_wide_nul(&file_path.to_string_lossy());

    let mut file_info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wpath.as_ptr()),
        ..Default::default()
    };

    let mut trust_data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 {
            pFile: &mut file_info,
        },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwUIContext: WINTRUST_DATA_UICONTEXT(0),
        ..Default::default()
    };

    let verify_status = unsafe {
        WinVerifyTrust(
            HWND(INVALID_HANDLE_VALUE.0),
            &mut action_guid,
            &mut trust_data as *mut _ as *mut _,
        )
    };

    // Luôn đóng trạng thái WinVerifyTrust để tránh rò rỉ handle
    trust_data.dwStateAction = WTD_STATEACTION_CLOSE;
    unsafe {
        let _ = WinVerifyTrust(
            HWND(INVALID_HANDLE_VALUE.0),
            &mut action_guid,
            &mut trust_data as *mut _ as *mut _,
        );
    }

    if verify_status != 0 {
        return Err(format!(
            "Chữ ký số Authenticode của tệp tải WebView2 không hợp lệ (mã 0x{verify_status:08X}). Đã hủy thực thi vì lý do bảo mật."
        ));
    }

    // Kiểm tra chứng thư người ký phải thuộc Microsoft Corporation
    let mut cert_store = HCERTSTORE::default();
    let mut crypt_msg = std::ptr::null_mut();
    let query_ok = unsafe {
        CryptQueryObject(
            CERT_QUERY_OBJECT_FILE,
            wpath.as_ptr() as *const _,
            CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED,
            CERT_QUERY_FORMAT_FLAG_BINARY,
            0,
            None,
            None,
            None,
            Some(&mut cert_store),
            Some(&mut crypt_msg),
            None,
        )
    };

    if query_ok.is_err() || cert_store.is_invalid() {
        if !crypt_msg.is_null() {
            unsafe {
                let _ = CryptMsgClose(Some(crypt_msg));
            }
        }
        return Err("Không thể đọc chứng thư số của trình cài đặt WebView2.".into());
    }

    let mut is_microsoft_signer = false;
    unsafe {
        let mut prev = std::ptr::null();
        loop {
            let ctx = CertEnumCertificatesInStore(cert_store, Some(prev));
            if ctx.is_null() {
                break;
            }
            let mut name_buf = [0u16; 256];
            let chars = CertGetNameStringW(
                ctx,
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                0,
                None,
                Some(&mut name_buf),
            );
            if chars > 1 {
                let name = String::from_utf16_lossy(&name_buf[..(chars as usize - 1)]);
                if name.eq_ignore_ascii_case("Microsoft Corporation")
                    || name.to_ascii_lowercase().starts_with("microsoft ")
                {
                    is_microsoft_signer = true;
                    let _ = CertFreeCertificateContext(Some(ctx));
                    break;
                }
            }
            prev = ctx;
        }
        let _ = CertCloseStore(Some(cert_store), 0);
        if !crypt_msg.is_null() {
            let _ = CryptMsgClose(Some(crypt_msg));
        }
    }

    if !is_microsoft_signer {
        return Err(
            "Chứng thư số của tệp WebView2 không thuộc Microsoft Corporation — đã chặn thực thi."
                .into(),
        );
    }

    Ok(())
}

#[cfg(not(windows))]
fn verify_microsoft_authenticode(_file_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Kiểm tra và tự động tải Edge WebView2 Evergreen Bootstrapper an toàn (chống TOCTOU + kiểm chứng chữ ký Microsoft)
pub fn ensure_webview2_runtime() -> Result<(), String> {
    if is_webview2_installed() {
        return Ok(());
    }

    let private_dir = create_private_download_dir()?;
    struct DirCleanup(PathBuf);
    impl Drop for DirCleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _dir_cleanup = DirCleanup(private_dir.clone());

    let bootstrapper = private_dir.join("MicrosoftEdgeWebview2Setup.exe");
    let escaped_out = bootstrapper.to_string_lossy().replace('\'', "''");
    let ps_download = format!(
        "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; Invoke-WebRequest -Uri '{BOOTSTRAPPER_URL}' -OutFile '{escaped_out}' -UseBasicParsing"
    );

    let mut dl_cmd = Command::new("powershell");
    dl_cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-Command",
        &ps_download,
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        dl_cmd.creation_flags(0x0800_0000);
    }

    let dl_status = dl_cmd
        .status()
        .map_err(|e| format!("Không thể tải thành phần giao diện WebView2: {e}"))?;

    if !dl_status.success() || !bootstrapper.is_file() {
        return Err(
            "Tải Microsoft Edge WebView2 Runtime thất bại. Vui lòng kiểm tra kết nối Internet."
                .into(),
        );
    }

    // Khóa tệp ở chế độ chỉ đọc (`FILE_SHARE_READ`) suốt quá trình xác minh chữ ký và thực thi chống đánh tráo TOCTOU
    #[cfg(windows)]
    let _pin_guard = {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ_ONLY: u32 = 0x0000_0001;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ_ONLY)
            .open(&bootstrapper)
            .map_err(|e| format!("Không thể khóa bảo vệ tệp WebView2 trước khi xác minh: {e}"))?
    };

    verify_microsoft_authenticode(&bootstrapper)?;

    let mut inst_cmd = Command::new(&bootstrapper);
    inst_cmd.args(["/silent", "/install"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        inst_cmd.creation_flags(0x0800_0000);
    }

    let install_status = inst_cmd
        .status()
        .map_err(|e| format!("Không thể khởi chạy trình cài WebView2: {e}"))?;

    #[cfg(windows)]
    drop(_pin_guard);
    let _ = fs::remove_file(&bootstrapper);

    if !install_status.success() && !is_webview2_installed() {
        return Err(format!(
            "Cài đặt WebView2 thất bại (mã lỗi {:?}).",
            install_status.code()
        ));
    }

    Ok(())
}
