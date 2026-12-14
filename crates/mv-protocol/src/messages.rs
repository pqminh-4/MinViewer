use crate::ProtocolError;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::net::SocketAddr;

/// Định danh giao thức ALPN của MinViewer trên kết nối QUIC P2P
pub const MINVIEWER_ALPN: &[u8] = b"minviewer/p2p/v1";

/// Kích thước khung nhị phân tối đa (16 MiB) chống tràn bộ nhớ
pub const MAX_FRAME_SIZE: usize = 16 * 1024 * 1024;

/// Giới hạn kích thước khung tối đa trước khi xác thực SPAKE2 (64 KiB) chống cạn RAM DoS
pub const MAX_PREAUTH_FRAME_SIZE: usize = 64 * 1024;

/// Kích thước mỗi khối (chunk) truyền file tiêu chuẩn: 256 KiB
pub const FILE_CHUNK_SIZE: usize = 256 * 1024;

/// Loại luồng phân kênh độc lập trên 1 kết nối QUIC (gửi ở byte đầu tiên khi mở stream)
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StreamKind {
    Control = 0x01,
    Input = 0x02,
    Video = 0x03,
    Chat = 0x04,
    Clipboard = 0x05,
    FileTransfer = 0x06,
}

impl StreamKind {
    pub fn from_byte(b: u8) -> Option<Self> {
        match b {
            0x01 => Some(Self::Control),
            0x02 => Some(Self::Input),
            0x03 => Some(Self::Video),
            0x04 => Some(Self::Chat),
            0x05 => Some(Self::Clipboard),
            0x06 => Some(Self::FileTransfer),
            _ => None,
        }
    }
}

/// Chế độ kết nối phiên làm việc
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionMode {
    RemoteControl,
    ViewOnly,
    FileTransferOnly,
}

/// Cấu hình chất lượng hình ảnh và băng thông thích ứng
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QualityPreset {
    /// Tối ưu tốc độ phản hồi cực nhanh cho mạng yếu / 4G (30 FPS, nén mạnh)
    Speed,
    /// Cân bằng độ nét và tốc độ (60 FPS, thích ứng thông minh)
    Balanced,
    /// Siêu sắc nét 4:4:4 / Bitrate cao cho lập trình, thiết kế và văn bản
    UltraSharp,
}

/// Bộ quyền chủ máy cấp phép cho phiên điều khiển (có thể bật/tắt trực tiếp khi đang kết nối)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostPermissions {
    pub allow_input: bool,
    pub allow_clipboard: bool,
    pub allow_file_transfer: bool,
    pub allow_audio: bool,
    pub allow_system_actions: bool,
}

impl Default for HostPermissions {
    fn default() -> Self {
        Self {
            allow_input: true,
            allow_clipboard: true,
            allow_file_transfer: true,
            allow_audio: true,
            allow_system_actions: true,
        }
    }
}

/// Mô tả thông số một màn hình vật lý của máy bị điều khiển
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MonitorDescriptor {
    pub index: u8,
    pub id_name: String,
    pub friendly_name: String,
    pub width: u32,
    pub height: u32,
    pub virtual_x: i32,
    pub virtual_y: i32,
    pub scale_factor: f32,
    pub refresh_hz: u16,
    pub is_primary: bool,
}

/// Thông tin tổng quan của máy bị điều khiển trả về ngay sau khi xác thực thành công
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostSystemInfo {
    pub partner_id: String,
    pub hostname: String,
    pub username: String,
    pub os_version: String,
    pub monitors: Vec<MonitorDescriptor>,
    pub permissions: HostPermissions,
    pub is_elevated_admin: bool,
    pub is_uac_service_running: bool,
}

/// Một khe thách thức xác thực mật khẩu SPAKE2 từ Host
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpakeChallengeSlot {
    pub spake_msg_b: Vec<u8>,
    pub host_confirm_mac: [u8; 32],
}

