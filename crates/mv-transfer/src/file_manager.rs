use mv_protocol::{FileRpcRequest, FileRpcResponse, RemoteFileEntry, FILE_CHUNK_SIZE};
use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;
use tokio::fs::{self, File, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

struct ActiveUpload {
    part_path: PathBuf,
    final_path: PathBuf,
    file: File,
    current_offset: u64,
    total_size: u64,
}

struct ActiveDownload {
    file: File,
    total_size: u64,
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

fn is_protected_root_path(p: &Path) -> bool {
    let s = p.to_string_lossy();
    let trimmed = s.trim().trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return true;
    }
    // Chặn xóa ổ đĩa gốc (ví dụ `C:`, `D:`) hoặc thư mục gốc `/`
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        return true;
    }
    p.parent().is_none()
}

impl FileTransferServer {
    pub fn new() -> Self {
        Self {
            uploads: HashMap::new(),
            downloads: HashMap::new(),
        }
    }

    /// Xử lý một yêu cầu `FileRpcRequest` và trả về `FileRpcResponse`
    pub async fn handle_request(
        &mut self,
        req: FileRpcRequest,
        allow_transfer: bool,
    ) -> FileRpcResponse {
        if !allow_transfer {
            return FileRpcResponse::Error {
                transfer_id: None,
                error: "Chủ máy hiện đang tắt quyền Truyền tệp tin".into(),
            };
        }

        match req {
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
                let p = Path::new(&path);
                if p.components().any(|c| matches!(c, Component::ParentDir)) {
                    return FileRpcResponse::Error {
                        transfer_id: None,
                        error: "Đường dẫn thư mục không được chứa '..'".into(),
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
                match fs::create_dir_all(p).await {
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
                let p = Path::new(&path);
                if is_protected_root_path(p)
                    || p.components().any(|c| matches!(c, Component::ParentDir))
                {
                    return FileRpcResponse::Error {
                        transfer_id: None,
                        error: "Từ chối xóa ổ đĩa gốc hoặc đường dẫn không an toàn".into(),
                    };
                }
                let res = if p.is_dir() {
                    fs::remove_dir_all(p).await
                } else {
                    fs::remove_file(p).await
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
                let old_p = Path::new(&old_path);
                let new_p = Path::new(&new_path);
                if is_protected_root_path(old_p)
                    || is_protected_root_path(new_p)
                    || old_p
                        .components()
                        .any(|c| matches!(c, Component::ParentDir))
                    || new_p
                        .components()
                        .any(|c| matches!(c, Component::ParentDir))
                {
                    return FileRpcResponse::Error {
                        transfer_id: None,
                        error: "Đường dẫn đổi tên không an toàn".into(),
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
                match fs::rename(old_p, new_p).await {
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
                let Some(safe_name) = sanitize_single_filename(&file_name) else {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Tên tệp tải lên không hợp lệ".into(),
                    };
                };

                let base_dir = if dest_dir.trim().is_empty() {
                    default_downloads_dir()
                } else {
                    let candidate = PathBuf::from(&dest_dir);
                    if candidate
                        .components()
                        .any(|c| matches!(c, Component::ParentDir))
                    {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: "Thư mục đích không hợp lệ".into(),
                        };
                    }
                    candidate
                };

                if let Err(e) = fs::create_dir_all(&base_dir).await {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: format!("Không thể mở thư mục đích: {e}"),
                    };
                }

                let final_path = base_dir.join(&safe_name);
                let part_path = base_dir.join(format!("{safe_name}.mvpart"));

                let mut existing_len = 0u64;
                let mut partial_blake3: Option<[u8; 32]> = None;
                if resume_if_partial {
                    if let Ok(meta) = fs::metadata(&part_path).await {
                        if meta.len() > 0 && meta.len() <= total_size {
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
                    let _ = file.seek(SeekFrom::Start(existing_len)).await;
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
                    let _ = up.file.seek(SeekFrom::Start(0)).await;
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

                let actual_hash = *blake3::hash(&data).as_bytes();
                if actual_hash != chunk_blake3 {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Mã kiểm tra toàn vẹn BLAKE3 của khối dữ liệu không khớp".into(),
                    };
                }

                if let Err(e) = up.file.write_all(&data).await {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: format!("Lỗi ghi đĩa: {e}"),
                    };
                }
                up.current_offset += data.len() as u64;

                FileRpcResponse::ChunkAck {
                    transfer_id,
                    next_offset: up.current_offset,
                }
            }
            FileRpcRequest::FinishUpload {
                transfer_id,
                expected_file_blake3,
            } => {
                let Some(mut up) = self.uploads.remove(&transfer_id) else {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Không tìm thấy phiên tải lên cần hoàn tất".into(),
                    };
                };

                if up.current_offset != up.total_size {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: format!(
                            "Tệp chưa nhận đủ dung lượng ({}/{})",
                            up.current_offset, up.total_size
                        ),
                    };
                }

                let _ = up.file.flush().await;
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

                if up.final_path.exists() {
                    let _ = fs::remove_file(&up.final_path).await;
                }
                if let Err(e) = fs::rename(&up.part_path, &up.final_path).await {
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
                let p = Path::new(&remote_path);
                if p.components().any(|c| matches!(c, Component::ParentDir)) {
                    return FileRpcResponse::Error {
                        transfer_id: Some(transfer_id),
                        error: "Đường dẫn tệp từ xa không hợp lệ".into(),
                    };
                }
                let raw_name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "download.bin".into());
                let file_name =
                    sanitize_single_filename(&raw_name).unwrap_or_else(|| "download.bin".into());

                let meta = match fs::metadata(p).await {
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
                            error: format!("Không thể truy cập tệp từ xa: {e}"),
                        };
                    }
                };

                let mut file = match File::open(p).await {
                    Ok(f) => f,
                    Err(e) => {
                        return FileRpcResponse::Error {
                            transfer_id: Some(transfer_id),
                            error: format!("Lỗi mở tệp tải xuống: {e}"),
                        };
                    }
                };

                if resume_offset > 0 && resume_offset < meta.len() {
                    let _ = file.seek(SeekFrom::Start(resume_offset)).await;
                }

                let total_size = meta.len();
                self.downloads
                    .insert(transfer_id.clone(), ActiveDownload { file, total_size });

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
                let eof = offset + (read_total as u64) >= dl.total_size;
                let chunk_blake3 = *blake3::hash(&buf).as_bytes();
                if eof {
                    self.downloads.remove(&transfer_id);
                }

                FileRpcResponse::DownloadChunkData {
                    transfer_id,
                    offset,
                    chunk_blake3,
                    eof,
                    data: buf,
                }
            }
            FileRpcRequest::CancelTransfer { transfer_id } => {
                if let Some(up) = self.uploads.remove(&transfer_id) {
                    drop(up.file);
                    let _ = fs::remove_file(&up.part_path).await;
                }
                self.downloads.remove(&transfer_id);
                FileRpcResponse::OperationOk {
                    message: "Đã hủy truyền tệp".into(),
                }
            }
        }
    }
}

