use crate::events::AppEvent;
use bytes::Bytes;
use mv_audio::spawn_system_audio_loopback;
use mv_capture::{create_platform_capturer, list_system_monitors};
use mv_codec::UnifiedVideoEncoder;
use mv_input::{create_platform_injector, sync_current_thread_desktop};
use mv_net::VerifiedHostSession;
use mv_protocol::{
    encode_framed, read_framed, write_framed, ChatPacket, ClipboardPacket, ControlMessage,
    HostPermissions, InputEvent, MonitorDescriptor, QualityPreset, RealtimeDatagram, SessionMode,
    StreamKind, VideoCodec,
};
use mv_service::{AgentIpcRequest, AgentIpcResponse, BlockingAgentClient, ElevatedAgentClient};
use mv_transfer::{ClipboardBridge, FileTransferServer};
use parking_lot::{Mutex as SyncMutex, RwLock};
use serde::Serialize;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc, watch, Semaphore};
use tracing::{info, warn};

const MAX_CONCURRENT_FILE_STREAMS: usize = 8;
const AGENT_INPUT_RETRY_COOLDOWN: Duration = Duration::from_secs(2);

/// Thông tin hiển thị lên giao diện Chủ máy khi đang có đối tác kết nối vào
#[derive(Debug, Clone, Serialize)]
pub struct IncomingHostSessionInfo {
    pub session_id: String,
    pub viewer_name: String,
    pub viewer_partner_id: String,
    pub session_fingerprint: String,
    pub mode: SessionMode,
    pub started_unix_ms: u64,
    pub paused_screen: bool,
    pub permissions: HostPermissions,
}

#[derive(Debug, Clone)]
enum CaptureCtrlCmd {
    SelectMonitor(Option<u8>),
    SetQuality { preset: QualityPreset, target_fps: u8 },
    SetCodec(VideoCodec),
    ReportRtt(u32),
    ForceKeyframe,
}

enum LocalInputCmd {
    Event(InputEvent),
    UpdateMonitors(Vec<MonitorDescriptor>),
    ReleaseAll,
}

/// Quản lý một phiên đang được điều khiển phía Máy chủ (Host)
pub struct ActiveHostSessionHandle {
    pub info: RwLock<IncomingHostSessionInfo>,
    permissions: Arc<RwLock<HostPermissions>>,
    audio_capture_active: Arc<AtomicBool>,
    audio_muted_by_viewer: Arc<AtomicBool>,
    paused_screen: Arc<AtomicBool>,
    cap_cmd_tx: std::sync::mpsc::Sender<CaptureCtrlCmd>,
    chat_out_tx: mpsc::UnboundedSender<ChatPacket>,
    control_out_tx: mpsc::UnboundedSender<ControlMessage>,
    stop_tx: watch::Sender<bool>,
}

impl ActiveHostSessionHandle {
    fn sync_audio_capture_flag(&self) {
        let should_capture = self.permissions.read().allow_audio
            && !self.audio_muted_by_viewer.load(Ordering::Relaxed)
            && !self.paused_screen.load(Ordering::Relaxed);
        self.audio_capture_active
            .store(should_capture, Ordering::Relaxed);
    }

    pub fn current_permissions(&self) -> HostPermissions {
        *self.permissions.read()
    }

    pub fn set_permissions(&self, perms: HostPermissions) {
        *self.permissions.write() = perms;
        self.info.write().permissions = perms;
        self.sync_audio_capture_flag();
        let _ = self
            .control_out_tx
            .send(ControlMessage::PermissionsUpdated { permissions: perms });
    }

    pub fn set_codec(&self, codec: VideoCodec) {
        let _ = self.cap_cmd_tx.send(CaptureCtrlCmd::SetCodec(codec));
    }

    pub fn set_paused_screen(&self, paused: bool) {
        self.paused_screen.store(paused, Ordering::SeqCst);
        self.info.write().paused_screen = paused;
        self.sync_audio_capture_flag();
        let _ = self
            .control_out_tx
            .send(ControlMessage::HostPausedScreen { paused });
    }

