#[cfg(windows)]
pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    use windows::Win32::{
        Foundation::{GlobalFree, HANDLE},
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        },
    };
    const CF_UNICODETEXT: u32 = 13;

    // Đánh dấu nội dung copy nội bộ (VD: Mật khẩu phiên / Partner ID) để ClipboardBridge không gửi sang máy đối tác
    mv_transfer::mark_internal_clipboard_text(text);

    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        let mut opened = false;
        let mut last_err = String::new();
        for _ in 0..5 {
            match OpenClipboard(None) {
                Ok(()) => {
                    opened = true;
                    break;
                }
                Err(e) => {
                    last_err = e.to_string();
                    std::thread::sleep(std::time::Duration::from_millis(12));
                }
            }
        }
        if !opened {
            return Err(format!("Không thể mở Clipboard Windows: {last_err}"));
        }

        let res = (|| -> Result<(), String> {
            EmptyClipboard().map_err(|e| format!("EmptyClipboard thất bại: {e}"))?;
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len)
                .map_err(|e| format!("GlobalAlloc thất bại: {e}"))?;
            let ptr = GlobalLock(hmem);
            if ptr.is_null() {
                let _ = GlobalFree(Some(hmem));
                return Err("GlobalLock trả về con trỏ rỗng".into());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
            let _ = GlobalUnlock(hmem);
            if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0))).is_err() {
                let _ = GlobalFree(Some(hmem));
                return Err("SetClipboardData thất bại".into());
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        res
    }
}

#[cfg(not(windows))]
pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    mv_transfer::mark_internal_clipboard_text(text);
    Err("Sao chép Clipboard bản địa chỉ hỗ trợ trên Windows".into())
}
