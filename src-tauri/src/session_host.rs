use bytes::Bytes;
use parking_lot::{Mutex as SyncMutex, RwLock};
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
use mv_transfer::{ClipboardBridge, FileTransferServer, SharedTransferLimits};
use serde::Serialize;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, watch, Mutex};
use tracing::{info, warn};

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

/// Quản lý một phiên đang được điều khiển phía Máy chủ (Host)
pub struct ActiveHostSessionHandle {
    pub info: RwLock<IncomingHostSessionInfo>,
    permissions: Arc<RwLock<HostPermissions>>,
    audio_capture_active: Arc<AtomicBool>,
    audio_muted_by_viewer: Arc<AtomicBool>,
    paused_screen: Arc<AtomicBool>,
    chat_out_tx: mpsc::UnboundedSender<ChatPacket>,
    control_out_tx: mpsc::UnboundedSender<ControlMessage>,
    stop_tx: watch::Sender<bool>,
}

impl ActiveHostSessionHandle {
    pub fn set_permissions(&self, perms: HostPermissions) -> IncomingHostSessionInfo {
        *self.permissions.write() = perms;
        let updated_info = {
            let mut info = self.info.write();
            info.permissions = perms;
            info.clone()
        };
        let should_capture_audio =
            perms.allow_audio && !self.audio_muted_by_viewer.load(Ordering::Relaxed);
        self.audio_capture_active
            .store(should_capture_audio, Ordering::Relaxed);
        let _ = self
            .control_out_tx
            .send(ControlMessage::PermissionsUpdated { permissions: perms });
        updated_info
    }

    pub fn set_paused_screen(&self, paused: bool) {
        self.paused_screen.store(paused, Ordering::SeqCst);
        self.info.write().paused_screen = paused;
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
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            let _ = stop_tx.send(true);
        });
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

