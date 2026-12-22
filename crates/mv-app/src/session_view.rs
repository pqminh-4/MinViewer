//! Multi-window Pure Rust Iced 0.14 Remote Desktop Session Window (`RemoteSessionState`).
//!
//! Renders 100% opaque, color-accurate 60 FPS remote desktop video (`4:4:4` Dirty-Tiles / H.264)
//! with aspect-ratio-exact pointer/scroll/keyboard scancode forwarding, paired with a compact
//! frosted Telemetry Cyan floating HUD bar, 2-way Chat drawer, and BLAKE3 dual-pane File Manager.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke};
use iced::widget::{
    button, column, container, image as iced_image, progress_bar, row, scrollable, stack, text,
    text_input, Canvas, Space,
};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Padding, Point, Rectangle, Renderer,
    Size, Theme,
};
use mv_core::{
    ActiveViewerSessionHandle, CursorOverlaySnapshot, DirectoryListingDto,
    FileTransferProgressEvent, SessionTelemetry, ViewerSessionSummary,
};
use mv_protocol::{
    format_partner_id, ChatPacket, HostPermissions, MonitorDescriptor, MouseBtn,
    QualityPreset, RemoteFileEntry, SessionMode, SpecialSystemAction, VideoCodec,
};
use minstudio_ui::fonts::{MONO_BOLD, MONO_MEDIUM, UI_MEDIUM, UI_REGULAR, UI_SEMIBOLD};
use minstudio_ui::theme::{
    badge_pill_style, close_btn_style, ghost_btn_style, glass_elevated_style, glass_input_style,
    glass_progress_style, glass_scrollable_style, inset_box_style, primary_btn_style, StudioTheme,
};

pub const MAX_TRANSFER_QUEUE_ITEMS: usize = 50;

/// Zeroized-on-drop credentials kept in RAM solely to support one-click Reconnect inside an open session window.
pub struct ReconnectCredentials {
    pub partner_id: String,
    pub password: String,
    pub mode: SessionMode,
}

impl Drop for ReconnectCredentials {
    fn drop(&mut self) {
        unsafe {
            for b in self.password.as_bytes_mut() {
                std::ptr::write_volatile(b, 0);
            }
        }
        std::sync::atomic::compiler_fence(Ordering::SeqCst);
    }
}

#[derive(Debug, Clone)]
pub struct SessionChatEntry {
    pub id: String,
    pub sender: String,
    pub body: String,
    pub time_str: String,
    pub is_mine: bool,
}

#[derive(Debug, Clone)]
pub enum SessionMsg {
    PointerMoved(f32, f32),
    PointerButton(MouseBtn, bool, f32, f32),
    PointerWheel(i16, i16),
    SelectMonitor(Option<u8>),
    CycleQuality,
    ToggleCodec,
    RequestKeyframe,
    ToggleAudioMute,
    ToggleClipboardSync,
    ToggleFullscreen,
    SendSpecial(SpecialSystemAction),
    ReleaseModifiers,
    ToggleChat,
    ChatDraftChanged(String),
    SendChat,
    ToggleFileManager,
    NavLocalDir(String),
    NavLocalUp,
    NavRemoteDir(String),
    NavRemoteUp,
    RefreshFiles,
    SelectLocalEntry(Option<String>),
    SelectRemoteEntry(Option<String>),
    UploadSelected,
    PickAndUpload,
    DownloadSelected,
    NewFolderDraftChanged(String),
    CreateRemoteFolder,
    RenameDraftChanged(String),
    RenameSelectedRemote,
    DeleteSelectedRemote,
    CancelTransfer(String),
    ClearFinishedTransfers,
    Reconnect,
    Disconnect,
}

pub struct RemoteSessionState {
    pub session_id: String,
    pub summary: ViewerSessionSummary,
    pub handle: Arc<ActiveViewerSessionHandle>,
    pub reconnect_creds: Option<ReconnectCredentials>,

    // Video & Remote Cursor
    pub frame_gen: u64,
    pub frame_handle: Option<iced_image::Handle>,
    pub frame_w: u32,
    pub frame_h: u32,
    pub cursor: CursorOverlaySnapshot,

    // Session Status & Telemetry
    pub telemetry: SessionTelemetry,
    pub permissions: HostPermissions,
    pub monitors: Vec<MonitorDescriptor>,
    pub selected_monitor: Option<u8>,
    pub quality: QualityPreset,
    pub codec: VideoCodec,
    pub audio_muted: bool,
    pub clipboard_sync: bool,
    pub fullscreen: bool,
    pub host_paused: bool,
    pub secure_desktop: Option<(bool, bool)>,
    pub disconnected_reason: Option<String>,
    pub reconnecting: bool,

    // 2-Way Chat Drawer
    pub chat_open: bool,
    pub chat_messages: Vec<SessionChatEntry>,
    pub chat_draft: String,
    pub unread_chat: usize,
    pub peer_typing_until: Option<Instant>,