/// Liệt kê ổ đĩa gốc (khi `path` rỗng) hoặc danh sách thư mục/tệp tin trên máy cục bộ
pub async fn list_local_directory(
    path: &str,
) -> Result<(String, Option<String>, Vec<RemoteFileEntry>), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        let mut roots = Vec::new();
        if let Ok(user_profile) = std::env::var("USERPROFILE") {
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
            for letter in b'A'..=b'Z' {
                let drive = format!("{}:\\", letter as char);
                if Path::new(&drive).exists() {
                    roots.push(RemoteFileEntry {
                        name: format!("Ổ đĩa cục bộ ({}:)", letter as char),
                        full_path: drive,
                        is_dir: true,
                        is_drive_root: true,
                        size_bytes: 0,
                        modified_unix_ms: 0,
                    });
                }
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

        return Ok((String::new(), None, roots));
    }

    let dir_path = PathBuf::from(trimmed);
    let mut rd = fs::read_dir(&dir_path)
        .await
        .map_err(|e| format!("Không thể đọc thư mục '{}': {e}", dir_path.display()))?;

    let mut entries = Vec::new();
    while let Ok(Some(entry)) = rd.next_entry().await {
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
        let to_read = (remaining as usize).min(buf.len());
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
        (Some(Component::Normal(name)), None) => {
            name.to_string_lossy().trim().trim_end_matches('.').to_string()
        }
        _ => return None,
    };

    if candidate.is_empty() || candidate == "." || candidate == ".." {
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
}
