use crate::events::AppEvent;
use mv_audio::RemoteAudioPlayer;
use mv_codec::{DecodedRgbaFrame, UnifiedVideoDecoder};
use mv_net::VerifiedViewerSession;
use mv_protocol::{
    decode_payload, read_framed, write_framed, ChatPacket, ClipboardPacket, ControlMessage,
    CursorShapePacket, FileRpcRequest, FileRpcResponse, HostSystemInfo, InputEvent, QualityPreset,
    RealtimeDatagram, RemoteFileEntry, SessionMode, StreamKind, VideoCodec, VideoFramePacket,
    FILE_CHUNK_SIZE,
};
use mv_transfer::{
    compute_file_blake3, compute_file_prefix_blake3, sanitize_single_filename, ClipboardBridge,
};
use parking_lot::{Mutex as SyncMutex, RwLock};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::io::SeekFrom;
use std::path::{Component, Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    Arc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::fs::{self, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc, watch};
use tracing::{debug, info};

const PROGRESS_THROTTLE: Duration = Duration::from_millis(100);
const MAX_CURSOR_DIM: u16 = 256;
const MAX_CURSOR_CACHE_ENTRIES: usize = 32;

fn invoke_notifier(lock: &RwLock<Option<NotifyCallback>>) {
    let cb = lock.read().clone();
    if let Some(f) = cb {
        f();
    }
}

async fn atomic_replace_local_file(part_path: &Path, final_path: &Path) -> std::io::Result<()> {
    let target_exists = fs::symlink_metadata(final_path).await.is_ok();
    if !target_exists {
        return fs::rename(part_path, final_path).await;
    }
    let backup_path = final_path.with_extension(format!(
        "{}.mvbak",
        final_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("tmp")
    ));
    let _ = fs::remove_file(&backup_path).await;
    fs::rename(final_path, &backup_path).await?;
    match fs::rename(part_path, final_path).await {
        Ok(()) => {
            let _ = fs::remove_file(&backup_path).await;
            Ok(())
        }
        Err(e) => {
            let _ = fs::rename(&backup_path, final_path).await;
            Err(e)
        }
    }
}

/// Thông tin tóm tắt của một phiên điều khiển phía Viewer trả về cho giao diện
#[derive(Debug, Clone, Serialize)]
pub struct ViewerSessionSummary {
    pub session_id: String,
    pub host_info: HostSystemInfo,
    pub session_fingerprint: String,
    pub mode: SessionMode,
    pub connected_unix_ms: u64,
}

/// Chỉ số chất lượng đường truyền thời gian thực hiển thị trên Floating Toolbar
#[derive(Debug, Clone, Serialize)]
pub struct SessionTelemetry {
    pub session_id: String,
    pub fps: u32,
    pub kbps: u32,
    pub rtt_ms: u32,
    pub codec: String,
    pub frame_width: u16,
    pub frame_height: u16,
}

/// Tiến độ truyền tệp tin hiển thị trên Trình Quản lý File
#[derive(Debug, Clone, Serialize)]
pub struct FileTransferProgressEvent {
    pub session_id: String,
    pub transfer_id: String,
    pub file_name: String,
    pub direction: String, // "upload" | "download"
    pub transferred_bytes: u64,
    pub total_bytes: u64,
    pub speed_mbps: f32,
    pub status: String, // "running" | "completed" | "cancelled" | "error"
    pub error: Option<String>,
}

/// Trạng thái vị trí con trỏ phần cứng mới nhất từ Host (không sao chép bộ đệm hình ảnh 8MB)
#[derive(Debug, Clone)]
pub struct CursorOverlaySnapshot {
    pub x_norm: f32,
    pub y_norm: f32,
    pub visible: bool,
    pub shape_hash: u64,
}

impl Default for CursorOverlaySnapshot {
    fn default() -> Self {
        Self {
            x_norm: 0.5,
            y_norm: 0.5,
            visible: false,
            shape_hash: 0,
        }
    }
}

struct FileStreamPair {
    send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
}

impl FileStreamPair {
    async fn call(&mut self, req: &FileRpcRequest) -> Result<FileRpcResponse, String> {
        write_framed(&mut self.send, req)
            .await
            .map_err(|e| format!("Lỗi gửi lệnh tệp tin: {e}"))?;
        read_framed(&mut self.recv)
            .await
            .map_err(|e| format!("Lỗi nhận phản hồi tệp tin: {e}"))
    }
}

type NotifyCallback = Arc<dyn Fn() + Send + Sync>;

/// Bộ điều khiển trọn vẹn một phiên kết nối từ máy Điều khiển (Viewer) tới một máy Đối tác.
/// Giải mã Video (H.264 / Dirty-Tile JPEG / LZ4) và phát Âm thanh (WASAPI) 100% thuần Rust.
pub struct ActiveViewerSessionHandle {
    pub summary: RwLock<ViewerSessionSummary>,
    connection: iroh::endpoint::Connection,
    events_tx: broadcast::Sender<AppEvent>,
    latest_frame: Arc<RwLock<Option<Arc<DecodedRgbaFrame>>>>,
    frame_generation: Arc<AtomicU64>,
    on_frame_ready: Arc<RwLock<Option<NotifyCallback>>>,
    cursor_pos: Arc<RwLock<CursorOverlaySnapshot>>,
    cursor_shapes: Arc<RwLock<HashMap<u64, Arc<CursorShapePacket>>>>,
    on_cursor_updated: Arc<RwLock<Option<NotifyCallback>>>,
    audio_player: Arc<RemoteAudioPlayer>,
    input_tx: mpsc::UnboundedSender<InputEvent>,
    chat_tx: mpsc::UnboundedSender<ChatPacket>,
    control_tx: mpsc::UnboundedSender<ControlMessage>,
    cancel_tokens: Arc<RwLock<HashMap<String, Arc<AtomicBool>>>>,
    clipboard_enabled: Arc<AtomicBool>,
    stop_tx: watch::Sender<bool>,
}

impl ActiveViewerSessionHandle {
    /// Đăng ký callback đánh thức cửa sổ Slint mỗi khi có khung hình RGBA8 mới giải mã xong (0ms polling).
    pub fn set_frame_notifier(&self, cb: Option<NotifyCallback>) {
        let should_request_kf = cb.is_some();
        *self.on_frame_ready.write() = cb;
        if should_request_kf {
            let _ = self.control_tx.send(ControlMessage::RequestKeyframe);
        }
    }

    /// Đăng ký callback đánh thức cửa sổ Slint khi vị trí hoặc hình dạng con trỏ phần cứng đổi.
    pub fn set_cursor_notifier(&self, cb: Option<NotifyCallback>) {
        *self.on_cursor_updated.write() = cb;
    }

    /// Lấy khung hình RGBA8 mới nhất cùng số thế hệ (để UI chỉ upload lên GPU khi số thế hệ thay đổi).
    pub fn latest_frame(&self) -> (u64, Option<Arc<DecodedRgbaFrame>>) {
        let gen = self.frame_generation.load(Ordering::Acquire);
        let frame = self.latest_frame.read().clone();
        (gen, frame)
    }

    pub fn cursor_snapshot(&self) -> (CursorOverlaySnapshot, Option<Arc<CursorShapePacket>>) {
        let pos = self.cursor_pos.read().clone();
        let shape = if pos.shape_hash != 0 {
            self.cursor_shapes.read().get(&pos.shape_hash).cloned()
        } else {
            None
        };
        (pos, shape)
    }

    pub fn send_input(&self, ev: InputEvent) {
        let _ = self.input_tx.send(ev);
    }

    pub fn select_monitor(&self, monitor_index: Option<u8>) {
        let _ = self
            .control_tx
            .send(ControlMessage::SelectMonitor { monitor_index });
    }

    pub fn set_quality(&self, preset: QualityPreset, target_fps: u8) {
        let _ = self
            .control_tx
            .send(ControlMessage::SetQuality { preset, target_fps });
    }

    pub fn set_codec(&self, codec: VideoCodec) {
        let _ = self.control_tx.send(ControlMessage::SetCodec { codec });
    }

    pub fn request_keyframe(&self) {
        let _ = self.control_tx.send(ControlMessage::RequestKeyframe);
    }

    pub fn set_audio_muted(&self, muted: bool) {
        self.audio_player.set_muted(muted);
        let _ = self
            .control_tx
            .send(ControlMessage::SetAudioMuted { muted });
    }

    pub fn is_audio_muted(&self) -> bool {
        self.audio_player.is_muted()
    }

    pub fn set_clipboard_sync(&self, enabled: bool) {
        self.clipboard_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn send_chat(&self, sender_name: String, body: String) -> ChatPacket {
        let pkt = ChatPacket::TextMessage {
            id: uuid::Uuid::new_v4().to_string(),
            sender_name,
            from_host: false,
            body,
            sent_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
        };
        let _ = self.chat_tx.send(pkt.clone());
        pkt
    }

    pub fn send_typing(&self, is_typing: bool) {
        let _ = self.chat_tx.send(ChatPacket::TypingState { is_typing });
    }

    pub async fn rename_remote_entry(
        &self,
        old_path: String,
        new_path: String,
    ) -> Result<(), String> {
        match self
            .file_rpc_call(FileRpcRequest::RenameEntry { old_path, new_path })
            .await?
        {
            FileRpcResponse::OperationOk { .. } => Ok(()),
            FileRpcResponse::Error { error, .. } => Err(error),
            _ => Err("Phản hồi đổi tên tệp không hợp lệ".into()),
        }
    }

    /// Tải lên tệp đơn lẻ hoặc toàn bộ thư mục đệ quy sang thư mục đích trên máy đối tác
    pub async fn upload_path_recursive(
        &self,
        local_path: String,
        remote_dir: String,
    ) -> Result<usize, String> {
        let root = PathBuf::from(&local_path);
        let meta = fs::metadata(&root)
            .await
            .map_err(|e| format!("Không thể đọc đường dẫn '{}': {e}", root.display()))?;
        if meta.is_file() {
            self.upload_file(local_path, remote_dir).await?;
            return Ok(1);
        }
        if !meta.is_dir() {
            return Err("Đường dẫn nguồn không phải tệp tin hay thư mục hợp lệ".into());
        }

        let dir_name = root
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(sanitize_single_filename)
            .ok_or_else(|| "Tên thư mục nguồn không hợp lệ".to_string())?;
        let base_remote = if remote_dir.trim().is_empty() {
            dir_name.clone()
        } else {
            let sep = if remote_dir.contains('/') && !remote_dir.contains('\\') {
                '/'
            } else {
                '\\'
            };
            format!("{}{sep}{dir_name}", remote_dir.trim_end_matches(['\\', '/']))
        };

        let mut stack: Vec<(PathBuf, String)> = vec![(root, base_remote)];
        let mut uploaded = 0usize;
        while let Some((cur_local, cur_remote)) = stack.pop() {
            if !cur_remote.is_empty() && (cur_remote.contains('\\') || cur_remote.contains('/')) {
                let _ = self
                    .file_rpc_call(FileRpcRequest::CreateDirectory {
                        path: cur_remote.clone(),
                    })
                    .await;
            }
            let mut rd = fs::read_dir(&cur_local)
                .await
                .map_err(|e| format!("Không thể đọc thư mục '{}': {e}", cur_local.display()))?;
            while let Some(entry) = rd
                .next_entry()
                .await
                .map_err(|e| format!("Lỗi duyệt thư mục '{}': {e}", cur_local.display()))?
            {
                let path = entry.path();
                let Ok(m) = entry.metadata().await else {
                    continue;
                };
                if m.is_dir() {
                    if let Some(sub_name) = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .and_then(sanitize_single_filename)
                    {
                        let sep = if cur_remote.contains('/') && !cur_remote.contains('\\') {
                            '/'
                        } else {
                            '\\'
                        };
                        let next_remote = format!(
                            "{}{sep}{sub_name}",
                            cur_remote.trim_end_matches(['\\', '/'])
                        );
                        stack.push((path, next_remote));
                    }
                } else if m.is_file() {
                    self.upload_file(path.to_string_lossy().to_string(), cur_remote.clone())
                        .await?;
                    uploaded += 1;
                }
            }
        }
        Ok(uploaded)
    }

    /// Tải xuống tệp đơn lẻ hoặc toàn bộ thư mục đệ quy từ máy đối tác về máy cục bộ
    pub async fn download_entry_recursive(
        &self,
        remote_path: String,
        is_dir: bool,
        local_dir: String,
    ) -> Result<usize, String> {
        if !is_dir {
            self.download_file(remote_path, local_dir).await?;
            return Ok(1);
        }
        let target_base = if local_dir.trim().is_empty() {
            mv_transfer::default_downloads_dir()
        } else {
            PathBuf::from(&local_dir)
        };
        let leaf = remote_path
            .trim_end_matches(['\\', '/'])
            .rsplit(['\\', '/'])
            .next()
            .and_then(sanitize_single_filename)
            .unwrap_or_else(|| "DownloadedFolder".into());
        let root_dest = target_base.join(leaf);
        let mut stack: Vec<(String, PathBuf)> = vec![(remote_path, root_dest)];
        let mut downloaded = 0usize;
        while let Some((cur_remote, cur_local)) = stack.pop() {
            fs::create_dir_all(&cur_local)
                .await
                .map_err(|e| format!("Không thể tạo thư mục lưu '{}': {e}", cur_local.display()))?;
            let (_, _, entries) = self.list_remote_dir(cur_remote).await?;
            for entry in entries {
                if entry.is_dir {
                    if let Some(safe_sub) = sanitize_single_filename(&entry.name) {
                        stack.push((entry.full_path, cur_local.join(safe_sub)));
                    }
                } else {
                    self.download_file(
                        entry.full_path,
                        cur_local.to_string_lossy().to_string(),
                    )
                    .await?;
                    downloaded += 1;
                }
            }
        }
        Ok(downloaded)
    }

    pub fn cancel_transfer(&self, transfer_id: &str) {
        if let Some(flag) = self.cancel_tokens.read().get(transfer_id) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    async fn open_file_stream(&self) -> Result<FileStreamPair, String> {
        let (mut send, recv) = self
            .connection
            .open_bi()
            .await
            .map_err(|e| format!("Không thể mở kênh tệp P2P: {e}"))?;
        send.write_u8(StreamKind::FileTransfer as u8)
            .await
            .map_err(|e| format!("Lỗi khởi tạo kênh tệp: {e}"))?;
        Ok(FileStreamPair { send, recv })
    }

    pub async fn file_rpc_call(&self, req: FileRpcRequest) -> Result<FileRpcResponse, String> {
        let mut pair = self.open_file_stream().await?;
        let resp = pair.call(&req).await?;
        let _ = pair.send.finish();
        Ok(resp)
    }

    pub async fn list_remote_dir(
        &self,
        path: String,
    ) -> Result<(String, Option<String>, Vec<RemoteFileEntry>), String> {
        match self
            .file_rpc_call(FileRpcRequest::ListDirectory { path })
            .await?
        {
            FileRpcResponse::DirectoryListing {
                current_path,
                parent_path,
                entries,
            } => Ok((current_path, parent_path, entries)),
            FileRpcResponse::Error { error, .. } => Err(error),
            _ => Err("Phản hồi danh sách thư mục không hợp lệ".into()),
        }
    }

    /// Tải một tệp từ máy cục bộ lên máy đối tác trên luồng QUIC riêng có kiểm chứng BLAKE3
    pub async fn upload_file(
        &self,
        local_path: String,
        remote_dir: String,
    ) -> Result<String, String> {
        let src_path = PathBuf::from(&local_path);
        let meta = fs::metadata(&src_path)
            .await
            .map_err(|e| format!("Không thể đọc tệp nguồn '{}': {e}", src_path.display()))?;
        if !meta.is_file() {
            return Err("Đường dẫn tải lên không phải tệp tin hợp lệ".into());
        }

        let raw_name = src_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or_else(|| "Tên tệp không hợp lệ".to_string())?;
        let file_name = sanitize_single_filename(&raw_name)
            .ok_or_else(|| "Tên tệp không an toàn".to_string())?;
        let total_size = meta.len();
        let transfer_id = uuid::Uuid::new_v4().to_string();
        let session_id = self.summary.read().session_id.clone();

        let cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_tokens
            .write()
            .insert(transfer_id.clone(), cancel_flag.clone());
        struct TokenCleanup {
            map: Arc<RwLock<HashMap<String, Arc<AtomicBool>>>>,
            id: String,
        }
        impl Drop for TokenCleanup {
            fn drop(&mut self) {
                self.map.write().remove(&self.id);
            }
        }
        let _cleanup = TokenCleanup {
            map: self.cancel_tokens.clone(),
            id: transfer_id.clone(),
        };

        let emit_error = |transferred: u64, err: &str| {
            let _ = self.events_tx.send(AppEvent::TransferProgress(
                FileTransferProgressEvent {
                    session_id: session_id.clone(),
                    transfer_id: transfer_id.clone(),
                    file_name: file_name.clone(),
                    direction: "upload".into(),
                    transferred_bytes: transferred,
                    total_bytes: total_size,
                    speed_mbps: 0.0,
                    status: "error".into(),
                    error: Some(err.to_string()),
                },
            ));
        };

        // Gửi InitUpload TRƯỚC khi băm toàn tệp để tránh tốn CPU/IO nếu Host đang tắt quyền truyền tệp
        let mut stream = match self.open_file_stream().await {
            Ok(s) => s,
            Err(e) => {
                emit_error(0, &e);
                return Err(e);
            }
        };
        let init_resp = match stream
            .call(&FileRpcRequest::InitUpload {
                transfer_id: transfer_id.clone(),
                dest_dir: remote_dir,
                file_name: file_name.clone(),
                total_size,
                resume_if_partial: true,
            })
            .await
        {
            Ok(r) => r,
            Err(e) => {
                emit_error(0, &e);
                return Err(e);
            }
        };

        let (mut offset, remote_partial_hash) = match init_resp {
            FileRpcResponse::UploadReady {
                accepted_offset,
                partial_blake3,
                ..
            } => (accepted_offset.min(total_size), partial_blake3),
            FileRpcResponse::Error { error, .. } => {
                emit_error(0, &error);
                return Err(error);
            }
            _ => {
                let err = "Phản hồi InitUpload không hợp lệ".to_string();
                emit_error(0, &err);
                return Err(err);
            }
        };

        let expected_blake3 = match compute_file_blake3(&src_path).await {
            Ok(h) => h,
            Err(e) => {
                let err = format!("Không thể băm BLAKE3 tệp nguồn: {e}");
                emit_error(0, &err);
                return Err(err);
            }
        };

        if offset > 0 {
            let valid_partial = match (
                remote_partial_hash,
                compute_file_prefix_blake3(&src_path, offset).await,
            ) {
                (Some(rem_h), Ok(loc_h)) => rem_h == loc_h,
                _ => false,
            };
            if !valid_partial {
                offset = 0;
            }
        }

        let mut file = match fs::File::open(&src_path).await {
            Ok(f) => f,
            Err(e) => {
                let err = format!("Mở tệp nguồn thất bại: {e}");
                emit_error(offset, &err);
                return Err(err);
            }
        };
        if offset > 0 {
            if let Err(e) = file.seek(SeekFrom::Start(offset)).await {
                let err = format!("Seek tệp nguồn lỗi: {e}");
                emit_error(offset, &err);
                return Err(err);
            }
        }

        let started = Instant::now();
        let mut last_emit = Instant::now() - PROGRESS_THROTTLE;
        let base_offset = offset;
        let mut chunk_buf = vec![0u8; FILE_CHUNK_SIZE];

        // Phát sự kiện bắt đầu ngay lập tức
        let _ = self.events_tx.send(AppEvent::TransferProgress(
            FileTransferProgressEvent {
                session_id: session_id.clone(),
                transfer_id: transfer_id.clone(),
                file_name: file_name.clone(),
                direction: "upload".into(),
                transferred_bytes: offset,
                total_bytes: total_size,
                speed_mbps: 0.0,
                status: "running".into(),
                error: None,
            },
        ));

        while offset < total_size {
            if cancel_flag.load(Ordering::Relaxed) {
                let _ = stream
                    .call(&FileRpcRequest::CancelTransfer {
                        transfer_id: transfer_id.clone(),
                    })
                    .await;
                let _ = self.events_tx.send(AppEvent::TransferProgress(
                    FileTransferProgressEvent {
                        session_id,
                        transfer_id,
                        file_name,
                        direction: "upload".into(),
                        transferred_bytes: offset,
                        total_bytes: total_size,
                        speed_mbps: 0.0,
                        status: "cancelled".into(),
                        error: Some("Người dùng đã hủy truyền tệp".into()),
                    },
                ));
                return Err("Đã hủy tải lên tệp tin".into());
            }

            let to_read = (total_size - offset).min(FILE_CHUNK_SIZE as u64) as usize;
            if let Err(e) = file.read_exact(&mut chunk_buf[..to_read]).await {
                let err = format!("Đọc khối tệp lỗi: {e}");
                emit_error(offset, &err);
                return Err(err);
            }
            let slice = &chunk_buf[..to_read];
            let chunk_blake3 = *blake3::hash(slice).as_bytes();
            let expected_next = offset.saturating_add(to_read as u64);

            let ack_resp = match stream
                .call(&FileRpcRequest::UploadChunk {
                    transfer_id: transfer_id.clone(),
                    offset,
                    chunk_blake3,
                    data: slice.to_vec(),
                })
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    emit_error(offset, &e);
                    return Err(e);
                }
            };

            match ack_resp {
                FileRpcResponse::ChunkAck { next_offset, .. } => {
                    // Kiểm chứng next_offset khớp tuyệt đối chống panic trừ số âm & vòng lặp vô hạn
                    if next_offset != expected_next || next_offset > total_size {
                        let err = format!(
                            "Máy nhận báo vị trí ChunkAck bất thường ({next_offset} != {expected_next})"
                        );
                        emit_error(offset, &err);
                        return Err(err);
                    }
                    offset = next_offset;
                }
                FileRpcResponse::Error { error, .. } => {
                    emit_error(offset, &error);
                    return Err(error);
                }
                _ => {
                    let err = "Phản hồi ChunkAck không hợp lệ".to_string();
                    emit_error(offset, &err);
                    return Err(err);
                }
            }

            if last_emit.elapsed() >= PROGRESS_THROTTLE || offset >= total_size {
                last_emit = Instant::now();
                let elapsed = started.elapsed().as_secs_f32().max(0.001);
                let sent_now = offset.saturating_sub(base_offset) as f32;
                let speed_mbps = (sent_now / (1024.0 * 1024.0)) / elapsed;
                let _ = self.events_tx.send(AppEvent::TransferProgress(
                    FileTransferProgressEvent {
                        session_id: session_id.clone(),
                        transfer_id: transfer_id.clone(),
                        file_name: file_name.clone(),
                        direction: "upload".into(),
                        transferred_bytes: offset,
                        total_bytes: total_size,
                        speed_mbps,
                        status: "running".into(),
                        error: None,
                    },
                ));
            }
        }

        let finish_resp = match stream
            .call(&FileRpcRequest::FinishUpload {
                transfer_id: transfer_id.clone(),
                expected_file_blake3: expected_blake3,
            })
            .await
        {
            Ok(r) => r,
            Err(e) => {
                emit_error(offset, &e);
                return Err(e);
            }
        };

        let res = match finish_resp {
            FileRpcResponse::UploadCompleted { saved_path, .. } => {
                let elapsed = started.elapsed().as_secs_f32().max(0.001);
                let speed_mbps =
                    (total_size.saturating_sub(base_offset) as f32 / (1024.0 * 1024.0)) / elapsed;
                let _ = self.events_tx.send(AppEvent::TransferProgress(
                    FileTransferProgressEvent {
                        session_id,
                        transfer_id,
                        file_name,
                        direction: "upload".into(),
                        transferred_bytes: total_size,
                        total_bytes: total_size,
                        speed_mbps,
                        status: "completed".into(),
                        error: None,
                    },
                ));
                Ok(saved_path)
            }
            FileRpcResponse::Error { error, .. } => {
                emit_error(offset, &error);
                Err(error)
            }
            _ => {
                let err = "Phản hồi FinishUpload không hợp lệ".to_string();
                emit_error(offset, &err);
                Err(err)
            }
        };
        let _ = stream.send.finish();
        res
    }

    /// Tải một tệp từ máy đối tác về thư mục cục bộ trên luồng QUIC riêng có kiểm chứng BLAKE3 từng khối & toàn tệp
    pub async fn download_file(
        &self,
        remote_path: String,
        local_dir: String,
    ) -> Result<String, String> {
        let transfer_id = uuid::Uuid::new_v4().to_string();
        let session_id = self.summary.read().session_id.clone();

        let cancel_flag = Arc::new(AtomicBool::new(false));
        self.cancel_tokens
            .write()
            .insert(transfer_id.clone(), cancel_flag.clone());
        struct TokenCleanup {
            map: Arc<RwLock<HashMap<String, Arc<AtomicBool>>>>,
            id: String,
        }
        impl Drop for TokenCleanup {
            fn drop(&mut self) {
                self.map.write().remove(&self.id);
            }
        }
        let _cleanup = TokenCleanup {
            map: self.cancel_tokens.clone(),
            id: transfer_id.clone(),
        };

        let mut stream = self.open_file_stream().await?;
        let (file_name, total_size) = match stream
            .call(&FileRpcRequest::InitDownload {
                transfer_id: transfer_id.clone(),
                remote_path,
                resume_offset: 0,
            })
            .await?
        {
            FileRpcResponse::DownloadReady {
                file_name,
                total_size,
                ..
            } => (file_name, total_size),
            FileRpcResponse::Error { error, .. } => return Err(error),
            _ => return Err("Phản hồi InitDownload không hợp lệ".into()),
        };

        let target_dir = if local_dir.trim().is_empty() {
            mv_transfer::default_downloads_dir()
        } else {
            let cand = PathBuf::from(&local_dir);
            if cand.components().any(|c| matches!(c, Component::ParentDir)) {
                return Err("Thư mục lưu cục bộ không hợp lệ".into());
            }
            cand
        };
        fs::create_dir_all(&target_dir)
            .await
            .map_err(|e| format!("Không thể tạo thư mục lưu tệp: {e}"))?;

        let raw_leaf = Path::new(&file_name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("downloaded_file.bin");
        let safe_name =
            sanitize_single_filename(raw_leaf).unwrap_or_else(|| "downloaded_file.bin".into());
        let final_path = target_dir.join(&safe_name);
        let part_path = target_dir.join(format!("{safe_name}.{}.mvpart", &transfer_id[..8]));

        let emit_error = |transferred: u64, err: &str| {
            let _ = self.events_tx.send(AppEvent::TransferProgress(
                FileTransferProgressEvent {
                    session_id: session_id.clone(),
                    transfer_id: transfer_id.clone(),
                    file_name: safe_name.clone(),
                    direction: "download".into(),
                    transferred_bytes: transferred,
                    total_bytes: total_size,
                    speed_mbps: 0.0,
                    status: "error".into(),
                    error: Some(err.to_string()),
                },
            ));
        };

        let mut out_file = match OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&part_path)
            .await
        {
            Ok(f) => f,
            Err(e) => {
                let err = format!("Không thể tạo tệp lưu cục bộ: {e}");
                emit_error(0, &err);
                return Err(err);
            }
        };

        // RAII guard tự dọn `.mvpart` trên mọi nhánh thoát lỗi/hủy sớm
        struct PartFileGuard {
            path: PathBuf,
            armed: bool,
        }
        impl Drop for PartFileGuard {
            fn drop(&mut self) {
                if self.armed {
                    let _ = std::fs::remove_file(&self.path);
                }
            }
        }
        let mut part_guard = PartFileGuard {
            path: part_path.clone(),
            armed: true,
        };

        let mut offset = 0u64;
        let started = Instant::now();
        let mut last_emit = Instant::now() - PROGRESS_THROTTLE;
        let mut local_file_hasher = blake3::Hasher::new();

        let _ = self.events_tx.send(AppEvent::TransferProgress(
            FileTransferProgressEvent {
                session_id: session_id.clone(),
                transfer_id: transfer_id.clone(),
                file_name: safe_name.clone(),
                direction: "download".into(),
                transferred_bytes: 0,
                total_bytes: total_size,
                speed_mbps: 0.0,
                status: "running".into(),
                error: None,
            },
        ));

        while offset < total_size {
            if cancel_flag.load(Ordering::Relaxed) {
                drop(out_file);
                let _ = stream
                    .call(&FileRpcRequest::CancelTransfer {
                        transfer_id: transfer_id.clone(),
                    })
                    .await;
                let _ = self.events_tx.send(AppEvent::TransferProgress(
                    FileTransferProgressEvent {
                        session_id,
                        transfer_id,
                        file_name: safe_name,
                        direction: "download".into(),
                        transferred_bytes: offset,
                        total_bytes: total_size,
                        speed_mbps: 0.0,
                        status: "cancelled".into(),
                        error: Some("Người dùng đã hủy tải xuống".into()),
                    },
                ));
                return Err("Đã hủy tải xuống tệp tin".into());
            }

            let req_len = (total_size - offset).min(FILE_CHUNK_SIZE as u64) as u32;
            let chunk_resp = match stream
                .call(&FileRpcRequest::ReadDownloadChunk {
                    transfer_id: transfer_id.clone(),
                    offset,
                    length: req_len,
                })
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    drop(out_file);
                    emit_error(offset, &e);
                    return Err(e);
                }
            };

            match chunk_resp {
                FileRpcResponse::DownloadChunkData {
                    chunk_blake3,
                    eof,
                    data,
                    ..
                } => {
                    if *blake3::hash(&data).as_bytes() != chunk_blake3 {
                        drop(out_file);
                        let err = "Mã kiểm tra BLAKE3 khối tải xuống không khớp!".to_string();
                        emit_error(offset, &err);
                        return Err(err);
                    }
                    let Some(next_off) = offset.checked_add(data.len() as u64) else {
                        drop(out_file);
                        let err = "Tràn kích thước tải xuống".to_string();
                        emit_error(offset, &err);
                        return Err(err);
                    };
                    if next_off > total_size {
                        drop(out_file);
                        let err = format!(
                            "Dữ liệu tải xuống vượt quá dung lượng khai báo ({next_off} > {total_size})"
                        );
                        emit_error(offset, &err);
                        return Err(err);
                    }
                    if let Err(e) = out_file.write_all(&data).await {
                        drop(out_file);
                        let err = format!("Lỗi ghi tệp tải về: {e}");
                        emit_error(offset, &err);
                        return Err(err);
                    }
                    local_file_hasher.update(&data);
                    offset = next_off;

                    if last_emit.elapsed() >= PROGRESS_THROTTLE || offset >= total_size {
                        last_emit = Instant::now();
                        let elapsed = started.elapsed().as_secs_f32().max(0.001);
                        let speed_mbps = (offset as f32 / (1024.0 * 1024.0)) / elapsed;
                        let _ = self.events_tx.send(AppEvent::TransferProgress(
                            FileTransferProgressEvent {
                                session_id: session_id.clone(),
                                transfer_id: transfer_id.clone(),
                                file_name: safe_name.clone(),
                                direction: "download".into(),
                                transferred_bytes: offset,
                                total_bytes: total_size,
                                speed_mbps,
                                status: "running".into(),
                                error: None,
                            },
                        ));
                    }

                    if eof || data.is_empty() {
                        break;
                    }
                }
                FileRpcResponse::Error { error, .. } => {
                    drop(out_file);
                    emit_error(offset, &error);
                    return Err(error);
                }
                _ => {
                    drop(out_file);
                    let err = "Phản hồi DownloadChunkData không hợp lệ".to_string();
                    emit_error(offset, &err);
                    return Err(err);
                }
            }
        }

        // Chặn ghi đè tệp bị cắt cụt (early EOF trước khi đủ total_size)
        if offset != total_size {
            drop(out_file);
            let err = format!(
                "Tệp tải xuống bị thiếu dữ liệu ({offset}/{total_size} byte) — đã hủy để bảo vệ tệp cục bộ"
            );
            emit_error(offset, &err);
            return Err(err);
        }

        // Kiểm chứng mã băm BLAKE3 toàn bộ tệp với máy Host trước khi chốt tệp
        let local_whole_blake3 = *local_file_hasher.finalize().as_bytes();
        match stream
            .call(&FileRpcRequest::FinalizeDownload {
                transfer_id: transfer_id.clone(),
            })
            .await
        {
            Ok(FileRpcResponse::DownloadVerified {
                file_blake3,
                total_size: verified_size,
                ..
            }) => {
                if verified_size != total_size || file_blake3 != local_whole_blake3 {
                    drop(out_file);
                    let err = "Kiểm chứng toàn vẹn BLAKE3 toàn bộ tệp tải xuống thất bại!".to_string();
                    emit_error(offset, &err);
                    return Err(err);
                }
            }
            Ok(FileRpcResponse::Error { error, .. }) => {
                drop(out_file);
                emit_error(offset, &error);
                return Err(error);
            }
            Err(e) => {
                drop(out_file);
                emit_error(offset, &e);
                return Err(e);
            }
            _ => {}
        }

        if let Err(e) = out_file.flush().await {
            drop(out_file);
            let err = format!("Lỗi đồng bộ tệp tải về xuống đĩa: {e}");
            emit_error(offset, &err);
            return Err(err);
        }
        drop(out_file);

        if let Err(e) = atomic_replace_local_file(&part_path, &final_path).await {
            let err = format!("Không thể lưu tệp hoàn chỉnh: {e}");
            emit_error(offset, &err);
            return Err(err);
        }
        part_guard.armed = false;
        let _ = stream.send.finish();

        let elapsed = started.elapsed().as_secs_f32().max(0.001);
        let speed_mbps = (total_size as f32 / (1024.0 * 1024.0)) / elapsed;
        let _ = self.events_tx.send(AppEvent::TransferProgress(
            FileTransferProgressEvent {
                session_id,
                transfer_id,
                file_name: safe_name,
                direction: "download".into(),
                transferred_bytes: total_size,
                total_bytes: total_size,
                speed_mbps,
                status: "completed".into(),
                error: None,
            },
        ));

        Ok(final_path.to_string_lossy().to_string())
    }

    fn cancel_all_transfers(&self) {
        for flag in self.cancel_tokens.read().values() {
            flag.store(true, Ordering::SeqCst);
        }
    }

    pub fn disconnect(&self) {
        self.cancel_all_transfers();
        self.audio_player.stop();
        let _ = self.control_tx.send(ControlMessage::Disconnect {
            reason: "Người điều khiển đã đóng phiên kết nối".into(),
        });
        let stop_tx = self.stop_tx.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                tokio::time::sleep(Duration::from_millis(80)).await;
                let _ = stop_tx.send(true);
            });
        } else {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(80));
                let _ = stop_tx.send(true);
            });
        }
    }

    pub fn notify_disconnect(&self) {
        self.cancel_all_transfers();
        self.audio_player.stop();
        let _ = self.control_tx.send(ControlMessage::Disconnect {
            reason: "Người điều khiển đã đóng ứng dụng MinViewer".into(),
        });
    }

    pub fn stop_now(&self) {
        self.cancel_all_transfers();
        self.audio_player.stop();
        let _ = self.stop_tx.send(true);
    }
}

