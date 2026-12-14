use crate::{
    session_window::{
        apply_disconnected_event, apply_host_paused_event, apply_monitors_event,
        apply_permissions_event, apply_secure_desktop_event, apply_telemetry_event,
        apply_transfer_progress_event, apply_viewer_chat_event, format_local_datetime,
        format_local_hhmm, format_local_short_date, open_remote_session_window,
        ReconnectCredentials, SessionWindowManager,
    },
    tray::{decode_embedded_icon_rgba, TrayAction, TrayController},
    ui::{AuditLogItem, ChatMsgItem, DeviceCardData, HostSessionItem, MainWindow, Theme},
};
use mv_core::{
    autostart,
    clipboard::copy_text_to_clipboard,
    config::save_settings_with_secret,
    updater_service::{
        cancel_update_download, download_and_apply_update, perform_update_check,
        skip_update_version, spawn_background_update_checker, UpdaterUiSnapshot,
    },
    window_effects::{apply_native_backdrop_hwnd, resolve_effective_backdrop},
    AppEvent, AppSharedState,
};
use mv_net::NetworkDiagnostics;
use mv_protocol::{
    format_partner_id, ChatPacket, HostPermissions, LanPeerAnnouncement, SessionMode, VideoCodec,
};
use mv_service::SystemServiceState;
use mv_updater::{UpdateDownloadProgress, UpdateProgressPhase};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::{
    winit::{
        event::{ElementState, WindowEvent as WinitWindowEvent},
        keyboard::{KeyCode, PhysicalKey},
        window::{Icon as WinitIcon, ResizeDirection, UserAttentionType},
    },
    EventResult, WinitWindowAccessor,
};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};
use tracing::{info, warn};

/// Trạng thái UI chỉ nằm trên luồng sự kiện Slint (truy cập an toàn qua `thread_local!` từ `invoke_from_event_loop`)
struct UiThreadContext {
    main_weak: slint::Weak<MainWindow>,
    session_mgr: Rc<RefCell<SessionWindowManager>>,
    tray_controller: Option<TrayController>,
    lan_cache: Vec<LanPeerAnnouncement>,
    host_chats: HashMap<String, Vec<ChatMsgItem>>,
    host_unread: HashMap<String, i32>,
    main_visible: bool,
    icon_applied: bool,
    toast_timer: Timer,
    host_typing_timer: Timer,
    modal_auto_shown_version: Option<String>,
    initial_prefer_software: bool,
    ctrl_held: bool,
}

thread_local! {
    static UI_CTX: RefCell<Option<UiThreadContext>> = const { RefCell::new(None) };
}

fn with_ui_ctx<R>(f: impl FnOnce(&mut UiThreadContext) -> R) -> Option<R> {
    UI_CTX.with(|cell| {
        let mut opt = cell.borrow_mut();
        opt.as_mut().map(f)
    })
}

fn clone_session_mgr() -> Option<Rc<RefCell<SessionWindowManager>>> {
    with_ui_ctx(|ctx| ctx.session_mgr.clone())
}

/// Thay thế cửa sổ phiên bị ngắt bằng phiên vừa kết nối lại trên luồng giao diện Slint
pub fn replace_reconnected_session_on_ui(
    old_sid: String,
    state: Arc<AppSharedState>,
    rt: tokio::runtime::Handle,
    new_summary: mv_core::ViewerSessionSummary,
    creds: ReconnectCredentials,
) {
    let Some((mgr, main_weak)) = with_ui_ctx(|ctx| (ctx.session_mgr.clone(), ctx.main_weak.clone()))
    else {
        return;
    };
    state.disconnect_session(&old_sid, false);
    let old_removed = mgr.borrow_mut().sessions.remove(&old_sid);
    if let Some(old_open) = old_removed {
        old_open.handle.set_frame_notifier(None);
        old_open.handle.set_cursor_notifier(None);
        let _ = old_open.window.hide();
    }
    let st_cnt = state.clone();
    let mw_cnt = main_weak.clone();
    let on_cnt: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(w) = mw_cnt.upgrade() {
            w.set_active_viewer_count(st_cnt.viewer_sessions.read().len() as i32);
        }
    });
    open_remote_session_window(mgr, state, rt, new_summary, Some(creds), on_cnt.clone());
    on_cnt();
}

fn infer_device_kind(name: &str, os: &str) -> i32 {
    let lower = format!("{} {}", name.to_ascii_lowercase(), os.to_ascii_lowercase());
    if lower.contains("server") || lower.contains("workstation") || lower.contains("nas") {
        2
    } else if lower.contains("mac")
        || lower.contains("laptop")
        || lower.contains("book")
        || lower.contains("thinkpad")
        || lower.contains("surface")
    {
        0
    } else {
        1
    }
}

fn lan_peers_changed(prev: &[LanPeerAnnouncement], next: &[LanPeerAnnouncement]) -> bool {
    if prev.len() != next.len() {
        return true;
    }
    prev.iter().zip(next.iter()).any(|(a, b)| {
        a.partner_id != b.partner_id || a.hostname != b.hostname || a.os_name != b.os_name
    })
}

fn format_service_state(st: SystemServiceState, is_en: bool) -> (&'static str, bool) {
    match st {
        SystemServiceState::Running => (
            if is_en {
                "Running (UAC ready)"
            } else {
                "Đang chạy (UAC sẵn sàng)"
            },
            true,
        ),
        SystemServiceState::Stopped => (
            if is_en {
                "Installed (On-Demand)"
            } else {
                "Đã cài (Tự bật khi cần)"
            },
            true,
        ),
        SystemServiceState::NotInstalled => (
            if is_en {
                "Not installed"
            } else {
                "Chưa cài đặt"
            },
            false,
        ),
        SystemServiceState::UnsupportedPlatform => (
            if is_en {
                "Unsupported platform"
            } else {
                "Không hỗ trợ nền tảng"
            },
            false,
        ),
    }
}

fn format_mode_label(mode: SessionMode, is_en: bool) -> &'static str {
    match mode {
        SessionMode::RemoteControl => {
            if is_en {
                "Control"
            } else {
                "Điều khiển"
            }
        }
        SessionMode::ViewOnly => {
            if is_en {
                "View Only"
            } else {
                "Chỉ xem"
            }
        }
        SessionMode::FileTransferOnly => {
            if is_en {
                "File Transfer"
            } else {
                "Truyền tệp"
            }
        }
    }
}

fn codec_to_idx(c: VideoCodec) -> i32 {
    match c {
        VideoCodec::DirtyTilesJpeg => 0,
        VideoCodec::DirtyTilesLz4 => 1,
        VideoCodec::H264AnnexB => 2,
    }
}

fn idx_to_codec(idx: i32) -> VideoCodec {
    match idx {
        1 => VideoCodec::DirtyTilesLz4,
        2 => VideoCodec::H264AnnexB,
        _ => VideoCodec::DirtyTilesJpeg,
    }
}

fn apply_main_window_backdrop(win: &MainWindow, state: &Arc<AppSharedState>) {
    let (theme, material, perf_mode) = {
        let s = state.settings.read();
        (
            s.theme.clone(),
            s.backdrop_material.clone(),
            s.performance_mode.clone(),
        )
    };
    let effective = resolve_effective_backdrop(&perf_mode, &material);
    let mut applied = String::from("solid");
    let _ = win.window().with_winit_window(|w| {
        if let Ok(wh) = w.window_handle() {
            if let RawWindowHandle::Win32(h) = wh.as_raw() {
                applied = apply_native_backdrop_hwnd(h.hwnd.get(), &theme, effective);
            }
        }
    });
    let has_dwm_material = applied != "solid";
    win.global::<Theme>().set_has_backdrop(has_dwm_material);
    *state.active_backdrop.write() = applied.clone();
    win.set_active_backdrop(SharedString::from(applied));
}

fn apply_main_window_icon(win: &MainWindow) {
    let applied = win
        .window()
        .with_winit_window(|w| {
            if let Ok((rgba, width, height)) = decode_embedded_icon_rgba() {
                if let Ok(icon) = WinitIcon::from_rgba(rgba, width, height) {
                    w.set_window_icon(Some(icon));
                }
            }
        })
        .is_some();
    if applied {
        with_ui_ctx(|ctx| ctx.icon_applied = true);
    }
}

fn sync_theme_from_state(win: &MainWindow, state: &Arc<AppSharedState>) {
    let (is_dark, is_low_spec, is_en) = {
        let s = state.settings.read();
        (
            !s.theme.eq_ignore_ascii_case("light"),
            s.performance_mode == "low_spec",
            s.language.eq_ignore_ascii_case("en"),
        )
    };
    let theme = win.global::<Theme>();
    theme.set_dark(is_dark);
    theme.set_low_spec(is_low_spec);
    theme.set_is_en(is_en);

    if let Some(init_sw) = with_ui_ctx(|ctx| ctx.initial_prefer_software) {
        win.set_renderer_restart_needed(is_low_spec != init_sw);
    }

    if let Some(mgr) = clone_session_mgr() {
        mgr.borrow().sync_theme_to_all(is_dark, is_low_spec, is_en);
    }
}

fn show_toast_auto(win: &MainWindow, msg: String, is_error: bool) {
    win.set_toast_is_error(is_error);
    win.set_toast_message(SharedString::from(msg));
    let ww = win.as_weak();
    with_ui_ctx(|ctx| {
        ctx.toast_timer
            .start(TimerMode::SingleShot, Duration::from_secs(4), move || {
                if let Some(w) = ww.upgrade() {
                    w.set_toast_message(SharedString::new());
                }
            });
    });
}

