//! Giao thức IPC nội bộ qua Windows Named Pipe bảo mật (`\\.\pipe\MinViewerElevatedAgent_v1`)
//! giữa ứng dụng giao diện `minviewer.exe` và tiến trình ngầm đặc quyền cao `minviewer.exe --elevated-agent`.
//! Hoàn toàn KHÔNG lưu token bí mật ra tệp đĩa và bắt buộc xác minh đường dẫn nhị phân của tiến trình gọi
//! (`GetNamedPipeClientProcessId` + `QueryFullProcessImageNameW`) chống leo thang đặc quyền cục bộ (LPE).

use mv_capture::create_platform_capturer;
use mv_input::{create_platform_injector, sync_current_thread_desktop};
use mv_protocol::{CursorShapePacket, InputEvent};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;
use tracing::{info, warn};

/// Giới hạn khung IPC cục bộ (64 MiB) + nén LZ4 để màn hình UAC 4K/Ultrawide/Đa màn hình không bao giờ dính FrameTooLarge
const MAX_LOCAL_IPC_FRAME_BYTES: usize = 64 * 1024 * 1024;
const AGENT_IPC_CALL_TIMEOUT: Duration = Duration::from_millis(1500);
const AGENT_RECONNECT_COOLDOWN: Duration = Duration::from_secs(2);

async fn write_ipc_framed<W, T>(writer: &mut W, msg: &T) -> Result<(), String>
where
    W: tokio::io::AsyncWrite + Unpin,
    T: Serialize,
{
    let payload = postcard::to_allocvec(msg).map_err(|e| e.to_string())?;
    if payload.len() > MAX_LOCAL_IPC_FRAME_BYTES {
        return Err(format!("IPC frame quá lớn ({} bytes)", payload.len()));
    }
    let mut framed = Vec::with_capacity(4 + payload.len());
    framed.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    framed.extend_from_slice(&payload);
    writer.write_all(&framed).await.map_err(|e| e.to_string())?;
    writer.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

async fn read_ipc_framed<R, T>(reader: &mut R) -> Result<T, String>
where
    R: tokio::io::AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut len_buf = [0u8; 4];
    reader
        .read_exact(&mut len_buf)
        .await
        .map_err(|e| e.to_string())?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_LOCAL_IPC_FRAME_BYTES {
        return Err(format!("IPC frame vượt giới hạn ({len} bytes)"));
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await.map_err(|e| e.to_string())?;
    postcard::from_bytes(&buf).map_err(|e| e.to_string())
}

#[cfg(windows)]
use std::mem::size_of;
#[cfg(windows)]
use std::os::windows::io::AsRawHandle;
#[cfg(windows)]
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
#[cfg(windows)]
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL},
        Security::{
            Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW,
            PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        },
        System::{
            Pipes::GetNamedPipeClientProcessId,
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    },
};

pub const AGENT_PIPE_NAME: &str = r"\\.\pipe\MinViewerElevatedAgent_v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AgentIpcRequest {
    Ping,
    InjectInput(InputEvent),
    ReleaseModifiers,
    SelectMonitor(Option<u8>),
    RefreshMonitors,
    CaptureFrame,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum AgentIpcResponse {
    Pong {
        on_secure_desktop: bool,
        accessible: bool,
    },
    Ack,
    CapturedFrame {
        width: u32,
        height: u32,
        stride: usize,
        monitor_index: u8,
        has_changes: bool,
        /// Dữ liệu BGRA gốc (sau khi client tự giải nén) hoặc nén LZ4 trên dây khi `bgra_lz4 == true`
        bgra: Vec<u8>,
        bgra_lz4: bool,
        cursor_x_norm: f32,
        cursor_y_norm: f32,
        cursor_visible: bool,
        cursor_shape_hash: u64,
        cursor_new_shape: Option<CursorShapePacket>,
    },
    Error(String),
}

