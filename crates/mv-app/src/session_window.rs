use crate::ui::{
    ChatMsgItem, FileEntryItem, MonitorOption, RemoteSessionWindow, Theme, TransferTaskItem,
};
use mv_core::{
    scancodes::{from_windows_raw_scancode, map_keycode_name_to_win_scancode},
    window_effects::apply_native_backdrop_hwnd,
    ActiveViewerSessionHandle, AppSharedState, FileTransferProgressEvent, SessionTelemetry,
    ViewerSessionSummary,
};
use mv_protocol::{
    format_partner_id, ChatPacket, HostPermissions, InputEvent, MonitorDescriptor, MouseBtn,
    QualityPreset, RemoteFileEntry, SessionMode, SpecialSystemAction, VideoCodec,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::{
    winit::{
        event::{ElementState, Ime, WindowEvent as WinitWindowEvent},
        keyboard::{KeyCode, NativeKeyCode, PhysicalKey},
        window::{Fullscreen, Icon as WinitIcon},
    },
    EventResult, WinitWindowAccessor,
};
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer,
    TimerMode, VecModel,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::runtime::Handle as TokioHandle;

const MAX_TRANSFER_QUEUE_ITEMS: usize = 50;

/// Thông tin lưu tạm trong RAM để hỗ trợ nút "Kết nối lại" khi mất kết nối tạm thời (xóa sạch byte mật khẩu khi đóng cửa sổ)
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

pub struct OpenSessionWindow {
    pub window: RemoteSessionWindow,
    pub handle: Arc<ActiveViewerSessionHandle>,
    pub chat_model: Rc<VecModel<ChatMsgItem>>,
    pub transfers_model: Rc<VecModel<TransferTaskItem>>,
    pub typing_clear_timer: Timer,
    pub reconnect_creds: Option<ReconnectCredentials>,
}

/// Quản lý nhiều cửa sổ phiên điều khiển từ xa song song trên luồng giao diện Slint
pub struct SessionWindowManager {
    pub sessions: HashMap<String, OpenSessionWindow>,
}

impl SessionWindowManager {
    pub fn new() -> Self {
        Self {
            sessions: HashMap::new(),
        }
    }

    pub fn close_all(&mut self) {
        for (_, open) in self.sessions.drain() {
            open.handle.set_frame_notifier(None);
            open.handle.set_cursor_notifier(None);
            let _ = open.window.hide();
        }
    }

    pub fn sync_theme_to_all(&self, is_dark: bool, is_low_spec: bool, is_en: bool) {
        let theme_name = if is_dark { "dark" } else { "light" };
        for open in self.sessions.values() {
            let th = open.window.global::<Theme>();
            th.set_dark(is_dark);
            th.set_low_spec(is_low_spec);
            th.set_is_en(is_en);
            let _ = open.window.window().with_winit_window(|w| {
                if let Ok(wh) = w.window_handle() {
                    if let RawWindowHandle::Win32(h) = wh.as_raw() {
                        let _ = apply_native_backdrop_hwnd(h.hwnd.get(), theme_name, "solid");
                    }
                }
            });
        }
    }

    pub fn focus_any_open(&self) {
        for open in self.sessions.values() {
            let _ = open.window.show();
            let _ = open.window.window().with_winit_window(|w| {
                w.set_minimized(false);
                w.focus_window();
            });
        }
    }
}

#[cfg(windows)]
fn unix_ms_to_local_systemtime(unix_ms: u64) -> Option<windows::Win32::Foundation::SYSTEMTIME> {
    use windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    };
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    let ticks = EPOCH_DIFF_100NS.saturating_add(unix_ms.saturating_mul(10_000));
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    unsafe {
        let mut utc_st = SYSTEMTIME::default();
        FileTimeToSystemTime(&ft, &mut utc_st).ok()?;
        let mut local_st = SYSTEMTIME::default();
        SystemTimeToTzSpecificLocalTime(None, &utc_st, &mut local_st).ok()?;
        Some(local_st)
    }
}

/// Định dạng giờ địa phương `HH:MM` (chuẩn múi giờ hệ điều hành Windows)
pub fn format_local_hhmm(unix_ms: u64) -> String {
    if unix_ms == 0 {
        return "—".into();
    }
    #[cfg(windows)]
    if let Some(st) = unix_ms_to_local_systemtime(unix_ms) {
        return format!("{:02}:{:02}", st.wHour, st.wMinute);
    }
    let secs = (unix_ms / 1000) % 86400;
    let h = (secs / 3600) % 24;
    let m = (secs % 3600) / 60;
    format!("{h:02}:{m:02}")
}

/// Định dạng ngày giờ địa phương `dd/MM/yyyy HH:mm:ss` cho Nhật ký & Thiết bị
pub fn format_local_datetime(unix_ms: u64) -> String {
    if unix_ms == 0 {
        return "—".into();
    }
    #[cfg(windows)]
    if let Some(st) = unix_ms_to_local_systemtime(unix_ms) {
        return format!(
            "{:02}/{:02}/{:04} {:02}:{:02}:{:02}",
            st.wDay, st.wMonth, st.wYear, st.wHour, st.wMinute, st.wSecond
        );
    }
    let secs = (unix_ms / 1000) % 86400;
    let h = (secs / 3600) % 24;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02} UTC")
}

/// Định dạng rút gọn `dd/MM HH:mm` cho thẻ thiết bị
pub fn format_local_short_date(unix_ms: u64) -> String {
    if unix_ms == 0 {
        return String::new();
    }
    #[cfg(windows)]
    if let Some(st) = unix_ms_to_local_systemtime(unix_ms) {
        return format!("{:02}/{:02} {:02}:{:02}", st.wDay, st.wMonth, st.wHour, st.wMinute);
    }
    format_local_hhmm(unix_ms)
}

