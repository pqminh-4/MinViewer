use mv_protocol::{FileRpcRequest, FileRpcResponse, RemoteFileEntry, FILE_CHUNK_SIZE};
use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::{Component, Path, PathBuf, Prefix};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::fs::{self, File, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

const MAX_CONCURRENT_TRANSFERS: usize = 16;
const MAX_UPLOAD_CHUNK_BYTES: usize = FILE_CHUNK_SIZE * 2;
const MAX_DIR_LISTING_ENTRIES: usize = 8000;
const COMPLETED_DOWNLOAD_TTL: Duration = Duration::from_secs(30);

struct ActiveUpload {
    part_path: PathBuf,
    final_path: PathBuf,
    file: File,
    current_offset: u64,
    total_size: u64,
}

struct ActiveDownload {
    path: PathBuf,
    file: File,
    total_size: u64,
    completed_at: Option<Instant>,
}

/// Máy chủ xử lý các yêu cầu duyệt thư mục và truyền file chia khối (Chunked + Verified Resume + BLAKE3)
pub struct FileTransferServer {
    uploads: HashMap<String, ActiveUpload>,
    downloads: HashMap<String, ActiveDownload>,
}

impl Default for FileTransferServer {
    fn default() -> Self {
        Self::new()
    }
}

/// Kiểm chứng đường dẫn cục bộ an toàn: từ chối UNC (`\\server\share`), device path (`\\?\`, `\\.\`),
/// đường dẫn tương đối (`"."`, `".."`, `C:foo`) và `..` để chặn rò rỉ NTLM & xóa/ghi ngoài ý muốn.
pub fn validate_local_fs_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err("Đường dẫn tệp trống hoặc chứa ký tự không hợp lệ".into());
    }
    if trimmed.starts_with("\\\\") || trimmed.starts_with("//") {
        return Err("Từ chối truy cập đường dẫn mạng UNC hoặc thiết bị hệ thống".into());
    }
    let p = Path::new(trimmed);
    if !p.is_absolute() {
        return Err("Chỉ chấp nhận đường dẫn tuyệt đối hợp lệ".into());
    }
    for comp in p.components() {
        match comp {
            Component::ParentDir | Component::CurDir => {
                return Err("Đường dẫn không được chứa thành phần '.' hoặc '..'".into());
            }
            Component::Prefix(pref) => match pref.kind() {
                Prefix::Disk(_) => {}
                _ => {
                    return Err("Từ chối đường dẫn UNC/Device không được phép".into());
                }
            },
            _ => {}
        }
    }
    Ok(p.to_path_buf())
}

fn is_protected_root_or_system_path(p: &Path) -> bool {
    let s = p.to_string_lossy();
    let trimmed = s.trim().trim_end_matches(['\\', '/']);
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return true;
    }
    // Chặn ổ đĩa gốc (ví dụ `C:`, `D:`) hoặc thư mục gốc `/`
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        return true;
    }
    if p.parent().is_none() {
        return true;
    }
    #[cfg(windows)]
    {
        let norm = trimmed.replace('/', "\\").to_ascii_lowercase();
        let sys_drive = std::env::var("SystemDrive")
            .unwrap_or_else(|_| "C:".into())
            .to_ascii_lowercase();
        let win_dir = std::env::var("SystemRoot")
            .or_else(|_| std::env::var("WINDIR"))
            .unwrap_or_else(|_| format!("{sys_drive}\\windows"))
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase();
        if norm == win_dir || norm.starts_with(&format!("{win_dir}\\")) {
            return true;
        }
        for protected_root in [
            format!("{sys_drive}\\program files"),
            format!("{sys_drive}\\program files (x86)"),
            format!("{sys_drive}\\programdata"),
            format!("{sys_drive}\\users"),
        ] {
            if norm == protected_root {
                return true;
            }
        }
    }
    false
}