    // Dual-Pane BLAKE3 File Manager Drawer
    pub files_open: bool,
    pub local_path: String,
    pub local_parent: Option<String>,
    pub local_entries: Vec<RemoteFileEntry>,
    pub selected_local: Option<String>,
    pub remote_path: String,
    pub remote_parent: Option<String>,
    pub remote_entries: Vec<RemoteFileEntry>,
    pub selected_remote: Option<String>,
    pub new_folder_draft: String,
    pub rename_draft: String,
    pub files_status: Option<(String, bool)>,
    pub transfers: Vec<FileTransferProgressEvent>,
}

impl RemoteSessionState {
    pub fn new(
        summary: ViewerSessionSummary,
        handle: Arc<ActiveViewerSessionHandle>,
        reconnect_creds: Option<ReconnectCredentials>,
    ) -> Self {
        let sid = summary.session_id.clone();
        let monitors = summary.host_info.monitors.clone();
        let audio_muted = handle.is_audio_muted();
        let files_open = summary.mode == SessionMode::FileTransferOnly;
        Self {
            session_id: sid.clone(),
            summary,
            handle,
            reconnect_creds,
            frame_gen: 0,
            frame_handle: None,
            frame_w: 1920,
            frame_h: 1080,
            cursor: CursorOverlaySnapshot::default(),
            telemetry: SessionTelemetry {
                session_id: sid,
                fps: 0,
                kbps: 0,
                rtt_ms: 0,
                codec: "4:4:4".into(),
                frame_width: 0,
                frame_height: 0,
            },
            permissions: HostPermissions::default(),
            monitors,
            selected_monitor: None,
            quality: QualityPreset::Balanced,
            codec: VideoCodec::DirtyTilesJpeg,
            audio_muted,
            clipboard_sync: true,
            fullscreen: false,
            host_paused: false,
            secure_desktop: None,
            disconnected_reason: None,
            reconnecting: false,
            chat_open: false,
            chat_messages: Vec::new(),
            chat_draft: String::new(),
            unread_chat: 0,
            peer_typing_until: None,
            files_open,
            local_path: String::new(),
            local_parent: None,
            local_entries: Vec::new(),
            selected_local: None,
            remote_path: String::new(),
            remote_parent: None,
            remote_entries: Vec::new(),
            selected_remote: None,
            new_folder_draft: String::new(),
            rename_draft: String::new(),
            files_status: None,
            transfers: Vec::new(),
        }
    }

    pub fn refresh_frame_if_updated(&mut self) -> bool {
        let (gen, frame_opt) = self.handle.latest_frame();
        let (cursor, _shape) = self.handle.cursor_snapshot();
        self.cursor = cursor;
        if gen != self.frame_gen {
            if let Some(frame) = frame_opt {
                if frame.width > 0 && frame.height > 0 && !frame.rgba.is_empty() {
                    self.frame_gen = gen;
                    self.frame_w = frame.width;
                    self.frame_h = frame.height;
                    self.frame_handle = Some(iced_image::Handle::from_rgba(
                        frame.width,
                        frame.height,
                        frame.rgba.clone(),
                    ));
                    return true;
                }
            }
        }
        false
    }

    pub fn push_chat_packet(&mut self, pkt: ChatPacket) {
        match pkt {
            ChatPacket::TextMessage {
                id,
                sender_name,
                from_host,
                body,
                sent_unix_ms,
            } => {
                if self.chat_messages.iter().any(|m| m.id == id) {
                    return;
                }
                let time_str = format_hhmm(sent_unix_ms);
                self.chat_messages.push(SessionChatEntry {
                    id,
                    sender: sender_name,
                    body,
                    time_str,
                    is_mine: !from_host,
                });
                if from_host && !self.chat_open {
                    self.unread_chat = self.unread_chat.saturating_add(1);
                }
                if from_host {
                    self.peer_typing_until = None;
                }
            }
            ChatPacket::TypingState { is_typing } => {
                self.peer_typing_until = if is_typing {
                    Some(Instant::now() + Duration::from_secs(4))
                } else {
                    None
                };
            }
        }
    }

    pub fn update_transfer(&mut self, ev: FileTransferProgressEvent) {
        if let Some(existing) = self
            .transfers
            .iter_mut()
            .find(|t| t.transfer_id == ev.transfer_id)
        {
            *existing = ev;
        } else {
            self.transfers.insert(0, ev);
            if self.transfers.len() > MAX_TRANSFER_QUEUE_ITEMS {
                self.transfers.truncate(MAX_TRANSFER_QUEUE_ITEMS);
            }
        }
    }

    pub fn apply_local_listing(&mut self, dto: DirectoryListingDto) {
        self.local_path = dto.current_path;
        self.local_parent = dto.parent_path;
        self.local_entries = dto.entries;
        self.selected_local = None;
    }