fn format_bytes_human(bytes: u64) -> String {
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

fn join_remote_path(base_dir: &str, name: &str) -> String {
    let sep = if base_dir.contains('\\') { '\\' } else { '/' };
    let clean_base = base_dir.trim_end_matches(['\\', '/']);
    let clean_name = name.trim_start_matches(['\\', '/']);
    if clean_base.ends_with(':') {
        format!("{clean_base}{sep}{clean_name}")
    } else if clean_base.is_empty() {
        clean_name.to_string()
    } else {
        format!("{clean_base}{sep}{clean_name}")
    }
}

fn map_file_entries(entries: Vec<RemoteFileEntry>) -> Vec<FileEntryItem> {
    entries
        .into_iter()
        .map(|e| FileEntryItem {
            name: SharedString::from(e.name),
            full_path: SharedString::from(e.full_path),
            is_dir: e.is_dir,
            is_drive: e.is_drive_root,
            size_str: SharedString::from(if e.is_dir {
                String::new()
            } else {
                format_bytes_human(e.size_bytes)
            }),
            modified_str: SharedString::new(),
        })
        .collect()
}

fn build_monitor_options(monitors: &[MonitorDescriptor], is_en: bool) -> ModelRc<MonitorOption> {
    let mut items = Vec::with_capacity(monitors.len() + 1);
    items.push(MonitorOption {
        index: -1,
        label: SharedString::from(if is_en { "All" } else { "Tất cả" }),
        tooltip_label: SharedString::from(if is_en {
            "All Monitors"
        } else {
            "Tất cả màn hình"
        }),
        is_all: true,
    });
    for m in monitors {
        let short = if is_en {
            format!("M{}", m.index + 1)
        } else {
            format!("MH {}", m.index + 1)
        };
        let detail = format!("{} ({}×{} {}Hz)", m.friendly_name, m.width, m.height, m.refresh_hz);
        items.push(MonitorOption {
            index: m.index as i32,
            label: SharedString::from(short),
            tooltip_label: SharedString::from(detail),
            is_all: false,
        });
    }
    ModelRc::from(Rc::new(VecModel::from(items)))
}

fn pick_initial_monitor_idx(monitors: &[MonitorDescriptor]) -> i32 {
    if monitors.len() <= 1 {
        return -1;
    }
    monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
        .map(|m| m.index as i32)
        .unwrap_or(-1)
}

fn configure_session_winit_window(win: &RemoteSessionWindow, is_dark: bool) {
    let theme_name = if is_dark { "dark" } else { "light" };
    let _ = win.window().with_winit_window(|w| {
        // Bật IME bản địa để gõ tiếng Việt (Unikey / Telex / VNI) và nhận sự kiện Ime::Commit
        w.set_ime_allowed(true);
        if let Ok((rgba, width, height)) = crate::tray::decode_embedded_icon_rgba() {
            if let Ok(icon) = WinitIcon::from_rgba(rgba, width, height) {
                w.set_window_icon(Some(icon));
            }
        }
        if let Ok(wh) = w.window_handle() {
            if let RawWindowHandle::Win32(h) = wh.as_raw() {
                let _ = apply_native_backdrop_hwnd(h.hwnd.get(), theme_name, "solid");
            }
        }
    });
}

/// Mở một cửa sổ điều khiển từ xa native hoàn chỉnh cho phiên vừa xác thực
pub fn open_remote_session_window(
    mgr: Rc<RefCell<SessionWindowManager>>,
    state: Arc<AppSharedState>,
    rt: TokioHandle,
    summary: ViewerSessionSummary,
    reconnect_creds: Option<ReconnectCredentials>,
    on_viewer_count_changed: Rc<dyn Fn()>,
) {
    let session_id = summary.session_id.clone();
    let Some(handle) = state.viewer_sessions.read().get(&session_id).cloned() else {
        return;
    };

    let Ok(win) = RemoteSessionWindow::new() else {
        return;
    };

    let (is_dark, is_low_spec, is_en, throttle_ms, preferred_codec) = {
        let s = state.settings.read();
        let thr = match s.performance_mode.as_str() {
            "full" => 8u64,
            "low_spec" => 16u64,
            _ => 10u64,
        };
        (
            !s.theme.eq_ignore_ascii_case("light"),
            s.performance_mode == "low_spec",
            s.language.eq_ignore_ascii_case("en"),
            thr,
            s.preferred_codec,
        )
    };

    // Đồng bộ Theme độc lập cho cửa sổ phụ này
    {
        let th = win.global::<Theme>();
        th.set_dark(is_dark);
        th.set_low_spec(is_low_spec);
        th.set_is_en(is_en);
    }

    let is_file_only = summary.mode == SessionMode::FileTransferOnly;
    let locked_view_only = summary.mode == SessionMode::ViewOnly;

    win.set_session_id(SharedString::from(&session_id));
    win.set_host_name(SharedString::from(&summary.host_info.hostname));
    win.set_host_partner_id(SharedString::from(format_partner_id(
        &summary.host_info.partner_id,
    )));
    win.set_fingerprint(SharedString::from(&summary.session_fingerprint));
    win.set_is_file_only(is_file_only);
    win.set_file_manager_open(is_file_only);
    win.set_session_locked_view_only(locked_view_only);
    win.set_view_only(locked_view_only);
    win.set_host_allow_input(summary.host_info.permissions.allow_input);
    win.set_host_allow_audio(summary.host_info.permissions.allow_audio);
    win.set_host_allow_file(summary.host_info.permissions.allow_file_transfer);
    win.set_host_allow_system(summary.host_info.permissions.allow_system_actions);
    win.set_host_allow_clipboard(summary.host_info.permissions.allow_clipboard);
    win.set_clipboard_sync(summary.host_info.permissions.allow_clipboard);
    win.set_audio_muted(handle.is_audio_muted());
    win.set_can_reconnect(reconnect_creds.is_some());
    win.set_codec_idx(match preferred_codec {
        VideoCodec::DirtyTilesJpeg => 0,
        VideoCodec::DirtyTilesLz4 => 1,
        VideoCodec::H264AnnexB => 2,
    });
    win.set_monitors(build_monitor_options(&summary.host_info.monitors, is_en));
    win.set_selected_monitor_idx(pick_initial_monitor_idx(&summary.host_info.monitors));
    win.set_ui_scale_factor(win.window().scale_factor().max(0.5));

    // Tự động hạ về Speed 30 FPS ngay khi mở phiên ở chế độ Máy yếu
    if is_low_spec && !is_file_only {
        win.set_quality_preset(0);
        handle.set_quality(QualityPreset::Speed, 30);
    } else {
        win.set_quality_preset(1);
    }

    let chat_model = Rc::new(VecModel::<ChatMsgItem>::default());
    let transfers_model = Rc::new(VecModel::<TransferTaskItem>::default());
    let last_rendered_gen = Arc::new(AtomicU64::new(0));
    let last_shape_hash = Arc::new(AtomicU64::new(0));
    let frame_wakeup_pending = Arc::new(AtomicBool::new(false));
    let cursor_wakeup_pending = Arc::new(AtomicBool::new(false));

    win.set_chat_messages(ModelRc::from(chat_model.clone()));
    win.set_transfer_tasks(ModelRc::from(transfers_model.clone()));

    // ─── Adaptive mouse throttling + trailing flush đảm bảo tọa độ dừng cuối luôn chính xác ───
    let last_mouse_send = Rc::new(RefCell::new(
        Instant::now()
            .checked_sub(Duration::from_millis(50))
            .unwrap_or_else(Instant::now),
    ));
    let pending_mouse: Rc<RefCell<Option<(f32, f32)>>> = Rc::new(RefCell::new(None));
    let trailing_timer = Rc::new(Timer::default());
    {
        let h = handle.clone();
        let last_mv = last_mouse_send.clone();
        let pending_mv = pending_mouse.clone();
        let timer_mv = trailing_timer.clone();
        let win_weak = win.as_weak();
        win.on_pointer_moved(move |x_norm, y_norm| {
            let now = Instant::now();
            if now.duration_since(*last_mv.borrow()) < Duration::from_millis(throttle_ms) {
                *pending_mv.borrow_mut() = Some((x_norm, y_norm));
                if !timer_mv.running() {
                    let h_t = h.clone();
                    let last_t = last_mv.clone();
                    let pend_t = pending_mv.clone();
                    let ww_t = win_weak.clone();
                    timer_mv.start(
                        TimerMode::SingleShot,
                        Duration::from_millis(throttle_ms),
                        move || {
                            if let Some((px, py)) = pend_t.borrow_mut().take() {
                                *last_t.borrow_mut() = Instant::now();
                                let mon = ww_t
                                    .upgrade()
                                    .map(|w| w.get_selected_monitor_idx())
                                    .and_then(|i| if i >= 0 { Some(i as u8) } else { None });
                                h_t.send_input(InputEvent::MouseMove {
                                    x_norm: px,
                                    y_norm: py,
                                    monitor_index: mon,
                                });
                            }
                        },
                    );
                }
                return;
            }
            *pending_mv.borrow_mut() = None;
            *last_mv.borrow_mut() = now;
            let mon = win_weak
                .upgrade()
                .map(|w| w.get_selected_monitor_idx())
                .and_then(|i| if i >= 0 { Some(i as u8) } else { None });
            h.send_input(InputEvent::MouseMove {
                x_norm,
                y_norm,
                monitor_index: mon,
            });
        });
    }

    {
        let h = handle.clone();
        let win_weak = win.as_weak();
        win.on_pointer_button(move |btn_code, pressed, x_norm, y_norm| {
            let button = match btn_code {
                1 => MouseBtn::Right,
                2 => MouseBtn::Middle,
                3 => MouseBtn::Back,
                4 => MouseBtn::Forward,
                _ => MouseBtn::Left,
            };
            let mon = win_weak
                .upgrade()
                .map(|w| w.get_selected_monitor_idx())
                .and_then(|i| if i >= 0 { Some(i as u8) } else { None });
            h.send_input(InputEvent::MouseButton {
                button,
                pressed,
                x_norm,
                y_norm,
                monitor_index: mon,
            });
        });
    }

    {
        let h = handle.clone();
        win.on_pointer_wheel(move |dx, dy| {
            let delta_x = (dx * 2.0).clamp(-600.0, 600.0) as i16;
            let delta_y = (dy * 2.0).clamp(-600.0, 600.0) as i16;
            h.send_input(InputEvent::MouseWheel { delta_x, delta_y });
        });
    }

    {
        let h = handle.clone();
        win.on_release_modifiers(move || h.send_input(InputEvent::ReleaseAllModifiers));
    }

    // ─── Toolbar callbacks ───
    {
        let h = handle.clone();
        win.on_select_monitor(move |idx| {
            let opt = if idx >= 0 { Some(idx as u8) } else { None };
            h.select_monitor(opt);
        });
    }
    {
        let h = handle.clone();
        win.on_set_quality(move |preset_idx| {
            let (preset, fps) = match preset_idx {
                0 => (QualityPreset::Speed, 30),
                2 => (QualityPreset::UltraSharp, 60),
                _ => (QualityPreset::Balanced, 60),
            };
            h.set_quality(preset, fps);
        });
    }
    {
        let h = handle.clone();
        win.on_set_codec(move |codec_idx| {
            let codec = match codec_idx {
                1 => VideoCodec::DirtyTilesLz4,
                2 => VideoCodec::H264AnnexB,
                _ => VideoCodec::DirtyTilesJpeg,
            };
            h.set_codec(codec);
        });
    }
    {
        let h = handle.clone();
        win.on_request_keyframe(move || h.request_keyframe());
    }
    {
        let h = handle.clone();
        win.on_toggle_audio_mute(move |muted| h.set_audio_muted(muted));
    }
    {
        let h = handle.clone();
        win.on_toggle_clipboard_sync(move |enabled| h.set_clipboard_sync(enabled));
    }
    {
        let win_weak = win.as_weak();
        win.on_toggle_fullscreen(move || {
            if let Some(w) = win_weak.upgrade() {
                let next_fs = !w.get_is_fullscreen();
                let _ = w.window().with_winit_window(|ww| {
                    if next_fs {
                        ww.set_fullscreen(Some(Fullscreen::Borderless(None)));
                    } else {
                        ww.set_fullscreen(None);
                    }
                });
                w.set_is_fullscreen(next_fs);
            }
        });
    }
    {
        let h = handle.clone();
        win.on_send_special_action(move |code| {
            let action = match code {
                0 => SpecialSystemAction::CtrlAltDelete,
                1 => SpecialSystemAction::LockWorkstation,
                2 => SpecialSystemAction::ShowDesktop,
                3 => SpecialSystemAction::OpenTaskManager,
                _ => SpecialSystemAction::ToggleStartMenu,
            };
            h.send_input(InputEvent::SpecialAction(action));
        });
    }

    // ─── Chat callbacks (auto-scroll + typing state) ───
    {
        let win_weak = win.as_weak();
        win.on_open_chat(move || {
            if let Some(w) = win_weak.upgrade() {
                w.set_chat_open(true);
                w.set_unread_chat(0);
                w.invoke_scroll_chat_to_bottom();
            }
        });
    }
    {
        let st = state.clone();
        let sid = session_id.clone();
        let chat_m = chat_model.clone();
        let win_weak = win.as_weak();
        win.on_send_chat(move |body| {
            let trimmed = body.trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            st.send_session_typing(&sid, false, false);
            if let Ok(ChatPacket::TextMessage {
                id,
                sender_name,
                body,
                sent_unix_ms,
                ..
            }) = st.send_session_chat(&sid, trimmed, false)
            {
                chat_m.push(ChatMsgItem {
                    id: SharedString::from(id),
                    sender: SharedString::from(sender_name),
                    body: SharedString::from(body),
                    time_str: SharedString::from(format_local_hhmm(sent_unix_ms)),
                    is_mine: true,
                });
                if let Some(w) = win_weak.upgrade() {
                    w.invoke_scroll_chat_to_bottom();
                }
            }
        });
    }
    {
        let st = state.clone();
        let sid = session_id.clone();
        let last_typing_sent = Rc::new(RefCell::new(
            Instant::now()
                .checked_sub(Duration::from_secs(5))
                .unwrap_or_else(Instant::now),
        ));
        win.on_chat_draft_edited(move |txt| {
            let has_text = !txt.trim().is_empty();
            if !has_text {
                st.send_session_typing(&sid, false, false);
                return;
            }
            if last_typing_sent.borrow().elapsed() >= Duration::from_secs(2) {
                *last_typing_sent.borrow_mut() = Instant::now();
                st.send_session_typing(&sid, true, false);
            }
        });
    }

    // ─── File Transfer helpers ───
    let load_local_dir = {
        let st = state.clone();
        let rt_h = rt.clone();
        let win_weak = win.as_weak();
        Rc::new(move |path: String| {
            let st_c = st.clone();
            let ww = win_weak.clone();
            rt_h.spawn(async move {
                let res = st_c.list_local_dir(&path).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww.upgrade() {
                        match res {
                            Ok(dto) => {
                                w.set_local_path(SharedString::from(&dto.current_path));
                                w.set_local_parent_path(SharedString::from(
                                    dto.parent_path.unwrap_or_default(),
                                ));
                                w.set_selected_local_path(SharedString::new());
                                w.set_selected_local_is_dir(false);
                                w.set_local_entries(ModelRc::from(Rc::new(VecModel::from(
                                    map_file_entries(dto.entries),
                                ))));
                            }
                            Err(e) => {
                                w.set_file_status_error(true);
                                w.set_file_status_msg(SharedString::from(e));
                            }
                        }
                    }
                });
            });
        })
    };

    let load_remote_dir = {
        let st = state.clone();
        let rt_h = rt.clone();
        let win_weak = win.as_weak();
        let sid = session_id.clone();
        Rc::new(move |path: String| {
            let st_c = st.clone();
            let ww = win_weak.clone();
            let sid_c = sid.clone();
            rt_h.spawn(async move {
                let res = st_c.list_remote_dir(&sid_c, path).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww.upgrade() {
                        match res {
                            Ok(dto) => {
                                w.set_remote_path(SharedString::from(&dto.current_path));
                                w.set_remote_parent_path(SharedString::from(
                                    dto.parent_path.unwrap_or_default(),
                                ));
                                w.set_selected_remote_path(SharedString::new());
                                w.set_selected_remote_name(SharedString::new());
                                w.set_selected_remote_is_dir(false);
                                w.set_remote_entries(ModelRc::from(Rc::new(VecModel::from(
                                    map_file_entries(dto.entries),
                                ))));
                            }
                            Err(e) => {
                                w.set_file_status_error(true);
                                w.set_file_status_msg(SharedString::from(e));
                            }
                        }
                    }
                });
            });
        })
    };

    {
        let win_weak = win.as_weak();
        let ld_loc = load_local_dir.clone();
        let ld_rem = load_remote_dir.clone();
        win.on_open_file_manager(move || {
            if let Some(w) = win_weak.upgrade() {
                w.set_file_manager_open(true);
                let cur_l = w.get_local_path().to_string();
                let cur_r = w.get_remote_path().to_string();
                ld_loc(cur_l);
                ld_rem(cur_r);
            }
        });
    }
    {
        let ld_loc = load_local_dir.clone();
        win.on_nav_local_dir(move |p| ld_loc(p.to_string()));
    }
    {
        let win_weak = win.as_weak();
        let ld_loc = load_local_dir.clone();
        win.on_nav_local_up(move || {
            if let Some(w) = win_weak.upgrade() {
                let parent = w.get_local_parent_path().to_string();
                ld_loc(parent);
            }
        });
    }
    {
        let ld_rem = load_remote_dir.clone();
        win.on_nav_remote_dir(move |p| ld_rem(p.to_string()));
    }
    {
        let win_weak = win.as_weak();
        let ld_rem = load_remote_dir.clone();
        win.on_nav_remote_up(move || {
            if let Some(w) = win_weak.upgrade() {
                let parent = w.get_remote_parent_path().to_string();
                ld_rem(parent);
            }
        });
    }
    {
        let win_weak = win.as_weak();
        let ld_loc = load_local_dir.clone();
        let ld_rem = load_remote_dir.clone();
        win.on_refresh_files(move || {
            if let Some(w) = win_weak.upgrade() {
                ld_loc(w.get_local_path().to_string());
                ld_rem(w.get_remote_path().to_string());
            }
        });
    }
    {
        let h = handle.clone();
        let rt_h = rt.clone();
        let win_weak = win.as_weak();
        win.on_upload_selected_file(move || {
            let Some(w) = win_weak.upgrade() else { return };
            let local_p = w.get_selected_local_path().to_string();
            let remote_dir = w.get_remote_path().to_string();
            if local_p.is_empty() || remote_dir.is_empty() {
                return;
            }
            let hc = h.clone();
            let ww = win_weak.clone();
            let rdir_refresh = remote_dir.clone();
            rt_h.spawn(async move {
                let res = hc.upload_path_recursive(local_p, remote_dir).await;
                let refreshed = if res.is_ok() {
                    hc.list_remote_dir(rdir_refresh).await.ok()
                } else {
                    None
                };
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww.upgrade() {
                        match res {
                            Ok(count) => {
                                w.set_file_status_error(false);
                                w.set_file_status_msg(SharedString::from(format!(
                                    "Đã gửi xong {count} tệp!"
                                )));
                                if let Some((cp, pp, entries)) = refreshed {
                                    w.set_remote_path(SharedString::from(cp));
                                    w.set_remote_parent_path(SharedString::from(
                                        pp.unwrap_or_default(),
                                    ));
                                    w.set_remote_entries(ModelRc::from(Rc::new(VecModel::from(
                                        map_file_entries(entries),
                                    ))));
                                }
                            }
                            Err(e) => {
                                w.set_file_status_error(true);
                                w.set_file_status_msg(SharedString::from(e));
                            }
                        }
                    }
                });
            });
        });
    }
    {
        let h = handle.clone();
        let rt_h = rt.clone();
        let win_weak = win.as_weak();
        win.on_pick_and_upload_file(move || {
            let Some(w) = win_weak.upgrade() else { return };
            let remote_dir = w.get_remote_path().to_string();
            if remote_dir.is_empty() {
                return;
            }
            let hc = h.clone();
            let ww = win_weak.clone();
            rt_h.spawn(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title("Chọn một hoặc nhiều tệp gửi sang máy đối tác")
                    .pick_files()
                    .await;
                let Some(files) = picked else { return };
                if files.is_empty() {
                    return;
                }
                let mut ok_count = 0usize;
                let mut last_err = None;
                for file_handle in files {
                    let local_p = file_handle.path().to_string_lossy().to_string();
                    match hc.upload_file(local_p, remote_dir.clone()).await {
                        Ok(_) => ok_count += 1,
                        Err(e) => last_err = Some(e),
                    }
                }
                let refreshed = hc.list_remote_dir(remote_dir).await.ok();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww.upgrade() {
                        if let Some((cp, pp, entries)) = refreshed {
                            w.set_remote_path(SharedString::from(cp));
                            w.set_remote_parent_path(SharedString::from(pp.unwrap_or_default()));
                            w.set_remote_entries(ModelRc::from(Rc::new(VecModel::from(
                                map_file_entries(entries),
                            ))));
                        }
                        if let Some(err) = last_err {
                            w.set_file_status_error(true);
                            w.set_file_status_msg(SharedString::from(err));
                        } else {
                            w.set_file_status_error(false);
                            w.set_file_status_msg(SharedString::from(format!(
                                "Đã gửi thành công {ok_count} tệp"
                            )));
                        }
                    }
                });
            });
        });
    }
    {
        let h = handle.clone();
        let rt_h = rt.clone();
        let win_weak = win.as_weak();
        let st = state.clone();
        win.on_download_selected_file(move || {
            let Some(w) = win_weak.upgrade() else { return };
            let remote_p = w.get_selected_remote_path().to_string();
            let remote_is_dir = w.get_selected_remote_is_dir();
            let local_dir = w.get_local_path().to_string();
            if remote_p.is_empty() || local_dir.is_empty() {
                return;
            }
            let hc = h.clone();
            let st_c = st.clone();
            let ww = win_weak.clone();
            let ldir_refresh = local_dir.clone();
            rt_h.spawn(async move {
                let res = hc
                    .download_entry_recursive(remote_p, remote_is_dir, local_dir)
                    .await;
                let refreshed = if res.is_ok() {
                    st_c.list_local_dir(&ldir_refresh).await.ok()
                } else {
                    None
                };
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww.upgrade() {
                        match res {
                            Ok(count) => {
                                w.set_file_status_error(false);
                                w.set_file_status_msg(SharedString::from(format!(
                                    "Đã tải về {count} tệp!"
                                )));
                                if let Some(dto) = refreshed {
                                    w.set_local_path(SharedString::from(dto.current_path));
                                    w.set_local_parent_path(SharedString::from(
                                        dto.parent_path.unwrap_or_default(),
                                    ));
                                    w.set_local_entries(ModelRc::from(Rc::new(VecModel::from(
                                        map_file_entries(dto.entries),
                                    ))));
                                }
                            }
                            Err(e) => {
                                w.set_file_status_error(true);
                                w.set_file_status_msg(SharedString::from(e));
                            }
                        }
                    }
                });
            });
        });
    }
    {
        let st = state.clone();
        let rt_h = rt.clone();
        let sid = session_id.clone();
        let win_weak = win.as_weak();
        win.on_create_remote_folder(move |name| {
            let Some(w) = win_weak.upgrade() else { return };
            let cur = w.get_remote_path().to_string();
            let clean = name.trim().to_string();
            if cur.is_empty() || clean.is_empty() {
                return;
            }
            let target = join_remote_path(&cur, &clean);
            let st_c = st.clone();
            let sid_c = sid.clone();
            let ww = win_weak.clone();
            rt_h.spawn(async move {
                let res = st_c.create_remote_dir(&sid_c, target).await;
                let refreshed = if res.is_ok() {
                    st_c.list_remote_dir(&sid_c, cur).await.ok()
                } else {
                    None
                };
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww.upgrade() {
                        match res {
                            Ok(()) => {
                                w.set_file_status_error(false);
                                w.set_file_status_msg(SharedString::from("Đã tạo thư mục mới"));
                                if let Some(dto) = refreshed {
                                    w.set_remote_entries(ModelRc::from(Rc::new(VecModel::from(
                                        map_file_entries(dto.entries),
                                    ))));
                                }
                            }
                            Err(e) => {
                                w.set_file_status_error(true);
                                w.set_file_status_msg(SharedString::from(e));
                            }
                        }
                    }
                });
            });
        });
    }
    {
        let st = state.clone();
        let rt_h = rt.clone();
        let sid = session_id.clone();
        let win_weak = win.as_weak();
        win.on_rename_selected_remote(move |new_name| {
            let Some(w) = win_weak.upgrade() else { return };
            let sel = w.get_selected_remote_path().to_string();
            let cur = w.get_remote_path().to_string();
            let clean = new_name.trim().to_string();
            if sel.is_empty() || cur.is_empty() || clean.is_empty() {
                return;
            }
            let target = join_remote_path(&cur, &clean);
            let st_c = st.clone();
            let sid_c = sid.clone();
            let ww = win_weak.clone();
            rt_h.spawn(async move {
                let res = st_c.rename_remote_entry(&sid_c, sel, target).await;
                let refreshed = if res.is_ok() {
                    st_c.list_remote_dir(&sid_c, cur).await.ok()
                } else {
                    None
                };
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww.upgrade() {
                        match res {
                            Ok(()) => {
                                w.set_selected_remote_path(SharedString::new());
                                w.set_selected_remote_name(SharedString::new());
                                w.set_file_status_error(false);
                                w.set_file_status_msg(SharedString::from("Đã đổi tên thành công"));
                                if let Some(dto) = refreshed {
                                    w.set_remote_entries(ModelRc::from(Rc::new(VecModel::from(
                                        map_file_entries(dto.entries),
                                    ))));
                                }
                            }
                            Err(e) => {
                                w.set_file_status_error(true);
                                w.set_file_status_msg(SharedString::from(e));
                            }
                        }
                    }
                });
            });
        });
    }
    {
        let st = state.clone();
        let rt_h = rt.clone();
        let sid = session_id.clone();
        let win_weak = win.as_weak();
        win.on_delete_selected_remote(move || {
            let Some(w) = win_weak.upgrade() else { return };
            let sel = w.get_selected_remote_path().to_string();
            let cur = w.get_remote_path().to_string();
            if sel.is_empty() {
                return;
            }
            let st_c = st.clone();
            let sid_c = sid.clone();
            let ww = win_weak.clone();
            rt_h.spawn(async move {
                let res = st_c.delete_remote_entry(&sid_c, sel).await;
                let refreshed = if res.is_ok() {
                    st_c.list_remote_dir(&sid_c, cur).await.ok()
                } else {
                    None
                };
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww.upgrade() {
                        match res {
                            Ok(()) => {
                                w.set_selected_remote_path(SharedString::new());
                                w.set_selected_remote_name(SharedString::new());
                                w.set_file_status_error(false);
                                w.set_file_status_msg(SharedString::from("Đã xóa mục đã chọn"));
                                if let Some(dto) = refreshed {
                                    w.set_remote_entries(ModelRc::from(Rc::new(VecModel::from(
                                        map_file_entries(dto.entries),
                                    ))));
                                }
                            }
                            Err(e) => {
                                w.set_file_status_error(true);
                                w.set_file_status_msg(SharedString::from(e));
                            }
                        }
                    }
                });
            });
        });
    }
    {
        let h = handle.clone();
        win.on_cancel_transfer(move |tid| h.cancel_transfer(&tid));
    }
    {
        let tm = transfers_model.clone();
        win.on_clear_finished_transfers(move || {
            let mut idx = 0;
            while idx < tm.row_count() {
                if let Some(item) = tm.row_data(idx) {
                    if item.status.as_str() != "running" {
                        tm.remove(idx);
                        continue;
                    }
                }
                idx += 1;
            }
        });
    }

    // ─── Reconnect callback (khi bị ngắt kết nối tạm thời) ───
    {
        let mgr_c = mgr.clone();
        let st_c = state.clone();
        let rt_h = rt.clone();
        let sid_c = session_id.clone();
        let win_weak = win.as_weak();
        win.on_reconnect_session(move || {
            let creds_opt = {
                let m = mgr_c.borrow();
                m.sessions.get(&sid_c).and_then(|o| {
                    o.reconnect_creds
                        .as_ref()
                        .map(|c| (c.partner_id.clone(), c.password.clone(), c.mode))
                })
            };
            let Some((pid, pw, mode)) = creds_opt else {
                return;
            };
            if let Some(w) = win_weak.upgrade() {
                if w.get_reconnecting() {
                    return;
                }
                w.set_reconnecting(true);
            }
            let st_inner = st_c.clone();
            let rt_inner = rt_h.clone();
            let old_sid = sid_c.clone();
            let ww_inner = win_weak.clone();
            rt_h.spawn(async move {
                let res = st_inner.connect_to_partner(&pid, &pw, mode).await;
                let _ = slint::invoke_from_event_loop(move || match res {
                    Ok(new_summary) => {
                        crate::app_controller::replace_reconnected_session_on_ui(
                            old_sid,
                            st_inner,
                            rt_inner,
                            new_summary,
                            ReconnectCredentials {
                                partner_id: pid,
                                password: pw,
                                mode,
                            },
                        );
                    }
                    Err(err) => {
                        if let Some(w) = ww_inner.upgrade() {
                            w.set_reconnecting(false);
                            w.set_disconnect_reason(SharedString::from(format!(
                                "Kết nối lại thất bại: {err}"
                            )));
                        }
                    }
                });
            });
        });
    }

    // ─── Disconnect & Close cleanup ───
    {
        let mgr_c = mgr.clone();
        let st_c = state.clone();
        let sid_c = session_id.clone();
        let on_cnt = on_viewer_count_changed.clone();
        win.on_disconnect_session(move || {
            st_c.disconnect_session(&sid_c, false);
            let removed = mgr_c.borrow_mut().sessions.remove(&sid_c);
            if let Some(open) = removed {
                open.handle.set_frame_notifier(None);
                open.handle.set_cursor_notifier(None);
                let _ = open.window.hide();
            }
            on_cnt();
        });
    }

    // ─── Raw Winit Keyboard Scancodes + IME + ScaleFactor + Drag&Drop + Esc + Focus Release ───
    {
        let h_ev = handle.clone();
        let win_weak = win.as_weak();
        let mgr_c = mgr.clone();
        let st_c = state.clone();
        let rt_ev = rt.clone();
        let sid_c = session_id.clone();
        let on_cnt = on_viewer_count_changed.clone();

        win.window().on_winit_window_event(move |_winit_win, ev| {
            match ev {
                WinitWindowEvent::CloseRequested => {
                    st_c.disconnect_session(&sid_c, false);
                    let removed = mgr_c.borrow_mut().sessions.remove(&sid_c);
                    if let Some(open) = removed {
                        open.handle.set_frame_notifier(None);
                        open.handle.set_cursor_notifier(None);
                        let _ = open.window.hide();
                    }
                    on_cnt();
                    return EventResult::PreventDefault;
                }
                WinitWindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                    if let Some(w) = win_weak.upgrade() {
                        w.set_ui_scale_factor((*scale_factor as f32).max(0.5));
                    }
                }
                WinitWindowEvent::Focused(false) => {
                    h_ev.send_input(InputEvent::ReleaseAllModifiers);
                }
                WinitWindowEvent::DroppedFile(path) => {
                    let Some(w) = win_weak.upgrade() else {
                        return EventResult::Propagate;
                    };
                    if !w.get_host_allow_file() || w.get_disconnected() {
                        return EventResult::Propagate;
                    }
                    let dropped_path = path.to_string_lossy().to_string();
                    let cur_remote = w.get_remote_path().to_string();
                    w.set_file_manager_open(true);
                    w.set_file_status_error(false);
                    w.set_file_status_msg(SharedString::from("Đang tải lên mục vừa kéo thả..."));

                    let hc = h_ev.clone();
                    let ww = win_weak.clone();
                    rt_ev.spawn(async move {
                        let target_remote = if cur_remote.is_empty() {
                            match hc.list_remote_dir(String::new()).await {
                                Ok((cp, _, entries)) => {
                                    if !cp.is_empty() {
                                        cp
                                    } else {
                                        entries
                                            .into_iter()
                                            .find(|e| e.is_dir)
                                            .map(|e| e.full_path)
                                            .unwrap_or_default()
                                    }
                                }
                                Err(_) => String::new(),
                            }
                        } else {
                            cur_remote
                        };
                        if target_remote.is_empty() {
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(w) = ww.upgrade() {
                                    w.set_file_status_error(true);
                                    w.set_file_status_msg(SharedString::from(
                                        "Hãy mở một thư mục bên máy đối tác trước khi kéo thả tệp.",
                                    ));
                                }
                            });
                            return;
                        }
                        let res = hc
                            .upload_path_recursive(dropped_path, target_remote.clone())
                            .await;
                        let refreshed = hc.list_remote_dir(target_remote).await.ok();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = ww.upgrade() {
                                if let Some((cp, pp, entries)) = refreshed {
                                    w.set_remote_path(SharedString::from(cp));
                                    w.set_remote_parent_path(SharedString::from(
                                        pp.unwrap_or_default(),
                                    ));
                                    w.set_remote_entries(ModelRc::from(Rc::new(VecModel::from(
                                        map_file_entries(entries),
                                    ))));
                                }
                                match res {
                                    Ok(count) => {
                                        w.set_file_status_error(false);
                                        w.set_file_status_msg(SharedString::from(format!(
                                            "Đã gửi xong {count} tệp kéo thả!"
                                        )));
                                    }
                                    Err(e) => {
                                        w.set_file_status_error(true);
                                        w.set_file_status_msg(SharedString::from(e));
                                    }
                                }
                            }
                        });
                    });
                    return EventResult::PreventDefault;
                }
                WinitWindowEvent::KeyboardInput { event, .. } => {
                    let Some(w) = win_weak.upgrade() else {
                        return EventResult::Propagate;
                    };
                    let pressed = event.state == ElementState::Pressed;

                    // Phím Esc đóng nhanh các hộp thoại phụ trong cửa sổ phiên
                    if pressed && matches!(event.physical_key, PhysicalKey::Code(KeyCode::Escape)) {
                        if w.get_delete_confirm_open() {
                            w.set_delete_confirm_open(false);
                            return EventResult::PreventDefault;
                        }
                        if w.get_rename_modal_open() {
                            w.set_rename_modal_open(false);
                            return EventResult::PreventDefault;
                        }
                        if w.get_actions_menu_open() {
                            w.set_actions_menu_open(false);
                            return EventResult::PreventDefault;
                        }
                        if w.get_chat_open() {
                            w.set_chat_open(false);
                            return EventResult::PreventDefault;
                        }
                    }

                    if w.get_view_only()
                        || w.get_session_locked_view_only()
                        || !w.get_host_allow_input()
                        || w.get_host_paused()
                        || w.get_file_manager_open()
                        || w.get_is_file_only()
                        || w.get_chat_open()
                        || w.get_actions_menu_open()
                        || w.get_disconnected()
                    {
                        return EventResult::Propagate;
                    }

                    let mapped = match event.physical_key {
                        PhysicalKey::Unidentified(NativeKeyCode::Windows(raw)) => {
                            from_windows_raw_scancode(raw)
                        }
                        PhysicalKey::Code(code) => {
                            let dbg_name = format!("{code:?}");
                            map_keycode_name_to_win_scancode(&dbg_name)
                        }
                        _ => None,
                    };

                    if let Some(sc) = mapped {
                        h_ev.send_input(InputEvent::KeyScancode {
                            scancode: sc.scancode,
                            extended: sc.extended,
                            pressed,
                        });
                        return EventResult::PreventDefault;
                    }
                }
                WinitWindowEvent::Ime(Ime::Commit(text)) => {
                    let Some(w) = win_weak.upgrade() else {
                        return EventResult::Propagate;
                    };
                    if !w.get_view_only()
                        && !w.get_session_locked_view_only()
                        && w.get_host_allow_input()
                        && !w.get_host_paused()
                        && !w.get_file_manager_open()
                        && !w.get_is_file_only()
                        && !w.get_chat_open()
                        && !w.get_actions_menu_open()
                        && !w.get_disconnected()
                        && !text.is_empty()
                    {
                        h_ev.send_input(InputEvent::UnicodeText { text: text.clone() });
                        return EventResult::PreventDefault;
                    }
                }
                _ => {}
            }
            EventResult::Propagate
        });
    }

    // ─── Zero-polling Coalesced Video Frame & Cursor Notifiers ───
    {
        let h_frame = handle.clone();
        let win_weak = win.as_weak();
        let last_gen = last_rendered_gen.clone();
        let pending = frame_wakeup_pending.clone();
        handle.set_frame_notifier(Some(Arc::new(move || {
            if pending.swap(true, Ordering::AcqRel) {
                return;
            }
            let h_inner = h_frame.clone();
            let ww = win_weak.clone();
            let lg = last_gen.clone();
            let pend_inner = pending.clone();
            if slint::invoke_from_event_loop(move || {
                pend_inner.store(false, Ordering::Release);
                let Some(w) = ww.upgrade() else { return };
                let (gen, maybe_frame) = h_inner.latest_frame();
                let Some(frame) = maybe_frame else { return };
                if lg.swap(gen, Ordering::AcqRel) == gen {
                    return;
                }
                let expected = (frame.width as usize) * (frame.height as usize) * 4;
                if frame.rgba.len() < expected {
                    return;
                }
                let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                    &frame.rgba[..expected],
                    frame.width,
                    frame.height,
                );
                w.set_frame_width(frame.width as i32);
                w.set_frame_height(frame.height as i32);
                w.set_frame_image(Image::from_rgba8(buf));
                if !w.get_has_frame() {
                    w.set_has_frame(true);
                }
            })
            .is_err()
            {
                pending.store(false, Ordering::Release);
            }
        })));
    }

    {
        let h_cur = handle.clone();
        let win_weak = win.as_weak();
        let last_hash = last_shape_hash.clone();
        let pending = cursor_wakeup_pending.clone();
        handle.set_cursor_notifier(Some(Arc::new(move || {
            if pending.swap(true, Ordering::AcqRel) {
                return;
            }
            let h_inner = h_cur.clone();
            let ww = win_weak.clone();
            let lh = last_hash.clone();
            let pend_inner = pending.clone();
            if slint::invoke_from_event_loop(move || {
                pend_inner.store(false, Ordering::Release);
                let Some(w) = ww.upgrade() else { return };
                let (pos, shape_opt) = h_inner.cursor_snapshot();
                w.set_cursor_visible(pos.visible);
                w.set_cursor_x_norm(pos.x_norm);
                w.set_cursor_y_norm(pos.y_norm);

                if let Some(shape) = shape_opt {
                    if shape.shape_hash != 0 && lh.load(Ordering::Acquire) == shape.shape_hash {
                        return;
                    }
                    let expected = (shape.width as usize) * (shape.height as usize) * 4;
                    if shape.width > 0 && shape.height > 0 && shape.rgba_bytes.len() >= expected {
                        let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                            &shape.rgba_bytes[..expected],
                            shape.width as u32,
                            shape.height as u32,
                        );
                        w.set_cursor_image(Image::from_rgba8(buf));
                        w.set_cursor_width(shape.width as i32);
                        w.set_cursor_height(shape.height as i32);
                        w.set_cursor_hotspot_x(shape.hotspot_x as i32);
                        w.set_cursor_hotspot_y(shape.hotspot_y as i32);
                        lh.store(shape.shape_hash, Ordering::Release);
                    }
                }
            })
            .is_err()
            {
                pending.store(false, Ordering::Release);
            }
        })));
    }

    let _ = win.show();
    configure_session_winit_window(&win, is_dark);

    if is_file_only {
        load_local_dir(String::new());
        load_remote_dir(String::new());
    }

    mgr.borrow_mut().sessions.insert(
        session_id,
        OpenSessionWindow {
            window: win,
            handle,
            chat_model,
            transfers_model,
            typing_clear_timer: Timer::default(),
            reconnect_creds,
        },
    );
}

