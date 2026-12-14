use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread::JoinHandle;

/// Kết quả kiểm tra Đơn tiến trình (Single-Instance) cho phiên GUI của MinViewer
pub enum InstanceAcquireResult {
    /// Đây là tiến trình chính duy nhất cho thư mục dữ liệu này
    Primary(SingleInstanceGuard),
    /// Đã có tiến trình chính đang chạy (đã gửi tín hiệu đánh thức cửa sổ ẩn nếu mở thủ công)
    SecondaryExit,
}

/// Tạo mã băm ngắn 16 ký tự hex theo `app_data_dir` để bản Cài đặt và bản Portable cô lập không xung đột nhầm
pub fn instance_scope_hash(data_dir: &Path) -> String {
    let raw = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let norm = raw
        .to_string_lossy()
        .replace('/', "\\")
        .strip_prefix(r"\\?\")
        .map(|s| s.to_string())
        .unwrap_or_else(|| raw.to_string_lossy().replace('/', "\\"))
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    let digest = blake3::hash(norm.as_bytes());
    let hex_str = digest.to_hex();
    hex_str[..16].to_string()
}

#[cfg(windows)]
mod imp {
    use super::*;
    use parking_lot::Mutex;
    use std::sync::atomic::AtomicIsize;
    use std::time::Duration;
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{
                CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HANDLE,
                WAIT_OBJECT_0,
            },
            System::Threading::{
                CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject,
                EVENT_MODIFY_STATE, INFINITE,
            },
        },
    };

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub struct SingleInstanceGuard {
        mutex_handle: AtomicIsize,
        wake_event_handle: AtomicIsize,
        stop_flag: Arc<AtomicBool>,
        listener_thread: Mutex<Option<JoinHandle<()>>>,
    }

    // SAFETY: Các Win32 kernel HANDLE (`Mutex` & `Event`) được quản lý nguyên tử bằng `AtomicIsize`
    unsafe impl Send for SingleInstanceGuard {}
    unsafe impl Sync for SingleInstanceGuard {}

    impl SingleInstanceGuard {
        /// Khởi chạy luồng nền chờ tín hiệu đánh thức (`0% CPU` trên `WaitForSingleObject`)
        pub fn start_wake_listener<F>(&self, on_wake: F)
        where
            F: Fn() + Send + 'static,
        {
            if self.stop_flag.load(Ordering::SeqCst) {
                return;
            }
            let ev_raw = self.wake_event_handle.load(Ordering::SeqCst);
            if ev_raw == 0 {
                return;
            }
            let mut slot = self.listener_thread.lock();
            if slot.is_some() || self.stop_flag.load(Ordering::SeqCst) {
                return;
            }
            let stop = self.stop_flag.clone();
            let handle = std::thread::Builder::new()
                .name("mv-single-instance-wake".into())
                .spawn(move || {
                    let ev = HANDLE(ev_raw as *mut _);
                    loop {
                        let wait_res = unsafe { WaitForSingleObject(ev, INFINITE) };
                        if stop.load(Ordering::SeqCst) || wait_res != WAIT_OBJECT_0 {
                            break;
                        }
                        on_wake();
                    }
                })
                .ok();
            *slot = handle;
        }

        /// Dừng luồng lắng nghe VÀ đóng ngay lập tức khóa Mutex + Event kernel handle
        /// (bắt buộc để bản Portable cập nhật hoặc bản nâng quyền UAC chiếm được Mutex ngay)
        pub fn shutdown_and_release(&self) {
            self.stop_flag.store(true, Ordering::SeqCst);
            let ev_raw = self.wake_event_handle.load(Ordering::SeqCst);
            if ev_raw != 0 {
                unsafe {
                    let _ = SetEvent(HANDLE(ev_raw as *mut _));
                }
            }
            if let Some(th) = self.listener_thread.lock().take() {
                let _ = th.join();
            }
            let ev_to_close = self.wake_event_handle.swap(0, Ordering::SeqCst);
            if ev_to_close != 0 {
                unsafe {
                    let _ = CloseHandle(HANDLE(ev_to_close as *mut _));
                }
            }
            let mtx_to_close = self.mutex_handle.swap(0, Ordering::SeqCst);
            if mtx_to_close != 0 {
                unsafe {
                    let _ = CloseHandle(HANDLE(mtx_to_close as *mut _));
                }
            }
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            self.shutdown_and_release();
        }
    }

    pub fn acquire_or_wake_existing(
        data_dir: &Path,
        silent_launch: bool,
        replace_instance: bool,
    ) -> InstanceAcquireResult {
        let scope = instance_scope_hash(data_dir);
        let mutex_name = to_wide_nul(&format!(r"Local\MinViewer-SingleInstance-{scope}"));
        let wake_name = to_wide_nul(&format!(r"Local\MinViewer-WakeGui-{scope}"));

        let max_attempts = if replace_instance { 35 } else { 1 };
        let mut acquired_mutex: Option<HANDLE> = None;

        for attempt in 0..max_attempts {
            unsafe {
                match CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) {
                    Ok(h) => {
                        if GetLastError() == ERROR_ALREADY_EXISTS {
                            let _ = CloseHandle(h);
                            if attempt + 1 < max_attempts {
                                std::thread::sleep(Duration::from_millis(150));
                                continue;
                            }
                            if !silent_launch {
                                if let Ok(ev) = OpenEventW(
                                    EVENT_MODIFY_STATE,
                                    false,
                                    PCWSTR(wake_name.as_ptr()),
                                ) {
                                    let _ = SetEvent(ev);
                                    let _ = CloseHandle(ev);
                                }
                            }
                            return InstanceAcquireResult::SecondaryExit;
                        }
                        acquired_mutex = Some(h);
                        break;
                    }
                    Err(err) if err.code() == ERROR_ACCESS_DENIED.to_hresult() => {
                        // Mutex đã được tạo bởi phiên bản đang chạy ở quyền cao hơn (Elevated Admin):
                        // tuyệt đối không tự mở bản Primary thứ 2 gây xung đột settings.json & identity.key!
                        if attempt + 1 < max_attempts {
                            std::thread::sleep(Duration::from_millis(150));
                            continue;
                        }
                        if !silent_launch {
                            if let Ok(ev) =
                                OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(wake_name.as_ptr()))
                            {
                                let _ = SetEvent(ev);
                                let _ = CloseHandle(ev);
                            }
                        }
                        return InstanceAcquireResult::SecondaryExit;
                    }
                    Err(_) => {
                        // Hệ thống sandbox chặn tạo Named Mutex không liên quan tới quyền -> cho phép chạy an toàn
                        return InstanceAcquireResult::Primary(SingleInstanceGuard {
                            mutex_handle: AtomicIsize::new(0),
                            wake_event_handle: AtomicIsize::new(0),
                            stop_flag: Arc::new(AtomicBool::new(false)),
                            listener_thread: Mutex::new(None),
                        });
                    }
                }
            }
        }

        let mutex_raw = acquired_mutex.map(|h| h.0 as isize).unwrap_or(0);
        let wake_raw = unsafe {
            CreateEventW(None, false, false, PCWSTR(wake_name.as_ptr()))
                .ok()
                .map(|h| h.0 as isize)
                .unwrap_or(0)
        };

        InstanceAcquireResult::Primary(SingleInstanceGuard {
            mutex_handle: AtomicIsize::new(mutex_raw),
            wake_event_handle: AtomicIsize::new(wake_raw),
            stop_flag: Arc::new(AtomicBool::new(false)),
            listener_thread: Mutex::new(None),
        })
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub struct SingleInstanceGuard;

    impl SingleInstanceGuard {
        pub fn start_wake_listener<F>(&self, _on_wake: F)
        where
            F: Fn() + Send + 'static,
        {
        }

        pub fn shutdown_and_release(&self) {}
    }

    pub fn acquire_or_wake_existing(
        _data_dir: &Path,
        _silent_launch: bool,
        _replace_instance: bool,
    ) -> InstanceAcquireResult {
        InstanceAcquireResult::Primary(SingleInstanceGuard)
    }
}

pub use imp::{acquire_or_wake_existing, SingleInstanceGuard};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn instance_scope_hash_is_stable_and_case_insensitive_on_windows() {
        let a = instance_scope_hash(&PathBuf::from(r"C:\Users\Demo\AppData\Roaming\MinViewer"));
        let b = instance_scope_hash(&PathBuf::from(r"c:/users/demo/appdata/roaming/minviewer/"));
        assert_eq!(a.len(), 16);
        assert_eq!(a, b);
    }
}
