use crate::{
    autostart,
    config::save_settings_with_secret,
    window_effects, AppSharedState,
};
use mv_protocol::format_partner_id;
use std::sync::{atomic::Ordering, Arc};
use tauri::{
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
    App, AppHandle, Emitter, Manager, Wry,
};
use tracing::{info, warn};

const TRAY_ID: &str = "minviewer-tray";
const MENU_HEADER_ID: &str = "tray_header_status";
const MENU_OPEN_ID: &str = "tray_open_window";
const MENU_COPY_CREDS_ID: &str = "tray_copy_credentials";
const MENU_AUTOSTART_ID: &str = "tray_toggle_autostart";
const MENU_MIN_TO_TRAY_ID: &str = "tray_toggle_min_to_tray";
const MENU_QUIT_ID: &str = "tray_quit_app";

/// Bộ điều khiển biểu tượng & menu chuột phải dưới khay hệ thống Windows
pub struct TrayController {
    tray: TrayIcon<Wry>,
    header_item: MenuItem<Wry>,
    open_item: MenuItem<Wry>,
    copy_item: MenuItem<Wry>,
    chk_autostart: CheckMenuItem<Wry>,
    chk_min_to_tray: CheckMenuItem<Wry>,
    quit_item: MenuItem<Wry>,
}

struct TrayLabels {
    connecting_header: &'static str,
    open_window: &'static str,
    copy_creds: &'static str,
    launch_startup: &'static str,
    min_to_tray: &'static str,
    quit_app: &'static str,
    starting_tooltip: &'static str,
}

fn tray_labels_for_lang(lang: &str) -> TrayLabels {
    if lang.eq_ignore_ascii_case("en") {
        TrayLabels {
            connecting_header: "MinViewer • Connecting P2P...",
            open_window: "Open MinViewer",
            copy_creds: "Copy ID & Password",
            launch_startup: "Launch at Windows startup",
            min_to_tray: "Close button minimizes to tray",
            quit_app: "Quit MinViewer completely",
            starting_tooltip: "MinViewer — Starting P2P network...",
        }
    } else {
        TrayLabels {
            connecting_header: "MinViewer • Đang kết nối P2P...",
            open_window: "Mở cửa sổ MinViewer",
            copy_creds: "Sao chép ID & Mật khẩu",
            launch_startup: "Khởi động cùng Windows",
            min_to_tray: "Đóng cửa sổ sẽ ẩn xuống khay",
            quit_app: "Thoát hoàn toàn MinViewer",
            starting_tooltip: "MinViewer — Đang khởi động mạng P2P...",
        }
    }
}

impl TrayController {
    /// Đồng bộ văn bản trạng thái, ngôn ngữ VI/EN, tooltip và dấu tick trên menu khay từ `AppSharedState`
    pub fn sync_from_state(&self, state: &Arc<AppSharedState>) {
        let partner_id = state.cached_partner_id.read().clone();
        let active_hosts = state.host_sessions.read().len();
        let (launch_at_startup, minimize_to_tray, lang) = {
            let s = state.settings.read();
            (s.launch_at_startup, s.minimize_to_tray, s.language.clone())
        };
        let is_en = lang.eq_ignore_ascii_case("en");
        let labels = tray_labels_for_lang(&lang);
        let autostart_blocked = state.autostart_blocked_reason.read().is_some();

        let header_text = match &partner_id {
            Some(pid) if !pid.is_empty() => format!("MinViewer • ID: {}", format_partner_id(pid)),
            _ => labels.connecting_header.to_string(),
        };

        let tooltip = if active_hosts > 0 {
            if is_en {
                format!("MinViewer — {active_hosts} active incoming session(s)")
            } else {
                format!("MinViewer — Đang có {active_hosts} phiên điều khiển đến")
            }
        } else if let Some(pid) = &partner_id {
            if is_en {
                format!("MinViewer — Ready (ID: {})", format_partner_id(pid))
            } else {
                format!("MinViewer — Sẵn sàng (ID: {})", format_partner_id(pid))
            }
        } else {
            labels.starting_tooltip.to_string()
        };

        let _ = self.header_item.set_text(header_text);
        let _ = self.open_item.set_text(labels.open_window);
        let _ = self.copy_item.set_text(labels.copy_creds);
        let _ = self.chk_autostart.set_text(labels.launch_startup);
        let _ = self.chk_autostart.set_checked(launch_at_startup);
        let _ = self.chk_autostart.set_enabled(!autostart_blocked);
        let _ = self.chk_min_to_tray.set_text(labels.min_to_tray);
        let _ = self.chk_min_to_tray.set_checked(minimize_to_tray);
        let _ = self.quit_item.set_text(labels.quit_app);
        let _ = self.tray.set_tooltip(Some(tooltip));
    }
}