enum WorkerJob {
    Req(AgentIpcRequest, oneshot::Sender<AgentIpcResponse>),
}

#[cfg(windows)]
fn create_secure_pipe_instance(pipe_name: &str, is_first: bool) -> std::io::Result<NamedPipeServer> {
    // SDDL: SYSTEM (GA), Builtin Admins (GA), Interactive Console User (GRGW) — chặn đứng Network/Anonymous/Service khác
    let sddl: Vec<u16> = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), 1, &mut sd, None)
            .map_err(|e| std::io::Error::other(format!("SDDL error: {e}")))?;

        let mut sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };

        let mut opts = ServerOptions::new();
        opts.first_pipe_instance(is_first)
            .reject_remote_clients(true);
        let res = opts.create_with_security_attributes_raw(
            pipe_name,
            &mut sa as *mut _ as *mut std::ffi::c_void,
        );
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        res
    }
}

#[cfg(windows)]
fn query_process_image_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            proc_handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(proc_handle);
        ok.ok()?;
        let path_str = String::from_utf16_lossy(&buf[..len as usize]);
        Some(PathBuf::from(path_str))
    }
}

#[cfg(windows)]
fn normalize_win_path(p: &std::path::Path) -> String {
    let raw = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = raw.to_string_lossy().replace('/', "\\");
    s.strip_prefix(r"\\?\")
        .unwrap_or(&s)
        .to_ascii_lowercase()
}

/// Xác minh tiến trình kết nối vào Named Pipe có cùng đường dẫn thực thi với chính `MinViewer` hiện tại
#[cfg(windows)]
fn verify_pipe_client_executable(server: &NamedPipeServer, expected_exe_norm: &str) -> bool {
    unsafe {
        let raw_handle = HANDLE(server.as_raw_handle());
        let mut client_pid = 0u32;
        if GetNamedPipeClientProcessId(raw_handle, &mut client_pid).is_err() || client_pid == 0 {
            return false;
        }
        if client_pid == std::process::id() {
            return true;
        }
        let Some(client_path) = query_process_image_path(client_pid) else {
            return false;
        };
        normalize_win_path(&client_path) == expected_exe_norm
    }
}

/// Khởi chạy tiến trình ngầm `--elevated-agent` (100% Pure Rust Headless, không mở cửa sổ GUI)
pub fn run_headless_elevated_agent() -> Result<(), String> {
    run_headless_elevated_agent_on_pipe(AGENT_PIPE_NAME)
}

pub fn run_headless_elevated_agent_on_pipe(pipe_name: &str) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = pipe_name;
        Err("Headless Elevated Agent chỉ hỗ trợ trên Windows".into())
    }

    #[cfg(windows)]
    {
        let pipe_name_owned = pipe_name.to_string();
        let self_exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let expected_exe_norm = normalize_win_path(&self_exe);

        // Dọn tệp JSON cũ của phiên bản trước nếu còn sót lại trên đĩa
        if let Ok(pd) = std::env::var("PROGRAMDATA") {
            for folder in ["PreViewer", "MinViewer"] {
                let legacy_json = PathBuf::from(&pd).join(folder).join("elevated_agent.json");
                let _ = std::fs::remove_file(legacy_json);
            }
        }

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("Lỗi khởi tạo Tokio runtime cho Agent: {e}"))?;

        rt.block_on(async move {
            // Bắt buộc first_pipe_instance(true) — tuyệt đối không fallback sang pipe đã bị tiến trình khác chiếm trước!
            let mut server = create_secure_pipe_instance(&pipe_name_owned, true)
                .map_err(|e| format!("Không thể khởi tạo Named Pipe bảo mật độc quyền: {e}"))?;

            let (job_tx, job_rx) = std::sync::mpsc::channel::<WorkerJob>();
            std::thread::Builder::new()
                .name("mv-uac-desktop-worker".into())
                .spawn(move || {
                    let _ = sync_current_thread_desktop();
                    let monitors = mv_capture::list_system_monitors();
                    let mut injector = create_platform_injector(monitors);
                    // Khởi tạo lười (lazy): chỉ tạo DXGI/D3D11 khi thực sự cần chụp màn hình UAC/Win+L
                    let mut capturer: Option<Box<dyn mv_capture::ScreenCapturer>> = None;
                    let mut selected_monitor: Option<Option<u8>> = None;
                    let mut last_capture_at: Option<Instant> = None;

                    loop {
                        let job = match job_rx.recv_timeout(Duration::from_secs(5)) {
                            Ok(job) => job,
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                                // Tự động giải phóng D3D11/DXGI khi không còn chụp UAC quá 5 giây
                                if capturer.is_some()
                                    && last_capture_at
                                        .map(|t| t.elapsed() >= Duration::from_secs(5))
                                        .unwrap_or(true)
                                {
                                    capturer = None;
                                    last_capture_at = None;
                                }
                                continue;
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        };

                        let WorkerJob::Req(req, reply_tx) = job;
                        let (on_secure, accessible) = sync_current_thread_desktop();
                        let resp = match req {
                            AgentIpcRequest::Ping => AgentIpcResponse::Pong {
                                on_secure_desktop: on_secure,
                                accessible,
                            },
                            AgentIpcRequest::InjectInput(ev) => match injector.apply_event(&ev) {
                                Ok(()) => AgentIpcResponse::Ack,
                                Err(e) => AgentIpcResponse::Error(e.to_string()),
                            },
                            AgentIpcRequest::ReleaseModifiers => {
                                // Chỉ nhả phím đang giữ, KHÔNG hủy `capturer` dùng chung của các phiên khác
                                injector.release_all_pressed_keys();
                                AgentIpcResponse::Ack
                            }
                            AgentIpcRequest::SelectMonitor(idx) => {
                                selected_monitor = Some(idx);
                                if let Some(ref mut cap) = capturer {
                                    let _ = cap.select_monitor(idx);
                                    injector.update_monitors(cap.monitors().to_vec());
                                } else {
                                    injector.update_monitors(mv_capture::list_system_monitors());
                                }
                                AgentIpcResponse::Ack
                            }
                            AgentIpcRequest::RefreshMonitors => {
                                if let Some(ref mut cap) = capturer {
                                    let _ = cap.refresh_monitors();
                                    injector.update_monitors(cap.monitors().to_vec());
                                } else {
                                    injector.update_monitors(mv_capture::list_system_monitors());
                                }
                                AgentIpcResponse::Ack
                            }
                            AgentIpcRequest::CaptureFrame => {
                                if capturer.is_none() {
                                    capturer = create_platform_capturer().ok();
                                    if let (Some(ref mut cap), Some(sel)) =
                                        (&mut capturer, selected_monitor)
                                    {
                                        let _ = cap.select_monitor(sel);
                                    }
                                }
                                last_capture_at = Some(Instant::now());
                                if let Some(ref mut cap) = capturer {
                                    let cur = cap.capture_cursor();
                                    match cap.capture_next_frame() {
                                        Ok(frame) => {
                                            let (cx, cy, cvis, chash, cshape) = match cur {
                                                Some(c) => (
                                                    c.x_norm,
                                                    c.y_norm,
                                                    c.visible,
                                                    c.shape_hash,
                                                    c.new_shape,
                                                ),
                                                None => (0.0, 0.0, false, 0, None),
                                            };
                                            let packed_stride = (frame.width as usize) * 4;
                                            let (bgra, bgra_lz4) = if frame.has_changes {
                                                let raw_bgra = if frame.stride == packed_stride {
                                                    frame.bgra
                                                        [..packed_stride * frame.height as usize]
                                                        .to_vec()
                                                } else {
                                                    let mut compact = Vec::with_capacity(
                                                        packed_stride * frame.height as usize,
                                                    );
                                                    for r in 0..frame.height as usize {
                                                        let start = r * frame.stride;
                                                        compact.extend_from_slice(
                                                            &frame.bgra
                                                                [start..start + packed_stride],
                                                        );
                                                    }
                                                    compact
                                                };
                                                // Nén LZ4 siêu nhanh giúp màn hình UAC 4K/Ultrawide nhỏ gọn ~1-3 MiB
                                                (lz4_flex::compress_prepend_size(&raw_bgra), true)
                                            } else {
                                                (Vec::new(), false)
                                            };
                                            AgentIpcResponse::CapturedFrame {
                                                width: frame.width,
                                                height: frame.height,
                                                stride: packed_stride,
                                                monitor_index: frame.monitor_index,
                                                has_changes: frame.has_changes,
                                                bgra,
                                                bgra_lz4,
                                                cursor_x_norm: cx,
                                                cursor_y_norm: cy,
                                                cursor_visible: cvis,
                                                cursor_shape_hash: chash,
                                                cursor_new_shape: cshape,
                                            }
                                        }
                                        Err(e) => {
                                            capturer = None;
                                            AgentIpcResponse::Error(e.to_string())
                                        }
                                    }
                                } else {
                                    AgentIpcResponse::Error("Không thể khởi tạo bộ chụp UAC".into())
                                }
                            }
                        };
                        let _ = reply_tx.send(resp);
                    }
                })
                .map_err(|e| e.to_string())?;

            info!(pipe = %pipe_name_owned, "MinViewer Secure NamedPipe Agent đã sẵn sàng hỗ trợ UAC");

            loop {
                if server.connect().await.is_err() {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
                let mut connected_stream = server;
                server = match create_secure_pipe_instance(&pipe_name_owned, false) {
                    Ok(next_srv) => next_srv,
                    Err(e) => {
                        warn!("Lỗi khởi tạo phiên Named Pipe kế tiếp: {e}");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        match create_secure_pipe_instance(&pipe_name_owned, false) {
                            Ok(s) => s,
                            Err(_) => break,
                        }
                    }
                };

                if !verify_pipe_client_executable(&connected_stream, &expected_exe_norm) {
                    warn!("Đã chặn tiến trình không hợp lệ cố gắng kết nối vào Named Pipe SYSTEM");
                    continue;
                }

                let worker_tx = job_tx.clone();
                tokio::spawn(async move {
                    while let Ok(req) =
                        read_ipc_framed::<_, AgentIpcRequest>(&mut connected_stream).await
                    {
                        let (r_tx, r_rx) = oneshot::channel();
                        if worker_tx.send(WorkerJob::Req(req, r_tx)).is_err() {
                            break;
                        }
                        let Ok(resp) = r_rx.await else {
                            break;
                        };
                        if write_ipc_framed(&mut connected_stream, &resp).await.is_err() {
                            break;
                        }
                    }
                    // Nhả mọi phím đang nhấn nếu client pipe ngắt kết nối đột ngột
                    let (r_tx, _) = oneshot::channel();
                    let _ = worker_tx.send(WorkerJob::Req(AgentIpcRequest::ReleaseModifiers, r_tx));
                });
            }
            Ok(())
        })
    }
}