fn build_combined_devices(
    state: &Arc<AppSharedState>,
    lan_peers: &[LanPeerAnnouncement],
    filter: i32,
    search_query: &str,
) -> Vec<DeviceCardData> {
    let (saved, is_en) = {
        let s = state.settings.read();
        (s.saved_peers.clone(), s.language.eq_ignore_ascii_case("en"))
    };
    let q = search_query.trim().to_ascii_lowercase();
    let mut map: HashMap<String, DeviceCardData> = HashMap::new();

    for peer in &saved {
        let fmt_id = format_partner_id(&peer.partner_id);
        let name = if peer.alias.trim().is_empty() {
            peer.hostname.clone()
        } else {
            peer.alias.clone()
        };
        let kind = infer_device_kind(&name, &peer.os_name);
        map.insert(
            peer.partner_id.clone(),
            DeviceCardData {
                partner_id: SharedString::from(&peer.partner_id),
                formatted_id: SharedString::from(&fmt_id),
                name: SharedString::from(&name),
                subtitle: SharedString::from(&peer.os_name),
                last_seen_str: SharedString::from(format_local_short_date(
                    peer.last_connected_unix_ms,
                )),
                device_kind: kind,
                is_lan: false,
                is_favorite: peer.is_favorite,
                is_saved: true,
                status_label: SharedString::from(if peer.is_favorite {
                    if is_en { "Favorite" } else { "Yêu thích" }
                } else if is_en {
                    "Recent"
                } else {
                    "Gần đây"
                }),
            },
        );
    }

    for lan in lan_peers {
        if let Some(existing) = map.get_mut(&lan.partner_id) {
            existing.is_lan = true;
            existing.status_label = SharedString::from("LAN");
            if existing.subtitle.is_empty() {
                existing.subtitle = SharedString::from(&lan.os_name);
            }
        } else {
            let fmt_id = format_partner_id(&lan.partner_id);
            let kind = infer_device_kind(&lan.hostname, &lan.os_name);
            map.insert(
                lan.partner_id.clone(),
                DeviceCardData {
                    partner_id: SharedString::from(&lan.partner_id),
                    formatted_id: SharedString::from(&fmt_id),
                    name: SharedString::from(&lan.hostname),
                    subtitle: SharedString::from(&lan.os_name),
                    last_seen_str: SharedString::new(),
                    device_kind: kind,
                    is_lan: true,
                    is_favorite: false,
                    is_saved: false,
                    status_label: SharedString::from("LAN"),
                },
            );
        }
    }

    let mut list: Vec<DeviceCardData> = map
        .into_values()
        .filter(|d| match filter {
            1 => d.is_lan,
            2 => d.is_favorite,
            _ => true,
        })
        .filter(|d| {
            if q.is_empty() {
                true
            } else {
                d.name.to_ascii_lowercase().contains(&q)
                    || d.partner_id.contains(&q)
                    || d.formatted_id.contains(&q)
            }
        })
        .collect();

    list.sort_by(|a, b| {
        b.is_lan
            .cmp(&a.is_lan)
            .then_with(|| b.is_favorite.cmp(&a.is_favorite))
            .then_with(|| a.name.as_str().cmp(b.name.as_str()))
    });
    list
}

fn sync_devices_models(
    win: &MainWindow,
    state: &Arc<AppSharedState>,
    lan_peers: &[LanPeerAnnouncement],
) {
    let home_filter = win.get_home_filter();
    let home_list = build_combined_devices(state, lan_peers, home_filter, "");
    let row1: Vec<DeviceCardData> = home_list.iter().take(3).cloned().collect();
    let row2: Vec<DeviceCardData> = home_list.iter().skip(3).take(3).cloned().collect();
    win.set_home_row1(ModelRc::from(Rc::new(VecModel::from(row1))));
    win.set_home_row2(ModelRc::from(Rc::new(VecModel::from(row2))));

    let dev_filter = win.get_devices_filter();
    let query = win.get_device_search().to_string();
    let all_list = build_combined_devices(state, lan_peers, dev_filter, &query);
    win.set_all_devices(ModelRc::from(Rc::new(VecModel::from(all_list))));
}

fn sync_audit_logs_model(win: &MainWindow, state: &Arc<AppSharedState>) {
    let filter = win.get_audit_filter();
    let query = win.get_audit_search().to_string().trim().to_ascii_lowercase();
    let (logs, is_en) = {
        let s = state.settings.read();
        (s.audit_logs.clone(), s.language.eq_ignore_ascii_case("en"))
    };
    let items: Vec<AuditLogItem> = logs
        .into_iter()
        .filter_map(|e| {
            let (cat, label) = match e.event_type.as_str() {
                "INCOMING_CONNECTED" => (1, if is_en { "Incoming" } else { "Kết nối đến" }),
                "SOFTWARE_UPDATE" => (2, if is_en { "Update" } else { "Cập nhật" }),
                "AUTH_FAILED" => (3, if is_en { "Auth Failed" } else { "Sai mật khẩu" }),
                _ => (0, if is_en { "Outgoing" } else { "Kết nối đi" }),
            };
            let filter_ok = match filter {
                1 => cat == 1,
                2 => cat == 0,
                3 => cat == 2,
                4 => cat == 3,
                _ => true,
            };
            if !filter_ok {
                return None;
            }
            if !query.is_empty() {
                let matches_q = e.peer_name.to_ascii_lowercase().contains(&query)
                    || e.peer_id.to_ascii_lowercase().contains(&query)
                    || e.details.to_ascii_lowercase().contains(&query)
                    || e.event_type.to_ascii_lowercase().contains(&query);
                if !matches_q {
                    return None;
                }
            }
            Some(AuditLogItem {
                id: SharedString::from(e.id),
                time_str: SharedString::from(format_local_datetime(e.timestamp_ms)),
                event_type: SharedString::from(e.event_type),
                event_label: SharedString::from(label),
                peer_name: SharedString::from(e.peer_name),
                peer_id: SharedString::from(e.peer_id),
                details: SharedString::from(e.details),
                category: cat,
            })
        })
        .collect();
    win.set_audit_logs(ModelRc::from(Rc::new(VecModel::from(items))));
}

fn sync_host_sessions_model(
    win: &MainWindow,
    state: &Arc<AppSharedState>,
    unread_map: &HashMap<String, i32>,
) {
    let is_en = state.settings.read().language.eq_ignore_ascii_case("en");
    let mut entries: Vec<(u64, HostSessionItem)> = state
        .host_sessions
        .read()
        .values()
        .map(|h| {
            let info = h.info.read();
            let item = HostSessionItem {
                session_id: SharedString::from(&info.session_id),
                viewer_name: SharedString::from(&info.viewer_name),
                viewer_partner_id: SharedString::from(format_partner_id(&info.viewer_partner_id)),
                fingerprint: SharedString::from(&info.session_fingerprint),
                mode_label: SharedString::from(format_mode_label(info.mode, is_en)),
                paused_screen: info.paused_screen,
                unread_chat: *unread_map.get(&info.session_id).unwrap_or(&0),
                allow_input: info.permissions.allow_input,
                allow_clipboard: info.permissions.allow_clipboard,
                allow_file: info.permissions.allow_file_transfer,
                allow_audio: info.permissions.allow_audio,
                allow_system: info.permissions.allow_system_actions,
            };
            (info.started_unix_ms, item)
        })
        .collect();
    // Sắp xếp cố định theo thời điểm kết nối để các thẻ Host Banner không bị nhảy thứ tự
    entries.sort_by_key(|(ts, _)| *ts);
    let list: Vec<HostSessionItem> = entries.into_iter().map(|(_, item)| item).collect();
    win.set_active_host_sessions(ModelRc::from(Rc::new(VecModel::from(list))));
}

fn sync_diagnostics_ui(
    win: &MainWindow,
    diag: Option<&NetworkDiagnostics>,
    dht_ready: bool,
    is_en: bool,
) {
    if let Some(d) = diag {
        win.set_diag_nat_type(SharedString::from(format!("{:?}", d.topology)));
        let ext = d
            .public_ipv4
            .map(|a| a.to_string())
            .or_else(|| d.global_ipv6.map(|a| a.to_string()))
            .unwrap_or_else(|| {
                if let Some(local) = d.local_ipv4s.first() {
                    format!("LAN {local}")
                } else if is_en {
                    "Unknown".into()
                } else {
                    "Chưa xác định".into()
                }
            });
        win.set_diag_external_addr(SharedString::from(ext));

        let dht_str = if dht_ready {
            if is_en {
                "DHT published"
            } else {
                "DHT đã xuất bản"
            }
        } else if is_en {
            "Syncing DHT"
        } else {
            "Đang đồng bộ DHT"
        };
        let relay_str = match d.stun_rtt_ms {
            Some(ms) => format!("STUN RTT: {ms} ms • {dht_str}"),
            None => format!("P2P QUIC • {dht_str}"),
        };
        win.set_diag_relay_status(SharedString::from(relay_str));

        let pill = match (dht_ready, d.stun_rtt_ms) {
            (true, Some(ms)) => format!("{} • {ms}ms", if is_en { "Ready" } else { "Sẵn sàng" }),
            (true, None) => if is_en {
                "Ready • Direct P2P"
            } else {
                "Sẵn sàng • P2P Trực tiếp"
            }
            .into(),
            (false, _) => if is_en {
                "Syncing DHT..."
            } else {
                "Đang đồng bộ DHT..."
            }
            .into(),
        };
        win.set_status_pill_text(SharedString::from(pill));
    } else {
        win.set_status_pill_text(SharedString::from(if dht_ready {
            if is_en {
                "Ready • P2P"
            } else {
                "Sẵn sàng • P2P"
            }
        } else if is_en {
            "Connecting P2P..."
        } else {
            "Đang kết nối P2P..."
        }));
    }
}

