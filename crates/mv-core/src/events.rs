use crate::{
    config::AppSettings,
    session_host::IncomingHostSessionInfo,
    session_viewer::{FileTransferProgressEvent, SessionTelemetry},
    updater_service::UpdaterUiSnapshot,
};
use mv_net::NetworkDiagnostics;
use mv_protocol::{ChatPacket, HostPermissions, MonitorDescriptor};
use mv_updater::UpdateDownloadProgress;

/// Tập sự kiện định kiểu mạnh phát từ lõi nghiệp vụ (`mv-core`) tới lớp giao diện Slint & Khay hệ thống.
#[derive(Debug, Clone)]
pub enum AppEvent {
    NodeReady(String),
    DhtStatus(bool),
    Diagnostics(NetworkDiagnostics),
    SettingsUpdated(AppSettings),
    ServiceStateChanged,
    BackdropChanged(String),
    HostSessionStarted(IncomingHostSessionInfo),
    HostSessionEnded(String),
    ViewerTelemetry(SessionTelemetry),
    ViewerPermissions {
        session_id: String,
        permissions: HostPermissions,
    },
    ViewerMonitors {
        session_id: String,
        monitors: Vec<MonitorDescriptor>,
    },
    ViewerHostPaused {
        session_id: String,
        paused: bool,
    },
    ViewerSecureDesktop {
        session_id: String,
        on_uac: bool,
        capturable: bool,
    },
    ViewerDisconnected {
        session_id: String,
        reason: String,
    },
    ChatIncoming {
        session_id: String,
        packet: ChatPacket,
    },
    TransferProgress(FileTransferProgressEvent),
    UpdaterStatusChanged(UpdaterUiSnapshot),
    UpdaterDownloadProgress(UpdateDownloadProgress),
    TraySyncNeeded,
    ExitRequested,
}