/// Client kết nối tới `--elevated-agent` từ ứng dụng chính `minviewer.exe`
pub struct ElevatedAgentClient {
    #[cfg(windows)]
    stream: NamedPipeClient,
}

impl ElevatedAgentClient {
    /// Thử kết nối nhanh tới tiến trình `--elevated-agent` qua Named Pipe nếu Dịch vụ UAC đang chạy
    pub async fn try_connect() -> Option<Self> {
        Self::try_connect_pipe(AGENT_PIPE_NAME).await
    }

    pub async fn try_connect_pipe(pipe_name: &str) -> Option<Self> {
        #[cfg(not(windows))]
        {
            let _ = pipe_name;
            None
        }
        #[cfg(windows)]
        {
            const ERROR_PIPE_BUSY_CODE: i32 = 231;
            for _ in 0..5 {
                match ClientOptions::new().open(pipe_name) {
                    Ok(stream) => return Some(Self { stream }),
                    Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY_CODE) => {
                        tokio::time::sleep(Duration::from_millis(15)).await;
                    }
                    Err(_) => return None,
                }
            }
            None
        }
    }

    pub async fn call(&mut self, req: &AgentIpcRequest) -> Result<AgentIpcResponse, String> {
        #[cfg(not(windows))]
        {
            let _ = req;
            Err("Không hỗ trợ".into())
        }
        #[cfg(windows)]
        {
            write_ipc_framed(&mut self.stream, req).await?;
            let mut resp: AgentIpcResponse = tokio::time::timeout(
                AGENT_IPC_CALL_TIMEOUT,
                read_ipc_framed(&mut self.stream),
            )
            .await
            .map_err(|_| "Agent IPC quá thời gian phản hồi".to_string())??;

            if let AgentIpcResponse::CapturedFrame {
                ref mut bgra,
                ref mut bgra_lz4,
                ..
            } = resp
            {
                if *bgra_lz4 && !bgra.is_empty() {
                    let raw = lz4_flex::decompress_size_prepended(bgra)
                        .map_err(|e| format!("Giải nén LZ4 khung UAC thất bại: {e}"))?;
                    *bgra = raw;
                    *bgra_lz4 = false;
                }
            }
            Ok(resp)
        }
    }
}