fn sync_updater_ui(
    win: &MainWindow,
    snap: &UpdaterUiSnapshot,
    auto_open_modal: bool,
    force_open_modal: bool,
) {
    let is_en = win.global::<Theme>().get_is_en();
    win.set_update_checking(snap.checking);
    win.set_update_downloading(snap.downloading);
    if !snap.downloading {
        win.set_update_progress_percent(0.0);
        win.set_update_progress_label(SharedString::new());
    }
    win.set_update_error(SharedString::from(
        snap.last_error.clone().unwrap_or_default(),
    ));
    if let Some(ts) = snap.last_checked_unix_ms {
        win.set_update_last_checked(SharedString::from(format_local_datetime(ts)));
    }
    if let Some(avail) = snap.available.as_ref() {
        win.set_update_available(true);
        win.set_update_new_version(SharedString::from(&avail.version));
        let notes = if is_en && !avail.notes_en.trim().is_empty() {
            avail.notes_en.as_str()
        } else if !avail.notes_vi.trim().is_empty() {
            avail.notes_vi.as_str()
        } else {
            avail.notes_en.as_str()
        };
        win.set_update_release_notes(SharedString::from(notes));
        win.set_update_mandatory(avail.mandatory);

        let should_open = if force_open_modal {
            true
        } else if auto_open_modal && (!snap.is_skipped_by_user || avail.mandatory) {
            let already_shown = with_ui_ctx(|ctx| {
                ctx.modal_auto_shown_version.as_deref() == Some(avail.version.as_str())
            })
            .unwrap_or(false);
            if !already_shown || avail.mandatory {
                with_ui_ctx(|ctx| {
                    ctx.modal_auto_shown_version = Some(avail.version.clone());
                });
                true
            } else {
                false
            }
        } else {
            false
        };
        if should_open {
            win.set_update_modal_open(true);
        }
    } else {
        win.set_update_available(false);
    }
    if let Some(prog) = snap.progress.as_ref() {
        apply_update_progress_ui(win, prog);
    }
}

fn apply_update_progress_ui(win: &MainWindow, prog: &UpdateDownloadProgress) {
    let is_en = win.global::<Theme>().get_is_en();
    win.set_update_progress_percent(prog.percent as f32);
    let label = match prog.phase {
        UpdateProgressPhase::Downloading => {
            if is_en {
                format!("Downloading package ({:.1} MB/s)...", prog.speed_mbps)
            } else {
                format!("Đang tải gói cài đặt ({:.1} MB/s)...", prog.speed_mbps)
            }
        }
        UpdateProgressPhase::Verifying => if is_en {
            "Verifying Ed25519 + BLAKE3 signature..."
        } else {
            "Đang xác thực chữ ký số Ed25519 + BLAKE3..."
        }
        .into(),
        UpdateProgressPhase::Applying => if is_en {
            "Applying verified update..."
        } else {
            "Đang kích hoạt nâng cấp an toàn..."
        }
        .into(),
    };
    win.set_update_progress_label(SharedString::from(label));
}

fn sync_full_snapshot(
    win: &MainWindow,
    state: &Arc<AppSharedState>,
    lan_peers: &[LanPeerAnnouncement],
    unread_map: &HashMap<String, i32>,
    sync_editable_inputs: bool,
) {
    let snap = state.get_node_snapshot_sync();
    let is_en = snap.settings.language.eq_ignore_ascii_case("en");
    win.set_app_version(SharedString::from(&snap.app_version));
    win.set_install_flavor_label(SharedString::from(
        if snap.install_flavor == "portable" {
            if is_en {
                "Portable"
            } else {
                "Bản Portable"
            }
        } else if is_en {
            "Installed"
        } else {
            "Cài đặt hệ thống"
        },
    ));
    win.set_device_name(SharedString::from(&snap.settings.device_name));
    if sync_editable_inputs || win.get_settings_device_name().is_empty() {
        win.set_settings_device_name(SharedString::from(&snap.settings.device_name));
    }
    win.set_formatted_partner_id(SharedString::from(&snap.formatted_partner_id));
    win.set_session_password(SharedString::from(&snap.session_password));
    win.set_dht_ready(snap.dht_published);
    win.set_is_elevated(snap.is_elevated_admin);

    let (svc_lbl, svc_inst) = format_service_state(snap.service_state, is_en);
    win.set_service_state_label(SharedString::from(svc_lbl));
    win.set_service_installed(svc_inst);

    win.set_perm_input(snap.settings.permissions.allow_input);
    win.set_perm_clipboard(snap.settings.permissions.allow_clipboard);
    win.set_perm_file(snap.settings.permissions.allow_file_transfer);
    win.set_perm_audio(snap.settings.permissions.allow_audio);
    win.set_perm_system(snap.settings.permissions.allow_system_actions);

    win.set_performance_mode(SharedString::from(&snap.settings.performance_mode));
    win.set_backdrop_material(SharedString::from(&snap.settings.backdrop_material));
    win.set_active_backdrop(SharedString::from(&snap.active_backdrop));

    let hp = &snap.hardware_profile;
    let ram_gb = hp.total_ram_mb as f64 / 1024.0;
    win.set_hardware_summary(SharedString::from(if is_en {
        format!(
            "{} CPU threads • {:.1} GB RAM • Windows Transparency: {}",
            hp.cpu_cores,
            ram_gb,
            if hp.windows_transparency_enabled {
                "On"
            } else {
                "Off"
            }
        )
    } else {
        format!(
            "{} luồng CPU • {:.1} GB RAM • Windows Transparency: {}",
            hp.cpu_cores,
            ram_gb,
            if hp.windows_transparency_enabled {
                "Bật"
            } else {
                "Tắt"
            }
        )
    }));
    win.set_hardware_recommended(SharedString::from(&hp.recommended_mode));
    win.set_hardware_low_spec_reason(SharedString::from(
        hp.low_spec_reason.clone().unwrap_or_default(),
    ));

    win.set_launch_at_startup(snap.settings.launch_at_startup);
    win.set_start_minimized_to_tray(snap.settings.start_minimized_to_tray);
    win.set_minimize_to_tray(snap.settings.minimize_to_tray);
    win.set_autostart_disabled_by_os(snap.autostart_disabled_by_os);
    win.set_autostart_blocked_reason(SharedString::from(
        snap.autostart_blocked_reason.unwrap_or_default(),
    ));

    win.set_unattended_has_password(snap.settings.has_unattended_password);
    win.set_unattended_enabled(snap.settings.unattended_enabled);
    win.set_preferred_codec_idx(codec_to_idx(snap.settings.preferred_codec));
    win.set_enable_fallback_relay(snap.settings.enable_fallback_relay);
    win.set_enable_lan_discovery(snap.settings.enable_lan_discovery);
    win.set_auto_check_updates(snap.settings.auto_check_updates);
    if sync_editable_inputs {
        win.set_custom_manifest_url(SharedString::from(
            snap.settings.update_manifest_url.clone().unwrap_or_default(),
        ));
    }
    win.set_active_viewer_count(snap.active_viewer_sessions_count as i32);

    sync_theme_from_state(win, state);
    sync_diagnostics_ui(win, snap.diagnostics.as_ref(), snap.dht_published, is_en);
    sync_devices_models(win, state, lan_peers);
    sync_audit_logs_model(win, state);
    sync_host_sessions_model(win, state, unread_map);
}

fn do_restore_main(ww: &slint::Weak<MainWindow>, st: &Arc<AppSharedState>) {
    st.refresh_autostart_from_os();
    if let Some(w) = ww.upgrade() {
        let _ = w.show();
        with_ui_ctx(|ctx| ctx.main_visible = true);
        let need_icon = with_ui_ctx(|ctx| !ctx.icon_applied).unwrap_or(true);
        if need_icon {
            apply_main_window_icon(&w);
        }
        let _ = w.window().with_winit_window(|wwin| {
            wwin.set_minimized(false);
            wwin.set_visible(true);
            wwin.focus_window();
            w.set_is_maximized(wwin.is_maximized());
        });
        apply_main_window_backdrop(&w, st);
    }
}

fn do_explicit_quit(ww: &slint::Weak<MainWindow>, st: &Arc<AppSharedState>) {
    info!("Người dùng yêu cầu thoát hoàn toàn MinViewer");
    st.explicit_quit.store(true, Ordering::SeqCst);
    // Rút session_mgr ra trước rồi mới close_all để không giữ borrow_mut trên UI_CTX khi ẩn cửa sổ
    if let Some(mgr) = clone_session_mgr() {
        mgr.borrow_mut().close_all();
    }
    if let Some(w) = ww.upgrade() {
        let _ = w.hide();
    }
    let _ = slint::quit_event_loop();
}

