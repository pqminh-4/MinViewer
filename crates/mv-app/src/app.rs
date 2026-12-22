//! Multi-window Pure Rust Native Iced 0.14 UI for MinViewer (`v0.5.0`)
//! — MinDesign v3.2 Option 3: Pro Workstation (*Telemetry Cyan* `#06B6D4 → #2563EB`).
//!
//! - MainWindow: VisionOS See-Through Glass (`DX12 DirectComposition` + `WM_STYLECHANGING` Guard),
//!   pinned 92% high-frost left sidebar, dual-pane This Device / Remote Partner command stage,
//!   and dedicated Right Telemetry & Activity Inspector (QUIC RTT sparkline, 4:4:4/60 FPS/UAC,
//!   BLAKE3 transfer summary & live security audit feed).
//! - RemoteSessionWindow(s): 100% opaque color-accurate 60 FPS video canvas + compact floating
//!   Telemetry Cyan HUD bar + BLAKE3 dual-pane File Manager + E2EE 2-way Chat.
//! - All ThemeMode (5 modes) & Glass clarity sliders live exclusively inside Settings.
//! - Low-Spec performance mode automatically selects `ThemeMode::OpticalLite` (0-shader).

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use iced::futures::SinkExt;
use iced::keyboard::{self, key::NativeCode, key::Physical};
use iced::widget::{
    button, column, container, progress_bar, row, scrollable, slider, stack, text, text_input,
    Space,
};
use iced::{
    window, Alignment, Background, Color, Element, Event, Length, Padding, Size, Subscription, Task,
    Theme,
};
use minstudio_ui::chrome::{spatial_header, TitlebarProps};
use minstudio_ui::dock::{
    bottom_action_dock, left_floating_dock, spatial_shell, DockItem, FloatingDockState,
    SpatialShellProps,
};
use minstudio_ui::fonts::{DISPLAY_SEMIBOLD, MONO_BOLD, MONO_MEDIUM, UI_MEDIUM, UI_SEMIBOLD};
use minstudio_ui::theme::{
    badge_pill_style, close_btn_style, ghost_btn_style, glass_card_style, glass_elevated_style,
    glass_input_style, glass_progress_style, glass_scrollable_style, glass_slider_style,
    inset_box_style, primary_btn_style, StudioTheme,
};
use minstudio_ui::widgets::{keycap, metric_tile, section_heading, sparkline};
use minstudio_ui::{
    apply_window_backdrop_for_window, workstation_split_frame, AppId, BackdropBlurMode,
    BackdropStatus, GlassSettings, LayoutPreset, ThemeMode,
};
use mv_core::clipboard::copy_text_to_clipboard;
use mv_core::scancodes::{from_windows_raw_scancode, map_keycode_name_to_win_scancode};
use mv_core::updater_service::{
    cancel_update_download, download_and_apply_update, perform_update_check, skip_update_version,
    spawn_background_update_checker,
};
use mv_core::{
    AppEvent, AppSettings, AppSharedState, DirectoryListingDto, FileTransferProgressEvent,
    IncomingHostSessionInfo, NodeStatusSnapshot, UpdaterUiSnapshot, ViewerSessionSummary,
};
use mv_net::NatTopology;
use mv_protocol::{
    format_partner_id, ChatPacket, InputEvent, LanPeerAnnouncement,
    QualityPreset, SessionMode, VideoCodec,
};
use mv_service::SystemServiceState;
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

use crate::session_view::{
    format_bytes, format_hhmm, view_remote_session, ReconnectCredentials, RemoteSessionState,
    SessionChatEntry, SessionMsg,
};
use crate::tray::{decode_embedded_icon_rgba, TrayAction, TrayController};

// ============================================================================
// Runtime Bridge (Boot Context & Event Channels)
// ============================================================================

struct BootContext {
    state: Arc<AppSharedState>,
    rt: Arc<Runtime>,
    tray_rx: Mutex<Option<mpsc::UnboundedReceiver<TrayAction>>>,
    frame_rx: Mutex<Option<mpsc::UnboundedReceiver<window::Id>>>,
    frame_tx: mpsc::UnboundedSender<window::Id>,
    _tray_guard: Mutex<Option<TrayController>>,
}

// SAFETY: TrayController is kept alive inside BootContext for the lifetime of the GUI process;
// updates to it happen through the main Iced update loop via `sync_tray()`.
unsafe impl Send for BootContext {}
unsafe impl Sync for BootContext {}

static BOOT_CTX: OnceLock<BootContext> = OnceLock::new();

pub fn run_iced_app(state: Arc<AppSharedState>, rt: Arc<Runtime>) -> Result<(), String> {
    let (tray_tx, tray_rx) = mpsc::unbounded_channel::<TrayAction>();
    let (frame_tx, frame_rx) = mpsc::unbounded_channel::<window::Id>();

    // Wire Single-Instance wake listener -> restores Main Window
    {
        let tx_wake = tray_tx.clone();
        if let Some(guard) = state.single_instance_guard.lock().as_ref() {
            guard.start_wake_listener(move || {
                let _ = tx_wake.send(TrayAction::RestoreMainWindow);
            });
        }
    }

    // Wire Windows System Tray -> sends TrayAction into Iced subscription
    let tray_ctrl = {
        let tx_t = tray_tx.clone();
        match TrayController::setup(state.clone(), move |act| {
            let _ = tx_t.send(act);
        }) {
            Ok(t) => Some(t),
            Err(e) => {
                tracing::warn!("System tray unavailable: {e}");
                None
            }
        }
    };

    // Start P2P Engine, On-Demand UAC Service & Background Update Checker on mv-tokio
    {
        let st_engine = state.clone();
        rt.spawn(async move {
            st_engine.spawn_on_demand_service_start();
            st_engine.start_or_restart_p2p_engine().await;
            spawn_background_update_checker(st_engine);
        });
    }

    let _ = BOOT_CTX.set(BootContext {
        state,
        rt,
        tray_rx: Mutex::new(Some(tray_rx)),
        frame_rx: Mutex::new(Some(frame_rx)),
        frame_tx,
        _tray_guard: Mutex::new(tray_ctrl),
    });

    let mut daemon = iced::daemon(MinViewerApp::boot, MinViewerApp::update, MinViewerApp::view)
        .title(MinViewerApp::title)
        .theme(MinViewerApp::theme)
        .style(MinViewerApp::style)
        .subscription(MinViewerApp::subscription)
        .default_font(minstudio_ui::fonts::UI_REGULAR)
        .antialiasing(true);

    for font_bytes in minstudio_ui::fonts::ALL_FONT_BYTES {
        daemon = daemon.font(*font_bytes);
    }

    daemon
        .run()
        .map_err(|e| format!("Iced daemon exited with error: {e}"))
}

fn load_window_icon() -> Option<window::Icon> {
    let (rgba, w, h) = decode_embedded_icon_rgba().ok()?;
    window::icon::from_rgba(rgba, w, h).ok()
}

fn parse_theme_mode(raw: &str, legacy_theme: &str, perf_mode: &str) -> ThemeMode {
    if perf_mode == "low_spec" {
        return ThemeMode::OpticalLite;
    }
    match raw.trim().to_ascii_lowercase().as_str() {
        "vision-glass" | "visionglass" => ThemeMode::VisionGlass,
        "vision-glass-light" | "visionglasslight" => ThemeMode::VisionGlassLight,
        "obsidian-aurora" | "obsidianaurora" | "dark" => ThemeMode::ObsidianAurora,
        "luminous-pearl" | "luminouspearl" | "light" => ThemeMode::LuminousPearl,
        "optical-lite" | "opticallite" | "low_spec" => ThemeMode::OpticalLite,
        _ => {
            if legacy_theme.eq_ignore_ascii_case("light") {
                ThemeMode::VisionGlassLight
            } else {
                ThemeMode::VisionGlass
            }
        }
    }
}

fn theme_mode_to_slug(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::VisionGlass => "vision-glass",
        ThemeMode::VisionGlassLight => "vision-glass-light",
        ThemeMode::ObsidianAurora => "obsidian-aurora",
        ThemeMode::LuminousPearl => "luminous-pearl",
        ThemeMode::OpticalLite => "optical-lite",
    }
}

fn parse_blur_mode(raw: &str) -> BackdropBlurMode {
    if raw.eq_ignore_ascii_case("clear-glass") || raw.eq_ignore_ascii_case("clearglass") {
        BackdropBlurMode::ClearGlass
    } else {
        BackdropBlurMode::Win11Acrylic
    }
}