/// Khởi chạy toàn bộ đường ống truyền tải cho một phiên Host vừa xác thực thành công
pub fn spawn_verified_host_session(
    app: AppHandle,
    verified: VerifiedHostSession,
    initial_permissions: HostPermissions,
    preferred_codec: VideoCodec,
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
        chat_out_tx,
        control_out_tx: control_out_tx.clone(),
        stop_tx: stop_tx.clone(),
    });

    let _ = app.emit("host:session-started", &info);

    let conn = verified.connection;
    let ctrl_send = Arc::new(Mutex::new(verified.control_send));
    let mut ctrl_recv = verified.control_recv;

    // 1. Luồng chuyển tiếp ControlMessage từ Host -> Viewer + Ping đo RTT phục vụ ABR
    {
        let ctrl_send_writer = ctrl_send.clone();
        let mut stop_w = stop_rx.clone();
        tokio::spawn(async move {
            let mut rtt_ping_ticker = tokio::time::interval(Duration::from_millis(2000));
            let mut host_ping_seq = 0u64;
            loop {
                tokio::select! {
                    Some(msg) = control_out_rx.recv() => {
                        let mut guard = ctrl_send_writer.lock().await;
                        if write_framed(&mut *guard, &msg).await.is_err() {
                            break;
                        }
                    }
                    _ = rtt_ping_ticker.tick() => {
                        host_ping_seq += 1;
                        let now_us = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_micros() as u64;
                        let mut guard = ctrl_send_writer.lock().await;
                        if write_framed(&mut *guard, &ControlMessage::Ping { seq: host_ping_seq, sent_us: now_us }).await.is_err() {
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
        let cap_tx = cap_cmd_tx.clone();
        let ctrl_out = control_out_tx.clone();
        let muted_flag = audio_muted_by_viewer.clone();
        let aud_active_flag = audio_capture_active.clone();
        let perms_ctrl = permissions.clone();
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
                                let active = perms_ctrl.read().allow_audio && !muted;
                                aud_active_flag.store(active, Ordering::Relaxed);
                            }
                            ControlMessage::Ping { seq, sent_us } => {
                                let _ = ctrl_out.send(ControlMessage::Pong { seq, sent_us });
                            }
                            ControlMessage::Pong { sent_us, .. } => {
                                let now_us = SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_micros() as u64;
                                let rtt_ms = ((now_us.saturating_sub(sent_us)) / 1000).max(1) as u32;
                                let _ = cap_tx.send(CaptureCtrlCmd::ReportRtt(rtt_ms));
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
                    let mut last_secure_state = false;
                    let mut last_monitor_check = Instant::now();
                    let mut force_emit_once = true;
                    let mut last_sent_cursor: Option<(f32, f32, bool, u64, Instant)> = None;

                    let mut maybe_send_cursor = |x_norm: f32, y_norm: f32, visible: bool, shape_hash: u64| {
                        let now = Instant::now();
                        let should_send = match last_sent_cursor {
                            None => true,
                            Some((lx, ly, lv, lh, lt)) => {
                                (x_norm - lx).abs() > 1e-4
                                    || (y_norm - ly).abs() > 1e-4
                                    || visible != lv
                                    || shape_hash != lh
                                    || now.duration_since(lt) >= Duration::from_secs(2)
                            }
                        };
                        if should_send {
                            last_sent_cursor = Some((x_norm, y_norm, visible, shape_hash, now));
                            let dgram = RealtimeDatagram::CursorPosition {
                                x_norm,
                                y_norm,
                                visible,
                                shape_hash,
                            };
                            if let Ok(raw) = postcard::to_allocvec(&dgram) {
                                let _ = conn_dgram.send_datagram(Bytes::from(raw));
                            }
                        }
                    };

                    while !*stop_vid.borrow() {
                        let tick_start = Instant::now();

                        // Tự động phát hiện cắm/rút màn hình phụ hoặc đổi độ phân giải mỗi 2.5 giây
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
                                    force_emit_once = true;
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
                                    force_emit_once = true;
                                }
                                CaptureCtrlCmd::SetQuality { preset, target_fps } => {
                                    encoder.set_quality(preset, target_fps);
                                    capturer.invalidate_frame_cache();
                                    encoder.request_keyframe();
                                    force_emit_once = true;
                                }
                                CaptureCtrlCmd::SetCodec(codec) => {
                                    encoder.set_preferred_codec(codec);
                                    capturer.invalidate_frame_cache();
                                    encoder.request_keyframe();
                                    force_emit_once = true;
                                }
                                CaptureCtrlCmd::ReportRtt(rtt_ms) => {
                                    let _ = encoder.report_network_rtt(rtt_ms);
                                }
                                CaptureCtrlCmd::ForceKeyframe => {
                                    capturer.invalidate_frame_cache();
                                    encoder.request_keyframe();
                                    force_emit_once = true;
                                }
                            }
                        }

                        if paused_flag.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(50));
                            continue;
                        }

                        let (on_secure, thread_desktop_ok) = sync_current_thread_desktop();
                        let mut accessible = thread_desktop_ok;

                        if on_secure != last_secure_state {
                            let returning_to_normal = last_secure_state && !on_secure;
                            last_secure_state = on_secure;
                            encoder.request_keyframe();
                            if returning_to_normal {
                                let _ = capturer.refresh_monitors();
                            } else if on_secure && !thread_desktop_ok {
                                if let Some(AgentIpcResponse::Pong {
                                    accessible: agent_ok,
                                    ..
                                }) = uac_agent.request(&AgentIpcRequest::Ping)
                                {
                                    accessible = agent_ok;
                                }
                            }
                            let _ = ctrl_out_vid.send(ControlMessage::SecureDesktopStatus {
                                on_uac_or_lock_screen: on_secure,
                                capturable: accessible,
                            });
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
                                    if !accessible {
                                        let _ =
                                            ctrl_out_vid.send(ControlMessage::SecureDesktopStatus {
                                                on_uac_or_lock_screen: true,
                                                capturable: true,
                                            });
                                    }
                                    if let Some(shape) = cursor_new_shape {
                                        let _ = ctrl_out_vid.send(ControlMessage::CursorShape(shape));
                                    }
                                    maybe_send_cursor(
                                        cursor_x_norm,
                                        cursor_y_norm,
                                        cursor_visible,
                                        cursor_shape_hash,
                                    );
                                    if (has_changes || force_emit_once) && !bgra.is_empty() {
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
                                                force_emit_once = false;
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
                                maybe_send_cursor(
                                    cur.x_norm,
                                    cur.y_norm,
                                    cur.visible,
                                    cur.shape_hash,
                                );
                            }

                            if frame_tx.capacity() > 0 {
                                if let Ok(frame) = capturer.capture_next_frame() {
                                    if frame.has_changes || force_emit_once {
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
                                                force_emit_once = false;
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        let target_fps = encoder.current_tuning().target_fps.max(15) as u64;
                        let frame_budget = Duration::from_micros(1_000_000 / target_fps);
                        if let Some(rem) = frame_budget.checked_sub(tick_start.elapsed()) {
                            std::thread::sleep(rem);
                        }
                    }
                })
                .ok();

            while let Some(framed_pkt) = frame_rx.recv().await {
                if video_send.write_all(&framed_pkt).await.is_err() {
                    break;
                }
            }
        });

        // 4. Luồng thu phát Âm thanh hệ thống WASAPI Loopback
        let conn_aud = conn.clone();
        let perms_aud = permissions.clone();
        let muted_aud = audio_muted_by_viewer;
        let mut stop_aud = stop_rx.clone();
        let mut audio_rx = spawn_system_audio_loopback(stop_rx.clone(), audio_capture_active);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    Some(aud_pkt) = audio_rx.recv() => {
                        if !perms_aud.read().allow_audio || muted_aud.load(Ordering::Relaxed) {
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

    // 5. Luồng mở kênh Chat, Clipboard (chạy trên spawn_blocking không chặn Tokio) & nhận luồng từ Viewer
    {
        let conn_streams = conn.clone();
        let perms_streams = permissions.clone();
        let app_streams = app.clone();
        let sid_streams = session_id.clone();
        let mode = verified.mode;
        let stop_sender = stop_tx.clone();
        let mut stop_main = stop_rx.clone();

        tokio::spawn(async move {
            let conn_chat_out = conn_streams.clone();
            tokio::spawn(async move {
                if let Ok(mut chat_uni) = conn_chat_out.open_uni().await {
                    if chat_uni.write_u8(StreamKind::Chat as u8).await.is_ok() {
                        while let Some(pkt) = chat_out_rx.recv().await {
                            if write_framed(&mut chat_uni, &pkt).await.is_err() {
                                break;
                            }
                        }
                    }
                }
            });

            let conn_cb_out = conn_streams.clone();
            let perms_cb_out = perms_streams.clone();
            let shared_cb = Arc::new(SyncMutex::new(ClipboardBridge::new()));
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
                loop {
                    tokio::select! {
                        _ = ticker.tick() => {
                            if !perms_cb_out.read().allow_clipboard {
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

            let conn_bi = conn_streams.clone();
            let perms_bi = perms_streams.clone();
            let app_bi = app_streams.clone();
            let sid_bi = sid_streams.clone();
            let shared_cb_in = shared_cb.clone();

            let transfer_limits = SharedTransferLimits::new();
            let bi_loop = tokio::spawn(async move {
                while let Ok((mut send, mut recv)) = conn_bi.accept_bi().await {
                    let Ok(kind_b) = recv.read_u8().await else {
                        continue;
                    };
                    let perms_c = perms_bi.clone();
                    let limits_c = transfer_limits.clone();
                    if let Some(StreamKind::FileTransfer) = StreamKind::from_byte(kind_b) {
                        tokio::spawn(async move {
                            let mut ft_server = FileTransferServer::with_shared_limits(limits_c);
                            while let Ok(req) = read_framed(&mut recv).await {
                                let allow = perms_c.read().allow_file_transfer;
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
            let app_uni = app_streams.clone();
            let sid_uni = sid_streams.clone();
            let uni_loop = tokio::spawn(async move {
                while let Ok(mut recv) = conn_uni.accept_uni().await {
                    let Ok(kind_b) = recv.read_u8().await else {
                        continue;
                    };
                    let perms_c = perms_uni.clone();
                    let app_c = app_uni.clone();
                    let sid_c = sid_uni.clone();
                    let cb_c = shared_cb_in.clone();
                    let mut mon_rx = monitors_rx.clone();

                    match StreamKind::from_byte(kind_b) {
                        Some(StreamKind::Input) if mode == SessionMode::RemoteControl => {
                            tokio::spawn(async move {
                                let initial_mons = mon_rx.borrow_and_update().clone();
                                let mut injector = create_platform_injector(initial_mons);
                                let mut agent_client = ElevatedAgentClient::try_connect().await;
                                let mut last_agent_retry = Instant::now();

                                while let Ok(ev) = read_framed::<_, InputEvent>(&mut recv).await {
                                    if mon_rx.has_changed().unwrap_or(false) {
                                        let latest_mons = mon_rx.borrow_and_update().clone();
                                        injector.update_monitors(latest_mons);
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
                                        && last_agent_retry.elapsed() >= Duration::from_secs(2)
                                    {
                                        last_agent_retry = Instant::now();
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
                                            }
                                            _ => {}
                                        }
                                    }
                                    if !handled_by_agent {
                                        let _ = injector.apply_event(&ev);
                                    }
                                }
                                if let Some(ref mut client) = agent_client {
                                    let _ = client.call(&AgentIpcRequest::ReleaseModifiers).await;
                                }
                                injector.release_all_pressed_keys();
                            });
                        }
                        Some(StreamKind::Chat) => {
                            tokio::spawn(async move {
                                while let Ok(pkt) = read_framed::<_, ChatPacket>(&mut recv).await {
                                    let _ = app_c.emit(
                                        "chat:incoming",
                                        serde_json::json!({
                                            "sessionId": sid_c,
                                            "fromHost": false,
                                            "packet": pkt,
                                        }),
                                    );
                                }
                            });
                        }
                        Some(StreamKind::Clipboard) => {
                            tokio::spawn(async move {
                                while let Ok(pkt) =
                                    read_framed::<_, ClipboardPacket>(&mut recv).await
                                {
                                    if perms_c.read().allow_clipboard {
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
            let _ = app_bi.emit("host:session-ended", &sid_bi);
            on_closed(sid_bi);
        });
    }

    handle
}