/// Khởi chạy toàn bộ giao diện Native Slint (MainWindow + Tray + Multi-Window Viewer + Event Loop)
pub fn run_native_app(
    state: Arc<AppSharedState>,
    rt: Arc<tokio::runtime::Runtime>,
    active_renderer_label: &'static str,
) -> Result<(), String> {
    let main_win = MainWindow::new().map_err(|e| format!("Không thể tạo cửa sổ chính Slint: {e}"))?;
    main_win.set_active_renderer(SharedString::from(active_renderer_label));
    let initial_prefer_software = state.settings.read().performance_mode == "low_spec";

    // Khởi tạo ngữ cảnh luồng giao diện Slint
    UI_CTX.with(|cell| {
        *cell.borrow_mut() = Some(UiThreadContext {
            main_weak: main_win.as_weak(),
            session_mgr: Rc::new(RefCell::new(SessionWindowManager::new())),
            tray_controller: None,
            lan_cache: Vec::new(),
            host_chats: HashMap::new(),
            host_unread: HashMap::new(),
            main_visible: true,
            icon_applied: false,
            toast_timer: Timer::default(),
            host_typing_timer: Timer::default(),
            modal_auto_shown_version: None,
            initial_prefer_software,
            ctrl_held: false,
        });
    });

    struct UiCtxCleanup;
    impl Drop for UiCtxCleanup {
        fn drop(&mut self) {
            let taken = UI_CTX.with(|cell| cell.borrow_mut().take());
            if let Some(mut ctx) = taken {
                ctx.session_mgr.borrow_mut().close_all();
                ctx.tray_controller = None;
            }
        }
    }
    let _cleanup = UiCtxCleanup;

    let (init_lan, init_unread) = with_ui_ctx(|ctx| (ctx.lan_cache.clone(), ctx.host_unread.clone()))
        .unwrap_or_default();
    sync_full_snapshot(&main_win, &state, &init_lan, &init_unread, true);

    let show_toast = {
        let ww = main_win.as_weak();
        Rc::new(move |msg: String, is_error: bool| {
            if let Some(w) = ww.upgrade() {
                show_toast_auto(&w, msg, is_error);
            }
        })
    };

    // ─── Khay hệ thống Windows (mọi I/O đều chạy ngoài Win32 menu hook!) ───
    {
        let ww_tray = main_win.as_weak();
        let st_tray = state.clone();
        let rt_tray = rt.handle().clone();

        match TrayController::setup(state.clone(), move |action| match action {
            TrayAction::RestoreMainWindow => {
                let ww = ww_tray.clone();
                let st = st_tray.clone();
                let _ = slint::invoke_from_event_loop(move || do_restore_main(&ww, &st));
            }
            TrayAction::CopyCredentials => {
                let st = st_tray.clone();
                let ww = ww_tray.clone();
                rt_tray.spawn(async move {
                    let pid = st
                        .cached_partner_id
                        .read()
                        .clone()
                        .unwrap_or_else(|| "---------".into());
                    let pw = st.session_password.read().clone();
                    let payload = format!(
                        "ID MinViewer: {} | Mật khẩu: {}",
                        format_partner_id(&pid),
                        pw
                    );
                    if let Err(e) = copy_text_to_clipboard(&payload) {
                        warn!("Sao chép thông tin kết nối từ khay hệ thống thất bại: {e}");
                    } else {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = ww.upgrade() {
                                show_toast_auto(&w, "Đã sao chép ID và mật khẩu phiên".into(), false);
                            }
                        });
                    }
                });
            }
            TrayAction::ToggleAutostart => {
                let st = st_tray.clone();
                rt_tray.spawn(async move {
                    let next_val = !st.settings.read().launch_at_startup;
                    let portable = st.startup_opts.portable_flag;
                    let res = tokio::task::spawn_blocking(move || {
                        autostart::set_autostart_enabled(next_val, portable)
                    })
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()));
                    match res {
                        Ok(status) => {
                            *st.autostart_disabled_by_os.write() = status.disabled_by_os;
                            *st.autostart_blocked_reason.write() = status.blocked_reason.clone();
                            let updated_cfg = {
                                let enc = st.encrypted_unattended_b64.read().clone();
                                let mut cfg = st.settings.write();
                                cfg.launch_at_startup = status.enabled;
                                save_settings_with_secret(&cfg, &enc);
                                cfg.clone()
                            };
                            st.emit(AppEvent::SettingsUpdated(updated_cfg));
                        }
                        Err(e) => {
                            warn!("Không thể thay đổi mục Khởi động cùng Windows từ khay: {e}");
                        }
                    }
                    st.emit(AppEvent::TraySyncNeeded);
                });
            }
            TrayAction::ToggleMinimizeToTray => {
                let st = st_tray.clone();
                rt_tray.spawn(async move {
                    let updated_cfg = {
                        let enc = st.encrypted_unattended_b64.read().clone();
                        let mut cfg = st.settings.write();
                        cfg.minimize_to_tray = !cfg.minimize_to_tray;
                        save_settings_with_secret(&cfg, &enc);
                        cfg.clone()
                    };
                    st.emit(AppEvent::SettingsUpdated(updated_cfg));
                    st.emit(AppEvent::TraySyncNeeded);
                });
            }
            TrayAction::ExplicitQuit => {
                let ww = ww_tray.clone();
                let st = st_tray.clone();
                let _ = slint::invoke_from_event_loop(move || do_explicit_quit(&ww, &st));
            }
        }) {
            Ok(ctrl) => {
                with_ui_ctx(|ctx| ctx.tray_controller = Some(ctrl));
            }
            Err(e) => {
                warn!("Không thể khởi tạo biểu tượng khay hệ thống: {e}");
            }
        }
    }

    // ─── Lắng nghe tín hiệu đánh thức Đơn tiến trình (SingleInstanceGuard) ───
    {
        let ww_wake = main_win.as_weak();
        let st_wake = state.clone();
        if let Some(guard) = state.single_instance_guard.lock().as_ref() {
            guard.start_wake_listener(move || {
                let ww = ww_wake.clone();
                let st = st_wake.clone();
                let _ = slint::invoke_from_event_loop(move || do_restore_main(&ww, &st));
            });
        }
    }

    // ─── Điều khiển cửa sổ Frameless bản địa (kéo, 8 cạnh resize, minimize, maximize, close) ───
    {
        let ww = main_win.as_weak();
        main_win.on_drag_window(move || {
            if let Some(w) = ww.upgrade() {
                let _ = w.window().with_winit_window(|wwin| {
                    let _ = wwin.drag_window();
                });
            }
        });
    }
    {
        let ww = main_win.as_weak();
        main_win.on_resize_window(move |dir_code| {
            let dir = match dir_code {
                0 => ResizeDirection::North,
                1 => ResizeDirection::South,
                2 => ResizeDirection::West,
                3 => ResizeDirection::East,
                4 => ResizeDirection::NorthWest,
                5 => ResizeDirection::NorthEast,
                6 => ResizeDirection::SouthWest,
                _ => ResizeDirection::SouthEast,
            };
            if let Some(w) = ww.upgrade() {
                let _ = w.window().with_winit_window(|wwin| {
                    let _ = wwin.drag_resize_window(dir);
                });
            }
        });
    }
    {
        let ww = main_win.as_weak();
        main_win.on_minimize_window(move || {
            if let Some(w) = ww.upgrade() {
                let _ = w.window().with_winit_window(|wwin| wwin.set_minimized(true));
            }
        });
    }
    {
        let ww = main_win.as_weak();
        main_win.on_maximize_window(move || {
            if let Some(w) = ww.upgrade() {
                let _ = w.window().with_winit_window(|wwin| {
                    let next = !wwin.is_maximized();
                    wwin.set_maximized(next);
                    w.set_is_maximized(next);
                });
            }
        });
    }
    {
        let ww = main_win.as_weak();
        let st = state.clone();
        main_win.on_close_window(move || {
            let has_tray = with_ui_ctx(|ctx| ctx.tray_controller.is_some()).unwrap_or(false);
            let should_hide = has_tray
                && !st.explicit_quit.load(Ordering::SeqCst)
                && st.settings.read().minimize_to_tray;
            if should_hide {
                if let Some(w) = ww.upgrade() {
                    let _ = w.hide();
                    with_ui_ctx(|ctx| ctx.main_visible = false);
                }
            } else {
                do_explicit_quit(&ww, &st);
            }
        });
    }
    {
        let ww = main_win.as_weak();
        let st = state.clone();
        main_win.window().on_winit_window_event(move |wwin, ev| {
            match ev {
                WinitWindowEvent::CloseRequested => {
                    let has_tray =
                        with_ui_ctx(|ctx| ctx.tray_controller.is_some()).unwrap_or(false);
                    let should_hide = has_tray
                        && !st.explicit_quit.load(Ordering::SeqCst)
                        && st.settings.read().minimize_to_tray;
                    if should_hide {
                        if let Some(w) = ww.upgrade() {
                            let _ = w.hide();
                            with_ui_ctx(|ctx| ctx.main_visible = false);
                        }
                        return EventResult::PreventDefault;
                    } else {
                        do_explicit_quit(&ww, &st);
                    }
                }
                WinitWindowEvent::Resized(_) => {
                    if let Some(w) = ww.upgrade() {
                        w.set_is_maximized(wwin.is_maximized());
                    }
                }
                WinitWindowEvent::ModifiersChanged(mods) => {
                    let ctrl = mods.state().control_key();
                    with_ui_ctx(|ctx| ctx.ctrl_held = ctrl);
                }
                WinitWindowEvent::KeyboardInput { event, .. }
                    if event.state == ElementState::Pressed =>
                {
                    if let Some(w) = ww.upgrade() {
                        let ctrl = with_ui_ctx(|ctx| ctx.ctrl_held).unwrap_or(false);
                        match event.physical_key {
                            PhysicalKey::Code(KeyCode::Escape) => {
                                if w.get_update_modal_open()
                                    && !w.get_update_mandatory()
                                    && !w.get_update_downloading()
                                {
                                    w.set_update_modal_open(false);
                                    return EventResult::PreventDefault;
                                }
                                if w.get_host_chat_open() {
                                    w.set_host_chat_open(false);
                                    return EventResult::PreventDefault;
                                }
                                if !w.get_toast_message().is_empty() {
                                    w.set_toast_message(SharedString::new());
                                    return EventResult::PreventDefault;
                                }
                            }
                            PhysicalKey::Code(KeyCode::Digit1) if ctrl => {
                                w.set_active_tab(0);
                                return EventResult::PreventDefault;
                            }
                            PhysicalKey::Code(KeyCode::Digit2) if ctrl => {
                                w.set_active_tab(1);
                                return EventResult::PreventDefault;
                            }
                            PhysicalKey::Code(KeyCode::Digit3) if ctrl => {
                                w.set_active_tab(2);
                                return EventResult::PreventDefault;
                            }
                            PhysicalKey::Code(KeyCode::Digit4) if ctrl => {
                                w.set_active_tab(3);
                                return EventResult::PreventDefault;
                            }
                            PhysicalKey::Code(KeyCode::Digit5) if ctrl => {
                                w.set_active_tab(4);
                                return EventResult::PreventDefault;
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            EventResult::Propagate
        });
    }

    // ─── Helper cập nhật AppSettings bất đồng bộ ───
    let update_settings_async = {
        let st = state.clone();
        let rt_h = rt.handle().clone();
        let ww = main_win.as_weak();
        Rc::new(move |mutator: Box<dyn FnOnce(&mut mv_core::AppSettings) + Send>| {
            let st_c = st.clone();
            let ww_c = ww.clone();
            let mut next = st.settings.read().clone();
            mutator(&mut next);
            rt_h.spawn(async move {
                match st_c.update_app_settings(next).await {
                    Ok(_) => {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = ww_c.upgrade() {
                                sync_theme_from_state(&w, &st_c);
                                apply_main_window_backdrop(&w, &st_c);
                            }
                        });
                    }
                    Err(e) => {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = ww_c.upgrade() {
                                show_toast_auto(&w, e, true);
                            }
                        });
                    }
                }
            });
        })
    };

    {
        let upd = update_settings_async.clone();
        let st = state.clone();
        let toast = show_toast.clone();
        main_win.on_toggle_low_spec(move || {
            let (is_currently_low, is_en) = {
                let s = st.settings.read();
                (
                    s.performance_mode == "low_spec",
                    s.language.eq_ignore_ascii_case("en"),
                )
            };
            let next_mode = if is_currently_low {
                "balanced"
            } else {
                "low_spec"
            };
            toast(
                if next_mode == "low_spec" {
                    if is_en {
                        "Low-Spec Mode enabled (0ms animations, minimum CPU/RAM)".into()
                    } else {
                        "Đã bật Chế độ Máy yếu (0ms hiệu ứng, tiết kiệm tối đa CPU/RAM)".into()
                    }
                } else if is_en {
                    "Switched back to Balanced Mode".into()
                } else {
                    "Đã chuyển về Chế độ Cân bằng".into()
                },
                false,
            );
            upd(Box::new(move |cfg| {
                cfg.performance_mode = next_mode.into();
            }));
        });
    }
    {
        let upd = update_settings_async.clone();
        let st = state.clone();
        main_win.on_toggle_theme(move || {
            let currently_dark = !st.settings.read().theme.eq_ignore_ascii_case("light");
            let next_theme = if currently_dark { "light" } else { "dark" };
            upd(Box::new(move |cfg| {
                cfg.theme = next_theme.into();
            }));
        });
    }
    {
        let upd = update_settings_async.clone();
        let st = state.clone();
        main_win.on_toggle_language(move || {
            let currently_en = st.settings.read().language.eq_ignore_ascii_case("en");
            let next_lang = if currently_en { "vi" } else { "en" };
            upd(Box::new(move |cfg| {
                cfg.language = next_lang.into();
            }));
        });
    }
    {
        let upd = update_settings_async.clone();
        main_win.on_set_language(move |lang| {
            let l = if lang.eq_ignore_ascii_case("en") {
                "en"
            } else {
                "vi"
            };
            upd(Box::new(move |cfg| cfg.language = l.into()));
        });
    }
    {
        let upd = update_settings_async.clone();
        main_win.on_set_theme_dark(move |dark| {
            upd(Box::new(move |cfg| {
                cfg.theme = if dark { "dark".into() } else { "light".into() };
            }));
        });
    }
    {
        let upd = update_settings_async.clone();
        main_win.on_set_performance_mode(move |mode| {
            let m = mode.to_string();
            upd(Box::new(move |cfg| cfg.performance_mode = m));
        });
    }
    {
        let upd = update_settings_async.clone();
        main_win.on_set_backdrop_material(move |mat| {
            let m = mat.to_string();
            upd(Box::new(move |cfg| cfg.backdrop_material = m));
        });
    }

    // ─── Hardware Pass: Sao chép & Tạo mật khẩu mới & Quyền ───
    {
        let st = state.clone();
        let ww = main_win.as_weak();
        let toast = show_toast.clone();
        main_win.on_copy_credentials(move || {
            let pid = st
                .cached_partner_id
                .read()
                .clone()
                .unwrap_or_else(|| "---------".into());
            let pw = st.session_password.read().clone();
            let payload = format!(
                "ID MinViewer: {} | Mật khẩu: {}",
                format_partner_id(&pid),
                pw
            );
            match copy_text_to_clipboard(&payload) {
                Ok(()) => {
                    if let Some(w) = ww.upgrade() {
                        w.set_copied_feedback(true);
                        let ww2 = ww.clone();
                        Timer::single_shot(Duration::from_millis(1600), move || {
                            if let Some(w2) = ww2.upgrade() {
                                w2.set_copied_feedback(false);
                            }
                        });
                    }
                    toast("Đã sao chép ID và mật khẩu phiên".into(), false);
                }
                Err(e) => toast(e, true),
            }
        });
    }
    {
        let st = state.clone();
        let rt_h = rt.handle().clone();
        let ww = main_win.as_weak();
        main_win.on_regenerate_password(move || {
            let st_c = st.clone();
            let ww_c = ww.clone();
            rt_h.spawn(async move {
                match st_c.regenerate_password().await {
                    Ok(new_pw) => {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = ww_c.upgrade() {
                                w.set_session_password(SharedString::from(new_pw));
                                show_toast_auto(&w, "Đã tạo mật khẩu phiên mới".into(), false);
                            }
                        });
                    }
                    Err(e) => {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = ww_c.upgrade() {
                                show_toast_auto(&w, e, true);
                            }
                        });
                    }
                }
            });
        });
    }
    {
        let st = state.clone();
        main_win.on_permissions_changed(move |inp, cb, file, aud, sys| {
            st.update_host_permissions(HostPermissions {
                allow_input: inp,
                allow_clipboard: cb,
                allow_file_transfer: file,
                allow_audio: aud,
                allow_system_actions: sys,
            });
        });
    }

    // ─── Kết nối tới máy đối tác (chống nhấn đúp + lưu ReconnectCredentials + cập nhật count khi đóng) ───
    {
        main_win.on_focus_open_sessions(move || {
            if let Some(mgr) = clone_session_mgr() {
                mgr.borrow().focus_any_open();
            }
        });
    }
    {
        let st = state.clone();
        let rt_h = rt.handle().clone();
        let ww = main_win.as_weak();
        main_win.on_connect_partner(move |pid, pw, mode_code| {
            if let Some(w) = ww.upgrade() {
                if w.get_connecting() {
                    return;
                }
            }
            let clean_pid = pid.trim().to_string();
            let clean_pw = pw.trim().to_string();
            if clean_pid.is_empty() || clean_pw.is_empty() {
                if let Some(w) = ww.upgrade() {
                    w.set_connect_error(SharedString::from(
                        "Vui lòng nhập đầy đủ ID 9 số và mật khẩu của đối tác.",
                    ));
                }
                return;
            }
            let mode = match mode_code {
                1 => SessionMode::ViewOnly,
                2 => SessionMode::FileTransferOnly,
                _ => SessionMode::RemoteControl,
            };
            if let Some(w) = ww.upgrade() {
                w.set_connecting(true);
                w.set_connect_error(SharedString::new());
            }
            let st_c = st.clone();
            let ww_c = ww.clone();
            let rt_inner = rt_h.clone();
            rt_h.spawn(async move {
                let res = st_c.connect_to_partner(&clean_pid, &clean_pw, mode).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww_c.upgrade() {
                        w.set_connecting(false);
                        match res {
                            Ok(summary) => {
                                w.set_connect_password(SharedString::new());
                                w.set_ft_password(SharedString::new());
                                let st_cnt = st_c.clone();
                                let ww_cnt = ww_c.clone();
                                let on_cnt: Rc<dyn Fn()> = Rc::new(move || {
                                    if let Some(w2) = ww_cnt.upgrade() {
                                        w2.set_active_viewer_count(
                                            st_cnt.viewer_sessions.read().len() as i32,
                                        );
                                    }
                                });
                                on_cnt();
                                if let Some(mgr) = clone_session_mgr() {
                                    open_remote_session_window(
                                        mgr,
                                        st_c.clone(),
                                        rt_inner,
                                        summary,
                                        Some(ReconnectCredentials {
                                            partner_id: clean_pid,
                                            password: clean_pw,
                                            mode,
                                        }),
                                        on_cnt,
                                    );
                                }
                            }
                            Err(err) => {
                                w.set_connect_error(SharedString::from(err));
                            }
                        }
                    }
                });
            });
        });
    }

    // ─── Bộ lọc Thiết bị, Danh bạ & Nhật ký (kèm Tìm kiếm, Xóa & Xuất JSON) ───
    {
        let ww = main_win.as_weak();
        let st = state.clone();
        main_win.on_select_home_filter(move |_| {
            if let Some(w) = ww.upgrade() {
                let lan = with_ui_ctx(|ctx| ctx.lan_cache.clone()).unwrap_or_default();
                sync_devices_models(&w, &st, &lan);
            }
        });
    }
    {
        let ww = main_win.as_weak();
        let st = state.clone();
        main_win.on_select_devices_filter(move |_| {
            if let Some(w) = ww.upgrade() {
                let lan = with_ui_ctx(|ctx| ctx.lan_cache.clone()).unwrap_or_default();
                sync_devices_models(&w, &st, &lan);
            }
        });
    }
    {
        let ww = main_win.as_weak();
        let st = state.clone();
        main_win.on_search_devices_changed(move |_| {
            if let Some(w) = ww.upgrade() {
                let lan = with_ui_ctx(|ctx| ctx.lan_cache.clone()).unwrap_or_default();
                sync_devices_models(&w, &st, &lan);
            }
        });
    }
    {
        let ww = main_win.as_weak();
        let st = state.clone();
        main_win.on_select_audit_filter(move |_| {
            if let Some(w) = ww.upgrade() {
                sync_audit_logs_model(&w, &st);
            }
        });
    }
    {
        let ww = main_win.as_weak();
        let st = state.clone();
        main_win.on_search_audit_changed(move |_| {
            if let Some(w) = ww.upgrade() {
                sync_audit_logs_model(&w, &st);
            }
        });
    }
    {
        let st = state.clone();
        let ww = main_win.as_weak();
        main_win.on_clear_audit_logs(move || {
            st.clear_audit_logs();
            if let Some(w) = ww.upgrade() {
                sync_audit_logs_model(&w, &st);
                show_toast_auto(&w, "Đã xóa toàn bộ nhật ký bảo mật cục bộ".into(), false);
            }
        });
    }
    {
        let st = state.clone();
        let rt_h = rt.handle().clone();
        let ww = main_win.as_weak();
        main_win.on_export_audit_logs(move || {
            let logs = st.settings.read().audit_logs.clone();
            let ww_c = ww.clone();
            rt_h.spawn(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title("Xuất nhật ký kiểm toán bảo mật MinViewer")
                    .set_file_name("minviewer-audit-logs.json")
                    .add_filter("JSON", &["json"])
                    .save_file()
                    .await;
                let Some(dest) = picked else { return };
                let res = serde_json::to_string_pretty(&logs)
                    .map_err(|e| format!("Lỗi định dạng JSON: {e}"))
                    .and_then(|json| {
                        std::fs::write(dest.path(), json)
                            .map_err(|e| format!("Không thể ghi tệp xuất nhật ký: {e}"))
                    });
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww_c.upgrade() {
                        match res {
                            Ok(()) => show_toast_auto(
                                &w,
                                format!("Đã xuất nhật ký → {}", dest.path().display()),
                                false,
                            ),
                            Err(e) => show_toast_auto(&w, e, true),
                        }
                    }
                });
            });
        });
    }
    {
        let st = state.clone();
        let toast = show_toast.clone();
        main_win.on_toggle_favorite_peer(move |pid, name| {
            let alias = if name.is_empty() {
                None
            } else {
                Some(name.to_string())
            };
            if let Err(e) = st.toggle_favorite_peer(&pid, alias) {
                toast(e, true);
            }
        });
    }
    {
        let st = state.clone();
        let ww = main_win.as_weak();
        let toast = show_toast.clone();
        main_win.on_add_favorite_peer(move |pid, alias| {
            let opt = if alias.trim().is_empty() {
                None
            } else {
                Some(alias.trim().to_string())
            };
            match st.upsert_saved_peer(&pid, opt, Some(true)) {
                Ok(_) => {
                    if let Some(w) = ww.upgrade() {
                        w.set_add_peer_id(SharedString::new());
                        w.set_add_peer_alias(SharedString::new());
                    }
                    toast("Đã lưu thiết bị vào danh bạ".into(), false);
                }
                Err(e) => toast(e, true),
            }
        });
    }
    {
        let st = state.clone();
        main_win.on_remove_saved_peer(move |pid| {
            let _ = st.remove_saved_peer(&pid);
        });
    }

    // ─── Điều khiển phiên Host đến (kèm 5 nút quyền riêng cho từng phiên + Chat Typing) ───
    {
        let st = state.clone();
        let ww = main_win.as_weak();
        main_win.on_host_toggle_pause(move |sid, paused| {
            st.host_pause_screen(&sid, paused);
            if let Some(w) = ww.upgrade() {
                let unread = with_ui_ctx(|ctx| ctx.host_unread.clone()).unwrap_or_default();
                sync_host_sessions_model(&w, &st, &unread);
            }
        });
    }
    {
        let st = state.clone();
        let ww = main_win.as_weak();
        main_win.on_host_session_permissions_changed(move |sid, inp, cb, file, aud, sys| {
            st.update_host_session_permissions(
                &sid,
                HostPermissions {
                    allow_input: inp,
                    allow_clipboard: cb,
                    allow_file_transfer: file,
                    allow_audio: aud,
                    allow_system_actions: sys,
                },
            );
            if let Some(w) = ww.upgrade() {
                let unread = with_ui_ctx(|ctx| ctx.host_unread.clone()).unwrap_or_default();
                sync_host_sessions_model(&w, &st, &unread);
            }
        });
    }
    {
        let ww = main_win.as_weak();
        let st = state.clone();
        main_win.on_host_open_chat(move |sid, peer_name| {
            let sid_str = sid.to_string();
            let (msgs, unread) = with_ui_ctx(|ctx| {
                ctx.host_unread.insert(sid_str.clone(), 0);
                (
                    ctx.host_chats.get(&sid_str).cloned().unwrap_or_default(),
                    ctx.host_unread.clone(),
                )
            })
            .unwrap_or_default();
            if let Some(w) = ww.upgrade() {
                if w.get_host_chat_session_id().as_str() != sid_str {
                    w.set_host_chat_draft(SharedString::new());
                    w.set_host_chat_peer_typing(false);
                }
                w.set_host_chat_session_id(sid);
                w.set_host_chat_peer_name(peer_name);
                w.set_host_chat_messages(ModelRc::from(Rc::new(VecModel::from(msgs))));
                w.set_host_chat_open(true);
                w.invoke_scroll_host_chat_to_bottom();
                sync_host_sessions_model(&w, &st, &unread);
            }
        });
    }
    {
        let st = state.clone();
        let ww = main_win.as_weak();
        main_win.on_host_send_chat(move |sid, body| {
            let trimmed = body.trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            st.send_session_typing(&sid, false, true);
            if let Ok(ChatPacket::TextMessage {
                id,
                sender_name,
                body,
                sent_unix_ms,
                ..
            }) = st.send_session_chat(&sid, trimmed, true)
            {
                let item = ChatMsgItem {
                    id: SharedString::from(id),
                    sender: SharedString::from(sender_name),
                    body: SharedString::from(body),
                    time_str: SharedString::from(format_local_hhmm(sent_unix_ms)),
                    is_mine: true,
                };
                let list = with_ui_ctx(|ctx| {
                    let entry = ctx.host_chats.entry(sid.to_string()).or_default();
                    entry.push(item);
                    entry.clone()
                })
                .unwrap_or_default();
                if let Some(w) = ww.upgrade() {
                    w.set_host_chat_messages(ModelRc::from(Rc::new(VecModel::from(list))));
                    w.invoke_scroll_host_chat_to_bottom();
                }
            }
        });
    }
    {
        let st = state.clone();
        let last_sent = Rc::new(RefCell::new(
            Instant::now()
                .checked_sub(Duration::from_secs(5))
                .unwrap_or_else(Instant::now),
        ));
        main_win.on_host_chat_draft_edited(move |sid, txt| {
            if sid.is_empty() {
                return;
            }
            if txt.trim().is_empty() {
                st.send_session_typing(&sid, false, true);
                return;
            }
            if last_sent.borrow().elapsed() >= Duration::from_secs(2) {
                *last_sent.borrow_mut() = Instant::now();
                st.send_session_typing(&sid, true, true);
            }
        });
    }
    {
        let st = state.clone();
        main_win.on_host_disconnect(move |sid| {
            st.disconnect_session(&sid, true);
        });
    }

    // ─── Các callback trong tab Cài đặt ───
    {
        let upd = update_settings_async.clone();
        main_win.on_set_system_tray_options(move |autostart, start_min, min_tray| {
            upd(Box::new(move |cfg| {
                cfg.launch_at_startup = autostart;
                cfg.start_minimized_to_tray = start_min;
                cfg.minimize_to_tray = min_tray;
            }));
        });
    }
    {
        let st = state.clone();
        let rt_h = rt.handle().clone();
        let ww = main_win.as_weak();
        main_win.on_manage_uac_service(move |install| {
            if let Some(w) = ww.upgrade() {
                w.set_service_busy(true);
            }
            let st_c = st.clone();
            let ww_c = ww.clone();
            rt_h.spawn(async move {
                let res = st_c.manage_uac_service(install).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww_c.upgrade() {
                        w.set_service_busy(false);
                        let is_en = w.global::<Theme>().get_is_en();
                        match res {
                            Ok(svc_state) => {
                                let (lbl, inst) = format_service_state(svc_state, is_en);
                                w.set_service_state_label(SharedString::from(lbl));
                                w.set_service_installed(inst);
                                show_toast_auto(
                                    &w,
                                    if install {
                                        "Đã cài đặt dịch vụ UAC MinViewerService".into()
                                    } else {
                                        "Đã gỡ dịch vụ UAC MinViewerService".into()
                                    },
                                    false,
                                );
                            }
                            Err(e) => show_toast_auto(&w, e, true),
                        }
                    }
                });
            });
        });
    }
    {
        let st = state.clone();
        let toast = show_toast.clone();
        main_win.on_elevate_app(move || {
            if let Err(e) = st.elevate_current_app() {
                toast(e, true);
            }
        });
    }
    {
        let ww = main_win.as_weak();
        let st = state.clone();
        main_win.on_quit_app(move || do_explicit_quit(&ww, &st));
    }
    {
        let upd = update_settings_async.clone();
        let toast = show_toast.clone();
        main_win.on_save_device_name(move |name| {
            let trimmed = name.trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            toast("Đã lưu tên hiển thị thiết bị".into(), false);
            upd(Box::new(move |cfg| cfg.device_name = trimmed));
        });
    }
    {
        let st = state.clone();
        let rt_h = rt.handle().clone();
        let ww = main_win.as_weak();
        main_win.on_save_unattended_password(move |pw| {
            let pw_str = pw.to_string();
            let st_c = st.clone();
            let ww_c = ww.clone();
            rt_h.spawn(async move {
                let res = st_c.set_unattended_password(Some(pw_str)).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww_c.upgrade() {
                        match res {
                            Ok(_) => show_toast_auto(
                                &w,
                                "Đã lưu mật khẩu cố định (bảo vệ bởi Windows DPAPI)".into(),
                                false,
                            ),
                            Err(e) => show_toast_auto(&w, e, true),
                        }
                    }
                });
            });
        });
    }
    {
        let st = state.clone();
        let rt_h = rt.handle().clone();
        let ww = main_win.as_weak();
        main_win.on_clear_unattended_password(move || {
            let st_c = st.clone();
            let ww_c = ww.clone();
            rt_h.spawn(async move {
                let res = st_c.set_unattended_password(None).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww_c.upgrade() {
                        match res {
                            Ok(_) => show_toast_auto(
                                &w,
                                "Đã xóa mật khẩu truy cập cố định".into(),
                                false,
                            ),
                            Err(e) => show_toast_auto(&w, e, true),
                        }
                    }
                });
            });
        });
    }
    {
        let upd = update_settings_async.clone();
        main_win.on_set_unattended_enabled(move |enabled| {
            upd(Box::new(move |cfg| cfg.unattended_enabled = enabled));
        });
    }
    {
        let upd = update_settings_async.clone();
        main_win.on_set_network_video_options(move |codec_idx, relay, lan| {
            upd(Box::new(move |cfg| {
                cfg.preferred_codec = idx_to_codec(codec_idx);
                cfg.enable_fallback_relay = relay;
                cfg.enable_lan_discovery = lan;
            }));
        });
    }
    {
        let st = state.clone();
        let rt_h = rt.handle().clone();
        let ww = main_win.as_weak();
        main_win.on_refresh_diagnostics(move || {
            if let Some(w) = ww.upgrade() {
                w.set_diag_loading(true);
            }
            let st_c = st.clone();
            let ww_c = ww.clone();
            rt_h.spawn(async move {
                let res = st_c.refresh_network_diagnostics().await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww_c.upgrade() {
                        w.set_diag_loading(false);
                        if let Err(e) = res {
                            show_toast_auto(&w, e, true);
                        }
                    }
                });
            });
        });
    }

    // ─── Auto-Updater callbacks ───
    {
        let upd = update_settings_async.clone();
        main_win.on_set_update_options(move |auto_chk, custom_url| {
            let trimmed = custom_url.trim().to_string();
            upd(Box::new(move |cfg| {
                cfg.auto_check_updates = auto_chk;
                cfg.update_manifest_url = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed)
                };
            }));
        });
    }
    {
        let st = state.clone();
        let rt_h = rt.handle().clone();
        let ww = main_win.as_weak();
        main_win.on_check_for_updates(move || {
            let st_c = st.clone();
            let ww_c = ww.clone();
            rt_h.spawn(async move {
                let res = perform_update_check(&st_c, true).await;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = ww_c.upgrade() {
                        match res {
                            Ok(snap) => {
                                sync_updater_ui(&w, &snap, true, true);
                                if snap.available.is_none() {
                                    show_toast_auto(
                                        &w,
                                        "Bạn đang dùng phiên bản MinViewer mới nhất!".into(),
                                        false,
                                    );
                                }
                            }
                            Err(e) => show_toast_auto(&w, e, true),
                        }
                    }
                });
            });
        });
    }
    {
        let ww = main_win.as_weak();
        main_win.on_open_update_modal(move || {
            if let Some(w) = ww.upgrade() {
                w.set_update_modal_open(true);
            }
        });
    }
    {
        let st = state.clone();
        let rt_h = rt.handle().clone();
        let ww = main_win.as_weak();
        main_win.on_start_update(move |force| {
            let st_c = st.clone();
            let ww_c = ww.clone();
            rt_h.spawn(async move {
                if let Err(e) = download_and_apply_update(&st_c, force).await {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(w) = ww_c.upgrade() {
                            w.set_update_error(SharedString::from(e));
                        }
                    });
                }
            });
        });
    }
    {
        let st = state.clone();
        let ww = main_win.as_weak();
        main_win.on_cancel_update_download(move || {
            cancel_update_download(&st);
            if let Some(w) = ww.upgrade() {
                w.set_update_progress_percent(0.0);
                w.set_update_progress_label(SharedString::new());
            }
        });
    }
    {
        let st = state.clone();
        let ww = main_win.as_weak();
        main_win.on_skip_update_version(move || {
            let ver = st
                .updater
                .snapshot
                .read()
                .available
                .as_ref()
                .map(|a| a.version.clone());
            let _ = skip_update_version(&st, ver);
            if let Some(w) = ww.upgrade() {
                w.set_update_modal_open(false);
            }
        });
    }
    {
        let ww = main_win.as_weak();
        main_win.on_dismiss_update_modal(move || {
            if let Some(w) = ww.upgrade() {
                w.set_update_modal_open(false);
            }
        });
    }
    {
        let ww = main_win.as_weak();
        main_win.on_dismiss_toast(move || {
            if let Some(w) = ww.upgrade() {
                w.set_toast_message(SharedString::new());
            }
        });
    }

    // ─── Quét danh sách thiết bị LAN định kỳ 4 giây CHỈ khi cửa sổ chính hiện và KHÔNG bị thu nhỏ ───
    let lan_timer = Timer::default();
    {
        let st = state.clone();
        let rt_h = rt.handle().clone();
        let ww = main_win.as_weak();
        lan_timer.start(TimerMode::Repeated, Duration::from_secs(4), move || {
            let is_vis = with_ui_ctx(|ctx| ctx.main_visible).unwrap_or(false);
            if !is_vis {
                return;
            }
            let is_minimized = ww
                .upgrade()
                .and_then(|w| {
                    w.window()
                        .with_winit_window(|wwin| wwin.is_minimized().unwrap_or(false))
                })
                .unwrap_or(false);
            if is_minimized {
                return;
            }
            let st_c = st.clone();
            let ww_c = ww.clone();
            rt_h.spawn(async move {
                let peers = st_c.list_lan_devices().await;
                let _ = slint::invoke_from_event_loop(move || {
                    let changed = with_ui_ctx(|ctx| {
                        if lan_peers_changed(&ctx.lan_cache, &peers) {
                            ctx.lan_cache = peers;
                            Some(ctx.lan_cache.clone())
                        } else {
                            None
                        }
                    })
                    .flatten();
                    if let (Some(updated_lan), Some(w)) = (changed, ww_c.upgrade()) {
                        sync_devices_models(&w, &st_c, &updated_lan);
                    }
                });
            });
        });
    }

    // ─── Bộ lắng nghe sự kiện lõi `AppEvent` (100% không giữ borrow_mut qua ranh giới Slint/Winit) ───
    {
        let mut rx = state.subscribe();
        let ww = main_win.as_weak();
        let st = state.clone();

        rt.spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let ww_c = ww.clone();
                        let st_c = st.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            match ev {
                                AppEvent::NodeReady(pid) => {
                                    if let Some(w) = ww_c.upgrade() {
                                        w.set_formatted_partner_id(SharedString::from(
                                            format_partner_id(&pid),
                                        ));
                                    }
                                    with_ui_ctx(|ctx| {
                                        if let Some(t) = ctx.tray_controller.as_ref() {
                                            t.sync_from_state(&st_c);
                                        }
                                    });
                                }
                                AppEvent::DhtStatus(ready) => {
                                    if let Some(w) = ww_c.upgrade() {
                                        w.set_dht_ready(ready);
                                        let diag = st_c.diagnostics.read().clone();
                                        let is_en = w.global::<Theme>().get_is_en();
                                        sync_diagnostics_ui(&w, diag.as_ref(), ready, is_en);
                                    }
                                }
                                AppEvent::Diagnostics(diag) => {
                                    if let Some(w) = ww_c.upgrade() {
                                        let ready = *st_c.dht_published.read();
                                        let is_en = w.global::<Theme>().get_is_en();
                                        sync_diagnostics_ui(&w, Some(&diag), ready, is_en);
                                    }
                                }
                                AppEvent::SettingsUpdated(_) => {
                                    let (lan, unread) = with_ui_ctx(|ctx| {
                                        (ctx.lan_cache.clone(), ctx.host_unread.clone())
                                    })
                                    .unwrap_or_default();
                                    if let Some(w) = ww_c.upgrade() {
                                        sync_full_snapshot(&w, &st_c, &lan, &unread, false);
                                        apply_main_window_backdrop(&w, &st_c);
                                    }
                                    with_ui_ctx(|ctx| {
                                        if let Some(t) = ctx.tray_controller.as_ref() {
                                            t.sync_from_state(&st_c);
                                        }
                                    });
                                }
                                AppEvent::ServiceStateChanged => {
                                    if let Some(w) = ww_c.upgrade() {
                                        let is_en = w.global::<Theme>().get_is_en();
                                        let (lbl, inst) = format_service_state(
                                            mv_service::query_system_service_state(),
                                            is_en,
                                        );
                                        w.set_service_state_label(SharedString::from(lbl));
                                        w.set_service_installed(inst);
                                    }
                                }
                                AppEvent::BackdropChanged(b) => {
                                    if let Some(w) = ww_c.upgrade() {
                                        w.global::<Theme>().set_has_backdrop(b != "solid");
                                        w.set_active_backdrop(SharedString::from(b));
                                    }
                                }
                                AppEvent::HostSessionStarted(info) => {
                                    let unread =
                                        with_ui_ctx(|ctx| ctx.host_unread.clone()).unwrap_or_default();
                                    if let Some(w) = ww_c.upgrade() {
                                        sync_host_sessions_model(&w, &st_c, &unread);
                                        sync_audit_logs_model(&w, &st_c);
                                        show_toast_auto(
                                            &w,
                                            format!(
                                                "{} vừa kết nối vào máy này (E2EE: {})",
                                                info.viewer_name, info.session_fingerprint
                                            ),
                                            false,
                                        );
                                        let _ = w.window().with_winit_window(|wwin| {
                                            wwin.request_user_attention(Some(
                                                UserAttentionType::Informational,
                                            ));
                                        });
                                    }
                                    with_ui_ctx(|ctx| {
                                        if let Some(t) = ctx.tray_controller.as_ref() {
                                            t.sync_from_state(&st_c);
                                        }
                                    });
                                }
                                AppEvent::HostSessionEnded(sid) => {
                                    let unread = with_ui_ctx(|ctx| {
                                        ctx.host_chats.remove(&sid);
                                        ctx.host_unread.remove(&sid);
                                        ctx.host_unread.clone()
                                    })
                                    .unwrap_or_default();
                                    if let Some(w) = ww_c.upgrade() {
                                        if w.get_host_chat_session_id().as_str() == sid {
                                            w.set_host_chat_open(false);
                                            w.set_host_chat_peer_typing(false);
                                        }
                                        sync_host_sessions_model(&w, &st_c, &unread);
                                    }
                                    with_ui_ctx(|ctx| {
                                        if let Some(t) = ctx.tray_controller.as_ref() {
                                            t.sync_from_state(&st_c);
                                        }
                                    });
                                }
                                AppEvent::ViewerTelemetry(tel) => {
                                    if let Some(mgr) = clone_session_mgr() {
                                        apply_telemetry_event(&mgr.borrow(), tel);
                                    }
                                }
                                AppEvent::ViewerPermissions {
                                    session_id,
                                    permissions,
                                } => {
                                    if let Some(mgr) = clone_session_mgr() {
                                        apply_permissions_event(
                                            &mgr.borrow(),
                                            &session_id,
                                            permissions,
                                        );
                                    }
                                }
                                AppEvent::ViewerMonitors {
                                    session_id,
                                    monitors,
                                } => {
                                    if let Some(mgr) = clone_session_mgr() {
                                        apply_monitors_event(&mgr.borrow(), &session_id, &monitors);
                                    }
                                }
                                AppEvent::ViewerHostPaused { session_id, paused } => {
                                    if let Some(mgr) = clone_session_mgr() {
                                        apply_host_paused_event(&mgr.borrow(), &session_id, paused);
                                    }
                                }
                                AppEvent::ViewerSecureDesktop {
                                    session_id,
                                    on_uac,
                                    capturable,
                                } => {
                                    if let Some(mgr) = clone_session_mgr() {
                                        apply_secure_desktop_event(
                                            &mgr.borrow(),
                                            &session_id,
                                            on_uac,
                                            capturable,
                                        );
                                    }
                                }
                                AppEvent::ViewerDisconnected { session_id, reason } => {
                                    if let Some(mgr) = clone_session_mgr() {
                                        apply_disconnected_event(
                                            &mgr.borrow(),
                                            &session_id,
                                            reason,
                                        );
                                    }
                                    if let Some(w) = ww_c.upgrade() {
                                        w.set_active_viewer_count(
                                            st_c.viewer_sessions.read().len() as i32,
                                        );
                                    }
                                }
                                AppEvent::ChatIncoming { session_id, packet } => {
                                    let is_viewer = clone_session_mgr()
                                        .map(|m| m.borrow().sessions.contains_key(&session_id))
                                        .unwrap_or(false);
                                    if is_viewer {
                                        if let Some(mgr) = clone_session_mgr() {
                                            apply_viewer_chat_event(
                                                &mgr.borrow(),
                                                &session_id,
                                                packet,
                                            );
                                        }
                                    } else if st_c.host_sessions.read().contains_key(&session_id) {
                                        match packet {
                                            ChatPacket::TextMessage {
                                                id,
                                                sender_name,
                                                body,
                                                sent_unix_ms,
                                                ..
                                            } => {
                                                let item = ChatMsgItem {
                                                    id: SharedString::from(id),
                                                    sender: SharedString::from(sender_name),
                                                    body: SharedString::from(body),
                                                    time_str: SharedString::from(
                                                        format_local_hhmm(sent_unix_ms),
                                                    ),
                                                    is_mine: false,
                                                };
                                                let list = with_ui_ctx(|ctx| {
                                                    let entry = ctx
                                                        .host_chats
                                                        .entry(session_id.clone())
                                                        .or_default();
                                                    entry.push(item);
                                                    entry.clone()
                                                })
                                                .unwrap_or_default();
                                                if let Some(w) = ww_c.upgrade() {
                                                    if w.get_host_chat_open()
                                                        && w.get_host_chat_session_id().as_str()
                                                            == session_id
                                                    {
                                                        w.set_host_chat_peer_typing(false);
                                                        w.set_host_chat_messages(ModelRc::from(
                                                            Rc::new(VecModel::from(list)),
                                                        ));
                                                        w.invoke_scroll_host_chat_to_bottom();
                                                    } else {
                                                        let unread = with_ui_ctx(|ctx| {
                                                            *ctx.host_unread
                                                                .entry(session_id)
                                                                .or_insert(0) += 1;
                                                            ctx.host_unread.clone()
                                                        })
                                                        .unwrap_or_default();
                                                        sync_host_sessions_model(
                                                            &w, &st_c, &unread,
                                                        );
                                                    }
                                                }
                                            }
                                            ChatPacket::TypingState { is_typing } => {
                                                if let Some(w) = ww_c.upgrade() {
                                                    if w.get_host_chat_open()
                                                        && w.get_host_chat_session_id().as_str()
                                                            == session_id
                                                    {
                                                        w.set_host_chat_peer_typing(is_typing);
                                                        if is_typing {
                                                            let ww_t = ww_c.clone();
                                                            with_ui_ctx(|ctx| {
                                                                ctx.host_typing_timer.start(
                                                                    TimerMode::SingleShot,
                                                                    Duration::from_secs(4),
                                                                    move || {
                                                                        if let Some(w2) =
                                                                            ww_t.upgrade()
                                                                        {
                                                                            w2.set_host_chat_peer_typing(false);
                                                                        }
                                                                    },
                                                                );
                                                            });
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                AppEvent::TransferProgress(prog) => {
                                    if let Some(mgr) = clone_session_mgr() {
                                        apply_transfer_progress_event(&mgr.borrow(), prog);
                                    }
                                }
                                AppEvent::UpdaterStatusChanged(snap) => {
                                    if let Some(w) = ww_c.upgrade() {
                                        sync_updater_ui(&w, &snap, true, false);
                                    }
                                }
                                AppEvent::UpdaterDownloadProgress(prog) => {
                                    if let Some(w) = ww_c.upgrade() {
                                        apply_update_progress_ui(&w, &prog);
                                    }
                                }
                                AppEvent::TraySyncNeeded => {
                                    with_ui_ctx(|ctx| {
                                        if let Some(t) = ctx.tray_controller.as_ref() {
                                            t.sync_from_state(&st_c);
                                        }
                                    });
                                }
                                AppEvent::ExitRequested => {
                                    do_explicit_quit(&ww_c, &st_c);
                                }
                            }
                        });
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!(skipped, "Vòng lặp sự kiện UI bị trễ — đồng bộ lại toàn bộ trạng thái");
                        let ww_c = ww.clone();
                        let st_c = st.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            let (lan, unread) =
                                with_ui_ctx(|ctx| (ctx.lan_cache.clone(), ctx.host_unread.clone()))
                                    .unwrap_or_default();
                            if let Some(w) = ww_c.upgrade() {
                                sync_full_snapshot(&w, &st_c, &lan, &unread, false);
                            }
                        });
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    // ─── Khởi chạy nền P2P Engine, On-Demand Service & Auto-Updater ───
    {
        let st_bg = state.clone();
        rt.spawn(async move {
            st_bg.spawn_on_demand_service_start();
            spawn_background_update_checker(st_bg.clone());
            st_bg.start_or_restart_p2p_engine().await;
        });
    }

    // ─── Hiển thị hoặc khởi động ẩn xuống khay hệ thống (không ẩn nếu khay khởi tạo thất bại!) ───
    let has_tray = with_ui_ctx(|ctx| ctx.tray_controller.is_some()).unwrap_or(false);
    let start_hidden = has_tray
        && (state.startup_opts.start_minimized
            || (state.startup_opts.autostart && state.settings.read().start_minimized_to_tray));
    if !start_hidden {
        main_win
            .show()
            .map_err(|e| format!("Không thể hiển thị cửa sổ chính: {e}"))?;
        with_ui_ctx(|ctx| ctx.main_visible = true);
        apply_main_window_icon(&main_win);
        apply_main_window_backdrop(&main_win, &state);
    } else {
        with_ui_ctx(|ctx| ctx.main_visible = false);
        info!("MinViewer khởi động ẩn dưới khay hệ thống (Chế độ Tự khởi động / --minimized)");
    }

    slint::run_event_loop_until_quit()
        .map_err(|e| format!("Lỗi vòng lặp giao diện Slint: {e}"))?;

    Ok(())
}