/// Thông điệp bắt tay xác thực hai chiều trên luồng Control đầu tiên
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum HandshakePacket {
    /// Máy điều khiển gửi lời chào + thông điệp SPAKE2 A (100% Zero-Knowledge, không lộ hint mật khẩu)
    ViewerHello {
        viewer_name: String,
        viewer_partner_id: String,
        requested_mode: SessionMode,
        spake_msg_a: Vec<u8>,
    },
    /// Máy chủ phản hồi các khe SPAKE2 B + bằng chứng xác nhận khóa của Host
    HostChallenge {
        slots: Vec<SpakeChallengeSlot>,
    },
    /// Máy điều khiển gửi chỉ số khe khớp + bằng chứng xác nhận khóa của Viewer
    ViewerConfirm {
        slot_index: u8,
        viewer_confirm_mac: [u8; 32],
    },
    /// Kết quả xác thực cuối cùng từ Host
    AuthOutcome {
        accepted: bool,
        reason: Option<String>,
        session_fingerprint: String,
        host_info: Option<HostSystemInfo>,
    },
}

/// Gói điều khiển phiên hai chiều trên luồng Control
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ControlMessage {
    SelectMonitor {
        /// `None` nghĩa là ghép chung toàn bộ màn hình (All Monitors Virtual Desktop)
        monitor_index: Option<u8>,
    },
    SetQuality {
        preset: QualityPreset,
        target_fps: u8,
    },
    RequestKeyframe,
    SetAudioMuted {
        muted: bool,
    },
    PermissionsUpdated {
        permissions: HostPermissions,
    },
    MonitorsChanged {
        monitors: Vec<MonitorDescriptor>,
    },
    HostPausedScreen {
        paused: bool,
    },
    SecureDesktopStatus {
        on_uac_or_lock_screen: bool,
        capturable: bool,
    },
    CursorShape(CursorShapePacket),
    Ping {
        seq: u64,
        sent_us: u64,
    },
    Pong {
        seq: u64,
        sent_us: u64,
    },
    Disconnect {
        reason: String,
    },
    /// Đổi bộ mã hóa video trực tiếp trong phiên đang chạy
    SetCodec {
        codec: VideoCodec,
    },
}

/// Hình ảnh con trỏ chuột phần cứng (chỉ gửi khi con trỏ đổi hình dạng)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CursorShapePacket {
    pub shape_hash: u64,
    pub width: u16,
    pub height: u16,
    pub hotspot_x: u16,
    pub hotspot_y: u16,
    pub visible: bool,
    pub rgba_bytes: Vec<u8>,
}

/// Gói dữ liệu thời gian thực gửi qua QUIC Unreliable Datagram (0ms Head-of-Line blocking)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum RealtimeDatagram {
    CursorPosition {
        /// Tọa độ chuẩn hóa 0.0..=1.0 trên khung hình hiện tại
        x_norm: f32,
        y_norm: f32,
        visible: bool,
        shape_hash: u64,
    },
    AudioPacket(AudioFramePacket),
    NetProbe {
        seq: u32,
        client_ts_us: u64,
    },
    NetProbeAck {
        seq: u32,
        client_ts_us: u64,
    },
}

/// Định dạng mã hóa khung hình video
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoCodec {
    /// Dòng bit H.264 Annex-B (Hardware Media Foundation / OpenH264 Low-Latency)
    H264AnnexB,
    /// Các ô chữ nhật thay đổi (Dirty Rectangles) nén JPEG chất lượng cao 4:4:4 sắc nét
    DirtyTilesJpeg,
    /// Ô chữ nhật RGBA nén siêu tốc LZ4 cho vùng văn bản nhỏ độ trễ gần bằng 0
    DirtyTilesLz4,
}

/// Một vùng chữ nhật thay đổi trên khung hình (dùng cho chế độ Dirty Tiles hoặc Hybrid)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoTile {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub payload: Vec<u8>,
}

