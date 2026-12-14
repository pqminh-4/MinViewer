use mv_core::AppSharedState;
use mv_protocol::format_partner_id;
use std::sync::Arc;
use tray_icon::{
    menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem},
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};

const MENU_HEADER_ID: &str = "tray_header_status";
const MENU_OPEN_ID: &str = "tray_open_window";
const MENU_COPY_CREDS_ID: &str = "tray_copy_credentials";
const MENU_AUTOSTART_ID: &str = "tray_toggle_autostart";
const MENU_MIN_TO_TRAY_ID: &str = "tray_toggle_min_to_tray";
const MENU_QUIT_ID: &str = "tray_quit_app";

/// Giải mã PNG nhúng (`32x32.png`) sang `(rgba_bytes, width, height)` bằng crate `png` siêu nhẹ
pub fn decode_embedded_icon_rgba() -> Result<(Vec<u8>, u32, u32), String> {
    let raw = include_bytes!("../../../assets/icons/32x32.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&raw[..]));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("Lỗi đọc thông tin icon PNG: {e}"))?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("Lỗi giải mã khung icon PNG: {e}"))?;
    let bytes = &buf[..info.buffer_size()];

    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            let (chunks, _) = bytes.as_chunks::<3>();
            for chunk in chunks {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        _ => {
            return Err(format!(
                "Định dạng màu icon không hỗ trợ: {:?}",
                info.color_type
            ))
        }
    };
    Ok((rgba, info.width, info.height))
}

/// Các hành động phát sinh từ khay hệ thống Windows chuyển ra khỏi Win32 menu hook để xử lý bất đồng bộ an toàn
#[derive(Debug, Clone, Copy)]
pub enum TrayAction {
    RestoreMainWindow,
    CopyCredentials,
    ToggleAutostart,
    ToggleMinimizeToTray,
    ExplicitQuit,
}

/// Bộ điều khiển biểu tượng & menu chuột phải dưới khay hệ thống Windows (0% polling)
pub struct TrayController {
    tray: TrayIcon,
    header_item: MenuItem,
    open_item: MenuItem,
    copy_item: MenuItem,
    chk_autostart: CheckMenuItem,
    chk_min_to_tray: CheckMenuItem,
    quit_item: MenuItem,
}

impl TrayController {
    pub fn setup(
        state: Arc<AppSharedState>,
        on_action: impl Fn(TrayAction) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let (launch_at_startup, minimize_to_tray, is_en) = {
            let s = state.settings.read();
            (
                s.launch_at_startup,
                s.minimize_to_tray,
                s.language.eq_ignore_ascii_case("en"),
            )
        };
        let autostart_blocked = state.autostart_blocked_reason.read().is_some();

        let header_item = MenuItem::with_id(
            MenuId::new(MENU_HEADER_ID),
            if is_en {
                "MinViewer • Connecting P2P..."
            } else {
                "MinViewer • Đang kết nối P2P..."
            },
            false,
            None,
        );
        let open_item = MenuItem::with_id(
            MenuId::new(MENU_OPEN_ID),
            if is_en {
                "Open MinViewer"
            } else {
                "Mở cửa sổ MinViewer"
            },
            true,
            None,
        );
        let copy_item = MenuItem::with_id(
            MenuId::new(MENU_COPY_CREDS_ID),
            if is_en {
                "Copy ID & Password"
            } else {
                "Sao chép ID & Mật khẩu"
            },
            true,
            None,
        );
        let sep1 = PredefinedMenuItem::separator();
        let chk_autostart = CheckMenuItem::with_id(
            MenuId::new(MENU_AUTOSTART_ID),
            if is_en {
                "Launch at Windows Startup"
            } else {
                "Khởi động cùng Windows"
            },
            !autostart_blocked,
            launch_at_startup,
            None,
        );
        let chk_min_to_tray = CheckMenuItem::with_id(
            MenuId::new(MENU_MIN_TO_TRAY_ID),
            if is_en {
                "Minimize to tray on close"
            } else {
                "Đóng cửa sổ sẽ ẩn xuống khay"
            },
            true,
            minimize_to_tray,
            None,
        );
        let sep2 = PredefinedMenuItem::separator();
        let quit_item = MenuItem::with_id(
            MenuId::new(MENU_QUIT_ID),
            if is_en {
                "Quit MinViewer Completely"
            } else {
                "Thoát hoàn toàn MinViewer"
            },
            true,
            None,
        );

        let menu = Menu::new();
        menu.append_items(&[
            &header_item,
            &open_item,
            &copy_item,
            &sep1,
            &chk_autostart,
            &chk_min_to_tray,
            &sep2,
            &quit_item,
        ])
        .map_err(|e| format!("Không thể dựng menu khay hệ thống: {e}"))?;

        let (rgba, w, h) = decode_embedded_icon_rgba()?;
        let icon =
            Icon::from_rgba(rgba, w, h).map_err(|e| format!("Không thể tạo icon khay: {e}"))?;

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("MinViewer — Đang khởi động mạng P2P...")
            .with_icon(icon)
            .with_menu_on_left_click(false)
            .build()
            .map_err(|e| format!("Không thể tạo biểu tượng khay hệ thống: {e}"))?;

        let on_action = Arc::new(on_action);

        let act_menu = on_action.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| match event.id.0.as_str() {
            MENU_OPEN_ID => act_menu(TrayAction::RestoreMainWindow),
            MENU_COPY_CREDS_ID => act_menu(TrayAction::CopyCredentials),
            MENU_AUTOSTART_ID => act_menu(TrayAction::ToggleAutostart),
            MENU_MIN_TO_TRAY_ID => act_menu(TrayAction::ToggleMinimizeToTray),
            MENU_QUIT_ID => act_menu(TrayAction::ExplicitQuit),
            _ => {}
        }));

        let act_click = on_action;
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                act_click(TrayAction::RestoreMainWindow);
            }
        }));

        let ctrl = Self {
            tray,
            header_item,
            open_item,
            copy_item,
            chk_autostart,
            chk_min_to_tray,
            quit_item,
        };
        ctrl.sync_from_state(&state);
        Ok(ctrl)
    }

    pub fn sync_from_state(&self, state: &Arc<AppSharedState>) {
        let partner_id = state.cached_partner_id.read().clone();
        let active_hosts = state.host_sessions.read().len();
        let (launch_at_startup, minimize_to_tray, is_en) = {
            let s = state.settings.read();
            (
                s.launch_at_startup,
                s.minimize_to_tray,
                s.language.eq_ignore_ascii_case("en"),
            )
        };
        let autostart_blocked = state.autostart_blocked_reason.read().is_some();

        let header_text = match &partner_id {
            Some(pid) if !pid.is_empty() => format!("MinViewer • ID: {}", format_partner_id(pid)),
            _ => if is_en {
                "MinViewer • Connecting P2P..."
            } else {
                "MinViewer • Đang kết nối P2P..."
            }
            .to_string(),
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
        } else if is_en {
            "MinViewer — Starting P2P network...".to_string()
        } else {
            "MinViewer — Đang khởi động mạng P2P...".to_string()
        };

        self.header_item.set_text(header_text);
        self.open_item.set_text(if is_en {
            "Open MinViewer"
        } else {
            "Mở cửa sổ MinViewer"
        });
        self.copy_item.set_text(if is_en {
            "Copy ID & Password"
        } else {
            "Sao chép ID & Mật khẩu"
        });
        self.chk_autostart.set_text(if is_en {
            "Launch at Windows Startup"
        } else {
            "Khởi động cùng Windows"
        });
        self.chk_min_to_tray.set_text(if is_en {
            "Minimize to tray on close"
        } else {
            "Đóng cửa sổ sẽ ẩn xuống khay"
        });
        self.quit_item.set_text(if is_en {
            "Quit MinViewer Completely"
        } else {
            "Thoát hoàn toàn MinViewer"
        });
        self.chk_autostart.set_checked(launch_at_startup);
        self.chk_autostart.set_enabled(!autostart_blocked);
        self.chk_min_to_tray.set_checked(minimize_to_tray);
        let _ = self.tray.set_tooltip(Some(tooltip));
    }
}