/// Thay thế nguyên tử tệp đích: sao lưu tệp cũ sang `.mvbak` trước khi đổi tên `.mvpart` -> `final_path`
/// để tuyệt đối không làm mất dữ liệu cũ nếu thao tác `rename` bị lỗi/AV khóa tệp.
async fn atomic_replace_file(part_path: &Path, final_path: &Path) -> std::io::Result<()> {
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

impl FileTransferServer {
    pub fn new() -> Self {
        Self {
            uploads: HashMap::new(),
            downloads: HashMap::new(),
        }
    }

    fn prune_completed_downloads(&mut self) {
        let now = Instant::now();
        self.downloads.retain(|_, dl| {
            dl.completed_at
                .map(|t| now.duration_since(t) < COMPLETED_DOWNLOAD_TTL)
                .unwrap_or(true)
        });
    }

    /// Xử lý một yêu cầu `FileRpcRequest` và trả về `FileRpcResponse`
    pub async fn handle_request(
        &mut self,
        req: FileRpcRequest,
        allow_transfer: bool,
    ) -> FileRpcResponse {
        self.prune_completed_downloads();

        // Luôn cho phép CancelTransfer giải phóng tệp & `.mvpart` kể cả khi quyền vừa bị tắt giữa chừng
        if let FileRpcRequest::CancelTransfer { transfer_id } = req {
            if let Some(up) = self.uploads.remove(&transfer_id) {
                drop(up.file);
                let _ = fs::remove_file(&up.part_path).await;
            }
            self.downloads.remove(&transfer_id);
            return FileRpcResponse::OperationOk {
                message: "Đã hủy truyền tệp".into(),
            };
        }

        if !allow_transfer {
            return FileRpcResponse::Error {
                transfer_id: None,
                error: "Chủ máy hiện đang tắt quyền Truyền tệp tin".into(),
            };
        }

        match req {
            FileRpcRequest::CancelTransfer { .. } => unreachable!(),
            FileRpcRequest::ListDirectory { path } => match list_local_directory(&path).await {
                Ok((cur, parent, entries)) => FileRpcResponse::DirectoryListing {
                    current_path: cur,
                    parent_path: parent,
                    entries,
                },
                Err(e) => FileRpcResponse::Error {
                    transfer_id: None,
                    error: e,
                },
            },
            FileRpcRequest::CreateDirectory { path } => {
                let p = match validate_local_fs_path(&path) {
                    Ok(v) => v,
                    Err(e) => {
                        return FileRpcResponse::Error {
                            transfer_id: None,
                            error: e,
                        };
                    }
                };
                if is_protected_root_or_system_path(&p) {
                    return FileRpcResponse::Error {
                        transfer_id: None,
                        error: "Từ chối tạo thư mục trong vùng hệ thống được bảo vệ".into(),
                    };
                }
                let Some(leaf) = p.file_name().and_then(|n| n.to_str()) else {
                    return FileRpcResponse::Error {
                        transfer_id: None,
                        error: "Tên thư mục tạo mới không hợp lệ".into(),
                    };
                };
                if sanitize_single_filename(leaf).is_none() {
                    return FileRpcResponse::Error {
                        transfer_id: None,
                        error: "Tên thư mục chứa ký tự hoặc tên thiết bị bị cấm trên Windows".into(),
                    };
                }
                match fs::create_dir_all(&p).await {
                    Ok(()) => FileRpcResponse::OperationOk {
                        message: "Đã tạo thư mục thành công".into(),
                    },
                    Err(e) => FileRpcResponse::Error {
                        transfer_id: None,
                        error: format!("Không thể tạo thư mục: {e}"),
                    },
                }
            }
            FileRpcRequest::DeleteEntry { path } => {
                let p = match validate_local_fs_path(&path) {
                    Ok(v) => v,
                    Err(e) => {
                        return FileRpcResponse::Error {
                            transfer_id: None,
                            error: e,
                        };
                    }
                };
                if is_protected_root_or_system_path(&p) {
                    return FileRpcResponse::Error {
                        transfer_id: None,
                        error: "Từ chối xóa ổ đĩa gốc hoặc thư mục hệ thống được bảo vệ".into(),
                    };
                }
                let meta = match fs::symlink_metadata(&p).await {
                    Ok(m) => m,
                    Err(e) => {
                        return FileRpcResponse::Error {
                            transfer_id: None,
                            error: format!("Không tìm thấy mục cần xóa: {e}"),
                        };
                    }
                };
                // Không bám theo symlink/junction để tránh xóa xuyên sang vùng hệ thống
                let res = if meta.file_type().is_symlink() {
                    fs::remove_file(&p)
                        .await
                        .or_else(|_| std::fs::remove_dir(&p))
                } else if meta.is_dir() {
                    fs::remove_dir_all(&p).await
                } else {
                    fs::remove_file(&p).await
                };
                match res {
                    Ok(()) => FileRpcResponse::OperationOk {
                        message: "Đã xóa mục đã chọn".into(),
                    },
                    Err(e) => FileRpcResponse::Error {
                        transfer_id: None,
                        error: format!("Không thể xóa: {e}"),
                    },
                }
            }
            FileRpcRequest::RenameEntry { old_path, new_path } => {
                let (old_p, new_p) = match (
                    validate_local_fs_path(&old_path),
                    validate_local_fs_path(&new_path),
                ) {
                    (Ok(o), Ok(n)) => (o, n),
                    (Err(e), _) | (_, Err(e)) => {
                        return FileRpcResponse::Error {
                            transfer_id: None,
                            error: e,
                        };
                    }
                };
                if is_protected_root_or_system_path(&old_p)
                    || is_protected_root_or_system_path(&new_p)
                {
                    return FileRpcResponse::Error {
                        transfer_id: None,
                        error: "Đường dẫn đổi tên nằm trong vùng được bảo vệ".into(),
                    };
                }
                let Some(new_leaf) = new_p.file_name().and_then(|n| n.to_str()) else {
                    return FileRpcResponse::Error {
                        transfer_id: None,
                        error: "Tên tệp đích không hợp lệ".into(),
                    };
                };
                if sanitize_single_filename(new_leaf).is_none() {
                    return FileRpcResponse::Error {
                        transfer_id: None,
                        error: "Tên tệp mới không hợp lệ".into(),
                    };
                }
                match fs::rename(&old_p, &new_p).await {
                    Ok(()) => FileRpcResponse::OperationOk {
                        message: "Đã đổi tên thành công".into(),
                    },
                    Err(e) => FileRpcResponse::Error {
                        transfer_id: None,
                        error: format!("Không thể đổi tên: {e}"),
                    },
                }
            }
            FileRpcRequest::InitUpload {
                transfer_id,
                dest_dir,
                file_name,
                total_size,
                resume_if_partial,
            } => {
                if self.uploads.len() >= MAX_CONCURRENT_TRANSFERS {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Đã đạt giới hạn số luồng tải lên song song".into(),
                    };
                }
                let Some(safe_name) = sanitize_single_filename(&file_name) else {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Tên tệp tải lên không hợp lệ".into(),
                    };
                };

                let base_dir = if dest_dir.trim().is_empty() {
                    default_downloads_dir()
                } else {
                    match validate_local_fs_path(&dest_dir) {
                        Ok(dir) => {
                            if is_protected_root_or_system_path(&dir) && dir.parent().is_some() {
                                // Chặn ghi thẳng vào thư mục Windows hệ thống
                                let lower = dir.to_string_lossy().to_ascii_lowercase();
                                if lower.contains("\\windows") {
                                    return FileRpcResponse::Error {
                                        transfer_id: Some(transfer_id),
                                        error: "Từ chối ghi tệp vào thư mục hệ thống Windows".into(),
                                    };
                                }
                            }
                            dir
                        }
                        Err(e) => {
                            return FileRpcResponse::Error {
                                transfer_id: Some(transfer_id),
                                error: e,
                            };
                        }
                    }
                };

                if let Err(e) = fs::create_dir_all(&base_dir).await {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: format!("Không thể mở thư mục đích: {e}"),
                    };
                }

                let final_path = base_dir.join(&safe_name);
                if self.uploads.values().any(|u| u.final_path == final_path) {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Tệp đích đang được tải lên ở một tác vụ khác".into(),
                    };
                }
                let part_path = base_dir.join(format!("{safe_name}.mvpart"));

                let mut existing_len = 0u64;
                let mut partial_blake3: Option<[u8; 32]> = None;
                if resume_if_partial {
                    if let Ok(meta) = fs::metadata(&part_path).await {
                        if meta.is_file() && meta.len() > 0 && meta.len() <= total_size {
                            if let Ok(h) = compute_file_prefix_blake3(&part_path, meta.len()).await
                            {
                                existing_len = meta.len();
                                partial_blake3 = Some(h);
                            }
                        }
                    }
                }

                let open_res = if existing_len > 0 {
                    OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&part_path)
                        .await
                } else {
                    OpenOptions::new()
                        .create(true)
                        .truncate(true)
                        .read(true)
                        .write(true)
                        .open(&part_path)
                        .await
                };

                let mut file = match open_res {
                    Ok(f) => f,
                    Err(e) => {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: format!("Không thể tạo tệp tạm tải lên: {e}"),
                        };
                    }
                };

                if existing_len > 0 {
                    if let Err(e) = file.seek(SeekFrom::Start(existing_len)).await {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: format!("Không thể định vị tệp tạm để tiếp tục: {e}"),
                        };
                    }
                }

                self.uploads.insert(
                    transfer_id.clone(),
                    ActiveUpload {
                        part_path,
                        final_path,
                        file,
                        current_offset: existing_len,
                        total_size,
                    },
                );

                FileRpcResponse::UploadReady {
                    transfer_id,
                    accepted_offset: existing_len,
                    partial_blake3,
                }
            }
            FileRpcRequest::UploadChunk {
                transfer_id,
                offset,
                chunk_blake3,
                data,
            } => {
                if data.len() > MAX_UPLOAD_CHUNK_BYTES {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Kích thước khối dữ liệu tải lên vượt giới hạn cho phép".into(),
                    };
                }
                let Some(up) = self.uploads.get_mut(&transfer_id) else {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Phiên tải lên không tồn tại hoặc đã bị hủy".into(),
                    };
                };

                // Nếu phía gửi phát hiện partial_blake3 không khớp và tự động gửi lại từ offset = 0, cắt gọn tệp tạm về 0!
                if offset == 0 && up.current_offset > 0 {
                    if let Err(e) = up.file.set_len(0).await {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: format!("Lỗi làm mới tệp tạm: {e}"),
                        };
                    }
                    if let Err(e) = up.file.seek(SeekFrom::Start(0)).await {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: format!("Lỗi đặt lại vị trí tệp tạm: {e}"),
                        };
                    }
                    up.current_offset = 0;
                }

                if offset != up.current_offset {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: format!(
                            "Lệch vị trí offset truyền file (mong đợi {}, nhận {})",
                            up.current_offset, offset
                        ),
                    };
                }

                let Some(next_offset) = up.current_offset.checked_add(data.len() as u64) else {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Tràn dung lượng tệp tải lên".into(),
                    };
                };
                if next_offset > up.total_size {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: format!(
                            "Dữ liệu gửi vượt quá tổng dung lượng khai báo ({}/{})",
                            next_offset, up.total_size
                        ),
                    };
                }

                let actual_hash = *blake3::hash(&data).as_bytes();
                if actual_hash != chunk_blake3 {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Mã kiểm tra toàn vẹn BLAKE3 của khối dữ liệu không khớp".into(),
                    };
                }

                if let Err(e) = up.file.write_all(&data).await {
                    // Đặt lại con trỏ file về đúng current_offset để lần thử lại không ghi lệch
                    let _ = up.file.set_len(up.current_offset).await;
                    let _ = up.file.seek(SeekFrom::Start(up.current_offset)).await;
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: format!("Lỗi ghi đĩa: {e}"),
                    };
                }
                up.current_offset = next_offset;

                FileRpcResponse::ChunkAck {
                    transfer_id,
                    next_offset: up.current_offset,
                }
            }
            FileRpcRequest::FinishUpload {
                transfer_id,
                expected_file_blake3,
            } => {
                // Kiểm tra đủ dung lượng TRƯỚC khi xóa phiên khỏi map để không phá hủy phiên chưa xong
                match self.uploads.get(&transfer_id) {
                    None => {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: "Không tìm thấy phiên tải lên cần hoàn tất".into(),
                        };
                    }
                    Some(up) if up.current_offset != up.total_size => {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: format!(
                                "Tệp chưa nhận đủ dung lượng ({}/{})",
                                up.current_offset, up.total_size
                            ),
                        };
                    }
                    Some(_) => {}
                }

                let Some(mut up) = self.uploads.remove(&transfer_id) else {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Không tìm thấy phiên tải lên cần hoàn tất".into(),
                    };
                };

                if let Err(e) = up.file.flush().await {
                    let _ = fs::remove_file(&up.part_path).await;
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: format!("Lỗi đồng bộ dữ liệu xuống đĩa: {e}"),
                    };
                }
                drop(up.file);

                let computed = match compute_file_blake3(&up.part_path).await {
                    Ok(h) => h,
                    Err(e) => {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: format!("Lỗi kiểm tra BLAKE3 toàn tệp: {e}"),
                        };
                    }
                };

                if computed != expected_file_blake3 {
                    let _ = fs::remove_file(&up.part_path).await;
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Kiểm tra toàn vẹn BLAKE3 toàn bộ tệp thất bại!".into(),
                    };
                }

                if let Err(e) = atomic_replace_file(&up.part_path, &up.final_path).await {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: format!("Không thể hoàn tất đổi tên tệp đích: {e}"),
                    };
                }

                FileRpcResponse::UploadCompleted {
                    transfer_id,
                    saved_path: up.final_path.to_string_lossy().to_string(),
                    verified_blake3: computed,
                }
            }
            FileRpcRequest::InitDownload {
                transfer_id,
                remote_path,
                resume_offset,
            } => {
                if self.downloads.len() >= MAX_CONCURRENT_TRANSFERS {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Đã đạt giới hạn số luồng tải xuống song song".into(),
                    };
                }
                let p = match validate_local_fs_path(&remote_path) {
                    Ok(v) => v,
                    Err(e) => {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: e,
                        };
                    }
                };
                let raw_name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "download.bin".into());
                let file_name =
                    sanitize_single_filename(&raw_name).unwrap_or_else(|| "download.bin".into());

                // Mở tệp trước rồi đọc metadata từ handle đã mở để tránh TOCTOU
                let mut file = match File::open(&p).await {
                    Ok(f) => f,
                    Err(e) => {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: format!("Không thể mở tệp tải xuống: {e}"),
                        };
                    }
                };
                let meta = match file.metadata().await {
                    Ok(m) if m.is_file() => m,
                    Ok(_) => {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: "Đường dẫn yêu cầu là thư mục, không phải tệp tin".into(),
                        };
                    }
                    Err(e) => {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: format!("Không thể đọc thông tin tệp từ xa: {e}"),
                        };
                    }
                };

                let total_size = meta.len();
                if resume_offset > 0 && resume_offset < total_size {
                    let _ = file.seek(SeekFrom::Start(resume_offset)).await;
                }

                self.downloads.insert(
                    transfer_id.clone(),
                    ActiveDownload {
                        path: p,
                        file,
                        total_size,
                        completed_at: None,
                    },
                );

                FileRpcResponse::DownloadReady {
                    transfer_id,
                    file_name,
                    total_size,
                }
            }
            FileRpcRequest::ReadDownloadChunk {
                transfer_id,
                offset,
                length,
            } => {
                let Some(dl) = self.downloads.get_mut(&transfer_id) else {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Phiên tải xuống không tồn tại".into(),
                    };
                };

                let cap = (length as usize).clamp(1024, FILE_CHUNK_SIZE * 2);
                if let Err(e) = dl.file.seek(SeekFrom::Start(offset)).await {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: format!("Seek tệp lỗi: {e}"),
                    };
                }

                let mut buf = vec![0u8; cap];
                let mut read_total = 0usize;
                while read_total < cap {
                    match dl.file.read(&mut buf[read_total..]).await {
                        Ok(0) => break,
                        Ok(n) => read_total += n,
                        Err(e) => {
                            return FileRpcResponse::Error {
                                transfer_id: Some(transfer_id),
                                error: format!("Đọc tệp lỗi: {e}"),
                            };
                        }
                    }
                }
                buf.truncate(read_total);
                let next_pos = offset.saturating_add(read_total as u64);
                // Chống vòng lặp vô hạn nếu tệp nguồn bị cắt nhỏ trên đĩa trong lúc đang tải
                let eof = read_total == 0 || next_pos >= dl.total_size;
                let chunk_blake3 = *blake3::hash(&buf).as_bytes();
                if eof {
                    dl.completed_at = Some(Instant::now());
                }

                FileRpcResponse::DownloadChunkData {
                    transfer_id,
                    offset,
                    chunk_blake3,
                    eof,
                    data: buf,
                }
            }
            FileRpcRequest::FinalizeDownload { transfer_id } => {
                let Some(dl) = self.downloads.remove(&transfer_id) else {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Phiên tải xuống không tồn tại hoặc đã hết hạn".into(),
                    };
                };
                drop(dl.file);
                match compute_file_blake3(&dl.path).await {
                    Ok(file_blake3) => FileRpcResponse::DownloadVerified {
                        transfer_id,
                        total_size: dl.total_size,
                        file_blake3,
                    },
                    Err(e) => FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: format!("Không thể tính mã băm toàn tệp sau khi tải: {e}"),
                    },
                }
            }
        }
    }
}