// ============================================================================
// Multi-Window Types & Messages
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    Main,
    RemoteSession,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Connect,
    Devices,
    Sessions,
    Audit,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceFilter {
    All,
    Favorites,
    Lan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditFilter {
    All,
    Outgoing,
    Incoming,
    Security,
}

#[derive(Debug, Clone)]
pub enum Message {
    // Window & Lifecycle
    WindowOpened(WindowKind, window::Id),
    WindowCloseRequested(window::Id),
    WindowClosed(window::Id),
    WindowResized(window::Id, Size),
    CursorMoved(window::Id, [f32; 2]),
    DragMainWindow,
    MinimizeMainWindow,
    ToggleMaximizeMainWindow,
    CloseMainWindow,
    QuitApp,

    // MinDesign v3.2 Option 3 — Pro Workstation + VisionOS Glass
    BackdropApplied(BackdropStatus),
    SetThemeMode(ThemeMode),
    ApplyGlassSettings(GlassSettings),
    SetBackdropFrost(f32),
    SetMenuExpandedFrost(f32),
    SetBackdropBlurMode(BackdropBlurMode),
    DockHover(bool),
    ToggleDockPin,
    DockAnimTick(Instant),
    ToggleLanguage,
    SelectTab(NavTab),

    // Background Streams (mv-core AppEvent + Tray + Frame Wakeup + LAN Poll)
    CoreEvent(AppEvent),
    TraySignal(TrayAction),
    SessionFrameReady(window::Id),
    PollLanPeers,
    LanPeersLoaded(Vec<LanPeerAnnouncement>),

    // Connect Stage & Host Credentials
    CopyCredentials,
    RegeneratePassword,
    PasswordRegenerated(Result<String, String>),
    ToggleShowPassword,
    ToggleHostPerm(u8),
    PartnerIdChanged(String),
    PartnerPasswordChanged(String),
    SelectConnectMode(SessionMode),
    ConnectPartner,
    ConnectDone {
        result: Result<ViewerSessionSummary, String>,
        partner_id: String,
        password: String,
        mode: SessionMode,
    },
    QuickFillPartner(String),

    // Devices & LAN Directory
    SetDeviceFilter(DeviceFilter),
    DeviceSearchChanged(String),
    AddPeerIdChanged(String),
    AddPeerAliasChanged(String),
    AddFavoritePeer,
    ToggleFavoritePeer(String, String),
    RemoveSavedPeer(String),

    // Active Host Sessions & Host Chat Drawer
    HostTogglePause(String, bool),
    HostTogglePerm(String, u8),
    HostDisconnect(String),
    OpenHostChat(String, String),
    CloseHostChat,
    HostChatDraftChanged(String),
    HostSendChat,
    FocusSessionWindow(window::Id),

    // Audit Log
    SetAuditFilter(AuditFilter),
    AuditSearchChanged(String),
    ClearAuditLogs,
    ExportAuditLogs,
    ExportAuditDone(Result<String, String>),

    // Settings (Performance, Codec, Network, Device Name, Unattended, System/UAC, Updater)
    SetPerformanceMode(String),
    SetVideoCodec(VideoCodec),
    ToggleFallbackRelay,
    ToggleLanDiscovery,
    RefreshDiagnostics,
    DiagnosticsDone(Result<mv_net::NetworkDiagnostics, String>),
    DeviceNameDraftChanged(String),
    SaveDeviceName,
    UnattendedDraftChanged(String),
    SaveUnattendedPassword,
    ClearUnattendedPassword,
    ToggleUnattendedEnabled,
    ToggleLaunchAtStartup,
    ToggleStartMinimized,
    ToggleMinimizeToTray,
    ManageUacService(bool),
    UacServiceDone(Result<SystemServiceState, String>),
    ElevateApp,

    // Ed25519 + BLAKE3 Auto-Updater
    ToggleAutoCheckUpdates,
    UpdateUrlDraftChanged(String),
    SaveUpdateUrl,
    CheckForUpdates,
    UpdateCheckDone(Result<UpdaterUiSnapshot, String>),
    OpenUpdateModal,
    DismissUpdateModal,
    StartUpdate(bool),
    UpdateApplyDone(Result<(), String>),
    CancelUpdateDownload,
    SkipUpdateVersion,

    // Remote Session Window Events & Async Results
    SessionEvent(window::Id, SessionMsg),
    SessionKeyboard(window::Id, keyboard::Event),
    SessionLocalDirLoaded(window::Id, Result<DirectoryListingDto, String>),
    SessionRemoteDirLoaded(window::Id, Result<DirectoryListingDto, String>),
    SessionFileOpDone(window::Id, Result<String, String>),
    SessionReconnectDone(window::Id, Result<ViewerSessionSummary, String>),

    DismissToast,
}

// ============================================================================
// Main Application Struct
// ============================================================================

pub struct MinViewerApp {
    state: Arc<AppSharedState>,
    rt: Arc<Runtime>,
    snapshot: NodeStatusSnapshot,
    updater: UpdaterUiSnapshot,

    // Multi-window registry
    windows: HashMap<window::Id, WindowKind>,
    main_id: Option<window::Id>,
    sessions: HashMap<window::Id, RemoteSessionState>,

    // MinDesign v3.2 Option 3 — Pro Workstation state
    theme_mode: ThemeMode,
    backdrop_status: BackdropStatus,
    glass: GlassSettings,
    dock: FloatingDockState,
    last_dock_tick: Option<Instant>,
    started_at: Instant,
    cursor_norm: [f32; 2],
    main_size: Size,
    is_vi: bool,
    active_tab: NavTab,

    // Connect Form
    show_password: bool,
    partner_id_input: String,
    partner_password_input: String,
    connect_mode: SessionMode,
    connecting: bool,

    // Devices & LAN
    lan_peers: Vec<LanPeerAnnouncement>,
    device_filter: DeviceFilter,
    device_search: String,
    add_peer_id: String,
    add_peer_alias: String,

    // Right Telemetry Inspector live buffers
    rtt_history: VecDeque<f32>,
    recent_transfers: Vec<FileTransferProgressEvent>,

    // Host Chat Drawer
    host_chat_session_id: Option<String>,
    host_chat_peer_name: String,
    host_chat_messages: HashMap<String, Vec<SessionChatEntry>>,
    host_chat_draft: String,

    // Audit Log filter
    audit_filter: AuditFilter,
    audit_search: String,

    // Settings Drafts
    device_name_draft: String,
    unattended_draft: String,
    update_url_draft: String,
    service_busy: bool,
    diag_busy: bool,

    // Update Modal & Toast
    update_modal_open: bool,
    toast: Option<(String, bool)>,
}

impl MinViewerApp {
    fn boot() -> (Self, Task<Message>) {
        let ctx = BOOT_CTX.get().expect("BOOT_CTX must be initialized");
        let state = ctx.state.clone();
        let rt = ctx.rt.clone();

        let snapshot = state.get_node_snapshot_sync();
        let updater = state.updater.snapshot.read().clone();
        let cfg = &snapshot.settings;

        let theme_mode = parse_theme_mode(&cfg.theme_mode, &cfg.theme, &cfg.performance_mode);
        let glass = GlassSettings {
            backdrop_frost: cfg.backdrop_frost.clamp(0.0, 1.0),
            menu_expanded_frost: cfg.menu_expanded_frost.clamp(0.65, 0.98),
            blur_mode: parse_blur_mode(&cfg.backdrop_blur_mode),
        };
        let backdrop_status = if theme_mode.is_translucent() {
            match glass.blur_mode {
                BackdropBlurMode::Win11Acrylic => BackdropStatus::AcrylicActive,
                BackdropBlurMode::ClearGlass => BackdropStatus::ClearGlassActive,
            }
        } else {
            BackdropStatus::Disabled
        };

        let is_vi = !cfg.language.eq_ignore_ascii_case("en");
        let start_hidden = state.startup_opts.start_minimized
            || (state.startup_opts.autostart && cfg.start_minimized_to_tray);

        let mut app = Self {
            state,
            rt,
            device_name_draft: cfg.device_name.clone(),
            unattended_draft: String::new(),
            update_url_draft: cfg.update_manifest_url.clone().unwrap_or_default(),
            snapshot,
            updater,
            windows: HashMap::new(),
            main_id: None,
            sessions: HashMap::new(),
            theme_mode,
            backdrop_status,
            glass,
            // Option 3 — Pro Workstation starts with left dock pinned expanded (208px, 92% high-frost)!
            dock: LayoutPreset::ProWorkstation.initial_dock_state(),
            last_dock_tick: None,
            started_at: Instant::now(),
            cursor_norm: [-1.0, -1.0],
            main_size: Size::new(1340.0, 820.0),
            is_vi,
            active_tab: NavTab::Connect,
            show_password: false,
            partner_id_input: String::new(),
            partner_password_input: String::new(),
            connect_mode: SessionMode::RemoteControl,
            connecting: false,
            lan_peers: Vec::new(),
            device_filter: DeviceFilter::All,
            device_search: String::new(),
            add_peer_id: String::new(),
            add_peer_alias: String::new(),
            rtt_history: VecDeque::from([0.22, 0.30, 0.25, 0.35, 0.28, 0.24, 0.26, 0.22]),
            recent_transfers: Vec::new(),
            host_chat_session_id: None,
            host_chat_peer_name: String::new(),
            host_chat_messages: HashMap::new(),
            host_chat_draft: String::new(),
            audit_filter: AuditFilter::All,
            audit_search: String::new(),
            service_busy: false,
            diag_busy: false,
            update_modal_open: false,
            toast: None,
        };

        let mut tasks = Vec::new();
        if !start_hidden {
            tasks.push(app.open_or_focus_main_window());
        }
        (app, Task::batch(tasks))
    }

    fn studio_theme(&self) -> StudioTheme {
        StudioTheme::with_glass(
            AppId::MinViewer,
            self.theme_mode,
            None,
            self.backdrop_status,
            self.glass,
        )
    }

    fn sync_tray(&self) {
        if let Some(ctx) = BOOT_CTX.get() {
            if let Ok(guard) = ctx._tray_guard.lock() {
                if let Some(tray) = guard.as_ref() {
                    tray.sync_from_state(&self.state);
                }
            }
        }
    }

    fn open_or_focus_main_window(&mut self) -> Task<Message> {
        if let Some(id) = self.main_id {
            return Task::batch([window::minimize(id, false), window::gain_focus(id)]);
        }
        let mut settings = window::Settings {
            size: Size::new(1340.0, 820.0),
            min_size: Some(Size::new(1020.0, 640.0)),
            position: window::Position::Centered,
            decorations: false,
            resizable: true,
            transparent: true,
            icon: load_window_icon(),
            exit_on_close_request: false,
            ..Default::default()
        };
        #[cfg(target_os = "windows")]
        {
            settings.platform_specific.undecorated_shadow = true;
            settings.platform_specific.corner_preference =
                window::settings::platform::CornerPreference::Round;
        }
        let (id, open_task) = window::open(settings);
        self.main_id = Some(id);
        self.windows.insert(id, WindowKind::Main);
        open_task.map(|id| Message::WindowOpened(WindowKind::Main, id))
    }

    fn sync_main_backdrop(&self) -> Task<Message> {
        // Apply native DWM Acrylic/ClearGlass + WM_STYLECHANGING guard ONLY to MainWindow,
        // NEVER touching opaque RemoteSessionWindow(s)!
        if let Some(id) = self.main_id {
            apply_window_backdrop_for_window(
                id,
                self.theme_mode,
                self.glass.blur_mode,
                Message::BackdropApplied,
            )
        } else {
            Task::none()
        }
    }

    fn persist_settings_async(&self, next: AppSettings) -> Task<Message> {
        let st = self.state.clone();
        let handle = self.rt.handle().clone();
        Task::perform(
            async move {
                let _ = handle
                    .spawn(async move { st.update_app_settings(next).await })
                    .await;
            },
            |_| Message::PollLanPeers,
        )
    }

    fn title(&self, id: window::Id) -> String {
        if let Some(sess) = self.sessions.get(&id) {
            return sess.window_title();
        }
        format!("MinViewer v{} · Pro Workstation", env!("CARGO_PKG_VERSION"))
    }

    fn theme(&self, id: window::Id) -> Theme {
        let t = self.studio_theme();
        match self.windows.get(&id).copied() {
            Some(WindowKind::RemoteSession) => Theme::custom(
                "MinViewer Session Opaque",
                iced::theme::Palette {
                    background: Color::from_rgb(0.03, 0.04, 0.07),
                    text: t.text_primary,
                    primary: t.accent_from,
                    success: t.ok,
                    warning: t.warn,
                    danger: t.danger,
                },
            ),
            _ => t.iced_theme(),
        }
    }

    fn style(&self, theme: &Theme) -> iced::theme::Style {
        let p = theme.palette();
        iced::theme::Style {
            background_color: p.background,
            text_color: p.text,
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            Subscription::run(core_events_stream),
            Subscription::run(tray_events_stream),
            Subscription::run(frame_wakeup_stream),
            window::close_requests().map(Message::WindowCloseRequested),
            window::close_events().map(Message::WindowClosed),
            window::resize_events().map(|(id, sz)| Message::WindowResized(id, sz)),
            iced::time::every(Duration::from_secs(4)).map(|_| Message::PollLanPeers),
            if self.theme_mode == ThemeMode::OpticalLite {
                iced::event::listen_with(listen_events_lite)
            } else {
                iced::event::listen_with(listen_events_full)
            },
        ];

        if self.dock.is_animating() {
            subs.push(window::frames().map(Message::DockAnimTick));
        }

        Subscription::batch(subs)
    }

    fn push_toast(&mut self, msg: impl Into<String>, is_err: bool) {
        self.toast = Some((msg.into(), is_err));
    }

    fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::WindowOpened(kind, id) => {
                self.windows.insert(id, kind);
                match kind {
                    WindowKind::Main => {
                        self.main_id = Some(id);
                        self.sync_main_backdrop()
                    }
                    WindowKind::RemoteSession => {
                        if let Some(sess) = self.sessions.get(&id) {
                            if let Some(ctx) = BOOT_CTX.get() {
                                let tx = ctx.frame_tx.clone();
                                sess.handle.set_frame_notifier(Some(Arc::new(move || {
                                    let _ = tx.send(id);
                                })));
                                let tx2 = ctx.frame_tx.clone();
                                sess.handle.set_cursor_notifier(Some(Arc::new(move || {
                                    let _ = tx2.send(id);
                                })));
                            }
                            if sess.files_open {
                                return self.load_session_files(id);
                            }
                        }
                        Task::none()
                    }
                }
            }
            Message::WindowCloseRequested(id) => match self.windows.get(&id).copied() {
                Some(WindowKind::Main) => self.handle_close_main(),
                Some(WindowKind::RemoteSession) => {
                    if let Some(sess) = self.sessions.remove(&id) {
                        sess.handle.set_frame_notifier(None);
                        sess.handle.set_cursor_notifier(None);
                        self.state.disconnect_session(&sess.session_id, false);
                    }
                    self.windows.remove(&id);
                    window::close(id)
                }
                None => window::close(id),
            },
            Message::WindowClosed(id) => {
                self.windows.remove(&id);
                if self.main_id == Some(id) {
                    self.main_id = None;
                }
                if let Some(sess) = self.sessions.remove(&id) {
                    sess.handle.set_frame_notifier(None);
                    sess.handle.set_cursor_notifier(None);
                    self.state.disconnect_session(&sess.session_id, false);
                }
                if self.state.explicit_quit.load(Ordering::SeqCst) && self.windows.is_empty() {
                    return iced::exit();
                }
                Task::none()
            }
            Message::WindowResized(id, sz) => {
                if self.main_id == Some(id) {
                    self.main_size = Size::new(sz.width.max(1.0), sz.height.max(1.0));
                }
                Task::none()
            }
            Message::CursorMoved(id, pos) => {
                if self.main_id == Some(id) {
                    let w = self.main_size.width.max(1.0);
                    let h = self.main_size.height.max(1.0);
                    self.cursor_norm = [(pos[0] / w).clamp(0.0, 1.0), (pos[1] / h).clamp(0.0, 1.0)];
                }
                Task::none()
            }
            Message::DragMainWindow => self
                .main_id
                .map(window::drag)
                .unwrap_or_else(Task::none),
            Message::MinimizeMainWindow => self
                .main_id
                .map(|id| window::minimize(id, true))
                .unwrap_or_else(Task::none),
            Message::ToggleMaximizeMainWindow => self
                .main_id
                .map(window::toggle_maximize)
                .unwrap_or_else(Task::none),
            Message::CloseMainWindow => self.handle_close_main(),
            Message::QuitApp => self.quit_completely(),

            // MinDesign v3.2 Theme, Glass & Dock
            Message::BackdropApplied(status) => {
                self.backdrop_status = status;
                *self.state.active_backdrop.write() = status.label().to_string();
                Task::none()
            }
            Message::SetThemeMode(mode) => {
                self.theme_mode = mode;
                let mut cfg = self.state.settings.read().clone();
                cfg.theme_mode = theme_mode_to_slug(mode).into();
                cfg.theme = if mode.is_dark() { "dark" } else { "light" }.into();
                if mode == ThemeMode::OpticalLite {
                    cfg.performance_mode = "low_spec".into();
                } else if cfg.performance_mode == "low_spec" {
                    cfg.performance_mode = "balanced".into();
                }
                Task::batch([self.sync_main_backdrop(), self.persist_settings_async(cfg)])
            }
            Message::ApplyGlassSettings(glass) => {
                self.glass = glass;
                let mut cfg = self.state.settings.read().clone();
                cfg.backdrop_frost = glass.backdrop_frost;
                cfg.menu_expanded_frost = glass.menu_expanded_frost;
                cfg.backdrop_blur_mode = match glass.blur_mode {
                    BackdropBlurMode::Win11Acrylic => "acrylic".into(),
                    BackdropBlurMode::ClearGlass => "clear-glass".into(),
                };
                Task::batch([self.sync_main_backdrop(), self.persist_settings_async(cfg)])
            }
            Message::SetBackdropFrost(v) => {
                self.glass.backdrop_frost = v.clamp(0.0, 1.0);
                let mut cfg = self.state.settings.read().clone();
                cfg.backdrop_frost = self.glass.backdrop_frost;
                self.persist_settings_async(cfg)
            }
            Message::SetMenuExpandedFrost(v) => {
                self.glass.menu_expanded_frost = v.clamp(0.65, 0.98);
                let mut cfg = self.state.settings.read().clone();
                cfg.menu_expanded_frost = self.glass.menu_expanded_frost;
                self.persist_settings_async(cfg)
            }
            Message::SetBackdropBlurMode(blur) => {
                self.glass.blur_mode = blur;
                let mut cfg = self.state.settings.read().clone();
                cfg.backdrop_blur_mode = match blur {
                    BackdropBlurMode::Win11Acrylic => "acrylic".into(),
                    BackdropBlurMode::ClearGlass => "clear-glass".into(),
                };
                Task::batch([self.sync_main_backdrop(), self.persist_settings_async(cfg)])
            }
            Message::DockHover(hovered) => {
                self.dock.set_hovered(hovered);
                self.last_dock_tick = None;
                Task::none()
            }
            Message::ToggleDockPin => {
                self.dock.toggle_pin();
                self.last_dock_tick = None;
                Task::none()
            }
            Message::DockAnimTick(now) => {
                let dt = self
                    .last_dock_tick
                    .map(|prev| now.saturating_duration_since(prev).as_secs_f32())
                    .unwrap_or(0.016);
                self.last_dock_tick = Some(now);
                self.dock.tick(dt);
                if !self.dock.is_animating() {
                    self.last_dock_tick = None;
                }
                Task::none()
            }
            Message::ToggleLanguage => {
                self.is_vi = !self.is_vi;
                let mut cfg = self.state.settings.read().clone();
                cfg.language = if self.is_vi { "vi" } else { "en" }.into();
                self.persist_settings_async(cfg)
            }
            Message::SelectTab(tab) => {
                self.active_tab = tab;
                if tab == NavTab::Devices {
                    return self.spawn_lan_poll();
                }
                Task::none()
            }

            // Core Events from mv-core
            Message::CoreEvent(ev) => self.handle_core_event(ev),
            Message::TraySignal(act) => self.handle_tray_action(act),
            Message::SessionFrameReady(win_id) => {
                if let Some(sess) = self.sessions.get_mut(&win_id) {
                    let _ = sess.refresh_frame_if_updated();
                }
                Task::none()
            }
            Message::PollLanPeers => self.spawn_lan_poll(),
            Message::LanPeersLoaded(peers) => {
                self.lan_peers = peers;
                self.snapshot = self.state.get_node_snapshot_sync();
                Task::none()
            }

            // Host Credentials & Partner Connect
            Message::CopyCredentials => {
                let text = format!(
                    "MinViewer ID: {}\nPassword: {}",
                    self.snapshot.formatted_partner_id, self.snapshot.session_password
                );
                match copy_text_to_clipboard(&text) {
                    Ok(()) => self.push_toast(
                        if self.is_vi {
                            "Đã sao chép Partner ID & Mật khẩu phiên"
                        } else {
                            "Copied Partner ID & Session Password"
                        },
                        false,
                    ),
                    Err(e) => self.push_toast(e, true),
                }
                Task::none()
            }
            Message::RegeneratePassword => {
                let st = self.state.clone();
                let handle = self.rt.handle().clone();
                Task::perform(
                    async move {
                        handle
                            .spawn(async move { st.regenerate_password().await })
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Message::PasswordRegenerated,
                )
            }
            Message::PasswordRegenerated(Ok(_)) => {
                self.snapshot = self.state.get_node_snapshot_sync();
                self.push_toast(
                    if self.is_vi {
                        "Đã tạo mới mật khẩu phiên SPAKE2"
                    } else {
                        "Generated fresh SPAKE2 session password"
                    },
                    false,
                );
                Task::none()
            }
            Message::PasswordRegenerated(Err(e)) => {
                self.push_toast(e, true);
                Task::none()
            }
            Message::ToggleShowPassword => {
                self.show_password = !self.show_password;
                Task::none()
            }
            Message::ToggleHostPerm(idx) => {
                let mut perms = self.snapshot.settings.permissions;
                match idx {
                    0 => perms.allow_input = !perms.allow_input,
                    1 => perms.allow_clipboard = !perms.allow_clipboard,
                    2 => perms.allow_file_transfer = !perms.allow_file_transfer,
                    3 => perms.allow_audio = !perms.allow_audio,
                    _ => perms.allow_system_actions = !perms.allow_system_actions,
                }
                self.state.update_host_permissions(perms);
                self.snapshot = self.state.get_node_snapshot_sync();
                Task::none()
            }
            Message::PartnerIdChanged(v) => {
                self.partner_id_input = v;
                Task::none()
            }
            Message::PartnerPasswordChanged(v) => {
                self.partner_password_input = v;
                Task::none()
            }
            Message::SelectConnectMode(m) => {
                self.connect_mode = m;
                Task::none()
            }
            Message::ConnectPartner => {
                if self.connecting {
                    return Task::none();
                }
                let pid = self.partner_id_input.trim().to_string();
                let pw = self.partner_password_input.trim().to_string();
                if pid.is_empty() || pw.is_empty() {
                    self.push_toast(
                        if self.is_vi {
                            "Vui lòng nhập đầy đủ Partner ID 9 số và Mật khẩu đối tác"
                        } else {
                            "Please enter both 9-digit Partner ID and Password"
                        },
                        true,
                    );
                    return Task::none();
                }
                self.connecting = true;
                let mode = self.connect_mode;
                let st = self.state.clone();
                let handle = self.rt.handle().clone();
                let pid_c = pid.clone();
                let pw_c = pw.clone();
                Task::perform(
                    async move {
                        let result = handle
                            .spawn(async move { st.connect_to_partner(&pid_c, &pw_c, mode).await })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                        Message::ConnectDone {
                            result,
                            partner_id: pid,
                            password: pw,
                            mode,
                        }
                    },
                    |m| m,
                )
            }
            Message::ConnectDone {
                result,
                partner_id,
                password,
                mode,
            } => {
                self.connecting = false;
                match result {
                    Ok(summary) => {
                        self.partner_password_input.clear();
                        self.snapshot = self.state.get_node_snapshot_sync();
                        let creds = Some(ReconnectCredentials {
                            partner_id,
                            password,
                            mode,
                        });
                        self.open_session_window(summary, creds)
                    }
                    Err(e) => {
                        self.push_toast(e, true);
                        Task::none()
                    }
                }
            }
            Message::QuickFillPartner(pid) => {
                self.partner_id_input = format_partner_id(&pid);
                self.active_tab = NavTab::Connect;
                Task::none()
            }

            // Devices & LAN
            Message::SetDeviceFilter(f) => {
                self.device_filter = f;
                Task::none()
            }
            Message::DeviceSearchChanged(q) => {
                self.device_search = q;
                Task::none()
            }
            Message::AddPeerIdChanged(v) => {
                self.add_peer_id = v;
                Task::none()
            }
            Message::AddPeerAliasChanged(v) => {
                self.add_peer_alias = v;
                Task::none()
            }
            Message::AddFavoritePeer => {
                let alias = if self.add_peer_alias.trim().is_empty() {
                    None
                } else {
                    Some(self.add_peer_alias.clone())
                };
                match self
                    .state
                    .upsert_saved_peer(&self.add_peer_id, alias, Some(true))
                {
                    Ok(_) => {
                        self.add_peer_id.clear();
                        self.add_peer_alias.clear();
                        self.snapshot = self.state.get_node_snapshot_sync();
                        self.push_toast(
                            if self.is_vi {
                                "Đã lưu thiết bị vào Danh bạ"
                            } else {
                                "Saved device to Directory"
                            },
                            false,
                        );
                    }
                    Err(e) => self.push_toast(e, true),
                }
                Task::none()
            }
            Message::ToggleFavoritePeer(pid, alias) => {
                if let Err(e) = self.state.toggle_favorite_peer(&pid, Some(alias)) {
                    self.push_toast(e, true);
                } else {
                    self.snapshot = self.state.get_node_snapshot_sync();
                }
                Task::none()
            }
            Message::RemoveSavedPeer(pid) => {
                let _ = self.state.remove_saved_peer(&pid);
                self.snapshot = self.state.get_node_snapshot_sync();
                Task::none()
            }

            // Host Active Sessions & Host Chat
            Message::HostTogglePause(sid, paused) => {
                self.state.host_pause_screen(&sid, paused);
                self.snapshot = self.state.get_node_snapshot_sync();
                Task::none()
            }
            Message::HostTogglePerm(sid, idx) => {
                if let Some(info) = self
                    .snapshot
                    .active_host_sessions
                    .iter()
                    .find(|s| s.session_id == sid)
                {
                    let mut p = info.permissions;
                    match idx {
                        0 => p.allow_input = !p.allow_input,
                        1 => p.allow_clipboard = !p.allow_clipboard,
                        2 => p.allow_file_transfer = !p.allow_file_transfer,
                        3 => p.allow_audio = !p.allow_audio,
                        _ => p.allow_system_actions = !p.allow_system_actions,
                    }
                    self.state.update_host_session_permissions(&sid, p);
                    self.snapshot = self.state.get_node_snapshot_sync();
                }
                Task::none()
            }
            Message::HostDisconnect(sid) => {
                self.state.disconnect_session(&sid, true);
                if self.host_chat_session_id.as_deref() == Some(sid.as_str()) {
                    self.host_chat_session_id = None;
                }
                self.snapshot = self.state.get_node_snapshot_sync();
                Task::none()
            }
            Message::OpenHostChat(sid, peer_name) => {
                self.host_chat_session_id = Some(sid);
                self.host_chat_peer_name = peer_name;
                Task::none()
            }
            Message::CloseHostChat => {
                self.host_chat_session_id = None;
                Task::none()
            }
            Message::HostChatDraftChanged(v) => {
                self.host_chat_draft = v;
                if let Some(sid) = &self.host_chat_session_id {
                    self.state
                        .send_session_typing(sid, !self.host_chat_draft.is_empty(), true);
                }
                Task::none()
            }
            Message::HostSendChat => {
                let body = self.host_chat_draft.trim().to_string();
                if let Some(sid) = self.host_chat_session_id.clone() {
                    if !body.is_empty() {
                        match self.state.send_session_chat(&sid, body, true) {
                            Ok(ChatPacket::TextMessage {
                                id,
                                sender_name,
                                body,
                                sent_unix_ms,
                                ..
                            }) => {
                                self.host_chat_draft.clear();
                                self.host_chat_messages
                                    .entry(sid)
                                    .or_default()
                                    .push(SessionChatEntry {
                                        id,
                                        sender: sender_name,
                                        body,
                                        time_str: format_hhmm(sent_unix_ms),
                                        is_mine: true,
                                    });
                            }
                            Ok(_) => {}
                            Err(e) => self.push_toast(e, true),
                        }
                    }
                }
                Task::none()
            }
            Message::FocusSessionWindow(id) => {
                Task::batch([window::minimize(id, false), window::gain_focus(id)])
            }

            // Audit Log
            Message::SetAuditFilter(f) => {
                self.audit_filter = f;
                Task::none()
            }
            Message::AuditSearchChanged(q) => {
                self.audit_search = q;
                Task::none()
            }
            Message::ClearAuditLogs => {
                self.state.clear_audit_logs();
                self.snapshot = self.state.get_node_snapshot_sync();
                Task::none()
            }
            Message::ExportAuditLogs => {
                let logs = self.snapshot.settings.audit_logs.clone();
                Task::perform(
                    async move {
                        let picked = rfd::AsyncFileDialog::new()
                            .set_file_name("minviewer-audit-logs.json")
                            .add_filter("JSON", &["json"])
                            .save_file()
                            .await;
                        let Some(file) = picked else {
                            return Err("Đã hủy xuất nhật ký".into());
                        };
                        let json = serde_json::to_string_pretty(&logs).map_err(|e| e.to_string())?;
                        std::fs::write(file.path(), json).map_err(|e| e.to_string())?;
                        Ok(file.path().display().to_string())
                    },
                    Message::ExportAuditDone,
                )
            }
            Message::ExportAuditDone(Ok(path)) => {
                self.push_toast(format!("Đã xuất nhật ký: {path}"), false);
                Task::none()
            }
            Message::ExportAuditDone(Err(_)) => Task::none(),

            // Settings
            Message::SetPerformanceMode(mode) => {
                let mut cfg = self.state.settings.read().clone();
                cfg.performance_mode = mode.clone();
                if mode == "low_spec" {
                    self.theme_mode = ThemeMode::OpticalLite;
                    cfg.theme_mode = "optical-lite".into();
                } else if self.theme_mode == ThemeMode::OpticalLite {
                    self.theme_mode = ThemeMode::VisionGlass;
                    cfg.theme_mode = "vision-glass".into();
                }
                Task::batch([self.sync_main_backdrop(), self.persist_settings_async(cfg)])
            }
            Message::SetVideoCodec(codec) => {
                let mut cfg = self.state.settings.read().clone();
                cfg.preferred_codec = codec;
                self.persist_settings_async(cfg)
            }
            Message::ToggleFallbackRelay => {
                let mut cfg = self.state.settings.read().clone();
                cfg.enable_fallback_relay = !cfg.enable_fallback_relay;
                self.persist_settings_async(cfg)
            }
            Message::ToggleLanDiscovery => {
                let mut cfg = self.state.settings.read().clone();
                cfg.enable_lan_discovery = !cfg.enable_lan_discovery;
                self.persist_settings_async(cfg)
            }
            Message::RefreshDiagnostics => {
                if self.diag_busy {
                    return Task::none();
                }
                self.diag_busy = true;
                let st = self.state.clone();
                let handle = self.rt.handle().clone();
                Task::perform(
                    async move {
                        handle
                            .spawn(async move { st.refresh_network_diagnostics().await })
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Message::DiagnosticsDone,
                )
            }
            Message::DiagnosticsDone(Ok(diag)) => {
                self.diag_busy = false;
                if let Some(rtt) = diag.stun_rtt_ms {
                    self.push_rtt_sample(rtt);
                }
                self.snapshot = self.state.get_node_snapshot_sync();
                Task::none()
            }
            Message::DiagnosticsDone(Err(e)) => {
                self.diag_busy = false;
                self.push_toast(e, true);
                Task::none()
            }
            Message::DeviceNameDraftChanged(v) => {
                self.device_name_draft = v;
                Task::none()
            }
            Message::SaveDeviceName => {
                let clean = self.device_name_draft.trim().to_string();
                if clean.is_empty() {
                    return Task::none();
                }
                let mut cfg = self.state.settings.read().clone();
                cfg.device_name = clean;
                self.push_toast(
                    if self.is_vi {
                        "Đã lưu tên thiết bị"
                    } else {
                        "Saved device name"
                    },
                    false,
                );
                self.persist_settings_async(cfg)
            }
            Message::UnattendedDraftChanged(v) => {
                self.unattended_draft = v;
                Task::none()
            }
            Message::SaveUnattendedPassword => {
                let pw = self.unattended_draft.trim().to_string();
                if pw.chars().count() < 6 {
                    self.push_toast(
                        if self.is_vi {
                            "Mật khẩu cố định cần tối thiểu 6 ký tự"
                        } else {
                            "Unattended password must be at least 6 characters"
                        },
                        true,
                    );
                    return Task::none();
                }
                self.unattended_draft.clear();
                let st = self.state.clone();
                let handle = self.rt.handle().clone();
                Task::perform(
                    async move {
                        handle
                            .spawn(async move { st.set_unattended_password(Some(pw)).await })
                            .await
                            .map_err(|e| e.to_string())?
                            .map(|_| "OK".to_string())
                    },
                    Message::PasswordRegenerated,
                )
            }
            Message::ClearUnattendedPassword => {
                let st = self.state.clone();
                let handle = self.rt.handle().clone();
                Task::perform(
                    async move {
                        handle
                            .spawn(async move { st.set_unattended_password(None).await })
                            .await
                            .map_err(|e| e.to_string())?
                            .map(|_| "OK".to_string())
                    },
                    Message::PasswordRegenerated,
                )
            }
            Message::ToggleUnattendedEnabled => {
                let mut cfg = self.state.settings.read().clone();
                cfg.unattended_enabled = !cfg.unattended_enabled;
                self.persist_settings_async(cfg)
            }
            Message::ToggleLaunchAtStartup => {
                let mut cfg = self.state.settings.read().clone();
                cfg.launch_at_startup = !cfg.launch_at_startup;
                self.persist_settings_async(cfg)
            }
            Message::ToggleStartMinimized => {
                let mut cfg = self.state.settings.read().clone();
                cfg.start_minimized_to_tray = !cfg.start_minimized_to_tray;
                self.persist_settings_async(cfg)
            }
            Message::ToggleMinimizeToTray => {
                let mut cfg = self.state.settings.read().clone();
                cfg.minimize_to_tray = !cfg.minimize_to_tray;
                self.persist_settings_async(cfg)
            }
            Message::ManageUacService(install) => {
                if self.service_busy {
                    return Task::none();
                }
                self.service_busy = true;
                let st = self.state.clone();
                let handle = self.rt.handle().clone();
                Task::perform(
                    async move {
                        handle
                            .spawn(async move { st.manage_uac_service(install).await })
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Message::UacServiceDone,
                )
            }
            Message::UacServiceDone(Ok(_)) => {
                self.service_busy = false;
                self.snapshot = self.state.get_node_snapshot_sync();
                self.push_toast(
                    if self.is_vi {
                        "Đã cập nhật trạng thái dịch vụ Session 0 UAC"
                    } else {
                        "Updated Session 0 UAC service state"
                    },
                    false,
                );
                Task::none()
            }
            Message::UacServiceDone(Err(e)) => {
                self.service_busy = false;
                self.push_toast(e, true);
                Task::none()
            }
            Message::ElevateApp => {
                if let Err(e) = self.state.elevate_current_app() {
                    self.push_toast(e, true);
                }
                Task::none()
            }

            // Auto-Updater (Ed25519 + BLAKE3)
            Message::ToggleAutoCheckUpdates => {
                let mut cfg = self.state.settings.read().clone();
                cfg.auto_check_updates = !cfg.auto_check_updates;
                self.persist_settings_async(cfg)
            }
            Message::UpdateUrlDraftChanged(v) => {
                self.update_url_draft = v;
                Task::none()
            }
            Message::SaveUpdateUrl => {
                let mut cfg = self.state.settings.read().clone();
                let trimmed = self.update_url_draft.trim().to_string();
                cfg.update_manifest_url = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed)
                };
                self.persist_settings_async(cfg)
            }
            Message::CheckForUpdates => {
                let st = self.state.clone();
                let handle = self.rt.handle().clone();
                Task::perform(
                    async move {
                        handle
                            .spawn(async move { perform_update_check(&st, true).await })
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Message::UpdateCheckDone,
                )
            }
            Message::UpdateCheckDone(Ok(snap)) => {
                let has_new = snap.available.is_some();
                self.updater = snap;
                if has_new {
                    self.update_modal_open = true;
                } else {
                    self.push_toast(
                        if self.is_vi {
                            format!("MinViewer v{} đang là phiên bản mới nhất!", env!("CARGO_PKG_VERSION"))
                        } else {
                            format!("MinViewer v{} is up to date!", env!("CARGO_PKG_VERSION"))
                        },
                        false,
                    );
                }
                Task::none()
            }
            Message::UpdateCheckDone(Err(e)) => {
                self.push_toast(e, true);
                Task::none()
            }
            Message::OpenUpdateModal => {
                self.update_modal_open = true;
                Task::none()
            }
            Message::DismissUpdateModal => {
                self.update_modal_open = false;
                Task::none()
            }
            Message::StartUpdate(force) => {
                let st = self.state.clone();
                let handle = self.rt.handle().clone();
                Task::perform(
                    async move {
                        handle
                            .spawn(async move { download_and_apply_update(&st, force).await })
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    Message::UpdateApplyDone,
                )
            }
            Message::UpdateApplyDone(Ok(())) => Task::none(),
            Message::UpdateApplyDone(Err(e)) => {
                self.push_toast(e, true);
                Task::none()
            }
            Message::CancelUpdateDownload => {
                cancel_update_download(&self.state);
                Task::none()
            }
            Message::SkipUpdateVersion => {
                let ver = self.updater.available.as_ref().map(|a| a.version.clone());
                match skip_update_version(&self.state, ver) {
                    Ok(snap) => {
                        self.updater = snap;
                        self.update_modal_open = false;
                    }
                    Err(e) => self.push_toast(e, true),
                }
                Task::none()
            }

            // Remote Session Window Interactions
            Message::SessionEvent(win_id, sm) => self.handle_session_msg(win_id, sm),
            Message::SessionKeyboard(win_id, kev) => {
                self.handle_session_keyboard(win_id, kev);
                Task::none()
            }
            Message::SessionLocalDirLoaded(win_id, res) => {
                if let Some(sess) = self.sessions.get_mut(&win_id) {
                    match res {
                        Ok(dto) => sess.apply_local_listing(dto),
                        Err(e) => sess.files_status = Some((e, true)),
                    }
                }
                Task::none()
            }
            Message::SessionRemoteDirLoaded(win_id, res) => {
                if let Some(sess) = self.sessions.get_mut(&win_id) {
                    match res {
                        Ok(dto) => sess.apply_remote_listing(dto),
                        Err(e) => sess.files_status = Some((e, true)),
                    }
                }
                Task::none()
            }
            Message::SessionFileOpDone(win_id, res) => {
                let should_refresh = res.is_ok();
                if let Some(sess) = self.sessions.get_mut(&win_id) {
                    match res {
                        Ok(msg) => sess.files_status = Some((msg, false)),
                        Err(err) => sess.files_status = Some((err, true)),
                    }
                }
                if should_refresh {
                    return self.load_session_files(win_id);
                }
                Task::none()
            }
            Message::SessionReconnectDone(win_id, res) => {
                match res {
                    Ok(summary) => {
                        let new_handle = self
                            .state
                            .viewer_sessions
                            .read()
                            .get(&summary.session_id)
                            .cloned();
                        if let (Some(sess), Some(h)) = (self.sessions.get_mut(&win_id), new_handle)
                        {
                            sess.session_id = summary.session_id.clone();
                            sess.summary = summary;
                            sess.handle = h.clone();
                            sess.disconnected_reason = None;
                            sess.reconnecting = false;
                            if let Some(ctx) = BOOT_CTX.get() {
                                let tx = ctx.frame_tx.clone();
                                h.set_frame_notifier(Some(Arc::new(move || {
                                    let _ = tx.send(win_id);
                                })));
                            }
                        }
                    }
                    Err(e) => {
                        if let Some(sess) = self.sessions.get_mut(&win_id) {
                            sess.reconnecting = false;
                            sess.disconnected_reason = Some(e);
                        }
                    }
                }
                Task::none()
            }

            Message::DismissToast => {
                self.toast = None;
                Task::none()
            }
        }
    }

    fn handle_close_main(&mut self) -> Task<Message> {
        if self.snapshot.settings.minimize_to_tray && !self.state.explicit_quit.load(Ordering::SeqCst)
        {
            if let Some(id) = self.main_id.take() {
                self.windows.remove(&id);
                return window::close(id);
            }
            return Task::none();
        }
        self.quit_completely()
    }

    fn quit_completely(&mut self) -> Task<Message> {
        self.state.explicit_quit.store(true, Ordering::SeqCst);
        for (_, sess) in self.sessions.drain() {
            sess.handle.set_frame_notifier(None);
            sess.handle.set_cursor_notifier(None);
            self.state.disconnect_session(&sess.session_id, false);
        }
        let ids: Vec<window::Id> = self.windows.keys().copied().collect();
        self.windows.clear();
        self.main_id = None;
        if ids.is_empty() {
            iced::exit()
        } else {
            let mut tasks: Vec<Task<Message>> = ids.into_iter().map(window::close).collect();
            tasks.push(iced::exit());
            Task::batch(tasks)
        }
    }

    fn spawn_lan_poll(&self) -> Task<Message> {
        let st = self.state.clone();
        let handle = self.rt.handle().clone();
        Task::perform(
            async move {
                handle
                    .spawn(async move { st.list_lan_devices().await })
                    .await
                    .unwrap_or_default()
            },
            Message::LanPeersLoaded,
        )
    }

    fn open_session_window(
        &mut self,
        summary: ViewerSessionSummary,
        creds: Option<ReconnectCredentials>,
    ) -> Task<Message> {
        let Some(handle) = self
            .state
            .viewer_sessions
            .read()
            .get(&summary.session_id)
            .cloned()
        else {
            self.push_toast("Phiên Viewer đã đóng trước khi mở cửa sổ", true);
            return Task::none();
        };

        let settings = window::Settings {
            size: Size::new(1280.0, 780.0),
            min_size: Some(Size::new(720.0, 480.0)),
            position: window::Position::Centered,
            decorations: true,
            resizable: true,
            transparent: false,
            icon: load_window_icon(),
            exit_on_close_request: false,
            ..Default::default()
        };
        let (win_id, open_task) = window::open(settings);
        let sess_state = RemoteSessionState::new(summary, handle, creds);
        self.windows.insert(win_id, WindowKind::RemoteSession);
        self.sessions.insert(win_id, sess_state);
        open_task.map(|id| Message::WindowOpened(WindowKind::RemoteSession, id))
    }

    fn push_rtt_sample(&mut self, rtt_ms: u32) {
        let norm = (rtt_ms as f32 / 120.0).clamp(0.08, 1.0);
        self.rtt_history.push_back(norm);
        while self.rtt_history.len() > 18 {
            self.rtt_history.pop_front();
        }
    }

    fn handle_core_event(&mut self, ev: AppEvent) -> Task<Message> {
        match ev {
            AppEvent::NodeReady(_)
            | AppEvent::DhtStatus(_)
            | AppEvent::ServiceStateChanged
            | AppEvent::HostSessionStarted(_)
            | AppEvent::HostSessionEnded(_) => {
                self.snapshot = self.state.get_node_snapshot_sync();
                self.sync_tray();
                Task::none()
            }
            AppEvent::Diagnostics(diag) => {
                if let Some(rtt) = diag.stun_rtt_ms {
                    self.push_rtt_sample(rtt);
                }
                self.snapshot = self.state.get_node_snapshot_sync();
                Task::none()
            }
            AppEvent::SettingsUpdated(cfg) => {
                self.is_vi = !cfg.language.eq_ignore_ascii_case("en");
                self.device_name_draft = cfg.device_name.clone();
                self.snapshot = self.state.get_node_snapshot_sync();
                self.sync_tray();
                Task::none()
            }
            AppEvent::BackdropChanged(_) => {
                self.snapshot = self.state.get_node_snapshot_sync();
                Task::none()
            }
            AppEvent::ViewerTelemetry(tel) => {
                self.push_rtt_sample(tel.rtt_ms);
                for sess in self.sessions.values_mut() {
                    if sess.session_id == tel.session_id {
                        sess.telemetry = tel.clone();
                    }
                }
                Task::none()
            }
            AppEvent::ViewerPermissions {
                session_id,
                permissions,
            } => {
                for sess in self.sessions.values_mut() {
                    if sess.session_id == session_id {
                        sess.permissions = permissions;
                    }
                }
                Task::none()
            }
            AppEvent::ViewerMonitors {
                session_id,
                monitors,
            } => {
                for sess in self.sessions.values_mut() {
                    if sess.session_id == session_id {
                        sess.monitors = monitors.clone();
                    }
                }
                Task::none()
            }
            AppEvent::ViewerHostPaused { session_id, paused } => {
                for sess in self.sessions.values_mut() {
                    if sess.session_id == session_id {
                        sess.host_paused = paused;
                    }
                }
                Task::none()
            }
            AppEvent::ViewerSecureDesktop {
                session_id,
                on_uac,
                capturable,
            } => {
                for sess in self.sessions.values_mut() {
                    if sess.session_id == session_id {
                        sess.secure_desktop = Some((on_uac, capturable));
                    }
                }
                Task::none()
            }
            AppEvent::ViewerDisconnected { session_id, reason } => {
                for sess in self.sessions.values_mut() {
                    if sess.session_id == session_id {
                        sess.disconnected_reason = Some(reason.clone());
                    }
                }
                self.snapshot = self.state.get_node_snapshot_sync();
                Task::none()
            }
            AppEvent::ChatIncoming { session_id, packet } => {
                let mut matched_viewer = false;
                for sess in self.sessions.values_mut() {
                    if sess.session_id == session_id {
                        sess.push_chat_packet(packet.clone());
                        matched_viewer = true;
                    }
                }
                if !matched_viewer {
                    if let ChatPacket::TextMessage {
                        id,
                        sender_name,
                        from_host,
                        body,
                        sent_unix_ms,
                    } = packet
                    {
                        let list = self.host_chat_messages.entry(session_id).or_default();
                        if !list.iter().any(|m| m.id == id) {
                            list.push(SessionChatEntry {
                                id,
                                sender: sender_name,
                                body,
                                time_str: format_hhmm(sent_unix_ms),
                                is_mine: from_host,
                            });
                        }
                    }
                }
                Task::none()
            }
            AppEvent::TransferProgress(ev) => {
                for sess in self.sessions.values_mut() {
                    if sess.session_id == ev.session_id {
                        sess.update_transfer(ev.clone());
                    }
                }
                if let Some(ex) = self
                    .recent_transfers
                    .iter_mut()
                    .find(|t| t.transfer_id == ev.transfer_id)
                {
                    *ex = ev;
                } else {
                    self.recent_transfers.insert(0, ev);
                    if self.recent_transfers.len() > 10 {
                        self.recent_transfers.truncate(10);
                    }
                }
                Task::none()
            }
            AppEvent::UpdaterStatusChanged(snap) => {
                let show_modal = snap.available.is_some()
                    && !snap.is_skipped_by_user
                    && self.updater.available.is_none();
                self.updater = snap;
                if show_modal {
                    self.update_modal_open = true;
                }
                Task::none()
            }
            AppEvent::UpdaterDownloadProgress(prog) => {
                self.updater.progress = Some(prog);
                Task::none()
            }
            AppEvent::TraySyncNeeded => {
                self.snapshot = self.state.get_node_snapshot_sync();
                self.sync_tray();
                Task::none()
            }
            AppEvent::ExitRequested => self.quit_completely(),
        }
    }

    fn handle_tray_action(&mut self, act: TrayAction) -> Task<Message> {
        match act {
            TrayAction::RestoreMainWindow => self.open_or_focus_main_window(),
            TrayAction::CopyCredentials => self.update(Message::CopyCredentials),
            TrayAction::ToggleAutostart => self.update(Message::ToggleLaunchAtStartup),
            TrayAction::ToggleMinimizeToTray => self.update(Message::ToggleMinimizeToTray),
            TrayAction::ExplicitQuit => self.quit_completely(),
        }
    }

    fn load_session_files(&self, win_id: window::Id) -> Task<Message> {
        let Some(sess) = self.sessions.get(&win_id) else {
            return Task::none();
        };
        let local_p = sess.local_path.clone();
        let remote_p = sess.remote_path.clone();
        let sid = sess.session_id.clone();
        let st1 = self.state.clone();
        let st2 = self.state.clone();
        let h1 = self.rt.handle().clone();
        let h2 = self.rt.handle().clone();
        Task::batch([
            Task::perform(
                async move {
                    h1.spawn(async move { st1.list_local_dir(&local_p).await })
                        .await
                        .map_err(|e| e.to_string())?
                },
                move |res| Message::SessionLocalDirLoaded(win_id, res),
            ),
            Task::perform(
                async move {
                    h2.spawn(async move { st2.list_remote_dir(&sid, remote_p).await })
                        .await
                        .map_err(|e| e.to_string())?
                },
                move |res| Message::SessionRemoteDirLoaded(win_id, res),
            ),
        ])
    }

    fn handle_session_msg(&mut self, win_id: window::Id, sm: SessionMsg) -> Task<Message> {
        let Some(sess) = self.sessions.get_mut(&win_id) else {
            return Task::none();
        };
        match sm {
            SessionMsg::PointerMoved(x, y) => {
                sess.handle.send_input(InputEvent::MouseMove {
                    x_norm: x,
                    y_norm: y,
                    monitor_index: sess.selected_monitor,
                });
                Task::none()
            }
            SessionMsg::PointerButton(button, pressed, x, y) => {
                sess.handle.send_input(InputEvent::MouseButton {
                    button,
                    pressed,
                    x_norm: x,
                    y_norm: y,
                    monitor_index: sess.selected_monitor,
                });
                Task::none()
            }
            SessionMsg::PointerWheel(dx, dy) => {
                sess.handle.send_input(InputEvent::MouseWheel {
                    delta_x: dx,
                    delta_y: dy,
                });
                Task::none()
            }
            SessionMsg::SelectMonitor(idx) => {
                sess.selected_monitor = idx;
                sess.handle.select_monitor(idx);
                Task::none()
            }
            SessionMsg::CycleQuality => {
                sess.quality = match sess.quality {
                    QualityPreset::Balanced => QualityPreset::UltraSharp,
                    QualityPreset::UltraSharp => QualityPreset::Speed,
                    QualityPreset::Speed => QualityPreset::Balanced,
                };
                let fps = match sess.quality {
                    QualityPreset::Speed => 30,
                    _ => 60,
                };
                sess.handle.set_quality(sess.quality, fps);
                Task::none()
            }
            SessionMsg::ToggleCodec => {
                sess.codec = match sess.codec {
                    VideoCodec::DirtyTilesJpeg => VideoCodec::H264AnnexB,
                    _ => VideoCodec::DirtyTilesJpeg,
                };
                sess.handle.set_codec(sess.codec);
                Task::none()
            }
            SessionMsg::RequestKeyframe => {
                sess.handle.request_keyframe();
                Task::none()
            }
            SessionMsg::ToggleAudioMute => {
                sess.audio_muted = !sess.audio_muted;
                sess.handle.set_audio_muted(sess.audio_muted);
                Task::none()
            }
            SessionMsg::ToggleClipboardSync => {
                sess.clipboard_sync = !sess.clipboard_sync;
                sess.handle.set_clipboard_sync(sess.clipboard_sync);
                Task::none()
            }
            SessionMsg::ToggleFullscreen => {
                sess.fullscreen = !sess.fullscreen;
                let mode = if sess.fullscreen {
                    window::Mode::Fullscreen
                } else {
                    window::Mode::Windowed
                };
                window::set_mode(win_id, mode)
            }
            SessionMsg::SendSpecial(act) => {
                sess.handle.send_input(InputEvent::SpecialAction(act));
                Task::none()
            }
            SessionMsg::ReleaseModifiers => {
                sess.handle.send_input(InputEvent::ReleaseAllModifiers);
                Task::none()
            }
            SessionMsg::ToggleChat => {
                sess.chat_open = !sess.chat_open;
                if sess.chat_open {
                    sess.unread_chat = 0;
                }
                Task::none()
            }
            SessionMsg::ChatDraftChanged(v) => {
                sess.chat_draft = v;
                sess.handle.send_typing(!sess.chat_draft.is_empty());
                Task::none()
            }
            SessionMsg::SendChat => {
                let body = sess.chat_draft.trim().to_string();
                if !body.is_empty() {
                    let my_name = self.snapshot.settings.device_name.clone();
                    let pkt = sess.handle.send_chat(my_name, body);
                    sess.push_chat_packet(pkt);
                    sess.chat_draft.clear();
                }
                Task::none()
            }
            SessionMsg::ToggleFileManager => {
                sess.files_open = !sess.files_open;
                if sess.files_open {
                    return self.load_session_files(win_id);
                }
                Task::none()
            }
            SessionMsg::NavLocalDir(p) => {
                sess.local_path = p;
                self.load_session_files(win_id)
            }
            SessionMsg::NavLocalUp => {
                sess.local_path = sess.local_parent.clone().unwrap_or_default();
                self.load_session_files(win_id)
            }
            SessionMsg::NavRemoteDir(p) => {
                sess.remote_path = p;
                self.load_session_files(win_id)
            }
            SessionMsg::NavRemoteUp => {
                sess.remote_path = sess.remote_parent.clone().unwrap_or_default();
                self.load_session_files(win_id)
            }
            SessionMsg::RefreshFiles => self.load_session_files(win_id),
            SessionMsg::SelectLocalEntry(sel) => {
                sess.selected_local = sel;
                Task::none()
            }
            SessionMsg::SelectRemoteEntry(sel) => {
                if let Some(ref fp) = sel {
                    if let Some(entry) = sess.remote_entries.iter().find(|e| &e.full_path == fp) {
                        sess.rename_draft = entry.name.clone();
                    }
                }
                sess.selected_remote = sel;
                Task::none()
            }
            SessionMsg::UploadSelected => {
                let Some(local_path) = sess.selected_local.clone() else {
                    sess.files_status = Some(("Chưa chọn tệp cục bộ để tải lên".into(), true));
                    return Task::none();
                };
                let remote_dir = sess.remote_path.clone();
                let h_sess = sess.handle.clone();
                let rt_h = self.rt.handle().clone();
                Task::perform(
                    async move {
                        rt_h.spawn(async move {
                            let n = h_sess.upload_path_recursive(local_path, remote_dir).await?;
                            Ok::<String, String>(format!("Đã tải lên {n} tệp (BLAKE3 verified)"))
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    move |res| Message::SessionFileOpDone(win_id, res),
                )
            }
            SessionMsg::PickAndUpload => {
                let remote_dir = sess.remote_path.clone();
                let h_sess = sess.handle.clone();
                let rt_h = self.rt.handle().clone();
                Task::perform(
                    async move {
                        let Some(picked) = rfd::AsyncFileDialog::new().pick_file().await else {
                            return Err("Đã hủy chọn tệp".into());
                        };
                        let lp = picked.path().to_string_lossy().to_string();
                        rt_h.spawn(async move {
                            let n = h_sess.upload_path_recursive(lp, remote_dir).await?;
                            Ok::<String, String>(format!("Đã tải lên {n} tệp (BLAKE3 verified)"))
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    move |res| Message::SessionFileOpDone(win_id, res),
                )
            }
            SessionMsg::DownloadSelected => {
                let Some(remote_path) = sess.selected_remote.clone() else {
                    sess.files_status = Some(("Chưa chọn tệp đối tác để tải về".into(), true));
                    return Task::none();
                };
                let is_dir = sess
                    .remote_entries
                    .iter()
                    .find(|e| e.full_path == remote_path)
                    .map(|e| e.is_dir)
                    .unwrap_or(false);
                let local_dir = sess.local_path.clone();
                let h_sess = sess.handle.clone();
                let rt_h = self.rt.handle().clone();
                Task::perform(
                    async move {
                        rt_h.spawn(async move {
                            let n = h_sess
                                .download_entry_recursive(remote_path, is_dir, local_dir)
                                .await?;
                            Ok::<String, String>(format!("Đã tải về {n} tệp (BLAKE3 verified)"))
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    move |res| Message::SessionFileOpDone(win_id, res),
                )
            }
            SessionMsg::NewFolderDraftChanged(v) => {
                sess.new_folder_draft = v;
                Task::none()
            }
            SessionMsg::CreateRemoteFolder => {
                let name = sess.new_folder_draft.trim().to_string();
                if name.is_empty() {
                    return Task::none();
                }
                let base = sess.remote_path.trim_end_matches(['\\', '/']).to_string();
                let full = if base.is_empty() {
                    name
                } else {
                    format!("{base}\\{name}")
                };
                sess.new_folder_draft.clear();
                let sid = sess.session_id.clone();
                let st = self.state.clone();
                let rt_h = self.rt.handle().clone();
                Task::perform(
                    async move {
                        rt_h.spawn(async move {
                            st.create_remote_dir(&sid, full).await?;
                            Ok::<String, String>("Đã tạo thư mục mới".into())
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    move |res| Message::SessionFileOpDone(win_id, res),
                )
            }
            SessionMsg::RenameDraftChanged(v) => {
                sess.rename_draft = v;
                Task::none()
            }
            SessionMsg::RenameSelectedRemote => {
                let Some(old_path) = sess.selected_remote.clone() else {
                    return Task::none();
                };
                let new_name = sess.rename_draft.trim().to_string();
                if new_name.is_empty() {
                    return Task::none();
                }
                let parent = PathBuf::from(&old_path)
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let new_path = if parent.is_empty() {
                    new_name
                } else {
                    format!("{}\\{}", parent.trim_end_matches(['\\', '/']), new_name)
                };
                let sid = sess.session_id.clone();
                let st = self.state.clone();
                let rt_h = self.rt.handle().clone();
                Task::perform(
                    async move {
                        rt_h.spawn(async move {
                            st.rename_remote_entry(&sid, old_path, new_path).await?;
                            Ok::<String, String>("Đã đổi tên thành công".into())
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    move |res| Message::SessionFileOpDone(win_id, res),
                )
            }
            SessionMsg::DeleteSelectedRemote => {
                let Some(path) = sess.selected_remote.clone() else {
                    return Task::none();
                };
                let sid = sess.session_id.clone();
                let st = self.state.clone();
                let rt_h = self.rt.handle().clone();
                Task::perform(
                    async move {
                        rt_h.spawn(async move {
                            st.delete_remote_entry(&sid, path).await?;
                            Ok::<String, String>("Đã xóa mục đã chọn".into())
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    },
                    move |res| Message::SessionFileOpDone(win_id, res),
                )
            }
            SessionMsg::CancelTransfer(tid) => {
                sess.handle.cancel_transfer(&tid);
                Task::none()
            }
            SessionMsg::ClearFinishedTransfers => {
                sess.transfers.retain(|t| t.status == "running");
                Task::none()
            }
            SessionMsg::Reconnect => {
                let Some(creds) = sess.reconnect_creds.as_ref() else {
                    return Task::none();
                };
                if sess.reconnecting {
                    return Task::none();
                }
                sess.reconnecting = true;
                let pid = creds.partner_id.clone();
                let pw = creds.password.clone();
                let mode = creds.mode;
                let st = self.state.clone();
                let rt_h = self.rt.handle().clone();
                Task::perform(
                    async move {
                        rt_h.spawn(async move { st.connect_to_partner(&pid, &pw, mode).await })
                            .await
                            .map_err(|e| e.to_string())?
                    },
                    move |res| Message::SessionReconnectDone(win_id, res),
                )
            }
            SessionMsg::Disconnect => {
                if let Some(s) = self.sessions.remove(&win_id) {
                    s.handle.set_frame_notifier(None);
                    s.handle.set_cursor_notifier(None);
                    self.state.disconnect_session(&s.session_id, false);
                }
                self.windows.remove(&win_id);
                window::close(win_id)
            }
        }
    }

    fn handle_session_keyboard(&mut self, win_id: window::Id, kev: keyboard::Event) {
        let Some(sess) = self.sessions.get(&win_id) else {
            return;
        };
        if sess.summary.mode != SessionMode::RemoteControl
            || !sess.permissions.allow_input
            || sess.disconnected_reason.is_some()
            || sess.chat_open
            || sess.files_open
        {
            return;
        }
        match kev {
            keyboard::Event::KeyPressed { physical_key, .. } => {
                if let Some(sc) = map_iced_physical_key(physical_key) {
                    sess.handle.send_input(InputEvent::KeyScancode {
                        scancode: sc.scancode,
                        extended: sc.extended,
                        pressed: true,
                    });
                }
            }
            keyboard::Event::KeyReleased { physical_key, .. } => {
                if let Some(sc) = map_iced_physical_key(physical_key) {
                    sess.handle.send_input(InputEvent::KeyScancode {
                        scancode: sc.scancode,
                        extended: sc.extended,
                        pressed: false,
                    });
                }
            }
            _ => {}
        }
    }

    // ========================================================================
    // Views
    // ========================================================================

    fn view(&self, id: window::Id) -> Element<'_, Message> {
        let t = self.studio_theme();
        if let Some(sess) = self.sessions.get(&id) {
            return view_remote_session(sess, t, self.is_vi)
                .map(move |sm| Message::SessionEvent(id, sm));
        }
        self.view_main_window(t)
    }

    fn view_main_window(&self, t: StudioTheme) -> Element<'_, Message> {
        // Borderless Spatial Header (NO theme or glass buttons on main screen!)
        let header = spatial_header(TitlebarProps {
            theme: t,
            subtitle: if self.is_vi {
                "Trạm P2P QUIC · 4:4:4 60 FPS"
            } else {
                "P2P QUIC Workstation · 4:4:4 60 FPS"
            },
            version: concat!("v", env!("CARGO_PKG_VERSION")),
            is_vi: self.is_vi,
            on_toggle_mode: None,
            on_toggle_lang: Message::ToggleLanguage,
            on_open_palette: None,
            on_minimize: Some(Message::MinimizeMainWindow),
            on_maximize: Some(Message::ToggleMaximizeMainWindow),
            on_close: Some(Message::CloseMainWindow),
            on_drag: Some(Message::DragMainWindow),
        });

        let active_total =
            self.snapshot.active_host_sessions.len() + self.sessions.len();
        let sessions_sub = if active_total > 0 {
            Some("LIVE")
        } else {
            Some("Host & Viewer")
        };

        // Option 3 — Pro Workstation Pinned High-Frost Left Sidebar (208px, 92% frost)
        let dock_items = vec![
            DockItem {
                label: if self.is_vi { "Kết nối" } else { "Connect" },
                sublabel: Some("ID 9 số · QUIC"),
                monogram: "CN",
                accent: t.accent_from,
                active: self.active_tab == NavTab::Connect,
                on_press: Message::SelectTab(NavTab::Connect),
            },
            DockItem {
                label: if self.is_vi { "Thiết bị LAN" } else { "Devices & LAN" },
                sublabel: Some("Saved · UDP"),
                monogram: "DV",
                accent: t.accent_to,
                active: self.active_tab == NavTab::Devices,
                on_press: Message::SelectTab(NavTab::Devices),
            },
            DockItem {
                label: if self.is_vi { "Phiên đang mở" } else { "Active Sessions" },
                sublabel: sessions_sub,
                monogram: "SS",
                accent: if active_total > 0 { t.ok } else { t.accent_lobe3 },
                active: self.active_tab == NavTab::Sessions,
                on_press: Message::SelectTab(NavTab::Sessions),
            },
            DockItem {
                label: if self.is_vi { "Nhật ký" } else { "Audit Log" },
                sublabel: Some("E2EE Events"),
                monogram: "LG",
                accent: t.warn,
                active: self.active_tab == NavTab::Audit,
                on_press: Message::SelectTab(NavTab::Audit),
            },
            DockItem {
                label: if self.is_vi { "Cài đặt" } else { "Settings" },
                sublabel: Some(if self.is_vi {
                    "Kính · UAC · OTA"
                } else {
                    "Glass · UAC · OTA"
                }),
                monogram: "ST",
                accent: t.accent_text,
                active: self.active_tab == NavTab::Settings,
                on_press: Message::SelectTab(NavTab::Settings),
            },
        ];

        let left_dock = left_floating_dock(
            t,
            self.dock,
            dock_items,
            self.is_vi,
            Message::DockHover(true),
            Message::DockHover(false),
            Message::ToggleDockPin,
        );

        let main_body: Element<'_, Message> = match self.active_tab {
            NavTab::Connect => self.view_workstation_with_inspector(t, self.view_connect_stage(t)),
            NavTab::Devices => self.view_workstation_with_inspector(t, self.view_devices_stage(t)),
            NavTab::Sessions => {
                self.view_workstation_with_inspector(t, self.view_sessions_stage(t))
            }
            NavTab::Audit => self.view_audit_stage(t),
            NavTab::Settings => self.view_settings_stage(t),
        };

        // Clean Bottom Status Pill (NO theme/glass clutter)
        let p2p_ready = self.snapshot.dht_published || !self.lan_peers.is_empty();
        let mut bottom_row = row![
            container(
                row![
                    text("●")
                        .size(10.0)
                        .color(if p2p_ready { t.ok } else { t.warn }),
                    text(if p2p_ready {
                        if self.is_vi {
                            "P2P Serverless Active"
                        } else {
                            "P2P Serverless Active"
                        }
                    } else if self.is_vi {
                        "Đang khởi tạo QUIC / DHT..."
                    } else {
                        "Initializing QUIC / DHT..."
                    })
                    .font(MONO_MEDIUM)
                    .size(10.5)
                    .color(t.text_primary),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding(Padding::from([4, 10]))
            .style(badge_pill_style(
                t.surface_inset,
                t.border_hairline,
                t.text_secondary
            )),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if let Some(ref avail) = self.updater.available {
            let label = format!("↑ v{}", avail.version);
            bottom_row = bottom_row.push(
                button(text(label).font(MONO_BOLD).size(10.5))
                    .padding(Padding::from([4, 10]))
                    .style(ghost_btn_style(t, true, 999.0))
                    .on_press(Message::OpenUpdateModal),
            );
        }

        let main_content = scrollable(
            container(main_body)
                .padding(Padding::from([6, 4]))
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .style(glass_scrollable_style(t))
        .into();

        let shell = spatial_shell(SpatialShellProps {
            theme: t,
            time_sec: self.started_at.elapsed().as_secs_f32(),
            cursor_norm: self.cursor_norm,
            dock_state: self.dock,
            header,
            left_dock,
            main_content,
            bottom_dock: Some(bottom_action_dock(t, bottom_row)),
            modal_overlay: None,
        });

        let mut layers: Vec<Element<'_, Message>> = vec![shell];

        // Host Chat Drawer Overlay
        if self.host_chat_session_id.is_some() {
            layers.push(self.view_host_chat_drawer(t));
        }

        // Update Available / Download Progress Modal
        if self.update_modal_open {
            layers.push(self.view_update_modal(t));
        }

        // Floating Toast
        if let Some((msg, is_err)) = &self.toast {
            let (bg, bc, fg) = if *is_err {
                (t.danger_bg, t.danger, t.danger_text)
            } else {
                (t.ok_bg, t.ok, t.ok_text)
            };
            layers.push(
                container(
                    container(
                        row![
                            text(msg).font(UI_MEDIUM).size(12.0).color(fg),
                            button(text("✕").size(10.5).color(fg))
                                .padding(Padding::from([2, 6]))
                                .style(ghost_btn_style(t, false, 8.0))
                                .on_press(Message::DismissToast),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .padding(Padding::from([8, 14]))
                    .style(badge_pill_style(bg, bc, fg)),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::End)
                .align_y(Alignment::End)
                .padding(Padding::from([68, 22]))
                .into(),
            );
        }

        stack(layers)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// Option 3 — Pro Workstation Split Frame: Center Command Stage + Right Telemetry & Activity Inspector
    fn view_workstation_with_inspector<'a>(
        &'a self,
        t: StudioTheme,
        center: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let inspector = self.view_telemetry_inspector(t);
        workstation_split_frame(t, center, inspector, 296.0)
    }

    fn view_telemetry_inspector(&self, t: StudioTheme) -> Element<'_, Message> {
        let rtt_text = self
            .sessions
            .values()
            .next()
            .map(|s| format!("{} ms", s.telemetry.rtt_ms))
            .or_else(|| {
                self.snapshot
                    .diagnostics
                    .as_ref()
                    .and_then(|d| d.stun_rtt_ms)
                    .map(|ms| format!("{ms} ms"))
            })
            .unwrap_or_else(|| "P2P".into());

        let codec_badge = match self.snapshot.settings.preferred_codec {
            VideoCodec::DirtyTilesJpeg => "4:4:4 Codec",
            VideoCodec::H264AnnexB => "H.264 LowLat",
            VideoCodec::DirtyTilesLz4 => "LZ4 Crisp",
        };
        let uac_label = match self.snapshot.service_state {
            SystemServiceState::Running => "Session 0 UAC",
            SystemServiceState::Stopped => "UAC Stopped",
            _ => "User Mode",
        };

        let spark_pts: Vec<f32> = self.rtt_history.iter().copied().collect();

        // BLAKE3 Transfer summary block
        let transfer_block: Element<'_, Message> = if let Some(tr) = self.recent_transfers.first() {
            let pct = if tr.total_bytes > 0 {
                (tr.transferred_bytes as f32 / tr.total_bytes as f32 * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            container(
                column![
                    row![
                        text(if self.is_vi {
                            "Truyền tệp BLAKE3"
                        } else {
                            "BLAKE3 Transfer"
                        })
                        .font(UI_SEMIBOLD)
                        .size(11.5)
                        .color(t.text_primary),
                        Space::new().width(Length::Fill),
                        text(format!("{pct:.0}%"))
                            .font(MONO_BOLD)
                            .size(11.0)
                            .color(t.accent_text),
                    ],
                    progress_bar(0.0..=100.0, pct)
                        .girth(5)
                        .style(glass_progress_style(t)),
                    text(format!(
                        "{} · {} / {}",
                        tr.file_name,
                        format_bytes(tr.transferred_bytes),
                        format_bytes(tr.total_bytes)
                    ))
                    .font(MONO_MEDIUM)
                    .size(10.0)
                    .color(t.text_muted),
                ]
                .spacing(6),
            )
            .width(Length::Fill)
            .padding(11)
            .style(inset_box_style(t))
            .into()
        } else {
            container(
                column![
                    row![
                        text(if self.is_vi {
                            "Truyền tệp BLAKE3"
                        } else {
                            "BLAKE3 Transfer"
                        })
                        .font(UI_SEMIBOLD)
                        .size(11.5)
                        .color(t.text_primary),
                        Space::new().width(Length::Fill),
                        text("256 KB")
                            .font(MONO_MEDIUM)
                            .size(10.0)
                            .color(t.accent_text),
                    ],
                    text(if self.is_vi {
                        "Sẵn sàng truyền tệp hai chiều có kiểm chứng toàn vẹn."
                    } else {
                        "Ready for resumable integrity-verified file transfer."
                    })
                    .size(10.5)
                    .color(t.text_muted),
                ]
                .spacing(4),
            )
            .width(Length::Fill)
            .padding(11)
            .style(inset_box_style(t))
            .into()
        };

        // Live Audit Feed (6 latest entries)
        let mut feed_col = column![text(if self.is_vi {
            "NHẬT KÝ HOẠT ĐỘNG"
        } else {
            "LIVE ACTIVITY FEED"
        })
        .font(MONO_BOLD)
        .size(10.0)
        .color(t.text_muted)]
        .spacing(6);

        if self.snapshot.settings.audit_logs.is_empty() {
            feed_col = feed_col.push(
                text(if self.is_vi {
                    "Đang nghe cổng LAN UDP & Mainline DHT..."
                } else {
                    "Listening on LAN UDP & Mainline DHT..."
                })
                .size(11.0)
                .color(t.text_secondary),
            );
        } else {
            for log in self.snapshot.settings.audit_logs.iter().take(6) {
                feed_col = feed_col.push(
                    text(format!("{} · {}", format_hhmm(log.timestamp_ms), log.details))
                        .size(10.5)
                        .color(t.text_secondary),
                );
            }
        }

        column![
            row![
                text(if self.is_vi {
                    "Telemetry & Hoạt động"
                } else {
                    "Telemetry & Activity"
                })
                .font(DISPLAY_SEMIBOLD)
                .size(14.0)
                .color(t.text_primary),
                Space::new().width(Length::Fill),
                button(
                    text(if self.diag_busy { "..." } else { "↻" })
                        .font(MONO_BOLD)
                        .size(11.0),
                )
                .padding(Padding::from([3, 7]))
                .style(ghost_btn_style(t, false, 7.0))
                .on_press(Message::RefreshDiagnostics),
            ]
            .align_y(Alignment::Center),
            row![
                metric_tile(t, rtt_text, "QUIC RTT"),
                metric_tile(
                    t,
                    format!(
                        "{}H / {}V",
                        self.snapshot.active_host_sessions.len(),
                        self.sessions.len()
                    ),
                    if self.is_vi { "Phiên sống" } else { "Live" }
                ),
            ]
            .spacing(8),
            sparkline(t, spark_pts, 46.0),
            row![
                keycap(t, codec_badge),
                keycap(t, "60 FPS"),
                keycap(t, uac_label),
            ]
            .spacing(6),
            transfer_block,
            container(feed_col)
                .width(Length::Fill)
                .padding(11)
                .style(inset_box_style(t)),
        ]
        .spacing(12)
        .into()
    }

    // ------------------------------------------------------------------------
    // Tab 1: Connect Stage (This Device ID 9-digit + Connect Remote Partner)
    // ------------------------------------------------------------------------

    fn view_connect_stage(&self, t: StudioTheme) -> Element<'_, Message> {
        let pw_display = if self.show_password {
            self.snapshot.session_password.clone()
        } else {
            "•".repeat(self.snapshot.session_password.chars().count().max(6))
        };

        let perms = self.snapshot.settings.permissions;
        let perm_items = [
            (0u8, if self.is_vi { "Chuột & Phím" } else { "Input" }, perms.allow_input),
            (1, "Clipboard", perms.allow_clipboard),
            (2, if self.is_vi { "Truyền tệp" } else { "Files" }, perms.allow_file_transfer),
            (3, if self.is_vi { "Âm thanh" } else { "Audio" }, perms.allow_audio),
            (4, "UAC / Sys", perms.allow_system_actions),
        ];
        let mut perm_row = row![].spacing(6).align_y(Alignment::Center);
        for (idx, lbl, on) in perm_items {
            perm_row = perm_row.push(
                button(text(lbl).font(MONO_MEDIUM).size(10.0))
                    .padding(Padding::from([4, 9]))
                    .style(ghost_btn_style(t, on, 999.0))
                    .on_press(Message::ToggleHostPerm(idx)),
            );
        }

        // Card 1: This Device (Partner ID 9-Digit Luhn + Session Password)
        let this_device_card = container(
            column![
                row![
                    section_heading(
                        t,
                        if self.is_vi {
                            "MÁY CỦA BẠN · PARTNER ID"
                        } else {
                            "THIS DEVICE · PARTNER ID"
                        },
                    ),
                    Space::new().width(Length::Fill),
                    keycap(
                        t,
                        if self.snapshot.dht_published {
                            "QUIC P2P · Ready"
                        } else {
                            "QUIC Binding..."
                        }
                    ),
                    keycap(
                        t,
                        if self.snapshot.service_state == SystemServiceState::Running {
                            "Session 0 UAC"
                        } else if self.snapshot.is_elevated_admin {
                            "Admin UAC"
                        } else {
                            "Standard User"
                        }
                    ),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                row![
                    text(&self.snapshot.formatted_partner_id)
                        .font(MONO_BOLD)
                        .size(34.0)
                        .color(t.accent_text),
                    Space::new().width(Length::Fill),
                    button(
                        text(if self.is_vi { "Sao chép ID & MK" } else { "Copy ID & PW" })
                            .font(UI_SEMIBOLD)
                            .size(11.5),
                    )
                    .padding(Padding::from([7, 13]))
                    .style(ghost_btn_style(t, true, 9.0))
                    .on_press(Message::CopyCredentials),
                ]
                .align_y(Alignment::Center),
                row![
                    text(if self.is_vi { "Mật khẩu phiên:" } else { "Session Password:" })
                        .font(UI_MEDIUM)
                        .size(12.0)
                        .color(t.text_secondary),
                    text(pw_display)
                        .font(MONO_BOLD)
                        .size(15.0)
                        .color(t.text_primary),
                    button(
                        text(if self.show_password {
                            if self.is_vi { "Ẩn" } else { "Hide" }
                        } else if self.is_vi {
                            "Hiện"
                        } else {
                            "Show"
                        })
                        .size(11.0),
                    )
                    .padding(Padding::from([4, 9]))
                    .style(ghost_btn_style(t, false, 8.0))
                    .on_press(Message::ToggleShowPassword),
                    button(
                        text(if self.is_vi { "↻ Đổi mới" } else { "↻ Refresh" })
                            .size(11.0),
                    )
                    .padding(Padding::from([4, 9]))
                    .style(ghost_btn_style(t, false, 8.0))
                    .on_press(Message::RegeneratePassword),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                perm_row,
            ]
            .spacing(12),
        )
        .width(Length::Fill)
        .padding(18)
        .style(glass_card_style(t));

        // Card 2: Connect Remote Partner + Recent Devices Chips
        let modes = [
            (
                SessionMode::RemoteControl,
                if self.is_vi { "Điều khiển" } else { "Control" },
            ),
            (
                SessionMode::ViewOnly,
                if self.is_vi { "Chỉ xem" } else { "View Only" },
            ),
            (
                SessionMode::FileTransferOnly,
                if self.is_vi { "Truyền tệp" } else { "File Transfer" },
            ),
        ];
        let mut mode_row = row![].spacing(6);
        for (m, lbl) in modes {
            mode_row = mode_row.push(
                button(text(lbl).font(UI_SEMIBOLD).size(11.0))
                    .padding(Padding::from([5, 11]))
                    .style(ghost_btn_style(t, self.connect_mode == m, 999.0))
                    .on_press(Message::SelectConnectMode(m)),
            );
        }

        let mut recent_row = row![].spacing(6).align_y(Alignment::Center);
        for peer in self.snapshot.settings.saved_peers.iter().take(4) {
            let pid = peer.partner_id.clone();
            recent_row = recent_row.push(
                button(
                    text(format!("● {}", peer.alias))
                        .font(UI_MEDIUM)
                        .size(11.0),
                )
                .padding(Padding::from([5, 10]))
                .style(ghost_btn_style(t, false, 999.0))
                .on_press(Message::QuickFillPartner(pid)),
            );
        }
        for lan in self.lan_peers.iter().take(3) {
            let pid = lan.partner_id.clone();
            recent_row = recent_row.push(
                button(
                    text(format!("◉ {} (LAN)", lan.hostname))
                        .font(UI_MEDIUM)
                        .size(11.0),
                )
                .padding(Padding::from([5, 10]))
                .style(ghost_btn_style(t, true, 999.0))
                .on_press(Message::QuickFillPartner(pid)),
            );
        }

        let connect_card = container(
            column![
                row![
                    section_heading(
                        t,
                        if self.is_vi {
                            "KẾT NỐI ĐỐI TÁC P2P (SPAKE2 E2EE)"
                        } else {
                            "CONNECT REMOTE PARTNER (SPAKE2 E2EE)"
                        },
                    ),
                    Space::new().width(Length::Fill),
                    mode_row,
                ]
                .align_y(Alignment::Center),
                row![
                    text_input(
                        if self.is_vi {
                            "Nhập ID đối tác (9 chữ số)..."
                        } else {
                            "Enter 9-digit Partner ID..."
                        },
                        &self.partner_id_input,
                    )
                    .on_input(Message::PartnerIdChanged)
                    .padding(Padding::from([10, 12]))
                    .style(glass_input_style(t)),
                    text_input(
                        if self.is_vi {
                            "Mật khẩu phiên / cố định..."
                        } else {
                            "Session / unattended password..."
                        },
                        &self.partner_password_input,
                    )
                    .secure(true)
                    .on_input(Message::PartnerPasswordChanged)
                    .on_submit(Message::ConnectPartner)
                    .padding(Padding::from([10, 12]))
                    .style(glass_input_style(t)),
                ]
                .spacing(10),
                button(
                    container(
                        text(if self.connecting {
                            if self.is_vi {
                                "Đang xác thực SPAKE2 & đục lỗ QUIC..."
                            } else {
                                "Authenticating SPAKE2 & punching QUIC..."
                            }
                        } else if self.is_vi {
                            "→ Kết nối đối tác"
                        } else {
                            "→ Connect Partner"
                        })
                        .font(UI_SEMIBOLD)
                        .size(13.0),
                    )
                    .width(Length::Fill)
                    .align_x(iced::alignment::Horizontal::Center),
                )
                .width(Length::Fill)
                .padding(Padding::from([11, 18]))
                .style(primary_btn_style(t))
                .on_press(Message::ConnectPartner),
                text(if self.is_vi {
                    "Thiết bị gần đây & LAN nội bộ:"
                } else {
                    "Recent & Local LAN Devices:"
                })
                .font(UI_MEDIUM)
                .size(11.0)
                .color(t.text_muted),
                recent_row,
            ]
            .spacing(12),
        )
        .width(Length::Fill)
        .padding(18)
        .style(glass_card_style(t));

        column![this_device_card, connect_card].spacing(14).into()
    }

    // ------------------------------------------------------------------------
    // Tab 2: Devices & LAN Discovery
    // ------------------------------------------------------------------------

    fn view_devices_stage(&self, t: StudioTheme) -> Element<'_, Message> {
        let q = self.device_search.trim().to_ascii_lowercase();
        let filters = [
            (DeviceFilter::All, if self.is_vi { "Tất cả" } else { "All" }),
            (DeviceFilter::Favorites, if self.is_vi { "Yêu thích" } else { "Favorites" }),
            (DeviceFilter::Lan, "LAN UDP"),
        ];
        let mut filter_row = row![].spacing(6);
        for (f, lbl) in filters {
            filter_row = filter_row.push(
                button(text(lbl).font(UI_SEMIBOLD).size(11.0))
                    .padding(Padding::from([5, 11]))
                    .style(ghost_btn_style(t, self.device_filter == f, 999.0))
                    .on_press(Message::SetDeviceFilter(f)),
            );
        }

        let mut list_col = column![].spacing(8);

        if self.device_filter != DeviceFilter::Favorites {
            for lan in &self.lan_peers {
                if !q.is_empty()
                    && !lan.hostname.to_ascii_lowercase().contains(&q)
                    && !lan.partner_id.contains(&q)
                {
                    continue;
                }
                let pid = lan.partner_id.clone();
                let pid_fav = lan.partner_id.clone();
                let host = lan.hostname.clone();
                list_col = list_col.push(
                    container(
                        row![
                            column![
                                row![
                                    text(&lan.hostname)
                                        .font(UI_SEMIBOLD)
                                        .size(13.0)
                                        .color(t.text_primary),
                                    keycap(t, "LAN DIRECT"),
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                                text(format!(
                                    "{} · {}",
                                    format_partner_id(&lan.partner_id),
                                    lan.os_name
                                ))
                                .font(MONO_MEDIUM)
                                .size(11.0)
                                .color(t.accent_text),
                            ]
                            .spacing(3)
                            .width(Length::Fill),
                            button(text("★").size(12.0))
                                .padding(Padding::from([6, 10]))
                                .style(ghost_btn_style(t, false, 8.0))
                                .on_press(Message::ToggleFavoritePeer(pid_fav, host)),
                            button(
                                text(if self.is_vi { "Kết nối" } else { "Connect" })
                                    .font(UI_SEMIBOLD)
                                    .size(11.5),
                            )
                            .padding(Padding::from([6, 12]))
                            .style(primary_btn_style(t))
                            .on_press(Message::QuickFillPartner(pid)),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding(12)
                    .style(inset_box_style(t)),
                );
            }
        }

        if self.device_filter != DeviceFilter::Lan {
            for peer in &self.snapshot.settings.saved_peers {
                if self.device_filter == DeviceFilter::Favorites && !peer.is_favorite {
                    continue;
                }
                if !q.is_empty()
                    && !peer.alias.to_ascii_lowercase().contains(&q)
                    && !peer.hostname.to_ascii_lowercase().contains(&q)
                    && !peer.partner_id.contains(&q)
                {
                    continue;
                }
                let pid_c = peer.partner_id.clone();
                let pid_f = peer.partner_id.clone();
                let pid_d = peer.partner_id.clone();
                let alias_c = peer.alias.clone();
                list_col = list_col.push(
                    container(
                        row![
                            column![
                                text(&peer.alias)
                                    .font(UI_SEMIBOLD)
                                    .size(13.0)
                                    .color(t.text_primary),
                                text(format!(
                                    "{} · {}",
                                    format_partner_id(&peer.partner_id),
                                    peer.os_name
                                ))
                                .font(MONO_MEDIUM)
                                .size(11.0)
                                .color(t.text_muted),
                            ]
                            .spacing(3)
                            .width(Length::Fill),
                            button(text(if peer.is_favorite { "★" } else { "☆" }).size(12.0))
                                .padding(Padding::from([6, 10]))
                                .style(ghost_btn_style(t, peer.is_favorite, 8.0))
                                .on_press(Message::ToggleFavoritePeer(pid_f, alias_c)),
                            button(
                                text(if self.is_vi { "Điền ID" } else { "Use ID" })
                                    .font(UI_SEMIBOLD)
                                    .size(11.5),
                            )
                            .padding(Padding::from([6, 12]))
                            .style(primary_btn_style(t))
                            .on_press(Message::QuickFillPartner(pid_c)),
                            button(text("✕").size(11.0))
                                .padding(Padding::from([6, 9]))
                                .style(close_btn_style(t))
                                .on_press(Message::RemoveSavedPeer(pid_d)),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding(12)
                    .style(inset_box_style(t)),
                );
            }
        }

        container(
            column![
                row![
                    section_heading(
                        t,
                        if self.is_vi {
                            "DANH BẠ THIẾT BỊ & KHÁM PHÁ LAN"
                        } else {
                            "SAVED DEVICES & LAN DISCOVERY"
                        },
                    ),
                    Space::new().width(Length::Fill),
                    filter_row,
                ]
                .align_y(Alignment::Center),
                row![
                    text_input(
                        if self.is_vi {
                            "Tìm tên hoặc ID 9 chữ số..."
                        } else {
                            "Search alias or 9-digit ID..."
                        },
                        &self.device_search,
                    )
                    .on_input(Message::DeviceSearchChanged)
                    .padding(Padding::from([8, 12]))
                    .style(glass_input_style(t)),
                    button(text(if self.is_vi { "Quét LAN" } else { "Scan LAN" }).size(11.5))
                        .padding(Padding::from([8, 13]))
                        .style(ghost_btn_style(t, true, 8.0))
                        .on_press(Message::PollLanPeers),
                ]
                .spacing(8),
                row![
                    text_input(
                        if self.is_vi { "Thêm Partner ID..." } else { "Add Partner ID..." },
                        &self.add_peer_id,
                    )
                    .on_input(Message::AddPeerIdChanged)
                    .padding(Padding::from([8, 10]))
                    .style(glass_input_style(t)),
                    text_input(
                        if self.is_vi { "Biệt danh..." } else { "Alias..." },
                        &self.add_peer_alias,
                    )
                    .on_input(Message::AddPeerAliasChanged)
                    .padding(Padding::from([8, 10]))
                    .style(glass_input_style(t)),
                    button(
                        text(if self.is_vi { "+ Lưu" } else { "+ Save" })
                            .font(UI_SEMIBOLD)
                            .size(11.5),
                    )
                    .padding(Padding::from([8, 14]))
                    .style(primary_btn_style(t))
                    .on_press(Message::AddFavoritePeer),
                ]
                .spacing(8),
                list_col,
            ]
            .spacing(12),
        )
        .width(Length::Fill)
        .padding(18)
        .style(glass_card_style(t))
        .into()
    }

    // ------------------------------------------------------------------------
    // Tab 3: Active Host & Viewer Sessions
    // ------------------------------------------------------------------------

    fn view_sessions_stage(&self, t: StudioTheme) -> Element<'_, Message> {
        let mut host_col = column![section_heading(
            t,
            if self.is_vi {
                "PHIÊN ĐANG ĐIỀU KHIỂN MÁY NÀY (HOST)"
            } else {
                "INCOMING HOST SESSIONS"
            },
        )]
        .spacing(10);

        if self.snapshot.active_host_sessions.is_empty() {
            host_col = host_col.push(
                text(if self.is_vi {
                    "Hiện chưa có đối tác nào kết nối tới máy của bạn."
                } else {
                    "No remote partners are currently connected to this device."
                })
                .size(12.0)
                .color(t.text_muted),
            );
        } else {
            for hs in &self.snapshot.active_host_sessions {
                host_col = host_col.push(self.view_host_session_card(t, hs));
            }
        }

        let mut viewer_col = column![section_heading(
            t,
            if self.is_vi {
                "CỬA SỔ ĐIỀU KHIỂN ĐANG MỞ (VIEWER)"
            } else {
                "OPEN VIEWER SESSION WINDOWS"
            },
        )]
        .spacing(10);

        if self.sessions.is_empty() {
            viewer_col = viewer_col.push(
                text(if self.is_vi {
                    "Chưa có cửa sổ điều khiển từ xa nào đang mở."
                } else {
                    "No remote session windows are currently open."
                })
                .size(12.0)
                .color(t.text_muted),
            );
        } else {
            for (&wid, sess) in &self.sessions {
                viewer_col = viewer_col.push(
                    container(
                        row![
                            column![
                                text(&sess.summary.host_info.hostname)
                                    .font(UI_SEMIBOLD)
                                    .size(13.0)
                                    .color(t.text_primary),
                                text(format!(
                                    "{} · {} ms · {} FPS",
                                    format_partner_id(&sess.summary.host_info.partner_id),
                                    sess.telemetry.rtt_ms,
                                    sess.telemetry.fps
                                ))
                                .font(MONO_MEDIUM)
                                .size(11.0)
                                .color(t.accent_text),
                            ]
                            .spacing(3)
                            .width(Length::Fill),
                            button(
                                text(if self.is_vi { "Mở cửa sổ" } else { "Focus" })
                                    .font(UI_SEMIBOLD)
                                    .size(11.5),
                            )
                            .padding(Padding::from([6, 12]))
                            .style(primary_btn_style(t))
                            .on_press(Message::FocusSessionWindow(wid)),
                            button(text(if self.is_vi { "Ngắt" } else { "End" }).size(11.5))
                                .padding(Padding::from([6, 10]))
                                .style(close_btn_style(t))
                                .on_press(Message::SessionEvent(wid, SessionMsg::Disconnect)),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding(12)
                    .style(inset_box_style(t)),
                );
            }
        }

        column![
            container(host_col)
                .width(Length::Fill)
                .padding(18)
                .style(glass_card_style(t)),
            container(viewer_col)
                .width(Length::Fill)
                .padding(18)
                .style(glass_card_style(t)),
        ]
        .spacing(14)
        .into()
    }

    fn view_host_session_card<'a>(
        &'a self,
        t: StudioTheme,
        hs: &'a IncomingHostSessionInfo,
    ) -> Element<'a, Message> {
        let sid_pause = hs.session_id.clone();
        let sid_chat = hs.session_id.clone();
        let sid_end = hs.session_id.clone();
        let peer_name = hs.viewer_name.clone();
        let paused = hs.paused_screen;
        let p = hs.permissions;

        let perms = [
            (0u8, "Input", p.allow_input),
            (1, "Clip", p.allow_clipboard),
            (2, "Files", p.allow_file_transfer),
            (3, "Audio", p.allow_audio),
            (4, "Sys", p.allow_system_actions),
        ];
        let mut perm_row = row![].spacing(6);
        for (idx, lbl, active) in perms {
            let sid_p = hs.session_id.clone();
            perm_row = perm_row.push(
                button(text(lbl).font(MONO_MEDIUM).size(10.0))
                    .padding(Padding::from([4, 8]))
                    .style(ghost_btn_style(t, active, 999.0))
                    .on_press(Message::HostTogglePerm(sid_p, idx)),
            );
        }

        container(
            column![
                row![
                    column![
                        text(format!("{} ({})", hs.viewer_name, format_partner_id(&hs.viewer_partner_id)))
                            .font(UI_SEMIBOLD)
                            .size(13.0)
                            .color(t.text_primary),
                        text(format!("E2EE Fingerprint: {}", hs.session_fingerprint))
                            .font(MONO_MEDIUM)
                            .size(10.5)
                            .color(t.accent_text),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    button(
                        text(if paused {
                            if self.is_vi { "Tiếp tục" } else { "Resume" }
                        } else if self.is_vi {
                            "Tạm dừng hình"
                        } else {
                            "Pause Screen"
                        })
                        .size(11.0),
                    )
                    .padding(Padding::from([5, 10]))
                    .style(ghost_btn_style(t, paused, 8.0))
                    .on_press(Message::HostTogglePause(sid_pause, !paused)),
                    button(text("Chat").font(UI_SEMIBOLD).size(11.0))
                        .padding(Padding::from([5, 10]))
                        .style(ghost_btn_style(t, true, 8.0))
                        .on_press(Message::OpenHostChat(sid_chat, peer_name)),
                    button(text(if self.is_vi { "Ngắt" } else { "Kick" }).size(11.0))
                        .padding(Padding::from([5, 10]))
                        .style(close_btn_style(t))
                        .on_press(Message::HostDisconnect(sid_end)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                perm_row,
            ]
            .spacing(8),
        )
        .width(Length::Fill)
        .padding(12)
        .style(inset_box_style(t))
        .into()
    }

    // ------------------------------------------------------------------------
    // Tab 4: Security Audit Log
    // ------------------------------------------------------------------------

    fn view_audit_stage(&self, t: StudioTheme) -> Element<'_, Message> {
        let q = self.audit_search.trim().to_ascii_lowercase();
        let filters = [
            (AuditFilter::All, if self.is_vi { "Tất cả" } else { "All" }),
            (AuditFilter::Outgoing, if self.is_vi { "Kết nối đi" } else { "Outgoing" }),
            (AuditFilter::Incoming, if self.is_vi { "Kết nối đến" } else { "Incoming" }),
            (AuditFilter::Security, if self.is_vi { "Bảo mật / Cập nhật" } else { "Security" }),
        ];
        let mut f_row = row![].spacing(6);
        for (f, lbl) in filters {
            f_row = f_row.push(
                button(text(lbl).font(UI_SEMIBOLD).size(11.0))
                    .padding(Padding::from([5, 10]))
                    .style(ghost_btn_style(t, self.audit_filter == f, 999.0))
                    .on_press(Message::SetAuditFilter(f)),
            );
        }

        let mut rows = column![].spacing(6);
        for entry in &self.snapshot.settings.audit_logs {
            let et = entry.event_type.as_str();
            let pass_filter = match self.audit_filter {
                AuditFilter::All => true,
                AuditFilter::Outgoing => et.starts_with("OUTGOING"),
                AuditFilter::Incoming => et.starts_with("INCOMING"),
                AuditFilter::Security => !et.starts_with("OUTGOING") && !et.starts_with("INCOMING"),
            };
            if !pass_filter {
                continue;
            }
            if !q.is_empty()
                && !entry.details.to_ascii_lowercase().contains(&q)
                && !entry.peer_name.to_ascii_lowercase().contains(&q)
                && !entry.peer_id.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            rows = rows.push(
                container(
                    row![
                        text(format_hhmm(entry.timestamp_ms))
                            .font(MONO_MEDIUM)
                            .size(10.5)
                            .color(t.accent_text)
                            .width(Length::Fixed(72.0)),
                        column![
                            text(format!("{} · {} ({})", entry.event_type, entry.peer_name, entry.peer_id))
                                .font(UI_SEMIBOLD)
                                .size(11.5)
                                .color(t.text_primary),
                            text(&entry.details).size(11.5).color(t.text_secondary),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding(10)
                .style(inset_box_style(t)),
            );
        }

        container(
            column![
                row![
                    section_heading(
                        t,
                        if self.is_vi {
                            "NHẬT KÝ KIỂM TOÁN BẢO MẬT (E2EE AUDIT)"
                        } else {
                            "SECURITY AUDIT LOG"
                        },
                    ),
                    Space::new().width(Length::Fill),
                    f_row,
                ]
                .align_y(Alignment::Center),
                row![
                    text_input(
                        if self.is_vi {
                            "Lọc nhật ký theo thiết bị, sự kiện..."
                        } else {
                            "Filter audit entries..."
                        },
                        &self.audit_search,
                    )
                    .on_input(Message::AuditSearchChanged)
                    .padding(Padding::from([8, 12]))
                    .style(glass_input_style(t)),
                    button(text(if self.is_vi { "Xuất JSON" } else { "Export JSON" }).size(11.5))
                        .padding(Padding::from([8, 13]))
                        .style(ghost_btn_style(t, true, 8.0))
                        .on_press(Message::ExportAuditLogs),
                    button(text(if self.is_vi { "Xóa sạch" } else { "Clear" }).size(11.5))
                        .padding(Padding::from([8, 12]))
                        .style(close_btn_style(t))
                        .on_press(Message::ClearAuditLogs),
                ]
                .spacing(8),
                rows,
            ]
            .spacing(12),
        )
        .width(Length::Fill)
        .padding(18)
        .style(glass_card_style(t))
        .into()
    }

    // ------------------------------------------------------------------------
    // Tab 5: Settings (VisionOS Glass + Performance + Unattended + UAC + OTA)
    // ------------------------------------------------------------------------

    fn view_settings_stage(&self, t: StudioTheme) -> Element<'_, Message> {
        let cfg = &self.snapshot.settings;
        let is_clear = matches!(self.glass.blur_mode, BackdropBlurMode::ClearGlass);

        // 1. VisionOS Theme & Glass Effects Card (exclusively inside Settings!)
        let mut mode_row = row![].spacing(6).align_y(Alignment::Center);
        for mode in ThemeMode::ALL {
            mode_row = mode_row.push(
                button(text(mode.short_label()).font(MONO_MEDIUM).size(11.0))
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(t, self.theme_mode == mode, 9.0))
                    .on_press(Message::SetThemeMode(mode)),
            );
        }

        let vision_glass_card = container(
            column![
                row![
                    section_heading(
                        t,
                        if self.is_vi {
                            "GIAO DIỆN VISIONOS & KÍNH MỜ XUYÊN THẤU"
                        } else {
                            "VISIONOS APPEARANCE & SEE-THROUGH GLASS"
                        },
                    ),
                    Space::new().width(Length::Fill),
                    container(
                        text(format!("v3.2 · {}", self.backdrop_status.label()))
                            .font(MONO_BOLD)
                            .size(10.0)
                            .color(t.accent_text),
                    )
                    .padding(Padding::from([3, 9]))
                    .style(badge_pill_style(
                        t.accent_soft,
                        t.accent_border,
                        t.accent_text
                    )),
                ]
                .align_y(Alignment::Center),
                mode_row,
                row![
                    button(
                        text(if self.is_vi { "Siêu trong" } else { "Ultra Clear" })
                            .font(UI_MEDIUM)
                            .size(11.5),
                    )
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(t, is_clear, 9.0))
                    .on_press(Message::ApplyGlassSettings(GlassSettings::clear())),
                    button(
                        text(if self.is_vi { "Cân bằng" } else { "Balanced" })
                            .font(UI_MEDIUM)
                            .size(11.5),
                    )
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(
                        t,
                        !is_clear && (self.glass.backdrop_frost - 0.24).abs() < 0.05,
                        9.0,
                    ))
                    .on_press(Message::ApplyGlassSettings(GlassSettings::balanced())),
                    button(
                        text(if self.is_vi { "Mờ sâu" } else { "Deep Frosted" })
                            .font(UI_MEDIUM)
                            .size(11.5),
                    )
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(
                        t,
                        !is_clear && self.glass.backdrop_frost > 0.55,
                        9.0,
                    ))
                    .on_press(Message::ApplyGlassSettings(GlassSettings::frosted())),
                    Space::new().width(Length::Fill),
                    button(
                        text(if is_clear {
                            "ClearGlass (0-Blur)"
                        } else {
                            "Win11 Acrylic"
                        })
                        .font(MONO_MEDIUM)
                        .size(11.0),
                    )
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(t, true, 9.0))
                    .on_press(Message::SetBackdropBlurMode(self.glass.blur_mode.toggle())),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                row![
                    text(if self.is_vi {
                        "Độ mờ nền xuyên thấu:"
                    } else {
                        "Backdrop Frost:"
                    })
                    .font(UI_MEDIUM)
                    .size(12.0)
                    .color(t.text_secondary)
                    .width(Length::Fixed(170.0)),
                    slider(
                        0.0_f32..=1.0_f32,
                        self.glass.backdrop_frost,
                        Message::SetBackdropFrost,
                    )
                    .step(0.01_f32)
                    .width(Length::Fill)
                    .style(glass_slider_style(t)),
                    text(format!("{}%", (self.glass.backdrop_frost * 100.0).round() as u32))
                        .font(MONO_BOLD)
                        .size(11.0)
                        .color(t.accent_text)
                        .width(Length::Fixed(42.0)),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                row![
                    text(if self.is_vi {
                        "Độ mờ menu mở rộng:"
                    } else {
                        "Expanded Menu Frost:"
                    })
                    .font(UI_MEDIUM)
                    .size(12.0)
                    .color(t.text_secondary)
                    .width(Length::Fixed(170.0)),
                    slider(
                        0.65_f32..=0.98_f32,
                        self.glass.menu_expanded_frost,
                        Message::SetMenuExpandedFrost,
                    )
                    .step(0.01_f32)
                    .width(Length::Fill)
                    .style(glass_slider_style(t)),
                    text(format!(
                        "{}%",
                        (self.glass.menu_expanded_frost * 100.0).round() as u32
                    ))
                    .font(MONO_BOLD)
                    .size(11.0)
                    .color(t.ok_text)
                    .width(Length::Fixed(42.0)),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            ]
            .spacing(10),
        )
        .width(Length::Fill)
        .padding(18)
        .style(glass_card_style(t));

        // 2. Performance Tier (3-tier Low-Spec), Video Codec & P2P Network
        let perf_modes = [
            ("full", if self.is_vi { "Đầy đủ (GPU 60 FPS)" } else { "Full GPU" }),
            ("balanced", if self.is_vi { "Cân bằng" } else { "Balanced" }),
            ("low_spec", if self.is_vi { "Máy yếu (OpticalLite)" } else { "Low-Spec (Lite)" }),
        ];
        let mut perf_row = row![].spacing(8);
        for (code, lbl) in perf_modes {
            perf_row = perf_row.push(
                button(text(lbl).font(UI_SEMIBOLD).size(11.5))
                    .padding(Padding::from([7, 12]))
                    .style(ghost_btn_style(t, cfg.performance_mode == code, 9.0))
                    .on_press(Message::SetPerformanceMode(code.into())),
            );
        }

        let nat_label = self
            .snapshot
            .diagnostics
            .as_ref()
            .map(|d| match d.topology {
                NatTopology::OpenDirect => "Open Direct P2P",
                NatTopology::ConeNatFriendly => "Cone NAT (Hole-Punch OK)",
                NatTopology::SymmetricStrict => "Symmetric NAT (Relay Assist)",
                NatTopology::LanOnlyOrOffline => "LAN Only / Offline",
            })
            .unwrap_or("Chưa kiểm tra NAT");

        let perf_net_card = container(
            column![
                section_heading(
                    t,
                    if self.is_vi {
                        "HIỆU NĂNG, MÃ HÓA VIDEO & MẠNG P2P"
                    } else {
                        "PERFORMANCE, VIDEO CODEC & P2P NETWORK"
                    },
                ),
                perf_row,
                row![
                    button(
                        text("4:4:4 Dirty-Tiles")
                            .font(MONO_MEDIUM)
                            .size(11.0),
                    )
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(
                        t,
                        cfg.preferred_codec == VideoCodec::DirtyTilesJpeg,
                        8.0,
                    ))
                    .on_press(Message::SetVideoCodec(VideoCodec::DirtyTilesJpeg)),
                    button(text("H.264 Annex-B").font(MONO_MEDIUM).size(11.0))
                        .padding(Padding::from([6, 11]))
                        .style(ghost_btn_style(
                            t,
                            cfg.preferred_codec == VideoCodec::H264AnnexB,
                            8.0,
                        ))
                        .on_press(Message::SetVideoCodec(VideoCodec::H264AnnexB)),
                    button(
                        text(if cfg.enable_fallback_relay {
                            "NAT Relay: ON"
                        } else {
                            "NAT Relay: OFF"
                        })
                        .size(11.0),
                    )
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(t, cfg.enable_fallback_relay, 8.0))
                    .on_press(Message::ToggleFallbackRelay),
                    button(
                        text(if cfg.enable_lan_discovery {
                            "LAN UDP: ON"
                        } else {
                            "LAN UDP: OFF"
                        })
                        .size(11.0),
                    )
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(t, cfg.enable_lan_discovery, 8.0))
                    .on_press(Message::ToggleLanDiscovery),
                    Space::new().width(Length::Fill),
                    keycap(t, nat_label),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(10),
        )
        .width(Length::Fill)
        .padding(18)
        .style(glass_card_style(t));

        // 3. Device Name, Unattended DPAPI Access & System / Session 0 UAC Service
        let svc_installed = self.snapshot.service_state != SystemServiceState::NotInstalled
            && self.snapshot.service_state != SystemServiceState::UnsupportedPlatform;
        let system_card = container(
            column![
                section_heading(
                    t,
                    if self.is_vi {
                        "THIẾT BỊ, TRUY CẬP CỐ ĐỊNH (DPAPI) & DỊCH VỤ UAC"
                    } else {
                        "DEVICE, UNATTENDED ACCESS (DPAPI) & UAC SERVICE"
                    },
                ),
                row![
                    text_input(
                        if self.is_vi { "Tên máy hiển thị..." } else { "Device display name..." },
                        &self.device_name_draft,
                    )
                    .on_input(Message::DeviceNameDraftChanged)
                    .padding(Padding::from([8, 12]))
                    .style(glass_input_style(t)),
                    button(text(if self.is_vi { "Lưu tên" } else { "Save Name" }).size(11.5))
                        .padding(Padding::from([8, 14]))
                        .style(primary_btn_style(t))
                        .on_press(Message::SaveDeviceName),
                ]
                .spacing(8),
                row![
                    text_input(
                        if self.is_vi {
                            "Đặt mật khẩu truy cập cố định (>= 6 ký tự)..."
                        } else {
                            "Set unattended password (>= 6 chars)..."
                        },
                        &self.unattended_draft,
                    )
                    .secure(true)
                    .on_input(Message::UnattendedDraftChanged)
                    .padding(Padding::from([8, 12]))
                    .style(glass_input_style(t)),
                    button(text(if self.is_vi { "Lưu DPAPI" } else { "Save DPAPI" }).size(11.5))
                        .padding(Padding::from([8, 12]))
                        .style(primary_btn_style(t))
                        .on_press(Message::SaveUnattendedPassword),
                    button(
                        text(if cfg.unattended_enabled {
                            "Unattended: ON"
                        } else {
                            "Unattended: OFF"
                        })
                        .size(11.0),
                    )
                    .padding(Padding::from([8, 11]))
                    .style(ghost_btn_style(t, cfg.unattended_enabled, 8.0))
                    .on_press(Message::ToggleUnattendedEnabled),
                    button(text(if self.is_vi { "Thu hồi" } else { "Clear" }).size(11.0))
                        .padding(Padding::from([8, 10]))
                        .style(close_btn_style(t))
                        .on_press(Message::ClearUnattendedPassword),
                ]
                .spacing(8),
                row![
                    button(
                        text(if cfg.launch_at_startup {
                            "Startup: ON"
                        } else {
                            "Startup: OFF"
                        })
                        .size(11.0),
                    )
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(t, cfg.launch_at_startup, 8.0))
                    .on_press(Message::ToggleLaunchAtStartup),
                    button(
                        text(if cfg.start_minimized_to_tray {
                            "Start Tray: ON"
                        } else {
                            "Start Tray: OFF"
                        })
                        .size(11.0),
                    )
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(t, cfg.start_minimized_to_tray, 8.0))
                    .on_press(Message::ToggleStartMinimized),
                    button(
                        text(if cfg.minimize_to_tray {
                            "Close to Tray: ON"
                        } else {
                            "Close to Tray: OFF"
                        })
                        .size(11.0),
                    )
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(t, cfg.minimize_to_tray, 8.0))
                    .on_press(Message::ToggleMinimizeToTray),
                    Space::new().width(Length::Fill),
                    button(
                        text(if self.service_busy {
                            "..."
                        } else if svc_installed {
                            if self.is_vi {
                                "Gỡ MinViewerService"
                            } else {
                                "Uninstall Service"
                            }
                        } else if self.is_vi {
                            "Cài Session 0 UAC Service"
                        } else {
                            "Install UAC Service"
                        })
                        .size(11.0),
                    )
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(t, svc_installed, 8.0))
                    .on_press(Message::ManageUacService(!svc_installed)),
                    button(
                        text(if self.snapshot.is_elevated_admin {
                            "Admin ✓"
                        } else if self.is_vi {
                            "Chạy Admin"
                        } else {
                            "Elevate"
                        })
                        .size(11.0),
                    )
                    .padding(Padding::from([6, 11]))
                    .style(ghost_btn_style(t, self.snapshot.is_elevated_admin, 8.0))
                    .on_press(Message::ElevateApp),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            ]
            .spacing(10),
        )
        .width(Length::Fill)
        .padding(18)
        .style(glass_card_style(t));

        // 4. Ed25519 + BLAKE3 Auto-Updater Card
        let mut updater_col = column![
            row![
                section_heading(
                    t,
                    if self.is_vi {
                        "TỰ ĐỘNG CẬP NHẬT (XÁC THỰC ED25519 + BLAKE3)"
                    } else {
                        "AUTO-UPDATE (ED25519 + BLAKE3 VERIFIED)"
                    },
                ),
                Space::new().width(Length::Fill),
                keycap(
                    t,
                    if self.snapshot.install_flavor == "portable" {
                        "Portable"
                    } else {
                        "Installed"
                    }
                ),
                button(
                    text(if cfg.auto_check_updates {
                        "Auto-Check: ON"
                    } else {
                        "Auto-Check: OFF"
                    })
                    .size(11.0),
                )
                .padding(Padding::from([5, 10]))
                .style(ghost_btn_style(t, cfg.auto_check_updates, 8.0))
                .on_press(Message::ToggleAutoCheckUpdates),
                button(
                    text(if self.updater.checking {
                        "Checking..."
                    } else if self.is_vi {
                        "Kiểm tra cập nhật"
                    } else {
                        "Check Updates"
                    })
                    .font(UI_SEMIBOLD)
                    .size(11.5),
                )
                .padding(Padding::from([6, 13]))
                .style(primary_btn_style(t))
                .on_press(Message::CheckForUpdates),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text_input(
                    "Custom latest.json HTTPS URL (optional)...",
                    &self.update_url_draft,
                )
                .on_input(Message::UpdateUrlDraftChanged)
                .padding(Padding::from([7, 10]))
                .style(glass_input_style(t)),
                button(text(if self.is_vi { "Lưu URL" } else { "Save URL" }).size(11.0))
                    .padding(Padding::from([7, 12]))
                    .style(ghost_btn_style(t, false, 8.0))
                    .on_press(Message::SaveUpdateUrl),
                button(
                    text(if self.is_vi { "Thoát hoàn toàn" } else { "Quit App" })
                        .size(11.0),
                )
                .padding(Padding::from([7, 12]))
                .style(close_btn_style(t))
                .on_press(Message::QuitApp),
            ]
            .spacing(8),
        ]
        .spacing(10);

        if let Some(ref avail) = self.updater.available {
            updater_col = updater_col.push(
                container(
                    row![
                        text(format!(
                            "MinViewer v{} sẵn sàng ({}) — đã ký Ed25519 + BLAKE3",
                            avail.version,
                            format_bytes(avail.size_bytes)
                        ))
                        .font(UI_SEMIBOLD)
                        .size(12.0)
                        .color(t.ok_text)
                        .width(Length::Fill),
                        button(
                            text(if self.is_vi { "Mở chi tiết & Cài đặt" } else { "Install Update" })
                                .font(UI_SEMIBOLD)
                                .size(11.5),
                        )
                        .padding(Padding::from([6, 13]))
                        .style(primary_btn_style(t))
                        .on_press(Message::OpenUpdateModal),
                    ]
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding(11)
                .style(inset_box_style(t)),
            );
        }

        let updater_card = container(updater_col)
            .width(Length::Fill)
            .padding(18)
            .style(glass_card_style(t));

        column![vision_glass_card, perf_net_card, system_card, updater_card]
            .spacing(14)
            .into()
    }

    fn view_host_chat_drawer(&self, t: StudioTheme) -> Element<'_, Message> {
        let sid = self.host_chat_session_id.as_deref().unwrap_or("");
        let mut msg_col = column![].spacing(8);
        if let Some(list) = self.host_chat_messages.get(sid) {
            for m in list {
                msg_col = msg_col.push(
                    container(
                        column![
                            row![
                                text(&m.sender)
                                    .font(UI_SEMIBOLD)
                                    .size(10.5)
                                    .color(if m.is_mine { t.accent_text } else { t.text_primary }),
                                Space::new().width(Length::Fill),
                                text(&m.time_str).font(MONO_MEDIUM).size(9.5).color(t.text_muted),
                            ],
                            text(&m.body).size(12.0).color(t.text_primary),
                        ]
                        .spacing(3),
                    )
                    .width(Length::Fill)
                    .padding(9)
                    .style(inset_box_style(t)),
                );
            }
        }

        let card = container(
            column![
                row![
                    text(format!("Chat · {}", self.host_chat_peer_name))
                        .font(UI_SEMIBOLD)
                        .size(13.5)
                        .color(t.text_primary),
                    Space::new().width(Length::Fill),
                    button(text("✕").size(11.0))
                        .padding(Padding::from([3, 8]))
                        .style(ghost_btn_style(t, false, 7.0))
                        .on_press(Message::CloseHostChat),
                ]
                .align_y(Alignment::Center),
                scrollable(msg_col)
                    .height(Length::Fill)
                    .style(glass_scrollable_style(t)),
                row![
                    text_input(
                        if self.is_vi { "Nhập tin nhắn..." } else { "Type message..." },
                        &self.host_chat_draft,
                    )
                    .on_input(Message::HostChatDraftChanged)
                    .on_submit(Message::HostSendChat)
                    .padding(Padding::from([7, 10]))
                    .style(glass_input_style(t)),
                    button(text(if self.is_vi { "Gửi" } else { "Send" }).font(UI_SEMIBOLD).size(11.5))
                        .padding(Padding::from([7, 12]))
                        .style(primary_btn_style(t))
                        .on_press(Message::HostSendChat),
                ]
                .spacing(6),
            ]
            .spacing(10),
        )
        .width(Length::Fixed(320.0))
        .height(Length::Fixed(420.0))
        .padding(14)
        .style(glass_elevated_style(t));

        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::End)
            .padding(Padding::from([64, 22]))
            .into()
    }

    fn view_update_modal(&self, t: StudioTheme) -> Element<'_, Message> {
        let Some(ref avail) = self.updater.available else {
            return Space::new().width(0).height(0).into();
        };
        let notes = if self.is_vi && !avail.notes_vi.is_empty() {
            &avail.notes_vi
        } else if !avail.notes_en.is_empty() {
            &avail.notes_en
        } else {
            &avail.notes_vi
        };

        let mut col = column![
            row![
                text(format!("MinViewer v{} Available", avail.version))
                    .font(DISPLAY_SEMIBOLD)
                    .size(16.0)
                    .color(t.text_primary),
                Space::new().width(Length::Fill),
                button(text("✕").size(11.0))
                    .padding(Padding::from([3, 8]))
                    .style(ghost_btn_style(t, false, 7.0))
                    .on_press(Message::DismissUpdateModal),
            ]
            .align_y(Alignment::Center),
            text(format!(
                "v{} → v{} · {} · Ed25519 + BLAKE3 Verified",
                avail.current_version,
                avail.version,
                format_bytes(avail.size_bytes)
            ))
            .font(MONO_MEDIUM)
            .size(11.0)
            .color(t.accent_text),
            container(text(notes).size(12.0).color(t.text_secondary))
                .width(Length::Fill)
                .padding(12)
                .style(inset_box_style(t)),
        ]
        .spacing(12);

        if let Some(ref prog) = self.updater.progress {
            col = col.push(
                column![
                    text(format!(
                        "{:?} · {:.1}% ({:.1} MB/s)",
                        prog.phase, prog.percent, prog.speed_mbps
                    ))
                    .font(MONO_MEDIUM)
                    .size(10.5)
                    .color(t.accent_text),
                    progress_bar(0.0..=100.0, prog.percent as f32)
                        .girth(6)
                        .style(glass_progress_style(t)),
                ]
                .spacing(5),
            );
        }

        let active_total = self.snapshot.active_host_sessions.len() + self.sessions.len();
        let mut actions = row![].spacing(8).align_y(Alignment::Center);
        if self.updater.downloading {
            actions = actions.push(
                button(text(if self.is_vi { "Hủy tải" } else { "Cancel" }).size(12.0))
                    .padding(Padding::from([8, 14]))
                    .style(close_btn_style(t))
                    .on_press(Message::CancelUpdateDownload),
            );
        } else {
            actions = actions.push(
                button(
                    text(if active_total > 0 {
                        if self.is_vi {
                            "Ngắt phiên & Cập nhật ngay"
                        } else {
                            "Disconnect & Update Now"
                        }
                    } else if self.is_vi {
                        "Tải & Cập nhật (Ed25519)"
                    } else {
                        "Download & Update (Ed25519)"
                    })
                    .font(UI_SEMIBOLD)
                    .size(12.0),
                )
                .padding(Padding::from([8, 16]))
                .style(primary_btn_style(t))
                .on_press(Message::StartUpdate(active_total > 0)),
            );
            if !avail.mandatory {
                actions = actions.push(
                    button(text(if self.is_vi { "Bỏ qua bản này" } else { "Skip Version" }).size(11.5))
                        .padding(Padding::from([8, 12]))
                        .style(ghost_btn_style(t, false, 8.0))
                        .on_press(Message::SkipUpdateVersion),
                );
            }
        }
        col = col.push(actions);

        container(
            container(col)
                .max_width(480)
                .padding(22)
                .style(glass_elevated_style(t)),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(|_| container::Style {
            background: Some(Background::Color(Color::from_rgba(0.02, 0.04, 0.08, 0.68))),
            ..Default::default()
        })
        .into()
    }
}

// ============================================================================
// Subscriptions & Event Listeners
// ============================================================================

fn core_events_stream() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(128, |mut out: iced::futures::channel::mpsc::Sender<Message>| async move {
        let Some(ctx) = BOOT_CTX.get() else {
            std::future::pending::<()>().await;
            return;
        };
        let mut rx = ctx.state.subscribe();
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let _ = out.send(Message::CoreEvent(ev)).await;
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
        std::future::pending::<()>().await;
    })
}

fn tray_events_stream() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(32, |mut out: iced::futures::channel::mpsc::Sender<Message>| async move {
        let rx_opt = BOOT_CTX
            .get()
            .and_then(|ctx| ctx.tray_rx.lock().ok()?.take());
        if let Some(mut rx) = rx_opt {
            while let Some(act) = rx.recv().await {
                let _ = out.send(Message::TraySignal(act)).await;
            }
        }
        std::future::pending::<()>().await;
    })
}

fn frame_wakeup_stream() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(64, |mut out: iced::futures::channel::mpsc::Sender<Message>| async move {
        let rx_opt = BOOT_CTX
            .get()
            .and_then(|ctx| ctx.frame_rx.lock().ok()?.take());
        if let Some(mut rx) = rx_opt {
            while let Some(win_id) = rx.recv().await {
                let _ = out.send(Message::SessionFrameReady(win_id)).await;
            }
        }
        std::future::pending::<()>().await;
    })
}

fn listen_events_full(
    event: Event,
    _status: iced::event::Status,
    win_id: window::Id,
) -> Option<Message> {
    match event {
        Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
            Some(Message::CursorMoved(win_id, [position.x, position.y]))
        }
        Event::Keyboard(kev) => Some(Message::SessionKeyboard(win_id, kev)),
        _ => None,
    }
}

fn listen_events_lite(
    event: Event,
    _status: iced::event::Status,
    win_id: window::Id,
) -> Option<Message> {
    match event {
        Event::Keyboard(kev) => Some(Message::SessionKeyboard(win_id, kev)),
        _ => None,
    }
}

fn map_iced_physical_key(pk: Physical) -> Option<mv_core::scancodes::WinScancode> {
    match pk {
        Physical::Code(code) => map_keycode_name_to_win_scancode(&format!("{code:?}")),
        Physical::Unidentified(NativeCode::Windows(raw)) => from_windows_raw_scancode(raw),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minviewer_locks_to_option3_pro_workstation_and_5_modes() {
        assert_eq!(
            LayoutPreset::default_for_app(AppId::MinViewer),
            LayoutPreset::ProWorkstation
        );
        assert_eq!(
            parse_theme_mode("vision-glass", "dark", "balanced"),
            ThemeMode::VisionGlass
        );
        assert_eq!(
            parse_theme_mode("vision-glass", "dark", "low_spec"),
            ThemeMode::OpticalLite
        );
        for mode in ThemeMode::ALL {
            let t = StudioTheme::new(AppId::MinViewer, mode, None);
            assert_eq!(t.palette.app, AppId::MinViewer);
        }
    }
}