/// Phiên bản đồng bộ (blocking) dùng trực tiếp trong luồng OS `mv-host-capture` khi gặp màn hình UAC Winlogon
pub struct BlockingAgentClient {
    rt: Option<tokio::runtime::Runtime>,
    pipe_name: String,
    inner: Option<ElevatedAgentClient>,
    last_connect_fail: Option<Instant>,
}

impl Default for BlockingAgentClient {
    fn default() -> Self {
        Self::new()
    }
}

impl BlockingAgentClient {
    pub fn new() -> Self {
        Self::with_pipe_name(AGENT_PIPE_NAME)
    }

    pub fn with_pipe_name(pipe_name: &str) -> Self {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok();
        Self {
            rt,
            pipe_name: pipe_name.to_string(),
            inner: None,
            last_connect_fail: None,
        }
    }

    pub fn request(&mut self, req: &AgentIpcRequest) -> Option<AgentIpcResponse> {
        let rt = self.rt.as_ref()?;
        if self.inner.is_none() {
            if let Some(failed_at) = self.last_connect_fail {
                if failed_at.elapsed() < AGENT_RECONNECT_COOLDOWN {
                    return None;
                }
            }
            let name = self.pipe_name.clone();
            self.inner = rt.block_on(ElevatedAgentClient::try_connect_pipe(&name));
            if self.inner.is_none() {
                self.last_connect_fail = Some(Instant::now());
                return None;
            }
            self.last_connect_fail = None;
        }
        let client = self.inner.as_mut()?;
        match rt.block_on(client.call(req)) {
            Ok(resp) => Some(resp),
            Err(_) => {
                self.inner = None;
                self.last_connect_fail = Some(Instant::now());
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secure_named_pipe_agent_verifies_caller_and_responds() {
        let test_pipe = format!(r"\\.\pipe\MinViewerAgentTest_{}", std::process::id());
        let srv_pipe = test_pipe.clone();
        std::thread::spawn(move || {
            let _ = run_headless_elevated_agent_on_pipe(&srv_pipe);
        });
        std::thread::sleep(Duration::from_millis(250));

        let mut client = BlockingAgentClient::with_pipe_name(&test_pipe);
        let resp = client
            .request(&AgentIpcRequest::Ping)
            .expect("connect to secure named pipe elevated agent");
        assert!(matches!(resp, AgentIpcResponse::Pong { .. }));
    }
}