/// Khung hình video gửi từ Host sang Viewer
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoFramePacket {
    pub frame_seq: u64,
    pub capture_ts_us: u64,
    pub monitor_index: u8,
    pub frame_width: u16,
    pub frame_height: u16,
    pub is_keyframe: bool,
    pub codec: VideoCodec,
    /// Dùng cho H264AnnexB (chứa trọn AU NAL units)
    pub bitstream: Vec<u8>,
    /// Dùng cho DirtyTilesJpeg / DirtyTilesLz4
    pub tiles: Vec<VideoTile>,
}

/// Định dạng âm thanh truyền thời gian thực
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioCodec {
    Opus,
    PcmI16Stereo,
    ImaAdpcmStereo,
}

/// Khung âm thanh hệ thống từ WASAPI Loopback
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioFramePacket {
    pub seq: u32,
    pub timestamp_us: u64,
    pub sample_rate: u32,
    pub channels: u8,
    pub codec: AudioCodec,
    pub data: Vec<u8>,
}

/// Nút chuột vật lý
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseBtn {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// Tổ hợp lệnh hệ thống đặc biệt trên Windows
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpecialSystemAction {
    CtrlAltDelete,
    LockWorkstation,
    ShowDesktop,
    OpenTaskManager,
    ToggleStartMenu,
}

/// Sự kiện điều khiển từ xa trên luồng Input ưu tiên cao
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InputEvent {
    MouseMove {
        /// Tọa độ chuẩn hóa 0.0..=1.0 tương ứng với khung hiển thị hiện tại
        x_norm: f32,
        y_norm: f32,
        monitor_index: Option<u8>,
    },
    MouseButton {
        button: MouseBtn,
        pressed: bool,
        x_norm: f32,
        y_norm: f32,
        monitor_index: Option<u8>,
    },
    MouseWheel {
        delta_x: i16,
        delta_y: i16,
    },
    KeyScancode {
        /// Mã quét phím vật lý chuẩn Windows / USB HID quy đổi
        scancode: u16,
        extended: bool,
        pressed: bool,
    },
    UnicodeText {
        text: String,
    },
    ReleaseAllModifiers,
    SpecialAction(SpecialSystemAction),
}

/// Gói tin khung Chat nổi trực tiếp (giống UltraViewer)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ChatPacket {
    TextMessage {
        id: String,
        sender_name: String,
        from_host: bool,
        body: String,
        sent_unix_ms: u64,
    },
    TypingState {
        is_typing: bool,
    },
}

/// Nội dung đồng bộ Clipboard 2 chiều
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClipboardPacket {
    Text {
        origin_hash: u64,
        text: String,
    },
    ImagePng {
        origin_hash: u64,
        width: u32,
        height: u32,
        png_bytes: Vec<u8>,
    },
}

/// Mô tả một tệp hoặc thư mục trên ổ đĩa khi duyệt file từ xa
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteFileEntry {
    pub name: String,
    pub full_path: String,
    pub is_dir: bool,
    pub is_drive_root: bool,
    pub size_bytes: u64,
    pub modified_unix_ms: u64,
}