/// Khôi phục cửa sổ chính từ khay hệ thống, áp lại kính mờ DWM và đưa lên tiêu điểm
pub fn restore_main_window(app: &AppHandle, state: &Arc<AppSharedState>) {
    // Cập nhật lại trạng thái Registry thực tế phòng khi người dùng đổi trong Task Manager
    let auto_status = autostart::query_autostart_status();
    *state.autostart_disabled_by_os.write() = auto_status.disabled_by_os;
    *state.autostart_blocked_reason.write() = auto_status.blocked_reason.clone();
    *state.autostart_blocked_reason_code.write() = auto_status.blocked_reason_code.clone();
    {
        let mut cfg = state.settings.write();
        if cfg.launch_at_startup != auto_status.enabled {
            cfg.launch_at_startup = auto_status.enabled;
            let enc = state.encrypted_unattended_b64.read().clone();
            save_settings_with_secret(&cfg, &enc);
            let _ = app.emit("settings:updated", cfg.clone());
        }
    }
    if let Some(ctrl) = state.tray_controller.read().as_ref() {
        ctrl.sync_from_state(state);
    }

    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let (theme, material, perf_mode) = {
            let s = state.settings.read();
            (
                s.theme.clone(),
                s.backdrop_material.clone(),
                s.performance_mode.clone(),
            )
        };
        let effective_mat = window_effects::resolve_effective_backdrop(&perf_mode, &material);
        let applied = window_effects::apply_native_backdrop(&win, &theme, effective_mat);
        *state.active_backdrop.write() = applied.clone();
        let _ = app.emit("window:backdrop-changed", &applied);
        let _ = win.set_focus();
    }
}

/// Thu gọn cửa sổ chính xuống khay hệ thống
pub fn hide_main_window_to_tray(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
        let _ = app.emit("tray:minimized", ());
    }
}

/// Thoát hoàn toàn ứng dụng (đóng mọi cửa sổ phụ, ngắt P2P và dừng sạch `MinViewerService`)
pub fn request_explicit_quit(app: &AppHandle, state: &Arc<AppSharedState>) {
    info!("Người dùng yêu cầu thoát hoàn toàn MinViewer");
    state.explicit_quit.store(true, Ordering::SeqCst);
    for (lbl, win) in app.webview_windows() {
        if lbl != "main" {
            let _ = win.destroy();
        }
    }
    app.exit(0);
}

#[cfg(windows)]
pub(crate) fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    use windows::Win32::{
        Foundation::{GlobalFree, HANDLE},
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        },
    };
    const CF_UNICODETEXT: u32 = 13;

    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        OpenClipboard(None).map_err(|e| format!("Không thể mở Clipboard Windows: {e}"))?;
        let res = (|| -> Result<(), String> {
            EmptyClipboard().map_err(|e| format!("EmptyClipboard thất bại: {e}"))?;
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len)
                .map_err(|e| format!("GlobalAlloc thất bại: {e}"))?;
            let ptr = GlobalLock(hmem);
            if ptr.is_null() {
                let _ = GlobalFree(Some(hmem));
                return Err("GlobalLock trả về con trỏ rỗng".into());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
            let _ = GlobalUnlock(hmem);
            if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0))).is_err() {
                let _ = GlobalFree(Some(hmem));
                return Err("SetClipboardData thất bại".into());
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        res
    }
}

#[cfg(not(windows))]
pub(crate) fn copy_text_to_clipboard(_text: &str) -> Result<(), String> {
    Err("Sao chép Clipboard từ khay hệ thống chỉ hỗ trợ trên Windows".into())
}