pub fn apply_telemetry_event(mgr: &SessionWindowManager, tel: SessionTelemetry) {
    if let Some(open) = mgr.sessions.get(&tel.session_id) {
        let label = format!(
            "{} FPS • {} ms • {} Kbps • {}",
            tel.fps, tel.rtt_ms, tel.kbps, tel.codec
        );
        open.window.set_telemetry_text(SharedString::from(label));
    }
}

pub fn apply_permissions_event(
    mgr: &SessionWindowManager,
    session_id: &str,
    perms: HostPermissions,
) {
    if let Some(open) = mgr.sessions.get(session_id) {
        open.window.set_host_allow_input(perms.allow_input);
        open.window.set_host_allow_audio(perms.allow_audio);
        open.window.set_host_allow_file(perms.allow_file_transfer);
        open.window.set_host_allow_system(perms.allow_system_actions);
        open.window.set_host_allow_clipboard(perms.allow_clipboard);
    }
}

pub fn apply_monitors_event(
    mgr: &SessionWindowManager,
    session_id: &str,
    monitors: &[MonitorDescriptor],
) {
    if let Some(open) = mgr.sessions.get(session_id) {
        let is_en = open.window.global::<Theme>().get_is_en();
        open.window
            .set_monitors(build_monitor_options(monitors, is_en));

        let cur_idx = open.window.get_selected_monitor_idx();
        let still_exists = cur_idx < 0 || monitors.iter().any(|m| m.index as i32 == cur_idx);
        if !still_exists {
            let fallback = pick_initial_monitor_idx(monitors);
            open.window.set_selected_monitor_idx(fallback);
            open.handle
                .select_monitor(if fallback >= 0 { Some(fallback as u8) } else { None });
        }
    }
}

