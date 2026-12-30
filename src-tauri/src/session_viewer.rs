use base64::{engine::general_purpose::STANDARD as B64, Engine};
use parking_lot::{Mutex as SyncMutex, RwLock};
use mv_audio::decode_ima_adpcm_stereo;
use mv_net::VerifiedViewerSession;
use mv_protocol::{
    decode_payload, read_framed, write_framed, AudioCodec, ChatPacket, ClipboardPacket,
    ControlMessage, CursorShapePacket, FileRpcRequest, FileRpcResponse, HostSystemInfo, InputEvent,
    QualityPreset, RealtimeDatagram, RemoteFileEntry, SessionMode, StreamKind, VideoCodec,
    VideoFramePacket, FILE_CHUNK_SIZE,
};
use mv_transfer::{atomic_replace_file, sanitize_single_filename, ClipboardBridge};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::io::SeekFrom;
use std::path::{Component, Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    Arc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{
    ipc::{Channel, InvokeResponseBody},
    AppHandle, Emitter,
};
use tokio::fs::{self, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{mpsc, watch};
use tracing::info;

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

/// Phát sự kiện riêng tới đúng cửa sổ WebView của phiên điều khiển (tránh broadcast 60Hz sang cửa sổ Dashboard `main`) (P1-11)
fn emit_to_session<S: Serialize + Clone>(
    app: &AppHandle,
    target_label: &Arc<RwLock<String>>,
    event: &str,
    payload: S,
) {
    let lbl = target_label.read().clone();
    if !lbl.is_empty() {
        let _ = app.emit_to(&lbl, event, payload);
    } else {
        let _ = app.emit(event, payload);
    }
}

/// Bộ điều khiển trọn vẹn một phiên kết nối từ máy Điều khiển (Viewer) tới một máy Đối tác
pub struct ActiveViewerSessionHandle {
    pub summary: RwLock<ViewerSessionSummary>,
    target_window_label: Arc<RwLock<String>>,
    connection: iroh::endpoint::Connection,
    video_sink: Arc<RwLock<Option<Channel<InvokeResponseBody>>>>,
    audio_sink: Arc<RwLock<Option<Channel<InvokeResponseBody>>>>,
    last_cursor_shapes: Arc<RwLock<Vec<CursorShapePacket>>>,
    input_tx: mpsc::UnboundedSender<InputEvent>,
    chat_tx: mpsc::UnboundedSender<ChatPacket>,
    control_tx: mpsc::UnboundedSender<ControlMessage>,
    cancel_tokens: Arc<RwLock<HashMap<String, Arc<AtomicBool>>>>,
    clipboard_enabled: Arc<AtomicBool>,
    stop_tx: watch::Sender<bool>,
}

impl ActiveViewerSessionHandle {
    pub fn set_window_label(&self, label: String) {
        if !label.is_empty() {
            *self.target_window_label.write() = label;
        }
    }

    pub fn attach_video_channel(&self, ch: Channel<InvokeResponseBody>, app: &AppHandle) {
        *self.video_sink.write() = Some(ch);
        let sid = self.summary.read().session_id.clone();
        for shape in self.last_cursor_shapes.read().iter() {
            emit_to_session(
                app,
                &self.target_window_label,
                "viewer:cursor-shape",
                serde_json::json!({
                    "sessionId": sid,
                    "shapeHash": shape.shape_hash.to_string(),
                    "width": shape.width,
                    "height": shape.height,
                    "hotspotX": shape.hotspot_x,
                    "hotspotY": shape.hotspot_y,
                    "rgbaBase64": B64.encode(&shape.rgba_bytes),
                }),
            );
        }
        let _ = self.control_tx.send(ControlMessage::RequestKeyframe);
    }

    pub fn attach_audio_channel(&self, ch: Channel<InvokeResponseBody>) {
        *self.audio_sink.write() = Some(ch);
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
        let _ = self
            .control_tx
            .send(ControlMessage::SetAudioMuted { muted });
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

    pub fn cancel_transfer(&self, transfer_id: &str) {
        if let Some(flag) = self.cancel_tokens.read().get(transfer_id) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    /// Mở một luồng QUIC Bi-Stream độc lập cho mỗi thao tác RPC / Truyền tệp song song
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

    /// Tải một tệp từ máy cục bộ lên máy đối tác trên luồng QUIC riêng có kiểm chứng BLAKE3 phần Resume
    pub async fn upload_file(
        &self,
        app: AppHandle,
        local_path: String,
        remote_dir: String,
    ) -> Result<String, String> {
        let src_path = PathBuf::from(&local_path);
        let meta = fs::metadata(&src_path)
            .await
            .map_err(|e| format!("Không thể đọc tệp nguồn '{}': {e}", src_path.display()))?;
        if !meta.is_file() {
            return Err("Chỉ hỗ trợ tải lên tệp tin (hãy nén thư mục hoặc chọn từng tệp)".into());
        }

        let raw_name = src_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or_else(|| "Tên tệp không hợp lệ".to_string())?;
        let file_name =
            sanitize_single_filename(&raw_name).ok_or_else(|| "Tên tệp không an toàn".to_string())?;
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

        // Gọi InitUpload trước (kiểm tra quyền Host & offset resume) rồi băm BLAKE3 tăng dần ngay trong luồng gửi (P1-15)
        let mut stream = self.open_file_stream().await?;
        let init_resp = stream
            .call(&FileRpcRequest::InitUpload {
                transfer_id: transfer_id.clone(),
                dest_dir: remote_dir,
                file_name: file_name.clone(),
                total_size,
                resume_if_partial: true,
            })
            .await?;

        let (mut offset, remote_partial_hash) = match init_resp {
            FileRpcResponse::UploadReady {
                accepted_offset,
                partial_blake3,
                ..
            } => (accepted_offset, partial_blake3),
            FileRpcResponse::Error { error, .. } => return Err(error),
            _ => return Err("Phản hồi InitUpload không hợp lệ".into()),
        };

        let mut file = fs::File::open(&src_path)
            .await
            .map_err(|e| format!("Mở tệp nguồn thất bại: {e}"))?;

        let mut full_hasher = blake3::Hasher::new();
        let mut chunk_buf = vec![0u8; FILE_CHUNK_SIZE];

        // Nếu máy chủ có tệp `.mvpart` dang dở: vừa đọc kiểm chứng prefix BLAKE3 (có thể Hủy bất cứ lúc nào),
        // vừa nạp sẵn vào `full_hasher` để chỉ phải đọc đĩa ĐÚNG 1 LẦN duy nhất!
        if offset > 0 {
            let mut prefix_hasher = blake3::Hasher::new();
            let mut remaining = offset;
            let mut read_ok = true;
            while remaining > 0 {
                if cancel_flag.load(Ordering::Relaxed) {
                    let _ = stream
                        .call(&FileRpcRequest::CancelTransfer {
                            transfer_id: transfer_id.clone(),
                        })
                        .await;
                    emit_to_session(
                        &app,
                        &self.target_window_label,
                        "transfer:progress",
                        FileTransferProgressEvent {
                            session_id,
                            transfer_id,
                            file_name,
                            direction: "upload".into(),
                            transferred_bytes: 0,
                            total_bytes: total_size,
                            speed_mbps: 0.0,
                            status: "cancelled".into(),
                            error: Some("Người dùng đã hủy truyền tệp".into()),
                        },
                    );
                    return Err("Đã hủy tải lên tệp tin".into());
                }
                let to_read = (remaining as usize).min(FILE_CHUNK_SIZE);
                match file.read_exact(&mut chunk_buf[..to_read]).await {
                    Ok(_) => {
                        prefix_hasher.update(&chunk_buf[..to_read]);
                        remaining -= to_read as u64;
                    }
                    Err(_) => {
                        read_ok = false;
                        break;
                    }
                }
            }

            let valid_partial = read_ok
                && remote_partial_hash
                    .map(|rem_h| rem_h == *prefix_hasher.finalize().as_bytes())
                    .unwrap_or(false);

            if valid_partial {
                // Prefix khớp: giữ nguyên bộ băm `prefix_hasher` làm nền cho `full_hasher`
                full_hasher = prefix_hasher;
            } else {
                offset = 0;
                full_hasher.reset();
                file.seek(SeekFrom::Start(0))
                    .await
                    .map_err(|e| format!("Seek tệp nguồn lỗi: {e}"))?;
            }
        }

        let started = Instant::now();
        let base_offset = offset;

        while offset < total_size {
            if cancel_flag.load(Ordering::Relaxed) {
                let _ = stream
                    .call(&FileRpcRequest::CancelTransfer {
                        transfer_id: transfer_id.clone(),
                    })
                    .await;
                emit_to_session(
                    &app,
                    &self.target_window_label,
                    "transfer:progress",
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
                );
                return Err("Đã hủy tải lên tệp tin".into());
            }

            let to_read = ((total_size - offset) as usize).min(FILE_CHUNK_SIZE);
            file.read_exact(&mut chunk_buf[..to_read])
                .await
                .map_err(|e| format!("Đọc khối tệp lỗi: {e}"))?;
            let slice = &chunk_buf[..to_read];
            full_hasher.update(slice);
            let chunk_blake3 = *blake3::hash(slice).as_bytes();

            match stream
                .call(&FileRpcRequest::UploadChunk {
                    transfer_id: transfer_id.clone(),
                    offset,
                    chunk_blake3,
                    data: slice.to_vec(),
                })
                .await?
            {
                FileRpcResponse::ChunkAck { next_offset, .. } => {
                    offset = next_offset;
                }
                FileRpcResponse::Error { error, .. } => {
                    emit_to_session(
                        &app,
                        &self.target_window_label,
                        "transfer:progress",
                        FileTransferProgressEvent {
                            session_id,
                            transfer_id,
                            file_name,
                            direction: "upload".into(),
                            transferred_bytes: offset,
                            total_bytes: total_size,
                            speed_mbps: 0.0,
                            status: "error".into(),
                            error: Some(error.clone()),
                        },
                    );
                    return Err(error);
                }
                _ => return Err("Phản hồi ChunkAck không hợp lệ".into()),
            }

            let elapsed = started.elapsed().as_secs_f32().max(0.001);
            let sent_now = (offset - base_offset) as f32;
            let speed_mbps = (sent_now / (1024.0 * 1024.0)) / elapsed;

            emit_to_session(
                &app,
                &self.target_window_label,
                "transfer:progress",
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
            );
        }

        let expected_blake3 = *full_hasher.finalize().as_bytes();
        let res = match stream
            .call(&FileRpcRequest::FinishUpload {
                transfer_id: transfer_id.clone(),
                expected_file_blake3: expected_blake3,
            })
            .await?
        {
            FileRpcResponse::UploadCompleted { saved_path, .. } => {
                let elapsed = started.elapsed().as_secs_f32().max(0.001);
                let speed_mbps =
                    ((total_size - base_offset) as f32 / (1024.0 * 1024.0)) / elapsed;
                emit_to_session(
                    &app,
                    &self.target_window_label,
                    "transfer:progress",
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
                );
                Ok(saved_path)
            }
            FileRpcResponse::Error { error, .. } => Err(error),
            _ => Err("Phản hồi FinishUpload không hợp lệ".into()),
        };
        let _ = stream.send.finish();
        res
    }

    /// Tải một tệp từ máy đối tác về thư mục cục bộ trên luồng QUIC riêng có hỗ trợ Resume `.mvpart` & kiểm chứng BLAKE3 (P1-04)
    pub async fn download_file(
        &self,
        app: AppHandle,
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

        let target_dir = if local_dir.trim().is_empty() {
            mv_transfer::file_manager::default_downloads_dir()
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

        let raw_leaf_guess = Path::new(&remote_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("downloaded_file.bin");
        let guessed_safe_name = sanitize_single_filename(raw_leaf_guess)
            .unwrap_or_else(|| "downloaded_file.bin".into());
        let path_tag = &blake3::hash(remote_path.as_bytes()).to_hex().to_string()[..8];
        let guessed_part_path =
            target_dir.join(format!("{guessed_safe_name}.{path_tag}.mvpart"));

        let local_existing_len = fs::metadata(&guessed_part_path)
            .await
            .ok()
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .unwrap_or(0);

        let mut stream = self.open_file_stream().await?;
        let (file_name, total_size) = match stream
            .call(&FileRpcRequest::InitDownload {
                transfer_id: transfer_id.clone(),
                remote_path: remote_path.clone(),
                resume_offset: local_existing_len,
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

        let raw_leaf = Path::new(&file_name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("downloaded_file.bin");
        let safe_name =
            sanitize_single_filename(raw_leaf).unwrap_or_else(|| "downloaded_file.bin".into());
        let final_path = target_dir.join(&safe_name);
        let part_path = target_dir.join(format!("{safe_name}.{path_tag}.mvpart"));

        let mut offset = 0u64;
        let mut full_hasher = blake3::Hasher::new();

        // Kiểm chứng nhanh tiền tố `.mvpart` hiện có (4 KiB đầu & 4 KiB cuối) trước khi nối tiếp
        if part_path == guessed_part_path && local_existing_len > 0 && local_existing_len < total_size
        {
            let probe_len = (local_existing_len as usize).min(4096) as u32;
            let tail_off = local_existing_len.saturating_sub(probe_len as u64);

            let mut probe_ok = false;
            if let Ok(mut pf) = fs::File::open(&part_path).await {
                let mut local_head = vec![0u8; probe_len as usize];
                let mut local_tail = vec![0u8; probe_len as usize];
                let read_head_ok = pf.read_exact(&mut local_head).await.is_ok();
                let read_tail_ok = pf.seek(SeekFrom::Start(tail_off)).await.is_ok()
                    && pf.read_exact(&mut local_tail).await.is_ok();

                if read_head_ok && read_tail_ok {
                    let head_match = matches!(
                        stream
                            .call(&FileRpcRequest::ReadDownloadChunk {
                                transfer_id: transfer_id.clone(),
                                offset: 0,
                                length: probe_len,
                            })
                            .await,
                        Ok(FileRpcResponse::DownloadChunkData { data, .. }) if data == local_head
                    );
                    let tail_match = head_match
                        && matches!(
                            stream
                                .call(&FileRpcRequest::ReadDownloadChunk {
                                    transfer_id: transfer_id.clone(),
                                    offset: tail_off,
                                    length: probe_len,
                                })
                                .await,
                            Ok(FileRpcResponse::DownloadChunkData { data, .. }) if data == local_tail
                        );
                    if tail_match {
                        // Nạp toàn bộ tiền tố hợp lệ vào `full_hasher` (có kiểm tra `cancel_flag`)
                        if pf.seek(SeekFrom::Start(0)).await.is_ok() {
                            let mut rem = local_existing_len;
                            let mut buf = vec![0u8; FILE_CHUNK_SIZE];
                            let mut hashed_all = true;
                            while rem > 0 {
                                if cancel_flag.load(Ordering::Relaxed) {
                                    let _ = stream
                                        .call(&FileRpcRequest::CancelTransfer {
                                            transfer_id: transfer_id.clone(),
                                        })
                                        .await;
                                    return Err("Đã hủy tải xuống tệp tin".into());
                                }
                                let n = (rem as usize).min(buf.len());
                                if pf.read_exact(&mut buf[..n]).await.is_err() {
                                    hashed_all = false;
                                    break;
                                }
                                full_hasher.update(&buf[..n]);
                                rem -= n as u64;
                            }
                            if hashed_all {
                                offset = local_existing_len;
                                probe_ok = true;
                            }
                        }
                    }
                }
            }
            if !probe_ok {
                full_hasher.reset();
                offset = 0;
            }
        }

        let mut out_file = if offset > 0 {
            let mut f = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&part_path)
                .await
                .map_err(|e| format!("Không thể mở tệp tạm để tiếp tục tải: {e}"))?;
            f.seek(SeekFrom::Start(offset))
                .await
                .map_err(|e| format!("Seek tệp tạm lỗi: {e}"))?;
            f
        } else {
            OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(&part_path)
                .await
                .map_err(|e| format!("Không thể tạo tệp lưu cục bộ: {e}"))?
        };

        let started = Instant::now();
        let base_offset = offset;

        while offset < total_size {
            if cancel_flag.load(Ordering::Relaxed) {
                // Giữ lại `.mvpart` trên đĩa để lần tải lại sau có thể Resume (chỉ xóa nếu 0 byte)
                drop(out_file);
                if offset == 0 {
                    let _ = fs::remove_file(&part_path).await;
                }
                let _ = stream
                    .call(&FileRpcRequest::CancelTransfer {
                        transfer_id: transfer_id.clone(),
                    })
                    .await;
                emit_to_session(
                    &app,
                    &self.target_window_label,
                    "transfer:progress",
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
                );
                return Err("Đã hủy tải xuống tệp tin".into());
            }

            let req_len = ((total_size - offset) as usize).min(FILE_CHUNK_SIZE) as u32;
            match stream
                .call(&FileRpcRequest::ReadDownloadChunk {
                    transfer_id: transfer_id.clone(),
                    offset,
                    length: req_len,
                })
                .await?
            {
                FileRpcResponse::DownloadChunkData {
                    chunk_blake3,
                    eof,
                    data,
                    ..
                } => {
                    if *blake3::hash(&data).as_bytes() != chunk_blake3 {
                        drop(out_file);
                        let _ = fs::remove_file(&part_path).await;
                        let err = "Mã kiểm tra BLAKE3 khối tải xuống không khớp!".to_string();
                        emit_to_session(
                            &app,
                            &self.target_window_label,
                            "transfer:progress",
                            FileTransferProgressEvent {
                                session_id,
                                transfer_id,
                                file_name: safe_name,
                                direction: "download".into(),
                                transferred_bytes: offset,
                                total_bytes: total_size,
                                speed_mbps: 0.0,
                                status: "error".into(),
                                error: Some(err.clone()),
                            },
                        );
                        return Err(err);
                    }
                    full_hasher.update(&data);
                    out_file
                        .write_all(&data)
                        .await
                        .map_err(|e| format!("Lỗi ghi tệp tải về: {e}"))?;
                    offset += data.len() as u64;

                    let elapsed = started.elapsed().as_secs_f32().max(0.001);
                    let speed_mbps =
                        ((offset.saturating_sub(base_offset)) as f32 / (1024.0 * 1024.0)) / elapsed;
                    emit_to_session(
                        &app,
                        &self.target_window_label,
                        "transfer:progress",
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
                    );

                    if eof || data.is_empty() {
                        break;
                    }
                }
                FileRpcResponse::Error { error, .. } => {
                    drop(out_file);
                    let _ = fs::remove_file(&part_path).await;
                    emit_to_session(
                        &app,
                        &self.target_window_label,
                        "transfer:progress",
                        FileTransferProgressEvent {
                            session_id,
                            transfer_id,
                            file_name: safe_name,
                            direction: "download".into(),
                            transferred_bytes: offset,
                            total_bytes: total_size,
                            speed_mbps: 0.0,
                            status: "error".into(),
                            error: Some(error.clone()),
                        },
                    );
                    return Err(error);
                }
                _ => {
                    drop(out_file);
                    let _ = fs::remove_file(&part_path).await;
                    return Err("Phản hồi DownloadChunkData không hợp lệ".into());
                }
            }
        }

        out_file
            .flush()
            .await
            .map_err(|e| format!("Lỗi xả bộ đệm tệp tải về: {e}"))?;
        drop(out_file);

        // Xác minh toàn vẹn BLAKE3 toàn tệp với máy đối tác trước khi thay thế nguyên tử `.mvpart` -> tệp đích
        match stream
            .call(&FileRpcRequest::FinalizeDownload {
                transfer_id: transfer_id.clone(),
            })
            .await?
        {
            FileRpcResponse::DownloadVerified {
                total_size: verified_total,
                file_blake3,
                ..
            } => {
                let actual_hash = *full_hasher.finalize().as_bytes();
                if offset != verified_total || actual_hash != file_blake3 {
                    let _ = fs::remove_file(&part_path).await;
                    let _ = stream.send.finish();
                    let err =
                        "Mã băm toàn vẹn BLAKE3 toàn tệp không khớp — đã hủy tệp tải xuống."
                            .to_string();
                    emit_to_session(
                        &app,
                        &self.target_window_label,
                        "transfer:progress",
                        FileTransferProgressEvent {
                            session_id,
                            transfer_id,
                            file_name: safe_name,
                            direction: "download".into(),
                            transferred_bytes: offset,
                            total_bytes: total_size,
                            speed_mbps: 0.0,
                            status: "error".into(),
                            error: Some(err.clone()),
                        },
                    );
                    return Err(err);
                }
            }
            FileRpcResponse::Error { error, .. } => {
                let _ = fs::remove_file(&part_path).await;
                let _ = stream.send.finish();
                emit_to_session(
                    &app,
                    &self.target_window_label,
                    "transfer:progress",
                    FileTransferProgressEvent {
                        session_id,
                        transfer_id,
                        file_name: safe_name,
                        direction: "download".into(),
                        transferred_bytes: offset,
                        total_bytes: total_size,
                        speed_mbps: 0.0,
                        status: "error".into(),
                        error: Some(error.clone()),
                    },
                );
                return Err(error);
            }
            _ => {
                let _ = fs::remove_file(&part_path).await;
                let _ = stream.send.finish();
                return Err("Phản hồi FinalizeDownload không hợp lệ".into());
            }
        }

        // Thay thế nguyên tử có sao lưu `.mvbak` để tuyệt đối không làm mất tệp cục bộ cũ nếu AV khóa `.mvpart` (P1-04)
        atomic_replace_file(&part_path, &final_path)
            .await
            .map_err(|e| format!("Không thể lưu tệp hoàn chỉnh: {e}"))?;
        let _ = stream.send.finish();

        let elapsed = started.elapsed().as_secs_f32().max(0.001);
        let speed_mbps =
            ((total_size.saturating_sub(base_offset)) as f32 / (1024.0 * 1024.0)) / elapsed;
        emit_to_session(
            &app,
            &self.target_window_label,
            "transfer:progress",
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
        );

        Ok(final_path.to_string_lossy().to_string())
    }

    /// Tự động tải lên một tệp đơn hoặc duyệt đệ quy toàn bộ thư mục cục bộ (bỏ qua symlink, giới hạn độ sâu/số tệp an toàn)
    pub async fn upload_path_recursive(
        &self,
        app: AppHandle,
        local_path: String,
        remote_parent_dir: String,
    ) -> Result<u32, String> {
        const MAX_DEPTH: usize = 16;
        const MAX_FILES: u32 = 1000;

        let src = PathBuf::from(&local_path);
        let meta = fs::symlink_metadata(&src)
            .await
            .map_err(|e| format!("Không thể đọc đường dẫn nguồn '{}': {e}", src.display()))?;
        if meta.file_type().is_symlink() {
            return Err("Từ chối tải lên liên kết tượng trưng (Symlink) vì lý do bảo mật.".into());
        }
        if meta.is_file() {
            self.upload_file(app, local_path, remote_parent_dir).await?;
            return Ok(1);
        }
        if !meta.is_dir() {
            return Err("Đường dẫn nguồn không phải tệp tin hoặc thư mục hợp lệ.".into());
        }

        let resolved_remote_parent = if remote_parent_dir.trim().is_empty() {
            let (_, _, roots) = self.list_remote_dir(String::new()).await?;
            roots
                .into_iter()
                .find(|e| {
                    e.is_dir
                        && !e.is_drive_root
                        && e.full_path.to_ascii_lowercase().ends_with("downloads")
                })
                .map(|e| e.full_path)
                .ok_or_else(|| {
                    "Hãy mở một thư mục đích cụ thể trên máy đối tác trước khi gửi thư mục."
                        .to_string()
                })?
        } else {
            remote_parent_dir
        };

        let root_leaf = src
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(sanitize_single_filename)
            .ok_or_else(|| "Tên thư mục nguồn không hợp lệ.".to_string())?;
        let remote_root = join_remote_path(&resolved_remote_parent, &root_leaf);

        let mut queue: VecDeque<(PathBuf, String, usize)> = VecDeque::new();
        queue.push_back((src, remote_root, 0));
        let mut uploaded_files = 0u32;

        while let Some((cur_local, cur_remote, depth)) = queue.pop_front() {
            if depth > MAX_DEPTH {
                return Err(format!("Độ sâu thư mục vượt giới hạn an toàn ({MAX_DEPTH})."));
            }
            match self
                .file_rpc_call(FileRpcRequest::CreateDirectory {
                    path: cur_remote.clone(),
                })
                .await?
            {
                FileRpcResponse::OperationOk { .. } => {}
                FileRpcResponse::Error { error, .. } => return Err(error),
                _ => return Err("Phản hồi CreateDirectory không hợp lệ.".into()),
            }

            let mut rd = fs::read_dir(&cur_local)
                .await
                .map_err(|e| format!("Không đọc được thư mục '{}': {e}", cur_local.display()))?;
            while let Some(entry) = rd
                .next_entry()
                .await
                .map_err(|e| format!("Lỗi duyệt thư mục '{}': {e}", cur_local.display()))?
            {
                let p = entry.path();
                let Ok(ft) = entry.file_type().await else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                let Some(safe_leaf) = entry.file_name().to_str().and_then(sanitize_single_filename)
                else {
                    continue;
                };
                if ft.is_dir() {
                    queue.push_back((p, join_remote_path(&cur_remote, &safe_leaf), depth + 1));
                } else if ft.is_file() {
                    if uploaded_files >= MAX_FILES {
                        return Err(format!(
                            "Thư mục vượt giới hạn {MAX_FILES} tệp mỗi lượt truyền."
                        ));
                    }
                    self.upload_file(
                        app.clone(),
                        p.to_string_lossy().to_string(),
                        cur_remote.clone(),
                    )
                    .await?;
                    uploaded_files += 1;
                }
            }
        }

        Ok(uploaded_files)
    }

    /// Tải về đệ quy toàn bộ một thư mục từ máy đối tác về máy cục bộ (kèm kiểm tra toàn vẹn BLAKE3 từng tệp)
    pub async fn download_dir_recursive(
        &self,
        app: AppHandle,
        remote_dir: String,
        local_parent_dir: String,
    ) -> Result<u32, String> {
        const MAX_DEPTH: usize = 16;
        const MAX_FILES: u32 = 1000;

        let local_base = if local_parent_dir.trim().is_empty() {
            mv_transfer::file_manager::default_downloads_dir()
        } else {
            let cand = PathBuf::from(&local_parent_dir);
            if cand.components().any(|c| matches!(c, Component::ParentDir)) {
                return Err("Thư mục lưu cục bộ không hợp lệ.".into());
            }
            cand
        };

        let raw_leaf = remote_dir
            .trim_end_matches(['\\', '/'])
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("downloaded_folder");
        let safe_root = sanitize_single_filename(raw_leaf)
            .ok_or_else(|| "Tên thư mục từ xa không hợp lệ.".to_string())?;
        let local_root = local_base.join(safe_root);

        let mut queue: VecDeque<(String, PathBuf, usize)> = VecDeque::new();
        queue.push_back((remote_dir, local_root, 0));
        let mut downloaded_files = 0u32;

        while let Some((cur_remote, cur_local, depth)) = queue.pop_front() {
            if depth > MAX_DEPTH {
                return Err(format!("Độ sâu thư mục vượt giới hạn an toàn ({MAX_DEPTH})."));
            }
            fs::create_dir_all(&cur_local).await.map_err(|e| {
                format!("Không thể tạo thư mục cục bộ '{}': {e}", cur_local.display())
            })?;

            let (_, _, entries) = self.list_remote_dir(cur_remote).await?;
            for entry in entries {
                if entry.is_drive_root {
                    continue;
                }
                let Some(safe_name) = sanitize_single_filename(&entry.name) else {
                    continue;
                };
                if entry.is_dir {
                    queue.push_back((entry.full_path, cur_local.join(safe_name), depth + 1));
                } else {
                    if downloaded_files >= MAX_FILES {
                        return Err(format!(
                            "Thư mục vượt giới hạn {MAX_FILES} tệp mỗi lượt tải về."
                        ));
                    }
                    self.download_file(
                        app.clone(),
                        entry.full_path,
                        cur_local.to_string_lossy().to_string(),
                    )
                    .await?;
                    downloaded_files += 1;
                }
            }
        }

        Ok(downloaded_files)
    }

    pub fn disconnect(&self) {
        let _ = self.control_tx.send(ControlMessage::Disconnect {
            reason: "Người điều khiển đã đóng phiên kết nối".into(),
        });
        let stop_tx = self.stop_tx.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            let _ = stop_tx.send(true);
        });
    }

    pub fn notify_disconnect(&self) {
        let _ = self.control_tx.send(ControlMessage::Disconnect {
            reason: "Người điều khiển đã đóng ứng dụng MinViewer".into(),
        });
    }

    pub fn stop_now(&self) {
        let _ = self.stop_tx.send(true);
    }
}

fn join_remote_path(base: &str, child: &str) -> String {
    let trimmed = base.trim();
    if trimmed.is_empty() {
        return child.to_string();
    }
    let sep = if trimmed.contains('/') && !trimmed.contains('\\') {
        '/'
    } else {
        '\\'
    };
    if trimmed.ends_with('\\') || trimmed.ends_with('/') {
        format!("{trimmed}{child}")
    } else {
        format!("{trimmed}{sep}{child}")
    }
}

/// Đóng gói gói hình ảnh thành khung nhị phân siêu nhẹ đẩy thẳng qua Tauri Raw IPC Channel
/// - Opcode `0x01`: H.264 Annex-B (WebCodecs `VideoDecoder`)
/// - Opcode `0x02`: Dirty-Tiles JPEG (Canvas `createImageBitmap`)
/// - Opcode `0x03`: Dirty-Tiles RGBA8 nguyên gốc đã giải nén từ `DirtyTilesLz4` (Canvas `putImageData`)
fn pack_raw_video_ipc_frame(pkt: &VideoFramePacket) -> Vec<u8> {
    match pkt.codec {
        VideoCodec::H264AnnexB => {
            let mut out = Vec::with_capacity(12 + pkt.bitstream.len());
            out.push(0x01);
            out.push(u8::from(pkt.is_keyframe));
            out.extend_from_slice(&pkt.frame_width.to_le_bytes());
            out.extend_from_slice(&pkt.frame_height.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&(pkt.frame_seq as u32).to_le_bytes());
            out.extend_from_slice(&pkt.bitstream);
            out
        }
        VideoCodec::DirtyTilesJpeg => {
            let payload_sum: usize = pkt.tiles.iter().map(|t| 12 + t.payload.len()).sum();
            let mut out = Vec::with_capacity(12 + payload_sum);
            out.push(0x02);
            out.push(u8::from(pkt.is_keyframe));
            out.extend_from_slice(&pkt.frame_width.to_le_bytes());
            out.extend_from_slice(&pkt.frame_height.to_le_bytes());
            out.extend_from_slice(&(pkt.tiles.len() as u16).to_le_bytes());
            out.extend_from_slice(&(pkt.frame_seq as u32).to_le_bytes());
            for tile in &pkt.tiles {
                out.extend_from_slice(&tile.x.to_le_bytes());
                out.extend_from_slice(&tile.y.to_le_bytes());
                out.extend_from_slice(&tile.width.to_le_bytes());
                out.extend_from_slice(&tile.height.to_le_bytes());
                out.extend_from_slice(&(tile.payload.len() as u32).to_le_bytes());
                out.extend_from_slice(&tile.payload);
            }
            out
        }
        VideoCodec::DirtyTilesLz4 => {
            let mut decoded_tiles = Vec::with_capacity(pkt.tiles.len());
            let mut payload_sum = 0usize;
            for tile in &pkt.tiles {
                match mv_codec::decompress_lz4_tile_rgba(tile) {
                    Ok(rgba) => {
                        payload_sum += 12 + rgba.len();
                        decoded_tiles.push((tile, rgba));
                    }
                    Err(e) => {
                        tracing::warn!(
                            "Bỏ qua tile LZ4 lỗi ({}x{}): {e}",
                            tile.width,
                            tile.height
                        );
                    }
                }
            }
            if decoded_tiles.is_empty() {
                return Vec::new();
            }
            let mut out = Vec::with_capacity(12 + payload_sum);
            out.push(0x03);
            out.push(u8::from(pkt.is_keyframe));
            out.extend_from_slice(&pkt.frame_width.to_le_bytes());
            out.extend_from_slice(&pkt.frame_height.to_le_bytes());
            out.extend_from_slice(&(decoded_tiles.len() as u16).to_le_bytes());
            out.extend_from_slice(&(pkt.frame_seq as u32).to_le_bytes());
            for (tile, rgba) in decoded_tiles {
                out.extend_from_slice(&tile.x.to_le_bytes());
                out.extend_from_slice(&tile.y.to_le_bytes());
                out.extend_from_slice(&tile.width.to_le_bytes());
                out.extend_from_slice(&tile.height.to_le_bytes());
                out.extend_from_slice(&(rgba.len() as u32).to_le_bytes());
                out.extend_from_slice(&rgba);
            }
            out
        }
    }
}

/// Khởi chạy toàn bộ luồng thu nhận & điều khiển cho một phiên phía Viewer
pub async fn spawn_verified_viewer_session(
    app: AppHandle,
    verified: VerifiedViewerSession,
    on_closed: impl FnOnce(String) + Send + 'static,
) -> Arc<ActiveViewerSessionHandle> {
    let session_id = uuid::Uuid::new_v4().to_string();
    let connected_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let summary_lock = Arc::new(RwLock::new(ViewerSessionSummary {
        session_id: session_id.clone(),
        host_info: verified.host_info.clone(),
        session_fingerprint: verified.session_fingerprint.clone(),
        mode: verified.mode,
        connected_unix_ms,
    }));

    let video_sink: Arc<RwLock<Option<Channel<InvokeResponseBody>>>> = Arc::new(RwLock::new(None));
    let audio_sink: Arc<RwLock<Option<Channel<InvokeResponseBody>>>> = Arc::new(RwLock::new(None));
    let last_cursor_shapes: Arc<RwLock<Vec<CursorShapePacket>>> = Arc::new(RwLock::new(Vec::new()));

    let (input_tx, mut input_rx) = mpsc::unbounded_channel::<InputEvent>();
    let (chat_tx, mut chat_rx) = mpsc::unbounded_channel::<ChatPacket>();
    let (control_tx, mut control_rx) = mpsc::unbounded_channel::<ControlMessage>();
    let (stop_tx, stop_rx) = watch::channel(false);
    let clipboard_enabled = Arc::new(AtomicBool::new(true));

    let target_window_label = Arc::new(RwLock::new(format!("session-{session_id}")));
    let conn = verified.connection;

    let handle = Arc::new(ActiveViewerSessionHandle {
        summary: RwLock::new(summary_lock.read().clone()),
        target_window_label: target_window_label.clone(),
        connection: conn.clone(),
        video_sink: video_sink.clone(),
        audio_sink: audio_sink.clone(),
        last_cursor_shapes: last_cursor_shapes.clone(),
        input_tx,
        chat_tx,
        control_tx: control_tx.clone(),
        cancel_tokens: Arc::new(RwLock::new(HashMap::new())),
        clipboard_enabled: clipboard_enabled.clone(),
        stop_tx: stop_tx.clone(),
    });

    let frames_counter = Arc::new(AtomicU32::new(0));
    let bytes_counter = Arc::new(AtomicU64::new(0));
    let latest_rtt_ms = Arc::new(AtomicU32::new(12));
    // Khởi tạo rỗng để dropdown Codec trên UI không bị nhảy ngược về Tiles trước khi nhận khung hình thật đầu tiên (P1-07)
    let latest_codec = Arc::new(RwLock::new(String::new()));
    let latest_dims = Arc::new(RwLock::new((1920u16, 1080u16)));

    // 1. Luồng gửi ControlMessage + Ping đo RTT mỗi 1.5s
    {
        let mut ctrl_send = verified.control_send;
        let mut stop_c = stop_rx.clone();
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
                        let now_us = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_micros() as u64;
                        if write_framed(&mut ctrl_send, &ControlMessage::Ping { seq: ping_seq, sent_us: now_us }).await.is_err() {
                            break;
                        }
                    }
                    _ = stop_c.changed() => break,
                }
            }
        });
    }

    // 2. Luồng đọc ControlMessage từ Host (CursorShape, Ping/Pong, PermissionsUpdated, MonitorsChanged...)
    {
        let mut ctrl_recv = verified.control_recv;
        let ctrl_reply_tx = control_tx.clone();
        let handle_for_summary = handle.clone();
        let app_ctrl = app.clone();
        let lbl_ctrl = target_window_label.clone();
        let sid_ctrl = session_id.clone();
        let rtt_store = latest_rtt_ms.clone();
        let shapes_cache = last_cursor_shapes.clone();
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
                            ControlMessage::Pong { sent_us, .. } => {
                                let now_us = SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_micros() as u64;
                                let rtt = ((now_us.saturating_sub(sent_us)) / 1000) as u32;
                                rtt_store.store(rtt.max(1), Ordering::Relaxed);
                            }
                            ControlMessage::CursorShape(shape) => {
                                emit_to_session(
                                    &app_ctrl,
                                    &lbl_ctrl,
                                    "viewer:cursor-shape",
                                    serde_json::json!({
                                        "sessionId": sid_ctrl,
                                        "shapeHash": shape.shape_hash.to_string(),
                                        "width": shape.width,
                                        "height": shape.height,
                                        "hotspotX": shape.hotspot_x,
                                        "hotspotY": shape.hotspot_y,
                                        "rgbaBase64": B64.encode(&shape.rgba_bytes),
                                    }),
                                );
                                let mut cache = shapes_cache.write();
                                if cache.len() >= 16 {
                                    cache.remove(0);
                                }
                                cache.push(shape);
                            }
                            ControlMessage::PermissionsUpdated { permissions } => {
                                handle_for_summary.summary.write().host_info.permissions = permissions;
                                emit_to_session(
                                    &app_ctrl,
                                    &lbl_ctrl,
                                    "viewer:permissions",
                                    serde_json::json!({ "sessionId": sid_ctrl, "permissions": permissions }),
                                );
                            }
                            ControlMessage::MonitorsChanged { monitors } => {
                                handle_for_summary.summary.write().host_info.monitors = monitors.clone();
                                emit_to_session(
                                    &app_ctrl,
                                    &lbl_ctrl,
                                    "viewer:monitors",
                                    serde_json::json!({ "sessionId": sid_ctrl, "monitors": monitors }),
                                );
                            }
                            ControlMessage::HostPausedScreen { paused } => {
                                emit_to_session(
                                    &app_ctrl,
                                    &lbl_ctrl,
                                    "viewer:host-paused",
                                    serde_json::json!({ "sessionId": sid_ctrl, "paused": paused }),
                                );
                            }
                            ControlMessage::SecureDesktopStatus { on_uac_or_lock_screen, capturable } => {
                                emit_to_session(
                                    &app_ctrl,
                                    &lbl_ctrl,
                                    "viewer:secure-desktop",
                                    serde_json::json!({
                                        "sessionId": sid_ctrl,
                                        "onUac": on_uac_or_lock_screen,
                                        "capturable": capturable,
                                    }),
                                );
                            }
                            ControlMessage::Disconnect { reason } => {
                                emit_to_session(
                                    &app_ctrl,
                                    &lbl_ctrl,
                                    "viewer:disconnected",
                                    serde_json::json!({ "sessionId": sid_ctrl, "reason": reason }),
                                );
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
        tokio::spawn(async move {
            let Ok(mut inp_uni) = conn_inp.open_uni().await else {
                return;
            };
            if inp_uni.write_u8(StreamKind::Input as u8).await.is_err() {
                return;
            }
            while let Some(ev) = input_rx.recv().await {
                if write_framed(&mut inp_uni, &ev).await.is_err() {
                    break;
                }
            }
        });
    }

    // 4. Luồng gửi Chat (Viewer -> Host)
    {
        let conn_chat = conn.clone();
        tokio::spawn(async move {
            let Ok(mut chat_uni) = conn_chat.open_uni().await else {
                return;
            };
            if chat_uni.write_u8(StreamKind::Chat as u8).await.is_err() {
                return;
            }
            while let Some(pkt) = chat_rx.recv().await {
                if write_framed(&mut chat_uni, &pkt).await.is_err() {
                    break;
                }
            }
        });
    }

    // 5. Đồng bộ Clipboard hai chiều phía Viewer (qua spawn_blocking không chặn Tokio)
    let shared_cb = Arc::new(SyncMutex::new(ClipboardBridge::new()));
    {
        let conn_cb = conn.clone();
        let cb_out = shared_cb.clone();
        let cb_flag = clipboard_enabled.clone();
        let mut stop_cb = stop_rx.clone();
        tokio::spawn(async move {
            let Ok(mut cb_uni) = conn_cb.open_uni().await else {
                return;
            };
            if cb_uni.write_u8(StreamKind::Clipboard as u8).await.is_err() {
                return;
            }
            let mut ticker = tokio::time::interval(Duration::from_millis(650));
            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        if !cb_flag.load(Ordering::Relaxed) {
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

    // 6. Luồng nhận QUIC Datagrams thời gian thực (Con trỏ chuột 120Hz & Âm thanh hệ thống Stereo 48kHz)
    {
        let conn_dg = conn.clone();
        let app_dg = app.clone();
        let lbl_dg = target_window_label.clone();
        let sid_dg = session_id.clone();
        let aud_sink = audio_sink.clone();
        let mut stop_dg = stop_rx.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    res = conn_dg.read_datagram() => {
                        let Ok(bytes) = res else { break; };
                        let Ok(dg) = decode_payload::<RealtimeDatagram>(&bytes) else { continue; };
                        match dg {
                            RealtimeDatagram::CursorPosition { x_norm, y_norm, visible, shape_hash } => {
                                emit_to_session(
                                    &app_dg,
                                    &lbl_dg,
                                    "viewer:cursor-pos",
                                    serde_json::json!({
                                        "sessionId": sid_dg,
                                        "x": x_norm,
                                        "y": y_norm,
                                        "visible": visible,
                                        "shapeHash": shape_hash.to_string(),
                                    }),
                                );
                            }
                            RealtimeDatagram::AudioPacket(aud) => {
                                let maybe_ch = aud_sink.read().clone();
                                if let Some(ch) = maybe_ch {
                                    let pcm_i16 = match aud.codec {
                                        AudioCodec::ImaAdpcmStereo => decode_ima_adpcm_stereo(&aud.data),
                                        _ => Vec::new(),
                                    };
                                    if !pcm_i16.is_empty() {
                                        let frames = (pcm_i16.len() / (aud.channels.max(1) as usize)) as u16;
                                        let mut raw = Vec::with_capacity(8 + pcm_i16.len() * 2);
                                        raw.extend_from_slice(&aud.sample_rate.to_le_bytes());
                                        raw.extend_from_slice(&(aud.channels as u16).to_le_bytes());
                                        raw.extend_from_slice(&frames.to_le_bytes());
                                        for s in pcm_i16 {
                                            raw.extend_from_slice(&s.to_le_bytes());
                                        }
                                        let _ = ch.send(InvokeResponseBody::Raw(raw));
                                    }
                                }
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
        let app_tel = app.clone();
        let lbl_tel = target_window_label.clone();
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

                        emit_to_session(
                            &app_tel,
                            &lbl_tel,
                            "viewer:telemetry",
                            SessionTelemetry {
                                session_id: sid_tel.clone(),
                                fps,
                                kbps,
                                rtt_ms,
                                codec,
                                frame_width,
                                frame_height,
                            },
                        );
                    }
                    _ = stop_t.changed() => break,
                }
            }
        });
    }

    // 8. Luồng nhận các Uni-Streams từ Host (Video 60 FPS, Chat, Clipboard) & giám sát đóng kết nối
    {
        let conn_in = conn.clone();
        let vid_sink = video_sink.clone();
        let app_in = app.clone();
        let lbl_in = target_window_label.clone();
        let sid_in = session_id.clone();
        let fc = frames_counter;
        let bc = bytes_counter;
        let cc = latest_codec;
        let dc = latest_dims;
        let cb_in = shared_cb;
        let cb_flag = clipboard_enabled;
        let stop_sender = stop_tx.clone();
        let mut stop_main = stop_rx;

        tokio::spawn(async move {
            let uni_task = {
                let conn_u = conn_in.clone();
                let app_u = app_in.clone();
                let lbl_u = lbl_in.clone();
                let sid_u = sid_in.clone();
                tokio::spawn(async move {
                    while let Ok(mut recv) = conn_u.accept_uni().await {
                        let Ok(kind_b) = recv.read_u8().await else {
                            continue;
                        };
                        match StreamKind::from_byte(kind_b) {
                            Some(StreamKind::Video) => {
                                let vs = vid_sink.clone();
                                let fc_v = fc.clone();
                                let bc_v = bc.clone();
                                let cc_v = cc.clone();
                                let dc_v = dc.clone();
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

                                        let maybe_ch = vs.read().clone();
                                        if let Some(ch) = maybe_ch {
                                            let raw_ipc = pack_raw_video_ipc_frame(&pkt);
                                            if !raw_ipc.is_empty() {
                                                let _ = ch.send(InvokeResponseBody::Raw(raw_ipc));
                                            }
                                        }
                                    }
                                });
                            }
                            Some(StreamKind::Chat) => {
                                let app_c = app_u.clone();
                                let lbl_c = lbl_u.clone();
                                let sid_c = sid_u.clone();
                                tokio::spawn(async move {
                                    while let Ok(pkt) =
                                        read_framed::<_, ChatPacket>(&mut recv).await
                                    {
                                        emit_to_session(
                                            &app_c,
                                            &lbl_c,
                                            "chat:incoming",
                                            serde_json::json!({
                                                "sessionId": sid_c,
                                                "fromHost": true,
                                                "packet": pkt,
                                            }),
                                        );
                                    }
                                });
                            }
                            Some(StreamKind::Clipboard) => {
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

            uni_task.abort();
            info!(session_id = %sid_in, "Phiên điều khiển phía Viewer đã đóng");
            emit_to_session(
                &app_in,
                &lbl_in,
                "viewer:disconnected",
                serde_json::json!({
                    "sessionId": sid_in,
                    "reason": "Kết nối P2P đã kết thúc",
                }),
            );
            on_closed(sid_in);
        });
    }

    handle
}

#[cfg(test)]
mod tests {
    use super::*;
    use mv_codec::UnifiedVideoEncoder;
    use mv_protocol::QualityPreset;

    #[test]
    fn pack_raw_video_ipc_frame_separates_lz4_opcode_and_decompresses_rgba() {
        let w = 4u32;
        let h = 2u32;
        let stride = (w as usize) * 4;
        // 1 pixel BGRA = (B=10, G=20, R=30, A=255) -> RGBA = (30, 20, 10, 255)
        let mut bgra = Vec::with_capacity(stride * h as usize);
        for _ in 0..(w * h) {
            bgra.extend_from_slice(&[10, 20, 30, 255]);
        }

        let mut enc = UnifiedVideoEncoder::new(VideoCodec::DirtyTilesLz4, QualityPreset::UltraSharp);
        let pkt = enc
            .encode_bgra_frame(&bgra, w, h, stride, 0, 1234)
            .unwrap()
            .expect("expected lz4 keyframe packet");
        assert_eq!(pkt.codec, VideoCodec::DirtyTilesLz4);

        let raw = pack_raw_video_ipc_frame(&pkt);
        assert_eq!(raw[0], 0x03, "DirtyTilesLz4 must emit opcode 0x03 (RGBA)");
        assert_eq!(raw[1], 1, "keyframe flag");
        assert_eq!(u16::from_le_bytes([raw[2], raw[3]]), w as u16);
        assert_eq!(u16::from_le_bytes([raw[4], raw[5]]), h as u16);
        assert_eq!(u16::from_le_bytes([raw[6], raw[7]]), 1);
        let tile_len = u32::from_le_bytes([raw[20], raw[21], raw[22], raw[23]]) as usize;
        assert_eq!(tile_len, (w * h * 4) as usize);
        assert_eq!(&raw[24..28], &[30, 20, 10, 255]);
    }

    #[test]
    fn join_remote_path_handles_windows_posix_and_empty_bases() {
        assert_eq!(join_remote_path("", "docs"), "docs");
        assert_eq!(
            join_remote_path(r"C:\Users\Minh\Downloads", "folder"),
            r"C:\Users\Minh\Downloads\folder"
        );
        assert_eq!(
            join_remote_path(r"C:\Users\Minh\Downloads\", "folder"),
            r"C:\Users\Minh\Downloads\folder"
        );
        assert_eq!(
            join_remote_path("/home/minh/Downloads", "folder"),
            "/home/minh/Downloads/folder"
        );
    }
}