/// Khởi tạo biểu tượng khay hệ thống Concept A cùng menu chuột phải động trong `setup()`
pub fn setup_tray(app: &App<Wry>, state: Arc<AppSharedState>) -> tauri::Result<TrayController> {
    let (launch_at_startup, minimize_to_tray, lang) = {
        let s = state.settings.read();
        (s.launch_at_startup, s.minimize_to_tray, s.language.clone())
    };
    let labels = tray_labels_for_lang(&lang);
    let autostart_blocked = state.autostart_blocked_reason.read().is_some();

    let header_item = MenuItem::with_id(
        app,
        MENU_HEADER_ID,
        labels.connecting_header,
        false,
        None::<&str>,
    )?;
    let open_item = MenuItem::with_id(
        app,
        MENU_OPEN_ID,
        labels.open_window,
        true,
        None::<&str>,
    )?;
    let copy_item = MenuItem::with_id(
        app,
        MENU_COPY_CREDS_ID,
        labels.copy_creds,
        true,
        None::<&str>,
    )?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let chk_autostart = CheckMenuItem::with_id(
        app,
        MENU_AUTOSTART_ID,
        labels.launch_startup,
        !autostart_blocked,
        launch_at_startup,
        None::<&str>,
    )?;
    let chk_min_to_tray = CheckMenuItem::with_id(
        app,
        MENU_MIN_TO_TRAY_ID,
        labels.min_to_tray,
        true,
        minimize_to_tray,
        None::<&str>,
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(
        app,
        MENU_QUIT_ID,
        labels.quit_app,
        true,
        None::<&str>,
    )?;

    let menu = Menu::with_items(
        app,
        &[
            &header_item,
            &open_item,
            &copy_item,
            &sep1,
            &chk_autostart,
            &chk_min_to_tray,
            &sep2,
            &quit_item,
        ],
    )?;

    let icon = Image::from_bytes(include_bytes!("../icons/32x32.png"))
        .or_else(|_| {
            app.default_window_icon()
                .cloned()
                .ok_or_else(|| tauri::Error::AssetNotFound("icons/32x32.png".into()))
        })?;

    let st_menu = state.clone();
    let st_click = state.clone();

    let tray = TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip(labels.starting_tooltip)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app_handle, event| {
            let id = event.id().as_ref();
            match id {
                MENU_OPEN_ID => {
                    restore_main_window(app_handle, &st_menu);
                }
                MENU_COPY_CREDS_ID => {
                    let pid = st_menu
                        .cached_partner_id
                        .read()
                        .clone()
                        .unwrap_or_else(|| "---------".into());
                    let pw = st_menu.session_password.read().clone();
                    let is_en = st_menu.settings.read().language.eq_ignore_ascii_case("en");
                    let payload = if is_en {
                        format!("MinViewer ID: {} | Password: {}", format_partner_id(&pid), pw)
                    } else {
                        format!("ID MinViewer: {} | Mật khẩu: {}", format_partner_id(&pid), pw)
                    };
                    // Đánh dấu nội bộ trước khi ghi Clipboard để Clipboard Sync tuyệt đối không gửi mật khẩu đi (P0-02)
                    mv_transfer::mark_internal_clipboard_text(&payload);
                    if let Err(e) = copy_text_to_clipboard(&payload) {
                        warn!("Sao chép thông tin kết nối từ khay hệ thống thất bại: {e}");
                    }
                }
                MENU_AUTOSTART_ID => {
                    let next_val = !st_menu.settings.read().launch_at_startup;
                    match autostart::set_autostart_enabled(next_val, st_menu.startup_opts.portable_flag) {
                        Ok(status) => {
                            *st_menu.autostart_disabled_by_os.write() = status.disabled_by_os;
                            *st_menu.autostart_blocked_reason.write() = status.blocked_reason.clone();
                            *st_menu.autostart_blocked_reason_code.write() = status.blocked_reason_code.clone();
                            let updated_cfg = {
                                let enc = st_menu.encrypted_unattended_b64.read().clone();
                                let mut cfg = st_menu.settings.write();
                                cfg.launch_at_startup = status.enabled;
                                save_settings_with_secret(&cfg, &enc);
                                cfg.clone()
                            };
                            let _ = app_handle.emit("settings:updated", &updated_cfg);
                        }
                        Err(e) => {
                            warn!("Không thể thay đổi mục Khởi động cùng Windows từ khay: {e}");
                        }
                    }
                    if let Some(ctrl) = st_menu.tray_controller.read().as_ref() {
                        ctrl.sync_from_state(&st_menu);
                    }
                }
                MENU_MIN_TO_TRAY_ID => {
                    let updated_cfg = {
                        let enc = st_menu.encrypted_unattended_b64.read().clone();
                        let mut cfg = st_menu.settings.write();
                        cfg.minimize_to_tray = !cfg.minimize_to_tray;
                        save_settings_with_secret(&cfg, &enc);
                        cfg.clone()
                    };
                    let _ = app_handle.emit("settings:updated", &updated_cfg);
                    if let Some(ctrl) = st_menu.tray_controller.read().as_ref() {
                        ctrl.sync_from_state(&st_menu);
                    }
                }
                MENU_QUIT_ID => {
                    request_explicit_quit(app_handle, &st_menu);
                }
                _ => {}
            }
        })
        .on_tray_icon_event(move |tray_handle, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                restore_main_window(tray_handle.app_handle(), &st_click);
            }
        })
        .build(app)?;

    let controller = TrayController {
        tray,
        header_item,
        open_item,
        copy_item,
        chk_autostart,
        chk_min_to_tray,
        quit_item,
    };
    controller.sync_from_state(&state);
    Ok(controller)
}