/// Yêu cầu thao tác quản lý & truyền file hai chiều
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FileRpcRequest {
    /// Liệt kê danh sách ổ đĩa (`path = ""`) hoặc nội dung thư mục
    ListDirectory { path: String },
    CreateDirectory { path: String },
    DeleteEntry { path: String },
    RenameEntry { old_path: String, new_path: String },
    /// Khởi tạo tải file lên máy đối tác (hỗ trợ Resume từ offset nếu file tạm đã tồn tại)
    InitUpload {
        transfer_id: String,
        dest_dir: String,
        file_name: String,
        total_size: u64,
        resume_if_partial: bool,
    },
    /// Gửi 1 khối dữ liệu 256KB kèm mã kiểm chứng BLAKE3
    UploadChunk {
        transfer_id: String,
        offset: u64,
        chunk_blake3: [u8; 32],
        data: Vec<u8>,
    },
    /// Kết thúc tải lên và đối chiếu mã băm BLAKE3 toàn bộ file
    FinishUpload {
        transfer_id: String,
        expected_file_blake3: [u8; 32],
    },
    /// Yêu cầu tải một file từ máy đối tác về máy cục bộ
    InitDownload {
        transfer_id: String,
        remote_path: String,
        resume_offset: u64,
    },
    /// Đọc khối dữ liệu tiếp theo khi tải về
    ReadDownloadChunk {
        transfer_id: String,
        offset: u64,
        length: u32,
    },
    CancelTransfer {
        transfer_id: String,
    },
    /// Hoàn tất tải xuống và nhận mã băm BLAKE3 toàn bộ tệp từ máy chủ để đối chiếu toàn vẹn
    FinalizeDownload {
        transfer_id: String,
    },
}

/// Phản hồi từ trình xử lý truyền file
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum FileRpcResponse {
    DirectoryListing {
        current_path: String,
        parent_path: Option<String>,
        entries: Vec<RemoteFileEntry>,
    },
    OperationOk {
        message: String,
    },
    UploadReady {
        transfer_id: String,
        accepted_offset: u64,
        partial_blake3: Option<[u8; 32]>,
    },
    ChunkAck {
        transfer_id: String,
        next_offset: u64,
    },
    UploadCompleted {
        transfer_id: String,
        saved_path: String,
        verified_blake3: [u8; 32],
    },
    DownloadReady {
        transfer_id: String,
        file_name: String,
        total_size: u64,
    },
    DownloadChunkData {
        transfer_id: String,
        offset: u64,
        chunk_blake3: [u8; 32],
        eof: bool,
        data: Vec<u8>,
    },
    Error {
        transfer_id: Option<String>,
        error: String,
    },
    /// Xác nhận mã băm BLAKE3 toàn bộ tệp sau khi tải xuống đủ dung lượng
    DownloadVerified {
        transfer_id: String,
        total_size: u64,
        file_blake3: [u8; 32],
    },
}

/// Bản ghi thông tin kết nối phát trong mạng nội bộ LAN qua UDP Multicast/Broadcast (có chữ ký số Ed25519)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanPeerAnnouncement {
    pub partner_id: String,
    pub hostname: String,
    pub os_name: String,
    pub endpoint_id_hex: String,
    pub quic_addrs: Vec<SocketAddr>,
    pub announced_unix_ms: u64,
    pub signature_hex: String,
}

impl LanPeerAnnouncement {
    /// Tạo dữ liệu chuẩn hóa có phân tách miền để ký và kiểm chứng chữ ký Ed25519 chống giả mạo LAN
    pub fn signing_transcript(&self) -> Vec<u8> {
        let mut h = blake3::Hasher::new();
        h.update(b"MinViewer-LAN-Announce-Transcript-v1");
        h.update(self.partner_id.as_bytes());
        h.update(&[0]);
        h.update(self.hostname.as_bytes());
        h.update(&[0]);
        h.update(self.os_name.as_bytes());
        h.update(&[0]);
        h.update(self.endpoint_id_hex.as_bytes());
        h.update(&[0]);
        for addr in &self.quic_addrs {
            h.update(addr.to_string().as_bytes());
            h.update(&[0]);
        }
        h.update(&self.announced_unix_ms.to_le_bytes());
        h.finalize().as_bytes().to_vec()
    }
}

/// Đóng gói thông điệp bất kỳ thành mảng byte có tiền tố độ dài 4-byte Little-Endian
pub fn encode_framed<T: Serialize>(msg: &T) -> Result<Vec<u8>, ProtocolError> {
    let payload =
        postcard::to_allocvec(msg).map_err(|e| ProtocolError::Serialization(e.to_string()))?;
    if payload.len() > MAX_FRAME_SIZE {
        return Err(ProtocolError::FrameTooLarge(payload.len()));
    }
    let mut framed = Vec::with_capacity(4 + payload.len());
    framed.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    framed.extend_from_slice(&payload);
    Ok(framed)
}