pub fn apply_host_paused_event(mgr: &SessionWindowManager, session_id: &str, paused: bool) {
    if let Some(open) = mgr.sessions.get(session_id) {
        open.window.set_host_paused(paused);
        if paused {
            open.handle.send_input(InputEvent::ReleaseAllModifiers);
        }
    }
}

pub fn apply_secure_desktop_event(
    mgr: &SessionWindowManager,
    session_id: &str,
    on_uac: bool,
    capturable: bool,
) {
    if let Some(open) = mgr.sessions.get(session_id) {
        open.window.set_secure_desktop_uac(on_uac);
        open.window.set_secure_desktop_capturable(capturable);
    }
}

pub fn apply_disconnected_event(mgr: &SessionWindowManager, session_id: &str, reason: String) {
    if let Some(open) = mgr.sessions.get(session_id) {
        open.window.set_disconnected(true);
        open.window.set_reconnecting(false);
        open.window
            .set_disconnect_reason(SharedString::from(reason));
    }
}

pub fn apply_viewer_chat_event(mgr: &SessionWindowManager, session_id: &str, pkt: ChatPacket) {
    if let Some(open) = mgr.sessions.get(session_id) {
        match pkt {
            ChatPacket::TextMessage {
                id,
                sender_name,
                body,
                sent_unix_ms,
                ..
            } => {
                open.window.set_peer_typing(false);
                open.chat_model.push(ChatMsgItem {
                    id: SharedString::from(id),
                    sender: SharedString::from(sender_name),
                    body: SharedString::from(body),
                    time_str: SharedString::from(format_local_hhmm(sent_unix_ms)),
                    is_mine: false,
                });
                if open.window.get_chat_open() {
                    open.window.invoke_scroll_chat_to_bottom();
                } else {
                    let prev = open.window.get_unread_chat();
                    open.window.set_unread_chat(prev + 1);
                }
            }
            ChatPacket::TypingState { is_typing } => {
                open.window.set_peer_typing(is_typing);
                if is_typing {
                    let ww = open.window.as_weak();
                    open.typing_clear_timer.start(
                        TimerMode::SingleShot,
                        Duration::from_secs(4),
                        move || {
                            if let Some(w) = ww.upgrade() {
                                w.set_peer_typing(false);
                            }
                        },
                    );
                }
            }
        }
    }
}