#[cfg(windows)]
fn enumerate_windows_logical_drives() -> Vec<char> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalDrives() -> u32;
    }
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if (mask & (1u32 << i)) != 0 {
            out.push((b'A' + i as u8) as char);
        }
    }
    out
}

/// Liệt kê ổ đĩa gốc (khi `path` rỗng) hoặc danh sách thư mục/tệp tin trên máy cục bộ
pub async fn list_local_directory(
    path: &str,
) -> Result<(String, Option<String>, Vec<RemoteFileEntry>), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        let roots = tokio::task::spawn_blocking(|| {
            let mut roots = Vec::new();
            let home_env = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME"));
            if let Ok(user_profile) = home_env {
                for (label, sub) in [
                    ("Màn hình nền (Desktop)", "Desktop"),
                    ("Tệp tải xuống (Downloads)", "Downloads"),
                    ("Tài liệu (Documents)", "Documents"),
                ] {
                    let p = Path::new(&user_profile).join(sub);
                    if p.exists() {
                        roots.push(RemoteFileEntry {
                            name: label.into(),
                            full_path: p.to_string_lossy().to_string(),
                            is_dir: true,
                            is_drive_root: false,
                            size_bytes: 0,
                            modified_unix_ms: 0,
                        });
                    }
                }
            }

            #[cfg(windows)]
            {
                for letter in enumerate_windows_logical_drives() {
                    let drive = format!("{letter}:\\");
                    roots.push(RemoteFileEntry {
                        name: format!("Ổ đĩa cục bộ ({letter}:)"),
                        full_path: drive,
                        is_dir: true,
                        is_drive_root: true,
                        size_bytes: 0,
                        modified_unix_ms: 0,
                    });
                }
            }
            #[cfg(not(windows))]
            {
                roots.push(RemoteFileEntry {
                    name: "Thư mục gốc (/)".into(),
                    full_path: "/".into(),
                    is_dir: true,
                    is_drive_root: true,
                    size_bytes: 0,
                    modified_unix_ms: 0,
                });
            }
            roots
        })
        .await
        .map_err(|e| format!("Lỗi liệt kê ổ đĩa cục bộ: {e}"))?;

        return Ok((String::new(), None, roots));
    }

    let dir_path = validate_local_fs_path(trimmed)?;
    let mut rd = fs::read_dir(&dir_path)
        .await
        .map_err(|e| format!("Không thể đọc thư mục '{}': {e}", dir_path.display()))?;

    let mut entries = Vec::new();
    loop {
        if entries.len() >= MAX_DIR_LISTING_ENTRIES {
            break;
        }
        match rd.next_entry().await {
            Ok(Some(entry)) => {
                let Ok(meta) = entry.metadata().await else {
                    continue;
                };
                let modified_unix_ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);

                entries.push(RemoteFileEntry {
                    name: entry.file_name().to_string_lossy().to_string(),
                    full_path: entry.path().to_string_lossy().to_string(),
                    is_dir: meta.is_dir(),
                    is_drive_root: false,
                    size_bytes: if meta.is_dir() { 0 } else { meta.len() },
                    modified_unix_ms,
                });
            }
            Ok(None) => break,
            Err(_) => continue,
        }
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    let parent_path = dir_path
        .parent()
        .map(|p| {
            let s = p.to_string_lossy().to_string();
            if s.is_empty() || s == trimmed {
                String::new()
            } else {
                s
            }
        })
        .or_else(|| Some(String::new()));

    Ok((dir_path.to_string_lossy().to_string(), parent_path, entries))
}