    pub fn apply_remote_listing(&mut self, dto: DirectoryListingDto) {
        self.remote_path = dto.current_path;
        self.remote_parent = dto.parent_path;
        self.remote_entries = dto.entries;
        self.selected_remote = None;
    }

    pub fn window_title(&self) -> String {
        format!(
            "MinViewer — {} ({}) · {}ms",
            self.summary.host_info.hostname,
            format_partner_id(&self.summary.host_info.partner_id),
            self.telemetry.rtt_ms
        )
    }
}

/// Interactive transparent pointer/scroll/cursor overlay canvas aligned exactly to the remote video rect.
struct RemoteInputOverlay {
    frame_w: u32,
    frame_h: u32,
    cursor: CursorOverlaySnapshot,
    interactive: bool,
    accent: Color,
}

impl RemoteInputOverlay {
    fn video_rect(&self, bounds: Size) -> Rectangle {
        let fw = (self.frame_w.max(1)) as f32;
        let fh = (self.frame_h.max(1)) as f32;
        let bw = bounds.width.max(1.0);
        let bh = bounds.height.max(1.0);
        let scale = (bw / fw).min(bh / fh);
        let rw = fw * scale;
        let rh = fh * scale;
        Rectangle {
            x: (bw - rw) * 0.5,
            y: (bh - rh) * 0.5,
            width: rw,
            height: rh,
        }
    }

    fn normalize(&self, pos: Point, bounds: Size) -> Option<(f32, f32)> {
        let rect = self.video_rect(bounds);
        if rect.width <= 1.0 || rect.height <= 1.0 {
            return None;
        }
        let nx = ((pos.x - rect.x) / rect.width).clamp(0.0, 1.0);
        let ny = ((pos.y - rect.y) / rect.height).clamp(0.0, 1.0);
        Some((nx, ny))
    }
}

impl canvas::Program<SessionMsg> for RemoteInputOverlay {
    type State = Option<Instant>;