pub fn apply_transfer_progress_event(
    mgr: &SessionWindowManager,
    ev: FileTransferProgressEvent,
) {
    let Some(open) = mgr.sessions.get(&ev.session_id) else {
        return;
    };
    let pct = if ev.total_bytes == 0 {
        if ev.status == "completed" {
            100.0
        } else {
            0.0
        }
    } else {
        ((ev.transferred_bytes as f64 / ev.total_bytes as f64) * 100.0).clamp(0.0, 100.0) as f32
    };
    let item = TransferTaskItem {
        transfer_id: SharedString::from(&ev.transfer_id),
        file_name: SharedString::from(&ev.file_name),
        direction: SharedString::from(&ev.direction),
        percent: pct,
        speed_str: SharedString::from(format!("{:.1} MB/s", ev.speed_mbps)),
        size_str: SharedString::from(format!(
            "{} / {}",
            format_bytes_human(ev.transferred_bytes),
            format_bytes_human(ev.total_bytes)
        )),
        status: SharedString::from(&ev.status),
        error: SharedString::from(ev.error.unwrap_or_default()),
    };

    for i in 0..open.transfers_model.row_count() {
        if let Some(existing) = open.transfers_model.row_data(i) {
            if existing.transfer_id.as_str() == ev.transfer_id {
                open.transfers_model.set_row_data(i, item);
                return;
            }
        }
    }
    open.transfers_model.insert(0, item);
    while open.transfers_model.row_count() > MAX_TRANSFER_QUEUE_ITEMS {
        open.transfers_model
            .remove(open.transfers_model.row_count() - 1);
    }
}