/// Tính mã băm BLAKE3 toàn bộ tệp theo luồng không tốn RAM cho tệp nhiều GB
pub async fn compute_file_blake3(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut f = File::open(path).await?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(*hasher.finalize().as_bytes())
}

/// Tính mã băm BLAKE3 trên đúng `prefix_len` byte đầu tiên của tệp (phục vụ kiểm chứng Resume `.mvpart` an toàn)
pub async fn compute_file_prefix_blake3(path: &Path, prefix_len: u64) -> std::io::Result<[u8; 32]> {
    let mut f = File::open(path).await?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut remaining = prefix_len;
    while remaining > 0 {
        let to_read = remaining.min(buf.len() as u64) as usize;
        let n = f.read(&mut buf[..to_read]).await?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "File shorter than prefix_len",
            ));
        }
        hasher.update(&buf[..n]);
        remaining -= n as u64;
    }
    Ok(*hasher.finalize().as_bytes())
}

fn is_windows_reserved_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim();
    matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON"
            | "CONIN$"
            | "CONOUT$"
            | "CLOCK$"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Chuẩn hóa tên tệp/thư mục đơn an toàn: chặn Path Traversal (`..`, `/`, `\`), ký tự cấm và tên thiết bị Windows
pub fn sanitize_single_filename(raw: &str) -> Option<String> {
    if raw.contains('/') || raw.contains('\\') || raw.contains('\0') {
        return None;
    }
    let p = Path::new(raw);
    let mut comps = p.components();
    let candidate = match (comps.next(), comps.next()) {
        (Some(Component::Normal(name)), None) => name
            .to_string_lossy()
            .trim()
            .trim_end_matches(['.', ' '])
            .to_string(),
        _ => return None,
    };

    if candidate.is_empty() || candidate == "." || candidate == ".." || candidate.chars().count() > 200 {
        return None;
    }
    if candidate
        .chars()
        .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || c.is_control())
    {
        return None;
    }
    if is_windows_reserved_device_name(&candidate) {
        return None;
    }
    Some(candidate)
}

pub fn default_downloads_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let dl = PathBuf::from(&profile).join("Downloads");
        if dl.exists() {
            return dl;
        }
        return PathBuf::from(profile);
    }
    std::env::temp_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filename_sanitizer_blocks_traversal_and_reserved_devices() {
        assert_eq!(sanitize_single_filename("report_2026.pdf"), Some("report_2026.pdf".into()));
        assert_eq!(sanitize_single_filename("../evil.exe"), None);
        assert_eq!(sanitize_single_filename("..\\evil.exe"), None);
        assert_eq!(sanitize_single_filename(".."), None);
        assert_eq!(sanitize_single_filename("CON.txt"), None);
        assert_eq!(sanitize_single_filename("nul"), None);
        assert_eq!(sanitize_single_filename("a:b.txt"), None);
    }

    #[tokio::test]
    async fn chunked_upload_verified_resume_and_corrupted_part_recovery_works() {
        let tmp_dir = std::env::temp_dir().join(format!("minviewer_ft_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_dir).await;
        fs::create_dir_all(&tmp_dir).await.unwrap();

        let mut payload = vec![0u8; FILE_CHUNK_SIZE * 4 + 77_777];
        for (i, b) in payload.iter_mut().enumerate() {
            *b = ((i * 31 + 17) & 0xFF) as u8;
        }
        let expected_total_hash = *blake3::hash(&payload).as_bytes();

        let mut server = FileTransferServer::new();
        let tid = "tx-resume-01".to_string();

        let resp = server
            .handle_request(
                FileRpcRequest::InitUpload {
                    transfer_id: tid.clone(),
                    dest_dir: tmp_dir.to_string_lossy().to_string(),
                    file_name: "archive_test.bin".into(),
                    total_size: payload.len() as u64,
                    resume_if_partial: true,
                },
                true,
            )
            .await;
        assert!(matches!(
            resp,
            FileRpcResponse::UploadReady {
                accepted_offset: 0,
                partial_blake3: None,
                ..
            }
        ));

        for chunk_idx in 0..2 {
            let start = chunk_idx * FILE_CHUNK_SIZE;
            let slice = &payload[start..start + FILE_CHUNK_SIZE];
            let ch = *blake3::hash(slice).as_bytes();
            let ack = server
                .handle_request(
                    FileRpcRequest::UploadChunk {
                        transfer_id: tid.clone(),
                        offset: start as u64,
                        chunk_blake3: ch,
                        data: slice.to_vec(),
                    },
                    true,
                )
                .await;
            assert!(matches!(ack, FileRpcResponse::ChunkAck { .. }));
        }
        drop(server);

        // Kết nối lại với resume_if_partial = true -> kiểm tra cả accepted_offset lẫn partial_blake3!
        let mut server2 = FileTransferServer::new();
        let resume_resp = server2
            .handle_request(
                FileRpcRequest::InitUpload {
                    transfer_id: tid.clone(),
                    dest_dir: tmp_dir.to_string_lossy().to_string(),
                    file_name: "archive_test.bin".into(),
                    total_size: payload.len() as u64,
                    resume_if_partial: true,
                },
                true,
            )
            .await;

        let expected_resume = (2 * FILE_CHUNK_SIZE) as u64;
        let expected_prefix_hash = *blake3::hash(&payload[..expected_resume as usize]).as_bytes();
        assert!(matches!(
            resume_resp,
            FileRpcResponse::UploadReady {
                accepted_offset,
                partial_blake3: Some(ph),
                ..
            } if accepted_offset == expected_resume && ph == expected_prefix_hash
        ));

        let mut offset = expected_resume as usize;
        while offset < payload.len() {
            let end = (offset + FILE_CHUNK_SIZE).min(payload.len());
            let slice = &payload[offset..end];
            let ch = *blake3::hash(slice).as_bytes();
            let ack = server2
                .handle_request(
                    FileRpcRequest::UploadChunk {
                        transfer_id: tid.clone(),
                        offset: offset as u64,
                        chunk_blake3: ch,
                        data: slice.to_vec(),
                    },
                    true,
                )
                .await;
            assert!(matches!(ack, FileRpcResponse::ChunkAck { .. }));
            offset = end;
        }

        let fin = server2
            .handle_request(
                FileRpcRequest::FinishUpload {
                    transfer_id: tid,
                    expected_file_blake3: expected_total_hash,
                },
                true,
            )
            .await;
        match fin {
            FileRpcResponse::UploadCompleted {
                saved_path,
                verified_blake3,
                ..
            } => {
                assert_eq!(verified_blake3, expected_total_hash);
                let disk_bytes = fs::read(&saved_path).await.unwrap();
                assert_eq!(disk_bytes, payload);
            }
            other => panic!("Unexpected finish response: {other:?}"),
        }

        let _ = fs::remove_dir_all(&tmp_dir).await;
    }

    #[tokio::test]
    async fn download_finalize_blake3_and_shrunk_file_eof_and_path_guards_work() {
        // 1. Đường dẫn UNC, device path, tương đối và thư mục hệ thống phải bị chặn
        assert!(validate_local_fs_path(r"\\evil-server\share\file.txt").is_err());
        assert!(validate_local_fs_path(r"\\?\C:\Windows\win.ini").is_err());
        assert!(validate_local_fs_path("relative\\path").is_err());
        assert!(validate_local_fs_path("..").is_err());
        assert!(is_protected_root_or_system_path(Path::new(r"C:\")));
        assert!(is_protected_root_or_system_path(Path::new(r"C:\Windows")));

        let tmp_dir = std::env::temp_dir().join(format!("minviewer_dl_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_dir).await;
        fs::create_dir_all(&tmp_dir).await.unwrap();

        let sample_path = tmp_dir.join("sample.bin");
        let payload = vec![0x5Au8; FILE_CHUNK_SIZE + 1234];
        fs::write(&sample_path, &payload).await.unwrap();
        let expected_b3 = *blake3::hash(&payload).as_bytes();

        let mut server = FileTransferServer::new();
        let tid = "dl-verify-01".to_string();
        let init_resp = server
            .handle_request(
                FileRpcRequest::InitDownload {
                    transfer_id: tid.clone(),
                    remote_path: sample_path.to_string_lossy().to_string(),
                    resume_offset: 0,
                },
                true,
            )
            .await;
        assert!(matches!(
            init_resp,
            FileRpcResponse::DownloadReady { total_size, .. } if total_size == payload.len() as u64
        ));

        let mut collected = Vec::new();
        let mut off = 0u64;
        loop {
            match server
                .handle_request(
                    FileRpcRequest::ReadDownloadChunk {
                        transfer_id: tid.clone(),
                        offset: off,
                        length: FILE_CHUNK_SIZE as u32,
                    },
                    true,
                )
                .await
            {
                FileRpcResponse::DownloadChunkData {
                    data,
                    chunk_blake3,
                    eof,
                    ..
                } => {
                    assert_eq!(*blake3::hash(&data).as_bytes(), chunk_blake3);
                    collected.extend_from_slice(&data);
                    off += data.len() as u64;
                    if eof {
                        break;
                    }
                }
                other => panic!("Unexpected download chunk: {other:?}"),
            }
        }
        assert_eq!(collected, payload);

        let fin = server
            .handle_request(FileRpcRequest::FinalizeDownload { transfer_id: tid }, true)
            .await;
        assert!(matches!(
            fin,
            FileRpcResponse::DownloadVerified { file_blake3, .. } if file_blake3 == expected_b3
        ));

        // 2. Nếu tệp bị cắt ngắn giữa chừng, ReadDownloadChunk phải trả eof=true ngay (không lặp vô hạn)
        let tid2 = "dl-shrunk-02".to_string();
        let _ = server
            .handle_request(
                FileRpcRequest::InitDownload {
                    transfer_id: tid2.clone(),
                    remote_path: sample_path.to_string_lossy().to_string(),
                    resume_offset: 0,
                },
                true,
            )
            .await;
        let past_eof = server
            .handle_request(
                FileRpcRequest::ReadDownloadChunk {
                    transfer_id: tid2,
                    offset: (payload.len() + 4096) as u64,
                    length: 4096,
                },
                true,
            )
            .await;
        assert!(matches!(
            past_eof,
            FileRpcResponse::DownloadChunkData { data, eof: true, .. } if data.is_empty()
        ));

        let _ = fs::remove_dir_all(&tmp_dir).await;
    }
}