    fn update(
        &self,
        last_move: &mut Self::State,
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<SessionMsg>> {
        if !self.interactive {
            return None;
        }
        let pos = cursor.position_in(bounds)?;
        let (nx, ny) = self.normalize(pos, bounds.size())?;
        match event {
            iced::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let now = Instant::now();
                if last_move
                    .map(|t| now.duration_since(t) >= Duration::from_millis(8))
                    .unwrap_or(true)
                {
                    *last_move = Some(now);
                    return Some(canvas::Action::publish(SessionMsg::PointerMoved(nx, ny)));
                }
                None
            }
            iced::Event::Mouse(mouse::Event::ButtonPressed(btn)) => {
                let mapped = map_mouse_btn(*btn)?;
                Some(canvas::Action::publish(SessionMsg::PointerButton(
                    mapped, true, nx, ny,
                )))
            }
            iced::Event::Mouse(mouse::Event::ButtonReleased(btn)) => {
                let mapped = map_mouse_btn(*btn)?;
                Some(canvas::Action::publish(SessionMsg::PointerButton(
                    mapped, false, nx, ny,
                )))
            }
            iced::Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let (dx, dy) = match *delta {
                    mouse::ScrollDelta::Lines { x, y } => {
                        ((x * 120.0).round() as i16, (y * 120.0).round() as i16)
                    }
                    mouse::ScrollDelta::Pixels { x, y } => {
                        ((x * 3.0).round() as i16, (y * 3.0).round() as i16)
                    }
                };
                if dx != 0 || dy != 0 {
                    Some(canvas::Action::publish(SessionMsg::PointerWheel(dx, dy)))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry<Renderer>> {
        let mut frame = Frame::new(renderer, bounds.size());
        if self.cursor.visible {
            let rect = self.video_rect(bounds.size());
            let cx = rect.x + self.cursor.x_norm.clamp(0.0, 1.0) * rect.width;
            let cy = rect.y + self.cursor.y_norm.clamp(0.0, 1.0) * rect.height;
            let dot = Path::circle(Point::new(cx, cy), 4.0);
            frame.fill(&dot, Color::from_rgba(1.0, 1.0, 1.0, 0.85));
            frame.stroke(
                &dot,
                Stroke::default().with_color(self.accent).with_width(1.6),
            );
        }
        vec![frame.into_geometry()]
    }
}

fn map_mouse_btn(btn: mouse::Button) -> Option<MouseBtn> {
    match btn {
        mouse::Button::Left => Some(MouseBtn::Left),
        mouse::Button::Right => Some(MouseBtn::Right),
        mouse::Button::Middle => Some(MouseBtn::Middle),
        mouse::Button::Back => Some(MouseBtn::Back),
        mouse::Button::Forward => Some(MouseBtn::Forward),
        mouse::Button::Other(_) => None,
    }
}

/// Renders the opaque Remote Desktop Session Window with a sleek floating Telemetry Cyan HUD bar.
pub fn view_remote_session<'a>(
    sess: &'a RemoteSessionState,
    t: StudioTheme,
    is_vi: bool,
) -> Element<'a, SessionMsg> {
    // 1. Floating Translucent Top HUD Bar (always crisp & compact, never obscures desktop)
    let qual_label = match sess.quality {
        QualityPreset::Speed => "Speed",
        QualityPreset::Balanced => "Balanced",
        QualityPreset::UltraSharp => "4:4:4 Ultra",
    };
    let codec_label = match sess.codec {
        VideoCodec::H264AnnexB => "H.264",
        VideoCodec::DirtyTilesJpeg => "Tiles 4:4:4",
        VideoCodec::DirtyTilesLz4 => "LZ4",
    };

    let mut mon_row = row![].spacing(4).align_y(Alignment::Center);
    if sess.monitors.len() > 1 {
        mon_row = mon_row.push(
            button(text(if is_vi { "Tất cả" } else { "All" }).font(MONO_MEDIUM).size(10.0))
                .padding(Padding::from([3, 7]))
                .style(ghost_btn_style(t, sess.selected_monitor.is_none(), 7.0))
                .on_press(SessionMsg::SelectMonitor(None)),
        );
        for m in &sess.monitors {
            let idx = m.index;
            let active = sess.selected_monitor == Some(idx);
            mon_row = mon_row.push(
                button(text(format!("M{}", idx + 1)).font(MONO_MEDIUM).size(10.0))
                    .padding(Padding::from([3, 7]))
                    .style(ghost_btn_style(t, active, 7.0))
                    .on_press(SessionMsg::SelectMonitor(Some(idx))),
            );
        }
    }

    let chat_label = if sess.unread_chat > 0 {
        format!("Chat ({})", sess.unread_chat)
    } else {
        "Chat".into()
    };

    let hud_bar = container(
        row![
            container(
                row![
                    text("●")
                        .size(10.0)
                        .color(if sess.disconnected_reason.is_some() {
                            t.danger
                        } else {
                            t.ok
                        }),
                    text(&sess.summary.host_info.hostname)
                        .font(UI_SEMIBOLD)
                        .size(11.5)
                        .color(t.text_primary),
                    text(format!(
                        "{} ms · {} FPS · {} kbps",
                        sess.telemetry.rtt_ms, sess.telemetry.fps, sess.telemetry.kbps
                    ))
                    .font(MONO_MEDIUM)
                    .size(10.0)
                    .color(t.accent_text),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding(Padding::from([4, 10]))
            .style(badge_pill_style(
                t.accent_soft,
                t.accent_border,
                t.accent_text
            )),
            mon_row,
            Space::new().width(Length::Fill),
            button(text(qual_label).font(MONO_MEDIUM).size(10.0))
                .padding(Padding::from([4, 8]))
                .style(ghost_btn_style(t, false, 7.0))
                .on_press(SessionMsg::CycleQuality),
            button(text(codec_label).font(MONO_MEDIUM).size(10.0))
                .padding(Padding::from([4, 8]))
                .style(ghost_btn_style(t, false, 7.0))
                .on_press(SessionMsg::ToggleCodec),
            button(
                text(if sess.audio_muted { "🔇" } else { "🔊" })
                    .size(11.0),
            )
            .padding(Padding::from([4, 7]))
            .style(ghost_btn_style(t, !sess.audio_muted, 7.0))
            .on_press(SessionMsg::ToggleAudioMute),
            button(
                text(if is_vi { "Clipboard" } else { "Clip" })
                    .font(MONO_MEDIUM)
                    .size(10.0),
            )
            .padding(Padding::from([4, 8]))
            .style(ghost_btn_style(t, sess.clipboard_sync, 7.0))
            .on_press(SessionMsg::ToggleClipboardSync),
            button(text("Ctrl+Alt+Del").font(MONO_MEDIUM).size(10.0))
                .padding(Padding::from([4, 8]))
                .style(ghost_btn_style(t, false, 7.0))
                .on_press(SessionMsg::SendSpecial(SpecialSystemAction::CtrlAltDelete)),
            button(text("Reset Keys").font(MONO_MEDIUM).size(10.0))
                .padding(Padding::from([4, 8]))
                .style(ghost_btn_style(t, false, 7.0))
                .on_press(SessionMsg::ReleaseModifiers),
            button(
                text(if is_vi { "Tệp BLAKE3" } else { "Files" })
                    .font(UI_SEMIBOLD)
                    .size(10.5),
            )
            .padding(Padding::from([4, 9]))
            .style(ghost_btn_style(t, sess.files_open, 7.0))
            .on_press(SessionMsg::ToggleFileManager),
            button(text(chat_label).font(UI_SEMIBOLD).size(10.5))
                .padding(Padding::from([4, 9]))
                .style(ghost_btn_style(t, sess.chat_open || sess.unread_chat > 0, 7.0))
                .on_press(SessionMsg::ToggleChat),
            button(text(if sess.fullscreen { "⤢" } else { "⛶" }).size(11.5))
                .padding(Padding::from([4, 8]))
                .style(ghost_btn_style(t, sess.fullscreen, 7.0))
                .on_press(SessionMsg::ToggleFullscreen),
            button(text(if is_vi { "Ngắt" } else { "End" }).font(UI_SEMIBOLD).size(10.5))
                .padding(Padding::from([4, 10]))
                .style(close_btn_style(t))
                .on_press(SessionMsg::Disconnect),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([6, 12]))
    .style(move |_| container::Style {
        background: Some(Background::Color(Color::from_rgba(0.05, 0.08, 0.13, 0.94))),
        border: Border {
            color: t.border_hairline,
            width: 1.0,
            radius: 0.0.into(),
        },
        ..Default::default()
    });

    // 2. 100% Opaque Color-Accurate Remote Video Viewport
    let can_interact = sess.summary.mode == SessionMode::RemoteControl
        && sess.permissions.allow_input
        && sess.disconnected_reason.is_none()
        && !sess.files_open;

    let video_layer: Element<'a, SessionMsg> = if let Some(handle) = &sess.frame_handle {
        stack![
            container(
                iced_image(handle.clone())
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .content_fit(iced::ContentFit::Contain),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_| container::Style {
                background: Some(Background::Color(Color::from_rgb(0.03, 0.04, 0.07))),
                ..Default::default()
            }),
            Canvas::new(RemoteInputOverlay {
                frame_w: sess.frame_w,
                frame_h: sess.frame_h,
                cursor: sess.cursor.clone(),
                interactive: can_interact,
                accent: t.accent_from,
            })
            .width(Length::Fill)
            .height(Length::Fill),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else {
        container(
            column![
                text(if is_vi {
                    "Đang đồng bộ khung hình 4:4:4 QUIC..."
                } else {
                    "Synchronizing 4:4:4 QUIC video stream..."
                })
                .font(UI_SEMIBOLD)
                .size(15.0)
                .color(t.text_primary),
                text(format!(
                    "{} · E2EE Fingerprint: {}",
                    sess.summary.host_info.hostname, sess.summary.session_fingerprint
                ))
                .font(MONO_MEDIUM)
                .size(11.0)
                .color(t.accent_text),
                button(
                    text(if is_vi {
                        "Yêu cầu khung hình mới (Keyframe)"
                    } else {
                        "Request Keyframe"
                    })
                    .size(11.5),
                )
                .padding(Padding::from([7, 14]))
                .style(ghost_btn_style(t, true, 8.0))
                .on_press(SessionMsg::RequestKeyframe),
            ]
            .spacing(10)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgb(0.04, 0.05, 0.09))),
            ..Default::default()
        })
        .into()
    };

    let mut stage_layers: Vec<Element<'a, SessionMsg>> = vec![video_layer];

    // Secure Desktop (UAC) / Host Paused Banners
    if sess.host_paused {
        stage_layers.push(
            container(
                container(
                    text(if is_vi {
                        "Chủ máy đang tạm dừng chia sẻ màn hình"
                    } else {
                        "Host temporarily paused screen sharing"
                    })
                    .font(UI_SEMIBOLD)
                    .size(13.0)
                    .color(t.warn_text),
                )
                .padding(Padding::from([10, 18]))
                .style(badge_pill_style(t.warn_bg, t.warn, t.warn_text)),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into(),
        );
    } else if let Some((true, false)) = sess.secure_desktop {
        stage_layers.push(
            container(
                container(
                    text(if is_vi {
                        "Máy đối tác đang ở màn hình UAC / Khóa (cần MinViewerService Session 0 để hiển thị)"
                    } else {
                        "Remote PC is on UAC / Lock screen (install MinViewerService Session 0 to capture)"
                    })
                    .font(UI_MEDIUM)
                    .size(11.5)
                    .color(t.warn_text),
                )
                .padding(Padding::from([7, 14]))
                .style(badge_pill_style(t.warn_bg, t.warn, t.warn_text)),
            )
            .width(Length::Fill)
            .padding(12)
            .align_x(Alignment::Center)
            .into(),
        );
    }

    // Disconnected Overlay with One-Click Reconnect
    if let Some(reason) = &sess.disconnected_reason {
        let mut box_col = column![
            text(if is_vi {
                "Phiên kết nối đã ngắt"
            } else {
                "Remote session disconnected"
            })
            .font(UI_SEMIBOLD)
            .size(16.0)
            .color(t.danger_text),
            text(reason)
                .font(UI_REGULAR)
                .size(12.5)
                .color(t.text_secondary),
        ]
        .spacing(10)
        .align_x(Alignment::Center);

        let mut btn_row = row![].spacing(10);
        if sess.reconnect_creds.is_some() {
            btn_row = btn_row.push(
                button(
                    text(if sess.reconnecting {
                        if is_vi { "Đang kết nối lại..." } else { "Reconnecting..." }
                    } else if is_vi {
                        "Kết nối lại"
                    } else {
                        "Reconnect"
                    })
                    .font(UI_SEMIBOLD)
                    .size(12.0),
                )
                .padding(Padding::from([8, 16]))
                .style(primary_btn_style(t))
                .on_press(SessionMsg::Reconnect),
            );
        }
        btn_row = btn_row.push(
            button(text(if is_vi { "Đóng cửa sổ" } else { "Close Window" }).size(12.0))
                .padding(Padding::from([8, 14]))
                .style(ghost_btn_style(t, false, 8.0))
                .on_press(SessionMsg::Disconnect),
        );
        box_col = box_col.push(btn_row);

        stage_layers.push(
            container(
                container(box_col)
                    .max_width(420)
                    .padding(24)
                    .style(glass_elevated_style(t)),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(|_| container::Style {
                background: Some(Background::Color(Color::from_rgba(0.02, 0.04, 0.08, 0.78))),
                ..Default::default()
            })
            .into(),
        );
    }

    // Dual-Pane BLAKE3 File Manager Overlay
    if sess.files_open {
        stage_layers.push(view_file_manager_overlay(sess, t, is_vi));
    }

    // 2-Way Floating Chat Drawer (Right side)
    if sess.chat_open {
        stage_layers.push(view_session_chat_drawer(sess, t, is_vi));
    }

    column![
        hud_bar,
        stack(stage_layers)
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn view_session_chat_drawer<'a>(
    sess: &'a RemoteSessionState,
    t: StudioTheme,
    is_vi: bool,
) -> Element<'a, SessionMsg> {
    let mut msg_col = column![].spacing(8);
    if sess.chat_messages.is_empty() {
        msg_col = msg_col.push(
            text(if is_vi {
                "Chưa có tin nhắn. Nhập bên dưới để trò chuyện mã hóa E2EE."
            } else {
                "No messages yet. Type below for E2EE chat."
            })
            .size(11.5)
            .color(t.text_muted),
        );
    } else {
        for m in &sess.chat_messages {
            let bubble = container(
                column![
                    row![
                        text(&m.sender)
                            .font(UI_SEMIBOLD)
                            .size(10.5)
                            .color(if m.is_mine { t.accent_text } else { t.text_primary }),
                        Space::new().width(Length::Fill),
                        text(&m.time_str)
                            .font(MONO_MEDIUM)
                            .size(9.5)
                            .color(t.text_muted),
                    ],
                    text(&m.body).size(12.0).color(t.text_primary),
                ]
                .spacing(3),
            )
            .width(Length::Fill)
            .padding(9)
            .style(inset_box_style(t));
            msg_col = msg_col.push(bubble);
        }
    }

    let typing_note: Element<'a, SessionMsg> = if sess
        .peer_typing_until
        .map(|u| Instant::now() < u)
        .unwrap_or(false)
    {
        text(if is_vi { "Đối tác đang nhập..." } else { "Partner is typing..." })
            .font(MONO_MEDIUM)
            .size(10.0)
            .color(t.accent_text)
            .into()
    } else {
        Space::new().height(0).into()
    };

    let drawer = container(
        column![
            row![
                text(if is_vi { "Trò chuyện E2EE" } else { "E2EE Chat" })
                    .font(UI_SEMIBOLD)
                    .size(13.5)
                    .color(t.text_primary),
                Space::new().width(Length::Fill),
                button(text("✕").size(11.0))
                    .padding(Padding::from([3, 8]))
                    .style(ghost_btn_style(t, false, 7.0))
                    .on_press(SessionMsg::ToggleChat),
            ]
            .align_y(Alignment::Center),
            scrollable(msg_col)
                .height(Length::Fill)
                .style(glass_scrollable_style(t)),
            typing_note,
            row![
                text_input(
                    if is_vi { "Nhập tin nhắn..." } else { "Type a message..." },
                    &sess.chat_draft,
                )
                .on_input(SessionMsg::ChatDraftChanged)
                .on_submit(SessionMsg::SendChat)
                .padding(Padding::from([7, 10]))
                .style(glass_input_style(t)),
                button(text(if is_vi { "Gửi" } else { "Send" }).font(UI_SEMIBOLD).size(11.5))
                    .padding(Padding::from([7, 12]))
                    .style(primary_btn_style(t))
                    .on_press(SessionMsg::SendChat),
            ]
            .spacing(6),
        ]
        .spacing(10),
    )
    .width(Length::Fixed(310.0))
    .height(Length::Fill)
    .padding(14)
    .style(glass_elevated_style(t));

    container(drawer)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .padding(10)
        .into()
}

fn view_file_manager_overlay<'a>(
    sess: &'a RemoteSessionState,
    t: StudioTheme,
    is_vi: bool,
) -> Element<'a, SessionMsg> {
    // Local Pane
    let mut local_list = column![].spacing(4);
    for entry in &sess.local_entries {
        let is_sel = sess.selected_local.as_deref() == Some(entry.full_path.as_str());
        let icon = if entry.is_drive_root {
            "💾"
        } else if entry.is_dir {
            "📁"
        } else {
            "📄"
        };
        let fp = entry.full_path.clone();
        let is_dir = entry.is_dir;
        local_list = local_list.push(
            button(
                row![
                    text(format!("{icon} {}", entry.name))
                        .size(11.5)
                        .color(t.text_primary)
                        .width(Length::Fill),
                    text(if entry.is_dir {
                        "DIR".into()
                    } else {
                        format_bytes(entry.size_bytes)
                    })
                    .font(MONO_MEDIUM)
                    .size(10.0)
                    .color(t.text_muted),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([5, 8]))
            .style(ghost_btn_style(t, is_sel, 7.0))
            .on_press(if is_dir && is_sel {
                SessionMsg::NavLocalDir(fp)
            } else {
                SessionMsg::SelectLocalEntry(Some(fp))
            }),
        );
    }

    // Remote Pane
    let mut remote_list = column![].spacing(4);
    for entry in &sess.remote_entries {
        let is_sel = sess.selected_remote.as_deref() == Some(entry.full_path.as_str());
        let icon = if entry.is_drive_root {
            "💾"
        } else if entry.is_dir {
            "📁"
        } else {
            "📄"
        };
        let fp = entry.full_path.clone();
        let is_dir = entry.is_dir;
        remote_list = remote_list.push(
            button(
                row![
                    text(format!("{icon} {}", entry.name))
                        .size(11.5)
                        .color(t.text_primary)
                        .width(Length::Fill),
                    text(if entry.is_dir {
                        "DIR".into()
                    } else {
                        format_bytes(entry.size_bytes)
                    })
                    .font(MONO_MEDIUM)
                    .size(10.0)
                    .color(t.text_muted),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([5, 8]))
            .style(ghost_btn_style(t, is_sel, 7.0))
            .on_press(if is_dir && is_sel {
                SessionMsg::NavRemoteDir(fp)
            } else {
                SessionMsg::SelectRemoteEntry(Some(fp))
            }),
        );
    }

    let mut q_col = column![].spacing(6);
    for tr in sess.transfers.iter().take(6) {
        let pct = if tr.total_bytes > 0 {
            (tr.transferred_bytes as f32 / tr.total_bytes as f32 * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let tid = tr.transfer_id.clone();
        let mut r = row![
            text(format!(
                "{} {} · {:.0}% ({:.1} MB/s) [{}]",
                if tr.direction == "upload" { "↑" } else { "↓" },
                tr.file_name,
                pct,
                tr.speed_mbps,
                tr.status
            ))
            .font(MONO_MEDIUM)
            .size(10.0)
            .color(t.text_secondary)
            .width(Length::Fill),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if tr.status == "running" {
            r = r.push(
                button(text("✕").size(10.0))
                    .padding(Padding::from([2, 6]))
                    .style(ghost_btn_style(t, false, 6.0))
                    .on_press(SessionMsg::CancelTransfer(tid)),
            );
        }
        q_col = q_col.push(
            column![
                r,
                progress_bar(0.0..=100.0, pct)
                    .girth(4)
                    .style(glass_progress_style(t)),
            ]
            .spacing(3),
        );
    }

    let local_pane = container(
        column![
            row![
                text(if is_vi { "MÁY CỦA BẠN" } else { "LOCAL PC" })
                    .font(MONO_BOLD)
                    .size(10.5)
                    .color(t.accent_text),
                Space::new().width(Length::Fill),
                button(text("↑ Up").size(10.5))
                    .padding(Padding::from([3, 8]))
                    .style(ghost_btn_style(t, false, 7.0))
                    .on_press(SessionMsg::NavLocalUp),
                button(text(if is_vi { "Chọn tệp gửi..." } else { "Pick & Upload" }).size(10.5))
                    .padding(Padding::from([3, 8]))
                    .style(ghost_btn_style(t, true, 7.0))
                    .on_press(SessionMsg::PickAndUpload),
                button(text(if is_vi { "Tải lên →" } else { "Upload →" }).font(UI_SEMIBOLD).size(10.5))
                    .padding(Padding::from([3, 9]))
                    .style(primary_btn_style(t))
                    .on_press(SessionMsg::UploadSelected),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text(if sess.local_path.is_empty() {
                "Drives".into()
            } else {
                sess.local_path.clone()
            })
            .font(MONO_MEDIUM)
            .size(10.0)
            .color(t.text_muted),
            scrollable(local_list)
                .height(Length::Fill)
                .style(glass_scrollable_style(t)),
        ]
        .spacing(8),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(12)
    .style(inset_box_style(t));

    let remote_pane = container(
        column![
            row![
                text(if is_vi { "MÁY ĐỐI TÁC" } else { "REMOTE PC" })
                    .font(MONO_BOLD)
                    .size(10.5)
                    .color(t.accent_text),
                Space::new().width(Length::Fill),
                button(text("↑ Up").size(10.5))
                    .padding(Padding::from([3, 8]))
                    .style(ghost_btn_style(t, false, 7.0))
                    .on_press(SessionMsg::NavRemoteUp),
                button(text(if is_vi { "← Tải về" } else { "← Download" }).font(UI_SEMIBOLD).size(10.5))
                    .padding(Padding::from([3, 9]))
                    .style(primary_btn_style(t))
                    .on_press(SessionMsg::DownloadSelected),
                button(text(if is_vi { "Xóa" } else { "Delete" }).size(10.5))
                    .padding(Padding::from([3, 8]))
                    .style(close_btn_style(t))
                    .on_press(SessionMsg::DeleteSelectedRemote),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text(if sess.remote_path.is_empty() {
                "Drives".into()
            } else {
                sess.remote_path.clone()
            })
            .font(MONO_MEDIUM)
            .size(10.0)
            .color(t.text_muted),
            row![
                text_input(
                    if is_vi { "Tên thư mục mới..." } else { "New folder..." },
                    &sess.new_folder_draft,
                )
                .on_input(SessionMsg::NewFolderDraftChanged)
                .padding(Padding::from([5, 8]))
                .style(glass_input_style(t)),
                button(text("+ Dir").size(10.5))
                    .padding(Padding::from([5, 8]))
                    .style(ghost_btn_style(t, false, 7.0))
                    .on_press(SessionMsg::CreateRemoteFolder),
                text_input(
                    if is_vi { "Đổi tên mục chọn..." } else { "Rename selected..." },
                    &sess.rename_draft,
                )
                .on_input(SessionMsg::RenameDraftChanged)
                .padding(Padding::from([5, 8]))
                .style(glass_input_style(t)),
                button(text("Rename").size(10.5))
                    .padding(Padding::from([5, 8]))
                    .style(ghost_btn_style(t, false, 7.0))
                    .on_press(SessionMsg::RenameSelectedRemote),
            ]
            .spacing(6),
            scrollable(remote_list)
                .height(Length::Fill)
                .style(glass_scrollable_style(t)),
        ]
        .spacing(8),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(12)
    .style(inset_box_style(t));

    let status_el: Element<'a, SessionMsg> = if let Some((msg, is_err)) = &sess.files_status {
        text(msg)
            .size(11.0)
            .color(if *is_err { t.danger_text } else { t.ok_text })
            .into()
    } else {
        Space::new().height(0).into()
    };

    let card = container(
        column![
            row![
                text(if is_vi {
                    "TRÌNH TRUYỀN TỆP BLAKE3 HAI NGĂN (256KB RESUMABLE)"
                } else {
                    "DUAL-PANE BLAKE3 FILE MANAGER (256KB RESUMABLE)"
                })
                .font(MONO_BOLD)
                .size(11.5)
                .color(t.text_primary),
                Space::new().width(Length::Fill),
                button(text(if is_vi { "Làm mới" } else { "Refresh" }).size(10.5))
                    .padding(Padding::from([4, 9]))
                    .style(ghost_btn_style(t, false, 7.0))
                    .on_press(SessionMsg::RefreshFiles),
                button(text(if is_vi { "Dọn xong" } else { "Clear Done" }).size(10.5))
                    .padding(Padding::from([4, 9]))
                    .style(ghost_btn_style(t, false, 7.0))
                    .on_press(SessionMsg::ClearFinishedTransfers),
                button(text("✕").size(11.0))
                    .padding(Padding::from([4, 9]))
                    .style(ghost_btn_style(t, false, 7.0))
                    .on_press(SessionMsg::ToggleFileManager),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            status_el,
            row![local_pane, remote_pane]
                .spacing(12)
                .height(Length::FillPortion(3)),
            container(q_col)
                .width(Length::Fill)
                .padding(10)
                .style(inset_box_style(t)),
        ]
        .spacing(10),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(16)
    .style(glass_elevated_style(t));

    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(18)
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.02, 0.04, 0.08, 0.72))),
            ..Default::default()
        })
        .into()
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_hhmm(unix_ms: u64) -> String {
    use chrono::{DateTime, Local};
    let secs = (unix_ms / 1000) as i64;
    DateTime::from_timestamp(secs, 0)
        .map(|dt| dt.with_timezone(&Local).format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "--:--".into())
}