    pub fn send_chat(&self, sender_name: String, body: String) -> ChatPacket {
        let pkt = ChatPacket::TextMessage {
            id: uuid::Uuid::new_v4().to_string(),
            sender_name,
            from_host: true,
            body,
            sent_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
        };
        let _ = self.chat_out_tx.send(pkt.clone());
        pkt
    }

    pub fn send_typing(&self, is_typing: bool) {
        let _ = self.chat_out_tx.send(ChatPacket::TypingState { is_typing });
    }

    pub fn disconnect(&self) {
        let _ = self.control_out_tx.send(ControlMessage::Disconnect {
            reason: "Chủ máy đã chủ động kết thúc phiên điều khiển".into(),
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
        let _ = self.control_out_tx.send(ControlMessage::Disconnect {
            reason: "Chủ máy đã đóng ứng dụng MinViewer".into(),
        });
    }

    pub fn stop_now(&self) {
        let _ = self.stop_tx.send(true);
    }
}

/// Khởi chạy toàn bộ đường ống truyền tải cho một phiên Host vừa xác thực thành công.
/// Gọi `on_registered` đồng bộ trước khi phát `HostSessionStarted` và trước khi khởi chạy task theo dõi đóng phiên.
pub fn spawn_verified_host_session(
    events_tx: broadcast::Sender<AppEvent>,
    verified: VerifiedHostSession,
    initial_permissions: HostPermissions,
    preferred_codec: VideoCodec,
    on_registered: impl FnOnce(Arc<ActiveHostSessionHandle>),
    on_closed: impl FnOnce(String) + Send + 'static,
) -> Arc<ActiveHostSessionHandle> {
    let session_id = uuid::Uuid::new_v4().to_string();
    let started_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let info = IncomingHostSessionInfo {
        session_id: session_id.clone(),
        viewer_name: verified.viewer_name.clone(),
        viewer_partner_id: verified.viewer_partner_id.clone(),
        session_fingerprint: verified.session_fingerprint.clone(),
        mode: verified.mode,
        started_unix_ms,
        paused_screen: false,
        permissions: initial_permissions,
    };

    let permissions = Arc::new(RwLock::new(initial_permissions));
    let paused_screen = Arc::new(AtomicBool::new(false));
    let audio_muted_by_viewer = Arc::new(AtomicBool::new(false));
    let audio_capture_active = Arc::new(AtomicBool::new(initial_permissions.allow_audio));
    let (stop_tx, stop_rx) = watch::channel(false);
    let (chat_out_tx, mut chat_out_rx) = mpsc::unbounded_channel::<ChatPacket>();
    let (control_out_tx, mut control_out_rx) = mpsc::unbounded_channel::<ControlMessage>();
    let (cap_cmd_tx, cap_cmd_rx) = std::sync::mpsc::channel::<CaptureCtrlCmd>();
    let (monitors_tx, monitors_rx) = watch::channel::<Vec<MonitorDescriptor>>(list_system_monitors());

    let handle = Arc::new(ActiveHostSessionHandle {
        info: RwLock::new(info.clone()),
        permissions: permissions.clone(),
        audio_capture_active: audio_capture_active.clone(),
        audio_muted_by_viewer: audio_muted_by_viewer.clone(),
        paused_screen: paused_screen.clone(),
        cap_cmd_tx: cap_cmd_tx.clone(),
        chat_out_tx,
        control_out_tx: control_out_tx.clone(),
        stop_tx: stop_tx.clone(),
    });

    // Đăng ký vào bản đồ phiên Host TRƯỚC khi phát sự kiện hoặc spawn task đóng phiên (chống race)
    on_registered(handle.clone());
    let _ = events_tx.send(AppEvent::HostSessionStarted(info));

    let conn = verified.connection;
    let mut ctrl_send = verified.control_send;
    let mut ctrl_recv = verified.control_recv;
    let session_epoch = Instant::now();
    let last_ping_seq = Arc::new(AtomicU64::new(0));
    let last_ping_sent_us = Arc::new(AtomicU64::new(0));

    // 1. Luồng chuyển tiếp ControlMessage từ Host -> Viewer + Ping đo RTT đơn điệu phục vụ ABR
    {
        let mut stop_w = stop_rx.clone();
        let ping_seq_store = last_ping_seq.clone();
        let ping_ts_store = last_ping_sent_us.clone();
        tokio::spawn(async move {
            let mut rtt_ping_ticker = tokio::time::interval(Duration::from_millis(2000));
            let mut host_ping_seq = 0u64;
            loop {
                tokio::select! {
                    Some(msg) = control_out_rx.recv() => {
                        if write_framed(&mut ctrl_send, &msg).await.is_err() {
                            break;
                        }
                    }
                    _ = rtt_ping_ticker.tick() => {
                        host_ping_seq += 1;
                        let now_us = session_epoch.elapsed().as_micros() as u64;
                        ping_seq_store.store(host_ping_seq, Ordering::Relaxed);
                        ping_ts_store.store(now_us, Ordering::Relaxed);
                        if write_framed(&mut ctrl_send, &ControlMessage::Ping { seq: host_ping_seq, sent_us: now_us }).await.is_err() {
                            break;
                        }
                    }
                    _ = stop_w.changed() => break,
                }
            }
        });
    }

    // 2. Luồng đọc ControlMessage từ Viewer -> Host
    {
        let cap_tx = cap_cmd_tx;
        let ctrl_out = control_out_tx.clone();
        let muted_flag = audio_muted_by_viewer.clone();
        let aud_active_flag = audio_capture_active.clone();
        let paused_ctrl = paused_screen.clone();
        let perms_ctrl = permissions.clone();
        let ping_seq_check = last_ping_seq;
        let ping_ts_check = last_ping_sent_us;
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
                            ControlMessage::SelectMonitor { monitor_index } => {
                                let _ = cap_tx.send(CaptureCtrlCmd::SelectMonitor(monitor_index));
                            }
                            ControlMessage::SetQuality { preset, target_fps } => {
                                let _ = cap_tx.send(CaptureCtrlCmd::SetQuality { preset, target_fps });
                            }
                            ControlMessage::SetCodec { codec } => {
                                let _ = cap_tx.send(CaptureCtrlCmd::SetCodec(codec));
                            }
                            ControlMessage::RequestKeyframe => {
                                let _ = cap_tx.send(CaptureCtrlCmd::ForceKeyframe);
                            }
                            ControlMessage::SetAudioMuted { muted } => {
                                muted_flag.store(muted, Ordering::Relaxed);
                                let active = perms_ctrl.read().allow_audio
                                    && !muted
                                    && !paused_ctrl.load(Ordering::Relaxed);
                                aud_active_flag.store(active, Ordering::Relaxed);
                            }
                            ControlMessage::Ping { seq, sent_us } => {
                                let _ = ctrl_out.send(ControlMessage::Pong { seq, sent_us });
                            }
                            ControlMessage::Pong { seq, .. } => {
                                if seq > 0 && seq == ping_seq_check.load(Ordering::Relaxed) {
                                    let sent_us = ping_ts_check.load(Ordering::Relaxed);
                                    let now_us = session_epoch.elapsed().as_micros() as u64;
                                    let rtt_ms = ((now_us.saturating_sub(sent_us)) / 1000).clamp(1, 5000) as u32;
                                    let _ = cap_tx.send(CaptureCtrlCmd::ReportRtt(rtt_ms));
                                }
                            }
                            ControlMessage::Disconnect { .. } => {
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

    // 3. Nếu chế độ có xem màn hình, mở luồng Video & Audio & Con trỏ 60 FPS + Giám sát cắm/rút màn hình
    if verified.mode != SessionMode::FileTransferOnly {
        let conn_vid = conn.clone();
        let ctrl_out_vid = control_out_tx.clone();
        let paused_flag = paused_screen.clone();
        let stop_vid = stop_rx.clone();

        tokio::spawn(async move {
            let Ok(mut video_send) = conn_vid.open_uni().await else {
                return;
            };
            if video_send.write_u8(StreamKind::Video as u8).await.is_err() {
                return;
            }

            let (frame_tx, mut frame_rx) = mpsc::channel::<Vec<u8>>(3);
            let conn_dgram = conn_vid.clone();
            let stop_vid_cap = stop_vid.clone();

            std::thread::Builder::new()
                .name("mv-host-capture".into())
                .spawn(move || {
                    let _ = sync_current_thread_desktop();
                    let Ok(mut capturer) = create_platform_capturer() else {
                        warn!("Không thể khởi tạo bộ chụp màn hình trên Host");
                        return;
                    };
                    let mut encoder =
                        UnifiedVideoEncoder::new(preferred_codec, QualityPreset::Balanced);
                    let mut uac_agent = BlockingAgentClient::new();
                    let mut last_reported_secure: (bool, bool) = (false, true);
                    let mut last_monitor_check = Instant::now();

                    while !*stop_vid_cap.borrow() && !frame_tx.is_closed() {
                        let tick_start = Instant::now();

                        if last_monitor_check.elapsed() >= Duration::from_millis(2500) {
                            last_monitor_check = Instant::now();
                            let fresh = list_system_monitors();
                            if fresh != capturer.monitors() {
                                if let Ok(updated) = capturer.refresh_monitors() {
                                    let _ = monitors_tx.send(updated.clone());
                                    let _ = uac_agent.request(&AgentIpcRequest::RefreshMonitors);
                                    let _ = ctrl_out_vid.send(ControlMessage::MonitorsChanged {
                                        monitors: updated,
                                    });
                                    capturer.invalidate_frame_cache();
                                    encoder.request_keyframe();
                                }
                            }
                        }

                        while let Ok(cmd) = cap_cmd_rx.try_recv() {
                            match cmd {
                                CaptureCtrlCmd::SelectMonitor(m) => {
                                    let _ = capturer.select_monitor(m);
                                    let _ = uac_agent.request(&AgentIpcRequest::SelectMonitor(m));
                                    capturer.invalidate_frame_cache();
                                    encoder.request_keyframe();
                                }
                                CaptureCtrlCmd::SetQuality { preset, target_fps } => {
                                    encoder.set_quality(preset, target_fps);
                                    capturer.invalidate_frame_cache();
                                }
                                CaptureCtrlCmd::SetCodec(codec) => {
                                    encoder.set_preferred_codec(codec);
                                    capturer.invalidate_frame_cache();
                                }
                                CaptureCtrlCmd::ReportRtt(rtt_ms) => {
                                    let _ = encoder.report_network_rtt(rtt_ms);
                                }
                                CaptureCtrlCmd::ForceKeyframe => {
                                    capturer.invalidate_frame_cache();
                                    encoder.request_keyframe();
                                }
                            }
                        }

                        if paused_flag.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(50));
                            continue;
                        }

                        let (on_secure, thread_desktop_ok) = sync_current_thread_desktop();

                        if on_secure != last_reported_secure.0 {
                            let returning_to_normal = last_reported_secure.0 && !on_secure;
                            capturer.invalidate_frame_cache();
                            encoder.request_keyframe();
                            if returning_to_normal {
                                let _ = capturer.refresh_monitors();
                                last_reported_secure = (false, true);
                                let _ = ctrl_out_vid.send(ControlMessage::SecureDesktopStatus {
                                    on_uac_or_lock_screen: false,
                                    capturable: true,
                                });
                            } else {
                                let mut capturable = thread_desktop_ok;
                                if !capturable {
                                    if let Some(AgentIpcResponse::Pong {
                                        accessible: agent_ok,
                                        ..
                                    }) = uac_agent.request(&AgentIpcRequest::Ping)
                                    {
                                        capturable = agent_ok;
                                    }
                                }
                                last_reported_secure = (true, capturable);
                                let _ = ctrl_out_vid.send(ControlMessage::SecureDesktopStatus {
                                    on_uac_or_lock_screen: true,
                                    capturable,
                                });
                            }
                        }

                        if on_secure && !thread_desktop_ok {
                            if frame_tx.capacity() > 0 {
                                if let Some(AgentIpcResponse::CapturedFrame {
                                    width,
                                    height,
                                    stride,
                                    monitor_index,
                                    has_changes,
                                    bgra,
                                    bgra_lz4: _,
                                    cursor_x_norm,
                                    cursor_y_norm,
                                    cursor_visible,
                                    cursor_shape_hash,
                                    cursor_new_shape,
                                }) = uac_agent.request(&AgentIpcRequest::CaptureFrame)
                                {
                                    if last_reported_secure != (true, true) {
                                        last_reported_secure = (true, true);
                                        let _ =
                                            ctrl_out_vid.send(ControlMessage::SecureDesktopStatus {
                                                on_uac_or_lock_screen: true,
                                                capturable: true,
                                            });
                                    }
                                    if let Some(shape) = cursor_new_shape {
                                        let _ =
                                            ctrl_out_vid.send(ControlMessage::CursorShape(shape));
                                    }
                                    let dgram = RealtimeDatagram::CursorPosition {
                                        x_norm: cursor_x_norm,
                                        y_norm: cursor_y_norm,
                                        visible: cursor_visible,
                                        shape_hash: cursor_shape_hash,
                                    };
                                    if let Ok(raw) = postcard::to_allocvec(&dgram) {
                                        let _ = conn_dgram.send_datagram(Bytes::from(raw));
                                    }
                                    if has_changes && !bgra.is_empty() {
                                        let now_us = SystemTime::now()
                                            .duration_since(UNIX_EPOCH)
                                            .unwrap_or_default()
                                            .as_micros() as u64;
                                        if let Ok(Some(pkt)) = encoder.encode_bgra_frame(
                                            &bgra,
                                            width,
                                            height,
                                            stride,
                                            monitor_index,
                                            now_us,
                                        ) {
                                            if let Ok(framed) = encode_framed(&pkt) {
                                                let _ = frame_tx.try_send(framed);
                                            }
                                        }
                                    }
                                }
                            }
                        } else {
                            if let Some(cur) = capturer.capture_cursor() {
                                if let Some(shape) = cur.new_shape {
                                    let _ = ctrl_out_vid.send(ControlMessage::CursorShape(shape));
                                }
                                let dgram = RealtimeDatagram::CursorPosition {
                                    x_norm: cur.x_norm,
                                    y_norm: cur.y_norm,
                                    visible: cur.visible,
                                    shape_hash: cur.shape_hash,
                                };
                                if let Ok(raw) = postcard::to_allocvec(&dgram) {
                                    let _ = conn_dgram.send_datagram(Bytes::from(raw));
                                }
                            }

                            if frame_tx.capacity() > 0 {
                                if let Ok(frame) = capturer.capture_next_frame() {
                                    if frame.has_changes {
                                        if let Ok(Some(pkt)) = encoder.encode_bgra_frame(
                                            frame.bgra,
                                            frame.width,
                                            frame.height,
                                            frame.stride,
                                            frame.monitor_index,
                                            frame.capture_ts_us,
                                        ) {
                                            if let Ok(framed) = encode_framed(&pkt) {
                                                let _ = frame_tx.try_send(framed);
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        let target_fps = encoder.current_tuning().target_fps.clamp(10, 60) as u64;
                        let frame_budget = Duration::from_micros(1_000_000 / target_fps);
                        if let Some(rem) = frame_budget.checked_sub(tick_start.elapsed()) {
                            std::thread::sleep(rem);
                        }
                    }
                })
                .ok();

            let mut stop_vid_out = stop_vid;
            loop {
                tokio::select! {
                    maybe_pkt = frame_rx.recv() => {
                        let Some(framed_pkt) = maybe_pkt else { break; };
                        if video_send.write_all(&framed_pkt).await.is_err() {
                            break;
                        }
                    }
                    _ = stop_vid_out.changed() => break,
                }
            }
        });

        // 4. Luồng thu phát Âm thanh hệ thống WASAPI Loopback
        let conn_aud = conn.clone();
        let perms_aud = permissions.clone();
        let muted_aud = audio_muted_by_viewer;
        let paused_aud = paused_screen.clone();
        let mut stop_aud = stop_rx.clone();
        let mut audio_rx = spawn_system_audio_loopback(stop_rx.clone(), audio_capture_active);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    Some(aud_pkt) = audio_rx.recv() => {
                        if !perms_aud.read().allow_audio
                            || muted_aud.load(Ordering::Relaxed)
                            || paused_aud.load(Ordering::Relaxed)
                        {
                            continue;
                        }
                        let dgram = RealtimeDatagram::AudioPacket(aud_pkt);
                        if let Ok(raw) = postcard::to_allocvec(&dgram) {
                            let _ = conn_aud.send_datagram(Bytes::from(raw));
                        }
                    }
                    _ = stop_aud.changed() => break,
                }
            }
        });
    }

    // 5. Luồng mở kênh Chat, Clipboard & nhận luồng từ Viewer
    {
        let conn_streams = conn.clone();
        let perms_streams = permissions.clone();
        let paused_streams = paused_screen.clone();
        let ev_streams = events_tx;
        let sid_streams = session_id;
        let mode = verified.mode;
        let stop_sender = stop_tx.clone();
        let mut stop_main = stop_rx;

        tokio::spawn(async move {
            let conn_chat_out = conn_streams.clone();
            let mut stop_chat_out = stop_main.clone();
            tokio::spawn(async move {
                if let Ok(mut chat_uni) = conn_chat_out.open_uni().await {
                    if chat_uni.write_u8(StreamKind::Chat as u8).await.is_ok() {
                        loop {
                            tokio::select! {
                                Some(pkt) = chat_out_rx.recv() => {
                                    if write_framed(&mut chat_uni, &pkt).await.is_err() {
                                        break;
                                    }
                                }
                                _ = stop_chat_out.changed() => break,
                            }
                        }
                    }
                }
            });

            let shared_cb = Arc::new(SyncMutex::new(ClipboardBridge::new()));
            // Chỉ đồng bộ Clipboard chiều gửi khi ở chế độ RemoteControl (tuyệt đối không rò rỉ ở ViewOnly / FileTransferOnly)
            if mode == SessionMode::RemoteControl {
                let conn_cb_out = conn_streams.clone();
                let perms_cb_out = perms_streams.clone();
                let paused_cb_out = paused_streams.clone();
                let shared_cb_out = shared_cb.clone();
                let mut stop_cb = stop_main.clone();
                tokio::spawn(async move {
                    let Ok(mut cb_uni) = conn_cb_out.open_uni().await else {
                        return;
                    };
                    if cb_uni.write_u8(StreamKind::Clipboard as u8).await.is_err() {
                        return;
                    }
                    let mut ticker = tokio::time::interval(Duration::from_millis(650));
                    // Bỏ qua tick đầu tiên tại t=0 để không bao giờ phát đột ngột lúc vừa kết nối
                    ticker.tick().await;
                    loop {
                        tokio::select! {
                            _ = ticker.tick() => {
                                if !perms_cb_out.read().allow_clipboard
                                    || paused_cb_out.load(Ordering::Relaxed)
                                {
                                    continue;
                                }
                                let cb_ref = shared_cb_out.clone();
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

            let conn_bi = conn_streams.clone();
            let perms_bi = perms_streams.clone();
            let paused_bi = paused_streams.clone();
            let ev_bi = ev_streams.clone();
            let sid_bi = sid_streams.clone();
            let shared_cb_in = shared_cb.clone();
            let file_stream_sem = Arc::new(Semaphore::new(MAX_CONCURRENT_FILE_STREAMS));

            let bi_loop = tokio::spawn(async move {
                while let Ok((mut send, mut recv)) = conn_bi.accept_bi().await {
                    let Ok(kind_b) = recv.read_u8().await else {
                        continue;
                    };
                    if let Some(StreamKind::FileTransfer) = StreamKind::from_byte(kind_b) {
                        // Chế độ ViewOnly tuyệt đối không được phép duyệt/tải/xóa tệp!
                        if mode == SessionMode::ViewOnly {
                            let _ = write_framed(
                                &mut send,
                                &mv_protocol::FileRpcResponse::Error {
                                    transfer_id: None,
                                    error: "Phiên ở chế độ Chỉ xem (ViewOnly) không được phép truyền tệp"
                                        .into(),
                                },
                            )
                            .await;
                            continue;
                        }
                        let Ok(permit) = file_stream_sem.clone().try_acquire_owned() else {
                            continue;
                        };
                        let perms_c = perms_bi.clone();
                        let paused_c = paused_bi.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            let mut ft_server = FileTransferServer::new();
                            while let Ok(req) = read_framed(&mut recv).await {
                                let allow = perms_c.read().allow_file_transfer
                                    && !paused_c.load(Ordering::Relaxed);
                                let resp = ft_server.handle_request(req, allow).await;
                                if write_framed(&mut send, &resp).await.is_err() {
                                    break;
                                }
                            }
                        });
                    }
                }
            });

            let conn_uni = conn_streams.clone();
            let perms_uni = perms_streams.clone();
            let paused_uni = paused_streams.clone();
            let ev_uni = ev_streams.clone();
            let sid_uni = sid_streams.clone();
            let input_stream_active = Arc::new(AtomicBool::new(false));
            let chat_stream_active = Arc::new(AtomicBool::new(false));
            let cb_stream_active = Arc::new(AtomicBool::new(false));

            let uni_loop = tokio::spawn(async move {
                while let Ok(mut recv) = conn_uni.accept_uni().await {
                    let Ok(kind_b) = recv.read_u8().await else {
                        continue;
                    };
                    let perms_c = perms_uni.clone();
                    let paused_c = paused_uni.clone();
                    let ev_c = ev_uni.clone();
                    let sid_c = sid_uni.clone();
                    let cb_c = shared_cb_in.clone();
                    let mut mon_rx = monitors_rx.clone();

                    match StreamKind::from_byte(kind_b) {
                        Some(StreamKind::Input) if mode == SessionMode::RemoteControl => {
                            if input_stream_active.swap(true, Ordering::SeqCst) {
                                continue;
                            }
                            let active_guard_flag = input_stream_active.clone();
                            tokio::spawn(async move {
                                let initial_mons = mon_rx.borrow_and_update().clone();
                                // Chạy InputInjector trên luồng OS riêng biệt để SetThreadDesktop KHÔNG làm đổi desktop của luồng Tokio worker
                                let (local_tx, local_rx) = std::sync::mpsc::channel::<LocalInputCmd>();
                                let _ = std::thread::Builder::new()
                                    .name("mv-host-input".into())
                                    .spawn(move || {
                                        let mut injector = create_platform_injector(initial_mons);
                                        while let Ok(cmd) = local_rx.recv() {
                                            match cmd {
                                                LocalInputCmd::Event(ev) => {
                                                    let _ = injector.apply_event(&ev);
                                                }
                                                LocalInputCmd::UpdateMonitors(mons) => {
                                                    injector.update_monitors(mons);
                                                }
                                                LocalInputCmd::ReleaseAll => {
                                                    injector.release_all_pressed_keys();
                                                }
                                            }
                                        }
                                        injector.release_all_pressed_keys();
                                    });

                                let mut agent_client = ElevatedAgentClient::try_connect().await;
                                let mut last_agent_attempt = Instant::now();

                                while let Ok(ev) = read_framed::<_, InputEvent>(&mut recv).await {
                                    if mon_rx.has_changed().unwrap_or(false) {
                                        let latest_mons = mon_rx.borrow_and_update().clone();
                                        let _ = local_tx.send(LocalInputCmd::UpdateMonitors(latest_mons));
                                        if let Some(ref mut client) = agent_client {
                                            let _ = client.call(&AgentIpcRequest::RefreshMonitors).await;
                                        }
                                    }

                                    if paused_c.load(Ordering::Relaxed) {
                                        continue;
                                    }
                                    let cur_perms = *perms_c.read();
                                    if !cur_perms.allow_input {
                                        continue;
                                    }
                                    if matches!(ev, InputEvent::SpecialAction(_))
                                        && !cur_perms.allow_system_actions
                                    {
                                        continue;
                                    }

                                    let mut handled_by_agent = false;
                                    if agent_client.is_none()
                                        && last_agent_attempt.elapsed() >= AGENT_INPUT_RETRY_COOLDOWN
                                    {
                                        last_agent_attempt = Instant::now();
                                        agent_client = ElevatedAgentClient::try_connect().await;
                                    }
                                    if let Some(ref mut client) = agent_client {
                                        match client
                                            .call(&AgentIpcRequest::InjectInput(ev.clone()))
                                            .await
                                        {
                                            Ok(AgentIpcResponse::Ack) => {
                                                handled_by_agent = true;
                                            }
                                            Err(_) => {
                                                agent_client = None;
                                                last_agent_attempt = Instant::now();
                                            }
                                            _ => {}
                                        }
                                    }
                                    if !handled_by_agent {
                                        let _ = local_tx.send(LocalInputCmd::Event(ev));
                                    }
                                }
                                if let Some(ref mut client) = agent_client {
                                    let _ = client.call(&AgentIpcRequest::ReleaseModifiers).await;
                                }
                                let _ = local_tx.send(LocalInputCmd::ReleaseAll);
                                active_guard_flag.store(false, Ordering::SeqCst);
                            });
                        }
                        Some(StreamKind::Chat) => {
                            if chat_stream_active.swap(true, Ordering::SeqCst) {
                                continue;
                            }
                            let flag = chat_stream_active.clone();
                            tokio::spawn(async move {
                                while let Ok(pkt) = read_framed::<_, ChatPacket>(&mut recv).await {
                                    let _ = ev_c.send(AppEvent::ChatIncoming {
                                        session_id: sid_c.clone(),
                                        packet: pkt,
                                    });
                                }
                                flag.store(false, Ordering::SeqCst);
                            });
                        }
                        Some(StreamKind::Clipboard) if mode == SessionMode::RemoteControl => {
                            if cb_stream_active.swap(true, Ordering::SeqCst) {
                                continue;
                            }
                            let flag = cb_stream_active.clone();
                            tokio::spawn(async move {
                                while let Ok(pkt) =
                                    read_framed::<_, ClipboardPacket>(&mut recv).await
                                {
                                    if perms_c.read().allow_clipboard
                                        && !paused_c.load(Ordering::Relaxed)
                                    {
                                        let cb_apply = cb_c.clone();
                                        let _ = tokio::task::spawn_blocking(move || {
                                            cb_apply.lock().apply_remote_packet(pkt);
                                        })
                                        .await;
                                    }
                                }
                                flag.store(false, Ordering::SeqCst);
                            });
                        }
                        _ => {}
                    }
                }
            });

            tokio::select! {
                _ = conn_streams.closed() => {
                    let _ = stop_sender.send(true);
                }
                _ = stop_main.changed() => {
                    conn_streams.close(0u32.into(), b"host-closed");
                }
            }

            bi_loop.abort();
            uni_loop.abort();
            info!(session_id = %sid_bi, "Phiên điều khiển phía Host đã kết thúc");
            let _ = ev_bi.send(AppEvent::HostSessionEnded(sid_bi.clone()));
            on_closed(sid_bi);
        });
    }

    handle
}