/// Giải mã mảng byte không tính phần đầu 4-byte độ dài (từ chối byte rác dư thừa cuối gói)
pub fn decode_payload<T: DeserializeOwned>(payload: &[u8]) -> Result<T, ProtocolError> {
    if payload.len() > MAX_FRAME_SIZE {
        return Err(ProtocolError::FrameTooLarge(payload.len()));
    }
    let (val, rest) = postcard::take_from_bytes(payload)
        .map_err(|e| ProtocolError::Serialization(e.to_string()))?;
    if !rest.is_empty() {
        return Err(ProtocolError::Serialization(format!(
            "Phát hiện {} byte dư thừa sau gói postcard",
            rest.len()
        )));
    }
    Ok(val)
}

/// Đọc trọn vẹn 1 khung thông điệp với giới hạn kích thước tùy chỉnh (dùng 64 KiB cho giai đoạn pre-auth)
pub async fn read_framed_limited<R, T>(reader: &mut R, max_len: usize) -> Result<T, ProtocolError>
where
    R: tokio::io::AsyncRead + Unpin,
    T: DeserializeOwned,
{
    use tokio::io::AsyncReadExt;
    let effective_limit = max_len.min(MAX_FRAME_SIZE);
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > effective_limit {
        return Err(ProtocolError::FrameTooLarge(len));
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await?;
    decode_payload(&buf)
}

/// Đọc trọn vẹn 1 khung thông điệp từ bất kỳ luồng AsyncRead nào (QUIC BiStream / UniStream / NamedPipe)
pub async fn read_framed<R, T>(reader: &mut R) -> Result<T, ProtocolError>
where
    R: tokio::io::AsyncRead + Unpin,
    T: DeserializeOwned,
{
    read_framed_limited(reader, MAX_FRAME_SIZE).await
}

/// Ghi trọn vẹn 1 khung thông điệp vào bất kỳ luồng AsyncWrite nào
pub async fn write_framed<W, T>(writer: &mut W, msg: &T) -> Result<(), ProtocolError>
where
    W: tokio::io::AsyncWrite + Unpin,
    T: Serialize,
{
    use tokio::io::AsyncWriteExt;
    let framed = encode_framed(msg)?;
    writer.write_all(&framed).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn read_framed_limited_enforces_preauth_cap_and_rejects_trailing_bytes() {
        let mut oversized = Vec::new();
        oversized.extend_from_slice(&((MAX_PREAUTH_FRAME_SIZE + 1) as u32).to_le_bytes());
        let mut cursor = std::io::Cursor::new(oversized);
        let err = read_framed_limited::<_, ControlMessage>(&mut cursor, MAX_PREAUTH_FRAME_SIZE)
            .await
            .unwrap_err();
        assert!(matches!(err, ProtocolError::FrameTooLarge(_)));

        let msg = ControlMessage::RequestKeyframe;
        let mut raw = postcard::to_allocvec(&msg).unwrap();
        assert!(decode_payload::<ControlMessage>(&raw).is_ok());
        raw.push(0xAA);
        assert!(decode_payload::<ControlMessage>(&raw).is_err());
    }

    #[test]
    fn stream_kind_from_byte_roundtrip() {
        for (b, expected) in [
            (0x01, Some(StreamKind::Control)),
            (0x02, Some(StreamKind::Input)),
            (0x03, Some(StreamKind::Video)),
            (0x04, Some(StreamKind::Chat)),
            (0x05, Some(StreamKind::Clipboard)),
            (0x06, Some(StreamKind::FileTransfer)),
            (0xFF, None),
        ] {
            assert_eq!(StreamKind::from_byte(b), expected);
        }
    }
}