/// Khởi chạy toàn bộ luồng thu nhận, giải mã Video thuần Rust, phát WASAPI Audio & điều khiển cho một phiên Viewer.
/// Gọi `on_registered` đồng bộ trước khi khởi chạy các task nền để loại bỏ race condition với `on_closed`.
pub async fn spawn_verified_viewer_session(
    events_tx: broadcast::Sender<AppEvent>,
    verified: VerifiedViewerSession,
    on_registered: impl FnOnce(Arc<ActiveViewerSessionHandle>),
    on_closed: impl FnOnce(String) + Send + 'static,
) -> Arc<ActiveViewerSessionHandle> {
    let session_id = uuid::Uuid::new_v4().to_string();
    let connected_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let initial_dims = verified
        .host_info
        .monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| verified.host_info.monitors.first())
        .map(|m| (m.width.min(u16::MAX as u32) as u16, m.height.min(u16::MAX as u32) as u16))
        .unwrap_or((0, 0));

    let summary = ViewerSessionSummary {
        session_id: session_id.clone(),
        host_info: verified.host_info.clone(),
        session_fingerprint: verified.session_fingerprint.clone(),
        mode: verified.mode,
        connected_unix_ms,
    };

    let latest_frame: Arc<RwLock<Option<Arc<DecodedRgbaFrame>>>> = Arc::new(RwLock::new(None));
    let frame_generation = Arc::new(AtomicU64::new(0));
    let on_frame_ready: Arc<RwLock<Option<NotifyCallback>>> = Arc::new(RwLock::new(None));
    let cursor_pos = Arc::new(RwLock::new(CursorOverlaySnapshot::default()));
    let cursor_shapes: Arc<RwLock<HashMap<u64, Arc<CursorShapePacket>>>> =
        Arc::new(RwLock::new(HashMap::new()));
    let cursor_shape_order: Arc<RwLock<VecDeque<u64>>> = Arc::new(RwLock::new(VecDeque::new()));
    let on_cursor_updated: Arc<RwLock<Option<NotifyCallback>>> = Arc::new(RwLock::new(None));

    // Tự động bật loa chỉ khi chế độ có xem màn hình và Host cho phép âm thanh
    let initially_muted =
        verified.mode == SessionMode::FileTransferOnly || !verified.host_info.permissions.allow_audio;
    let audio_player = Arc::new(RemoteAudioPlayer::spawn(initially_muted));

    let (input_tx, mut input_rx) = mpsc::unbounded_channel::<InputEvent>();
    let (chat_tx, mut chat_rx) = mpsc::unbounded_channel::<ChatPacket>();
    let (control_tx, mut control_rx) = mpsc::unbounded_channel::<ControlMessage>();
    let (stop_tx, stop_rx) = watch::channel(false);
    // Chỉ bật Clipboard Sync mặc định khi ở chế độ RemoteControl và Host cho phép Clipboard
    let initial_cb_enabled =
        verified.mode == SessionMode::RemoteControl && verified.host_info.permissions.allow_clipboard;
    let clipboard_enabled = Arc::new(AtomicBool::new(initial_cb_enabled));
    let disconnected_emitted = Arc::new(AtomicBool::new(false));

    let conn = verified.connection;

    let handle = Arc::new(ActiveViewerSessionHandle {
        summary: RwLock::new(summary),
        connection: conn.clone(),
        events_tx: events_tx.clone(),
        latest_frame: latest_frame.clone(),
        frame_generation: frame_generation.clone(),
        on_frame_ready: on_frame_ready.clone(),
        cursor_pos: cursor_pos.clone(),
        cursor_shapes: cursor_shapes.clone(),
        on_cursor_updated: on_cursor_updated.clone(),
        audio_player: audio_player.clone(),
        input_tx,
        chat_tx,
        control_tx: control_tx.clone(),
        cancel_tokens: Arc::new(RwLock::new(HashMap::new())),
        clipboard_enabled: clipboard_enabled.clone(),
        stop_tx: stop_tx.clone(),
    });

    // Đăng ký vào bản đồ phiên Viewer TRƯỚC khi khởi chạy các task nền
    on_registered(handle.clone());

    let frames_counter = Arc::new(AtomicU32::new(0));
    let bytes_counter = Arc::new(AtomicU64::new(0));
    let latest_rtt_ms = Arc::new(AtomicU32::new(0));
    let latest_codec = Arc::new(RwLock::new(String::from("4:4:4 Crisp Tiles")));
    let latest_dims = Arc::new(RwLock::new(initial_dims));
    let session_epoch = Instant::now();
    let last_ping_seq = Arc::new(AtomicU64::new(0));
    let last_ping_sent_us = Arc::new(AtomicU64::new(0));

    // 1. Luồng gửi ControlMessage + Ping đo RTT đơn điệu mỗi 1.5s
    {
        let mut ctrl_send = verified.control_send;
        let mut stop_c = stop_rx.clone();
        let ping_seq_store = last_ping_seq.clone();
        let ping_ts_store = last_ping_sent_us.clone();
        tokio::spawn(async move {
            let mut ping_ticker = tokio::time::interval(Duration::from_millis(1500));
            let mut ping_seq = 0u64;
            loop {
                tokio::select! {
                    Some(msg) = control_rx.recv() => {
                        if write_framed(&mut ctrl_send, &msg).await.is_err() {
                            break;
                        }
                    }
                    _ = ping_ticker.tick() => {
                        ping_seq += 1;
                        let now_us = session_epoch.elapsed().as_micros() as u64;
                        ping_seq_store.store(ping_seq, Ordering::Relaxed);
                        ping_ts_store.store(now_us, Ordering::Relaxed);
                        if write_framed(&mut ctrl_send, &ControlMessage::Ping { seq: ping_seq, sent_us: now_us }).await.is_err() {
                            break;
                        }
                    }
                    _ = stop_c.changed() => break,
                }
            }
        });
    }

    // 2. Luồng đọc ControlMessage từ Host
    {
        let mut ctrl_recv = verified.control_recv;
        let ctrl_reply_tx = control_tx.clone();
        let handle_for_summary = handle.clone();
        let ev_ctrl = events_tx.clone();
        let sid_ctrl = session_id.clone();
        let rtt_store = latest_rtt_ms.clone();
        let shapes_cache = cursor_shapes.clone();
        let shapes_order = cursor_shape_order;
        let cur_notify = on_cursor_updated.clone();
        let ping_seq_check = last_ping_seq;
        let ping_ts_check = last_ping_sent_us;
        let disc_flag = disconnected_emitted.clone();
        let stop_sender = stop_tx.clone();
        let mut stop_r = stop_rx.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    res = read_framed::<_, ControlMessage>(&mut ctrl_recv) => {
                        let Ok(msg) = res else {
                            let _ = stop_sender.send(true);
                            break;
                        };
                        match msg {
                            ControlMessage::Ping { seq, sent_us } => {
                                let _ = ctrl_reply_tx.send(ControlMessage::Pong { seq, sent_us });
                            }
                            ControlMessage::Pong { seq, .. } => {
                                if seq > 0 && seq == ping_seq_check.load(Ordering::Relaxed) {
                                    let sent_us = ping_ts_check.load(Ordering::Relaxed);
                                    let now_us = session_epoch.elapsed().as_micros() as u64;
                                    let rtt = ((now_us.saturating_sub(sent_us)) / 1000).clamp(1, 5000) as u32;
                                    rtt_store.store(rtt, Ordering::Relaxed);
                                }
                            }
                            ControlMessage::CursorShape(shape) => {
                                let expected_len = (shape.width as usize)
                                    .checked_mul(shape.height as usize)
                                    .and_then(|px| px.checked_mul(4));
                                if shape.width == 0
                                    || shape.height == 0
                                    || shape.width > MAX_CURSOR_DIM
                                    || shape.height > MAX_CURSOR_DIM
                                    || expected_len != Some(shape.rgba_bytes.len())
                                {
                                    continue;
                                }
                                {
                                    let mut map = shapes_cache.write();
                                    let mut order = shapes_order.write();
                                    if !map.contains_key(&shape.shape_hash) {
                                        while map.len() >= MAX_CURSOR_CACHE_ENTRIES {
                                            if let Some(oldest) = order.pop_front() {
                                                map.remove(&oldest);
                                            } else {
                                                break;
                                            }
                                        }
                                        order.push_back(shape.shape_hash);
                                    }
                                    map.insert(shape.shape_hash, Arc::new(shape));
                                }
                                invoke_notifier(&cur_notify);
                            }
                            ControlMessage::PermissionsUpdated { permissions } => {
                                handle_for_summary.summary.write().host_info.permissions = permissions;
                                let _ = ev_ctrl.send(AppEvent::ViewerPermissions {
                                    session_id: sid_ctrl.clone(),
                                    permissions,
                                });
                            }
                            ControlMessage::MonitorsChanged { monitors } => {
                                handle_for_summary.summary.write().host_info.monitors = monitors.clone();
                                let _ = ev_ctrl.send(AppEvent::ViewerMonitors {
                                    session_id: sid_ctrl.clone(),
                                    monitors,
                                });
                            }
                            ControlMessage::HostPausedScreen { paused } => {
                                let _ = ev_ctrl.send(AppEvent::ViewerHostPaused {
                                    session_id: sid_ctrl.clone(),
                                    paused,
                                });
                            }
                            ControlMessage::SecureDesktopStatus { on_uac_or_lock_screen, capturable } => {
                                let _ = ev_ctrl.send(AppEvent::ViewerSecureDesktop {
                                    session_id: sid_ctrl.clone(),
                                    on_uac: on_uac_or_lock_screen,
                                    capturable,
                                });
                            }
                            ControlMessage::Disconnect { reason } => {
                                if !disc_flag.swap(true, Ordering::SeqCst) {
                                    let _ = ev_ctrl.send(AppEvent::ViewerDisconnected {
                                        session_id: sid_ctrl.clone(),
                                        reason,
                                    });
                                }
                                let _ = stop_sender.send(true);
                                break;
                            }
                            _ => {}
                        }
                    }
                    _ = stop_r.changed() => break,
                }
            }
        });
    }

    // 3. Luồng gửi Input ưu tiên cao (Viewer -> Host)
    if verified.mode == SessionMode::RemoteControl {
        let conn_inp = conn.clone();
        let mut stop_inp = stop_rx.clone();
        tokio::spawn(async move {
            let Ok(mut inp_uni) = conn_inp.open_uni().await else {
                return;
            };
            if inp_uni.write_u8(StreamKind::Input as u8).await.is_err() {
                return;
            }
            loop {
                tokio::select! {
                    Some(ev) = input_rx.recv() => {
                        if write_framed(&mut inp_uni, &ev).await.is_err() {
                            break;
                        }
                    }
                    _ = stop_inp.changed() => break,
                }
            }
        });
    }

    // 4. Luồng gửi Chat (Viewer -> Host)
    {
        let conn_chat = conn.clone();
        let mut stop_chat = stop_rx.clone();
        tokio::spawn(async move {
            let Ok(mut chat_uni) = conn_chat.open_uni().await else {
                return;
            };
            if chat_uni.write_u8(StreamKind::Chat as u8).await.is_err() {
                return;
            }
            loop {
                tokio::select! {
                    Some(pkt) = chat_rx.recv() => {
                        if write_framed(&mut chat_uni, &pkt).await.is_err() {
                            break;
                        }
                    }
                    _ = stop_chat.changed() => break,
                }
            }
        });
    }

    // 5. Đồng bộ Clipboard hai chiều phía Viewer (chỉ mở khi RemoteControl)
    let shared_cb = Arc::new(SyncMutex::new(ClipboardBridge::new()));
    if verified.mode == SessionMode::RemoteControl {
        let conn_cb = conn.clone();
        let cb_out = shared_cb.clone();
        let cb_flag = clipboard_enabled.clone();
        let handle_cb = handle.clone();
        let mut stop_cb = stop_rx.clone();
        tokio::spawn(async move {
            let Ok(mut cb_uni) = conn_cb.open_uni().await else {
                return;
            };
            if cb_uni.write_u8(StreamKind::Clipboard as u8).await.is_err() {
                return;
            }
            let mut ticker = tokio::time::interval(Duration::from_millis(650));
            // Bỏ tick t=0 chống gửi clipboard có sẵn trước phiên
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        if !cb_flag.load(Ordering::Relaxed)
                            || !handle_cb.summary.read().host_info.permissions.allow_clipboard
                        {
                            continue;
                        }
                        let cb_ref = cb_out.clone();
                        let maybe_pkt = tokio::task::spawn_blocking(move || {
                            cb_ref.lock().poll_local_change()
                        })
                        .await
                        .ok()
                        .flatten();
                        if let Some(pkt) = maybe_pkt {
                            if write_framed(&mut cb_uni, &pkt).await.is_err() {
                                break;
                            }
                        }
                    }
                    _ = stop_cb.changed() => break,
                }
            }
        });
    }

    // 6. Luồng nhận QUIC Datagrams thời gian thực (Con trỏ 120Hz & Âm thanh WASAPI Stereo 48kHz)
    {
        let conn_dg = conn.clone();
        let cur_pos = cursor_pos;
        let cur_notify = on_cursor_updated;
        let player = audio_player.clone();
        let mut stop_dg = stop_rx.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    res = conn_dg.read_datagram() => {
                        let Ok(bytes) = res else { break; };
                        let Ok(dg) = decode_payload::<RealtimeDatagram>(&bytes) else { continue; };
                        match dg {
                            RealtimeDatagram::CursorPosition { x_norm, y_norm, visible, shape_hash } => {
                                {
                                    let mut pos = cur_pos.write();
                                    pos.x_norm = x_norm;
                                    pos.y_norm = y_norm;
                                    pos.visible = visible;
                                    pos.shape_hash = shape_hash;
                                }
                                invoke_notifier(&cur_notify);
                            }
                            RealtimeDatagram::AudioPacket(aud) => {
                                player.push_packet(aud);
                            }
                            _ => {}
                        }
                    }
                    _ = stop_dg.changed() => break,
                }
            }
        });
    }

    // 7. Luồng phát Telemetry mỗi 1 giây lên thanh công cụ nổi
    {
        let ev_tel = events_tx.clone();
        let sid_tel = session_id.clone();
        let fc = frames_counter.clone();
        let bc = bytes_counter.clone();
        let rc = latest_rtt_ms.clone();
        let cc = latest_codec.clone();
        let dc = latest_dims.clone();
        let mut stop_t = stop_rx.clone();

        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(1));
            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        let fps = fc.swap(0, Ordering::Relaxed);
                        let bytes = bc.swap(0, Ordering::Relaxed);
                        let kbps = ((bytes * 8) / 1000) as u32;
                        let rtt_ms = rc.load(Ordering::Relaxed);
                        let (frame_width, frame_height) = *dc.read();
                        let codec = cc.read().clone();

                        let _ = ev_tel.send(AppEvent::ViewerTelemetry(SessionTelemetry {
                            session_id: sid_tel.clone(),
                            fps,
                            kbps,
                            rtt_ms,
                            codec,
                            frame_width,
                            frame_height,
                        }));
                    }
                    _ = stop_t.changed() => break,
                }
            }
        });
    }

    // 8. Luồng nhận các Uni-Streams từ Host (Video giải mã thuần Rust, Chat, Clipboard) & giám sát đóng kết nối
    {
        let conn_in = conn.clone();
        let ev_in = events_tx;
        let sid_in = session_id;
        let fc = frames_counter;
        let bc = bytes_counter;
        let cc = latest_codec;
        let dc = latest_dims;
        let cb_in = shared_cb;
        let cb_flag = clipboard_enabled;
        let ctrl_kf = control_tx;
        let player_cleanup = audio_player;
        let disc_flag = disconnected_emitted;
        let stop_sender = stop_tx.clone();
        let mut stop_main = stop_rx;

        tokio::spawn(async move {
            let video_stream_active = Arc::new(AtomicBool::new(false));
            let chat_stream_active = Arc::new(AtomicBool::new(false));
            let cb_stream_active = Arc::new(AtomicBool::new(false));

            let uni_task = {
                let conn_u = conn_in.clone();
                let ev_u = ev_in.clone();
                let sid_u = sid_in.clone();
                tokio::spawn(async move {
                    while let Ok(mut recv) = conn_u.accept_uni().await {
                        let Ok(kind_b) = recv.read_u8().await else {
                            continue;
                        };
                        match StreamKind::from_byte(kind_b) {
                            Some(StreamKind::Video) => {
                                if video_stream_active.swap(true, Ordering::SeqCst) {
                                    continue;
                                }
                                let vflag = video_stream_active.clone();
                                let fc_v = fc.clone();
                                let bc_v = bc.clone();
                                let cc_v = cc.clone();
                                let dc_v = dc.clone();
                                let lf_v = latest_frame.clone();
                                let fg_v = frame_generation.clone();
                                let nf_v = on_frame_ready.clone();
                                let kf_tx = ctrl_kf.clone();
                                // Dùng tokio::sync::mpsc bounded(4) để KHÔNG BAO GIỜ chặn Tokio worker thread!
                                let (pkt_tx, mut pkt_rx) = mpsc::channel::<VideoFramePacket>(4);

                                // Luồng giải mã chuyên biệt để không chặn runtime Tokio
                                let _ = std::thread::Builder::new()
                                    .name("mv-viewer-decode".into())
                                    .spawn(move || {
                                        let mut decoder = UnifiedVideoDecoder::new();
                                        let mut last_kf_req =
                                            Instant::now() - Duration::from_secs(2);
                                        while let Some(pkt) = pkt_rx.blocking_recv() {
                                            match decoder.decode_packet(&pkt) {
                                                Ok(Some(decoded)) => {
                                                    *lf_v.write() = Some(Arc::new(decoded));
                                                    fg_v.fetch_add(1, Ordering::Release);
                                                    invoke_notifier(&nf_v);
                                                }
                                                Ok(None) => {}
                                                Err(e) => {
                                                    debug!("Bỏ qua khung hình giải mã lỗi: {e}");
                                                    if last_kf_req.elapsed()
                                                        >= Duration::from_millis(500)
                                                    {
                                                        last_kf_req = Instant::now();
                                                        let _ = kf_tx
                                                            .send(ControlMessage::RequestKeyframe);
                                                    }
                                                }
                                            }
                                        }
                                    });

                                tokio::spawn(async move {
                                    while let Ok(pkt) =
                                        read_framed::<_, VideoFramePacket>(&mut recv).await
                                    {
                                        let approx_bytes = pkt.bitstream.len()
                                            + pkt
                                                .tiles
                                                .iter()
                                                .map(|t| t.payload.len())
                                                .sum::<usize>();
                                        fc_v.fetch_add(1, Ordering::Relaxed);
                                        bc_v.fetch_add(approx_bytes as u64, Ordering::Relaxed);
                                        *dc_v.write() = (pkt.frame_width, pkt.frame_height);
                                        *cc_v.write() = match pkt.codec {
                                            VideoCodec::H264AnnexB => "H.264 Low-Latency".into(),
                                            VideoCodec::DirtyTilesLz4 => "LZ4 Lossless Tiles".into(),
                                            VideoCodec::DirtyTilesJpeg => "4:4:4 Crisp Tiles".into(),
                                        };
                                        if pkt_tx.send(pkt).await.is_err() {
                                            break;
                                        }
                                    }
                                    vflag.store(false, Ordering::SeqCst);
                                });
                            }
                            Some(StreamKind::Chat) => {
                                if chat_stream_active.swap(true, Ordering::SeqCst) {
                                    continue;
                                }
                                let cflag = chat_stream_active.clone();
                                let ev_c = ev_u.clone();
                                let sid_c = sid_u.clone();
                                tokio::spawn(async move {
                                    while let Ok(pkt) =
                                        read_framed::<_, ChatPacket>(&mut recv).await
                                    {
                                        let _ = ev_c.send(AppEvent::ChatIncoming {
                                            session_id: sid_c.clone(),
                                            packet: pkt,
                                        });
                                    }
                                    cflag.store(false, Ordering::SeqCst);
                                });
                            }
                            Some(StreamKind::Clipboard) => {
                                if cb_stream_active.swap(true, Ordering::SeqCst) {
                                    continue;
                                }
                                let bflag = cb_stream_active.clone();
                                let cb_c = cb_in.clone();
                                let flag_c = cb_flag.clone();
                                tokio::spawn(async move {
                                    while let Ok(pkt) =
                                        read_framed::<_, ClipboardPacket>(&mut recv).await
                                    {
                                        if flag_c.load(Ordering::Relaxed) {
                                            let cb_apply = cb_c.clone();
                                            let _ = tokio::task::spawn_blocking(move || {
                                                cb_apply.lock().apply_remote_packet(pkt);
                                            })
                                            .await;
                                        }
                                    }
                                    bflag.store(false, Ordering::SeqCst);
                                });
                            }
                            _ => {}
                        }
                    }
                })
            };

            tokio::select! {
                _ = conn_in.closed() => {
                    let _ = stop_sender.send(true);
                }
                _ = stop_main.changed() => {
                    conn_in.close(0u32.into(), b"viewer-closed");
                }
            }

            player_cleanup.stop();
            uni_task.abort();
            info!(session_id = %sid_in, "Phiên điều khiển phía Viewer đã đóng");
            // Xóa phiên khỏi bản đồ TRƯỚC khi phát ViewerDisconnected để UI đọc active_viewer_count chính xác = 0
            on_closed(sid_in.clone());
            if !disc_flag.swap(true, Ordering::SeqCst) {
                let _ = ev_in.send(AppEvent::ViewerDisconnected {
                    session_id: sid_in,
                    reason: "Kết nối P2P đã kết thúc".into(),
                });
            }
        });
    }

    handle
}
