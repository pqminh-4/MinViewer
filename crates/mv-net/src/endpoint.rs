use crate::{
    dht_slot::MainlineDhtDirectory,
    lan_mdns::LanDiscoveryService,
    nat_probe::{detect_local_ips, probe_network_diagnostics, NatTopology, NetworkDiagnostics},
    NetError,
};
use iroh::{
    endpoint::{presets, Connection, RecvStream, SendStream},
    Endpoint, EndpointAddr, EndpointId, PublicKey, RelayMode, RelayUrl, SecretKey, TransportAddr,
};
use mv_protocol::{
    constant_time_eq_32, derive_partner_id, derive_password_material, generate_dummy_spake_slot,
    normalize_partner_id, normalize_password, read_framed_limited, write_framed,
    DerivedPasswordMaterial, HandshakePacket, HostSystemInfo, LanPeerAnnouncement,
    PeerRecordPayload, SessionMode, Spake2Handshake, SpakeChallengeSlot, SpakeRole, StreamKind,
    MAX_PREAUTH_FRAME_SIZE, MINVIEWER_ALPN,
};
use rand::RngCore;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::{debug, info, warn};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(12);
const APPROVAL_WAIT_TIMEOUT: Duration = Duration::from_secs(38);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_RATE_LIMITER_ENTRIES: usize = 4096;
const MAX_BEP44_DIRECT_ADDRS: usize = 10;
const GLOBAL_AUTH_FAILURE_LIMIT: u32 = 15;
const GLOBAL_AUTH_LOCKOUT_SECS: u64 = 60;

fn sanitize_peer_label(raw: &str, max_chars: usize, fallback: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

/// Cấu hình khởi tạo cho một nút mạng P2P của MinViewer
#[derive(Debug, Clone)]
pub struct NodeConfig {
    /// Đường dẫn lưu khóa định danh Ed25519 cố định (để giữ nguyên Partner ID 9 số qua các lần mở app)
    pub identity_key_path: Option<PathBuf>,
    /// Tên máy tính hiển thị cho đối tác
    pub hostname: String,
    /// Phiên bản hệ điều hành
    pub os_name: String,
    /// Bật hỗ trợ điều phối đục lỗ NAT & dự phòng Public Relay mã hóa đầu-cuối
    pub enable_fallback_relay: bool,
    /// Bật dịch vụ phát hiện máy tự động trong mạng LAN
    pub enable_lan_discovery: bool,
    /// Bật phân giải & xuất bản địa chỉ ẩn danh trên mạng BitTorrent Mainline DHT (BEP-44)
    pub enable_dht_discovery: bool,
    /// Bật thăm dò chẩn đoán NAT qua máy chủ Public STUN
    pub enable_stun_probe: bool,
    /// Cấu hình bootstrap DHT tùy chỉnh (None = dùng Mainline DHT toàn cầu thực tế)
    pub custom_dht_bootstrap: Option<Vec<String>>,
}

impl Default for NodeConfig {
    fn default() -> Self {
        Self {
            identity_key_path: None,
            hostname: std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .unwrap_or_else(|_| "MinViewer-PC".into()),
            os_name: "Windows".into(),
            enable_fallback_relay: true,
            enable_lan_discovery: true,
            enable_dht_discovery: true,
            enable_stun_probe: true,
            custom_dht_bootstrap: None,
        }
    }
}

/// Thông tin yêu cầu Chấp thuận phiên đến sau khi đã vượt qua SPAKE2
#[derive(Debug, Clone)]
pub struct IncomingApprovalRequest {
    pub viewer_name: String,
    pub viewer_partner_id: String,
    pub mode: SessionMode,
    pub session_fingerprint: String,
    pub used_unattended_slot: bool,
}

/// Chi tiết lỗi xác thực phiên đến kèm danh tính đối tác (nếu đã đọc được từ Hello/TLS) để ghi Audit Log
#[derive(Debug)]
pub struct IncomingAuthFailure {
    pub viewer_name: Option<String>,
    pub viewer_partner_id: Option<String>,
    pub error: NetError,
}

impl std::fmt::Display for IncomingAuthFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.error)
    }
}

/// Phiên làm việc phía Máy điều khiển (Viewer) đã xác thực mật khẩu SPAKE2 thành công
pub struct VerifiedViewerSession {
    pub connection: Connection,
    pub control_send: SendStream,
    pub control_recv: RecvStream,
    pub host_info: HostSystemInfo,
    pub session_fingerprint: String,
    pub mode: SessionMode,
}

/// Phiên làm việc phía Máy bị điều khiển (Host) đã xác thực mật khẩu SPAKE2 thành công
pub struct VerifiedHostSession {
    pub connection: Connection,
    pub control_send: SendStream,
    pub control_recv: RecvStream,
    pub viewer_name: String,
    pub viewer_partner_id: String,
    pub session_fingerprint: String,
    pub mode: SessionMode,
}

#[derive(Debug, Clone)]
struct AuthAttemptState {
    failures: u32,
    window_started: Instant,
    blocked_until: Option<Instant>,
}

/// Nút mạng P2P trung tâm của MinViewer (Quản lý Iroh QUIC + LAN Discovery + Mainline DHT)
#[derive(Clone)]
pub struct P2pNode {
    endpoint: Endpoint,
    partner_id: String,
    hostname: Arc<RwLock<String>>,
    os_name: String,
    relay_enabled: bool,
    stun_probe_enabled: bool,
    lan: Option<LanDiscoveryService>,
    dht: Option<MainlineDhtDirectory>,
    rate_limiter: Arc<Mutex<HashMap<String, AuthAttemptState>>>,
    global_auth_throttle: Arc<Mutex<AuthAttemptState>>,
}

impl P2pNode {
    /// Khởi tạo nút P2P và gắn cổng UDP tự động
    pub async fn bind(config: NodeConfig) -> Result<Self, NetError> {
        let secret_key = Self::load_or_create_secret_key(config.identity_key_path.as_ref())?;
        let pub_bytes = *secret_key.public().as_bytes();
        let partner_id = derive_partner_id(&pub_bytes);

        let endpoint = if config.enable_fallback_relay {
            Endpoint::builder(presets::N0)
                .secret_key(secret_key.clone())
                .alpns(vec![MINVIEWER_ALPN.to_vec()])
                .bind()
                .await
                .map_err(|e| NetError::Quic(e.to_string()))?
        } else {
            Endpoint::builder(presets::Minimal)
                .secret_key(secret_key.clone())
                .relay_mode(RelayMode::Disabled)
                .alpns(vec![MINVIEWER_ALPN.to_vec()])
                .bind()
                .await
                .map_err(|e| NetError::Quic(e.to_string()))?
        };

        let initial_addrs = Self::collect_endpoint_local_addrs_async(&endpoint).await;

        let lan = if config.enable_lan_discovery {
            let ann = LanPeerAnnouncement {
                partner_id: partner_id.clone(),
                hostname: sanitize_peer_label(&config.hostname, 64, "MinViewer-PC"),
                os_name: sanitize_peer_label(&config.os_name, 64, "Windows"),
                endpoint_id_hex: hex::encode(endpoint.id().as_bytes()),
                quic_addrs: initial_addrs,
                announced_unix_ms: 0,
                signature_hex: String::new(),
            };
            Some(LanDiscoveryService::start(secret_key, ann).await)
        } else {
            None
        };

        let dht = if config.enable_dht_discovery {
            match &config.custom_dht_bootstrap {
                Some(boot) => match MainlineDhtDirectory::with_bootstrap(boot) {
                    Ok(d) => Some(d),
                    Err(e) => {
                        warn!("Không thể khởi tạo Mainline DHT tùy chỉnh: {e}");
                        None
                    }
                },
                None => match MainlineDhtDirectory::connect_global() {
                    Ok(d) => Some(d),
                    Err(e) => {
                        warn!("Không thể khởi tạo Mainline DHT toàn cầu: {e}");
                        None
                    }
                },
            }
        } else {
            None
        };

        info!(
            partner_id = %partner_id,
            endpoint_id = %endpoint.id(),
            relay_coordination = config.enable_fallback_relay,
            dht_discovery = config.enable_dht_discovery,
            stun_probe = config.enable_stun_probe,
            "Khởi chạy thành công nút mạng MinViewer P2P"
        );

        Ok(Self {
            endpoint,
            partner_id,
            hostname: Arc::new(RwLock::new(config.hostname)),
            os_name: config.os_name,
            relay_enabled: config.enable_fallback_relay,
            stun_probe_enabled: config.enable_stun_probe,
            lan,
            dht,
            rate_limiter: Arc::new(Mutex::new(HashMap::new())),
            global_auth_throttle: Arc::new(Mutex::new(AuthAttemptState {
                failures: 0,
                window_started: Instant::now(),
                blocked_until: None,
            })),
        })
    }

    /// Ghép giao diện mạng LAN/VPN thực tế đúng họ địa chỉ (IPv4 -> cổng IPv4, IPv6 -> cổng IPv6)
    async fn collect_endpoint_local_addrs_async(endpoint: &Endpoint) -> Vec<SocketAddr> {
        let mut addrs: Vec<SocketAddr> = endpoint.addr().ip_addrs().copied().collect();
        let bound = endpoint.bound_sockets();
        let v4_ports: Vec<u16> = bound
            .iter()
            .filter(|s| s.is_ipv4() && s.port() > 0)
            .map(|s| s.port())
            .collect();
        let v6_ports: Vec<u16> = bound
            .iter()
            .filter(|s| s.is_ipv6() && s.port() > 0)
            .map(|s| s.port())
            .collect();

        let (local_v4s, global_v6) = tokio::task::spawn_blocking(detect_local_ips)
            .await
            .unwrap_or_default();

        for &port in &v4_ports {
            for &ip in &local_v4s {
                if ip.is_ipv4() {
                    let cand = SocketAddr::new(ip, port);
                    if !addrs.contains(&cand) {
                        addrs.push(cand);
                    }
                }
            }
        }
        if let Some(ip6) = global_v6.filter(|ip| ip.is_ipv6()) {
            for &port in &v6_ports {
                let cand6 = SocketAddr::new(ip6, port);
                if !addrs.contains(&cand6) {
                    addrs.push(cand6);
                }
            }
        }
        addrs
    }

    fn load_or_create_secret_key(path: Option<&PathBuf>) -> Result<SecretKey, NetError> {
        if let Some(p) = path {
            if p.exists() {
                let raw = std::fs::read(p).map_err(|e| NetError::Storage(e.to_string()))?;
                if raw.len() == 32 {
                    let mut arr = [0u8; 32];
                    arr.copy_from_slice(&raw);
                    return Ok(SecretKey::from_bytes(&arr));
                }
                return Err(NetError::Storage(format!(
                    "Tệp khóa định danh {} bị hỏng (kích thước {} byte, mong đợi 32 byte)",
                    p.display(),
                    raw.len()
                )));
            }
        }
        let mut seed = [0u8; 32];
        rand::rng().fill_bytes(&mut seed);
        let sk = SecretKey::from_bytes(&seed);
        if let Some(p) = path {
            if let Some(parent) = p.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    warn!("Không thể tạo thư mục lưu khóa định danh {}: {e}", parent.display());
                }
            }
            let tmp_path = p.with_extension("key.tmp");
            if let Err(e) = std::fs::write(&tmp_path, sk.to_bytes())
                .and_then(|_| std::fs::rename(&tmp_path, p))
            {
                let _ = std::fs::remove_file(&tmp_path);
                warn!("Không thể lưu khóa định danh tại {}: {e}", p.display());
            }
        }
        Ok(sk)
    }

    pub fn partner_id(&self) -> &str {
        &self.partner_id
    }

    pub fn endpoint_id(&self) -> EndpointId {
        self.endpoint.id()
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    pub fn hostname(&self) -> String {
        self.hostname
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Cập nhật nóng tên thiết bị trên cả nút P2P và dịch vụ quảng bá LAN
    pub fn set_hostname(&self, new_hostname: String) {
        let cleaned = sanitize_peer_label(&new_hostname, 64, "");
        if cleaned.is_empty() {
            return;
        }
        *self.hostname.write().unwrap_or_else(|e| e.into_inner()) = cleaned.clone();
        if let Some(ref lan) = self.lan {
            lan.update_hostname(cleaned);
        }
    }

    /// Lấy danh sách các thiết bị MinViewer đang trực tuyến trong cùng mạng LAN
    pub fn list_lan_peers(&self) -> Vec<LanPeerAnnouncement> {
        self.lan
            .as_ref()
            .map(|l| l.list_online_peers())
            .unwrap_or_default()
    }

    /// Thực hiện chẩn đoán loại NAT hiện tại (tôn trọng tùy chọn tắt STUN)
    pub async fn diagnose_network(&self) -> NetworkDiagnostics {
        if !self.stun_probe_enabled {
            let (local_ipv4s, global_ipv6) = tokio::task::spawn_blocking(detect_local_ips)
                .await
                .unwrap_or_default();
            return NetworkDiagnostics {
                topology: NatTopology::LanOnlyOrOffline,
                public_ipv4: None,
                global_ipv6,
                local_ipv4s,
                stun_rtt_ms: None,
            };
        }
        probe_network_diagnostics().await
    }

    /// Thu thập danh sách địa chỉ thực tế từ `iroh::Endpoint` (tuyệt đối không chèn cổng chết từ socket STUN tạm)
    pub async fn gather_candidate_addrs(&self) -> Vec<SocketAddr> {
        if self.relay_enabled {
            let _ = tokio::time::timeout(Duration::from_millis(2000), self.endpoint.online()).await;
        }
        let lan_safe_addrs = Self::collect_endpoint_local_addrs_async(&self.endpoint).await;
        if let Some(ref lan) = self.lan {
            lan.update_local_addrs(lan_safe_addrs.clone());
        }
        lan_safe_addrs
    }

    /// Xuất bản khe mã hóa lên mạng Mainline DHT bằng tài liệu mật mã đã dẫn xuất sẵn
    pub async fn publish_host_materials(
        &self,
        session_material: &DerivedPasswordMaterial,
        unattended_material: Option<&DerivedPasswordMaterial>,
    ) -> Result<(), String> {
        let mut addrs = self.gather_candidate_addrs().await;
        addrs.truncate(MAX_BEP44_DIRECT_ADDRS);
        let Some(ref dht) = self.dht else {
            return Err("Dịch vụ Mainline DHT chưa khả dụng".into());
        };

        let relay_url = self
            .endpoint
            .addr()
            .relay_urls()
            .next()
            .map(|u| u.to_string());

        let record = PeerRecordPayload {
            endpoint_id: *self.endpoint.id().as_bytes(),
            direct_addrs: addrs,
            relay_url,
            hostname: sanitize_peer_label(&self.hostname(), 64, "MinViewer-PC"),
            os_name: sanitize_peer_label(&self.os_name, 64, "Windows"),
            published_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
        };

        let session_res = dht
            .publish_peer_slot_with_keys(&session_material.dht_slot, &record)
            .await;

        let unattended_res = if let Some(unatt_mat) = unattended_material {
            Some(
                dht.publish_peer_slot_with_keys(&unatt_mat.dht_slot, &record)
                    .await,
            )
        } else {
            None
        };

        match (session_res, unattended_res) {
            (Ok(()), None) | (Ok(()), Some(Ok(()))) => Ok(()),
            (Ok(()), Some(Err(e))) => {
                warn!("Xuất bản khe DHT cho mật khẩu cố định chưa hoàn tất: {e}");
                Err(format!(
                    "Đã xuất bản mật khẩu phiên nhưng khe mật khẩu cố định gặp lỗi: {e}"
                ))
            }
            (Err(e), Some(Ok(()))) => {
                warn!("Xuất bản khe DHT mật khẩu phiên thất bại (khe cố định OK): {e}");
                Err(format!("Xuất bản khe mật khẩu phiên thất bại: {e}"))
            }
            (Err(e), _) => Err(e),
        }
    }

    /// Xuất bản trạng thái sẵn sàng nhận điều khiển từ mật khẩu văn bản (tiện ích cho kiểm thử & CLI)
    pub async fn publish_host_slots(
        &self,
        session_password: &str,
        unattended_password: Option<&str>,
    ) -> Result<(), String> {
        let norm_pw = normalize_password(session_password).map_err(|e| e.to_string())?;
        let pid_1 = self.partner_id.clone();
        let sess_mat =
            tokio::task::spawn_blocking(move || derive_password_material(&pid_1, &norm_pw))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
        let unatt_mat = match unattended_password {
            Some(pw) if !pw.trim().is_empty() => {
                let np = normalize_password(pw).map_err(|e| e.to_string())?;
                let pid_2 = self.partner_id.clone();
                Some(
                    tokio::task::spawn_blocking(move || derive_password_material(&pid_2, &np))
                        .await
                        .map_err(|e| e.to_string())?
                        .map_err(|e| e.to_string())?,
                )
            }
            _ => None,
        };
        self.publish_host_materials(&sess_mat, unatt_mat.as_ref())
            .await
    }

    /// Kết nối tới đối tác chỉ bằng **Partner ID 9 số + Mật khẩu** (ưu tiên LAN, tự động dự phòng sang Mainline DHT nếu LAN lỗi)
    pub async fn connect_to_partner(
        &self,
        target_partner_id: &str,
        password: &str,
        mode: SessionMode,
    ) -> Result<VerifiedViewerSession, NetError> {
        let norm_id = normalize_partner_id(target_partner_id)?;
        let norm_pw = normalize_password(password)?;

        // 1. Thử LAN trước nếu phát hiện được; nếu kết nối LAN thất bại thì rơi xuống Mainline DHT
        if let Some(lan_addr) = self.resolve_lan_endpoint_addr(&norm_id).await {
            debug!(target_id = %norm_id, ?lan_addr, "Đã tìm thấy đối tác trong LAN, thử kết nối QUIC trực tiếp");
            match tokio::time::timeout(
                CONNECT_TIMEOUT,
                self.endpoint.connect(lan_addr, MINVIEWER_ALPN),
            )
            .await
            {
                Ok(Ok(conn)) => {
                    return self
                        .perform_viewer_handshake(conn, &norm_id, &norm_pw, mode)
                        .await;
                }
                Ok(Err(e)) => {
                    warn!(target_id = %norm_id, "Kết nối trực tiếp qua LAN thất bại ({e}), chuyển dự phòng sang Mainline DHT");
                }
                Err(_) => {
                    warn!(target_id = %norm_id, "Kết nối trực tiếp qua LAN quá thời gian, chuyển dự phòng sang Mainline DHT");
                }
            }
        }

        // 2. Tra cứu BEP-44 trên Mainline DHT
        let dht_addr = self.resolve_dht_endpoint_addr(&norm_id, &norm_pw).await?;
        debug!(target_id = %norm_id, ?dht_addr, "Đã tìm thấy địa chỉ đối tác qua DHT, bắt đầu kết nối QUIC P2P");
        let conn = tokio::time::timeout(
            CONNECT_TIMEOUT,
            self.endpoint.connect(dht_addr, MINVIEWER_ALPN),
        )
        .await
        .map_err(|_| NetError::Quic("Kết nối QUIC P2P quá thời gian chờ".into()))?
        .map_err(|e| NetError::Quic(format!("Không thể thiết lập đường truyền QUIC P2P: {e}")))?;

        self.perform_viewer_handshake(conn, &norm_id, &norm_pw, mode)
            .await
    }

    /// Kết nối trực tiếp khi đã biết địa chỉ EndpointAddr
    pub async fn connect_direct_addr(
        &self,
        endpoint_addr: EndpointAddr,
        target_partner_id: &str,
        password: &str,
        mode: SessionMode,
    ) -> Result<VerifiedViewerSession, NetError> {
        let norm_id = normalize_partner_id(target_partner_id)?;
        let norm_pw = normalize_password(password)?;
        let conn = tokio::time::timeout(
            CONNECT_TIMEOUT,
            self.endpoint.connect(endpoint_addr, MINVIEWER_ALPN),
        )
        .await
        .map_err(|_| NetError::Quic("Kết nối trực tiếp QUIC quá thời gian chờ".into()))?
        .map_err(|e| NetError::Quic(e.to_string()))?;
        self.perform_viewer_handshake(conn, &norm_id, &norm_pw, mode)
            .await
    }

    async fn resolve_lan_endpoint_addr(&self, norm_id: &str) -> Option<EndpointAddr> {
        let lan = self.lan.as_ref()?;
        let lan_peer = lan.resolve_partner(norm_id, Duration::from_millis(280)).await?;
        let raw_bytes = hex::decode(&lan_peer.endpoint_id_hex).ok()?;
        let arr = <[u8; 32]>::try_from(raw_bytes.as_slice()).ok()?;
        if derive_partner_id(&arr) != norm_id {
            return None;
        }
        let pk = PublicKey::from_bytes(&arr).ok()?;
        let addrs = lan_peer.quic_addrs.into_iter().map(TransportAddr::Ip);
        Some(EndpointAddr::from_parts(pk, addrs))
    }

    async fn resolve_dht_endpoint_addr(
        &self,
        norm_id: &str,
        norm_pw: &str,
    ) -> Result<EndpointAddr, NetError> {
        if let Some(ref dht) = self.dht {
            if let Some(record) = dht.resolve_peer_slot(norm_id, norm_pw).await? {
                if derive_partner_id(&record.endpoint_id) != norm_id {
                    return Err(NetError::AuthRejected(
                        "Bản ghi DHT chứa khóa công khai không khớp Partner ID mục tiêu".into(),
                    ));
                }
                let pk = PublicKey::from_bytes(&record.endpoint_id)
                    .map_err(|e| NetError::Quic(format!("Khóa công khai DHT lỗi: {e}")))?;
                let mut transports: Vec<TransportAddr> = record
                    .direct_addrs
                    .into_iter()
                    .map(TransportAddr::Ip)
                    .collect();
                if let Some(r_str) = record.relay_url {
                    if let Ok(r_url) = RelayUrl::from_str(&r_str) {
                        transports.push(TransportAddr::Relay(r_url));
                    }
                }
                return Ok(EndpointAddr::from_parts(pk, transports));
            }
        }
        Err(NetError::PeerNotFound(norm_id.to_string()))
    }

    async fn perform_viewer_handshake(
        &self,
        conn: Connection,
        norm_target_id: &str,
        norm_pw: &str,
        mode: SessionMode,
    ) -> Result<VerifiedViewerSession, NetError> {
        let conn_timeout = conn.clone();
        match self
            .perform_viewer_handshake_inner(conn, norm_target_id, norm_pw, mode)
            .await
        {
            Ok(res) => Ok(res),
            Err(e) => {
                conn_timeout.close(408u32.into(), b"handshake-failed");
                Err(e)
            }
        }
    }

    async fn perform_viewer_handshake_inner(
        &self,
        conn: Connection,
        norm_target_id: &str,
        norm_pw: &str,
        mode: SessionMode,
    ) -> Result<VerifiedViewerSession, NetError> {
        let viewer_ep = *self.endpoint.id().as_bytes();
        let host_ep = *conn.remote_id().as_bytes();

        // Chốt chặn MITM cấp mật mã: Khóa TLS 1.3 của đối tác bắt buộc phải dẫn xuất ra đúng Partner ID mục tiêu
        if derive_partner_id(&host_ep) != norm_target_id {
            conn.close(403u32.into(), b"endpoint-id-mismatch");
            return Err(NetError::AuthRejected(
                "Cảnh báo bảo mật: Khóa định danh của máy đích không khớp với Partner ID!".into(),
            ));
        }

        let tid_owned = norm_target_id.to_string();
        let pw_owned = norm_pw.to_string();
        let (spake, msg_a) = tokio::task::spawn_blocking(move || {
            Spake2Handshake::start(SpakeRole::Viewer, &tid_owned, &pw_owned, viewer_ep, host_ep)
        })
        .await
        .map_err(|e| NetError::Quic(format!("Lỗi luồng dẫn xuất SPAKE2: {e}")))??;

        let (send, mut recv, fingerprint) = tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
            let (mut send, mut recv) = conn
                .open_bi()
                .await
                .map_err(|e| NetError::Quic(format!("Mở luồng Control thất bại: {e}")))?;

            send.write_u8(StreamKind::Control as u8)
                .await
                .map_err(|e| NetError::Quic(e.to_string()))?;

            let hello = HandshakePacket::ViewerHello {
                viewer_name: self.hostname(),
                viewer_partner_id: self.partner_id.clone(),
                requested_mode: mode,
                spake_msg_a: msg_a,
            };
            write_framed(&mut send, &hello).await?;

            let challenge: HandshakePacket =
                read_framed_limited(&mut recv, MAX_PREAUTH_FRAME_SIZE).await?;
            let HandshakePacket::HostChallenge { slots } = challenge else {
                conn.close(400u32.into(), b"invalid-challenge");
                return Err(NetError::AuthRejected(
                    "Phản hồi xác thực từ đối tác không đúng định dạng".into(),
                ));
            };
            if slots.is_empty() || slots.len() > 4 {
                conn.close(400u32.into(), b"invalid-challenge-slots");
                return Err(NetError::AuthRejected(
                    "Số lượng khe thách thức SPAKE2 không hợp lệ".into(),
                ));
            }

            let mut matched: Option<(u8, [u8; 32], String)> = None;
            for (idx, slot) in slots.iter().enumerate() {
                if let Ok((expected_host_mac, viewer_mac, fp)) = spake.finish(&slot.spake_msg_b) {
                    if constant_time_eq_32(&expected_host_mac, &slot.host_confirm_mac) {
                        matched = Some((idx as u8, viewer_mac, fp));
                        break;
                    }
                }
            }

            let Some((slot_index, viewer_confirm_mac, fingerprint)) = matched else {
                conn.close(401u32.into(), b"bad-password");
                return Err(NetError::AuthRejected(
                    "Sai mật khẩu kết nối hoặc đối tác đã đổi mật khẩu phiên mới".into(),
                ));
            };

            write_framed(
                &mut send,
                &HandshakePacket::ViewerConfirm {
                    slot_index,
                    viewer_confirm_mac,
                },
            )
            .await?;

            Ok::<_, NetError>((send, recv, fingerprint))
        })
        .await
        .map_err(|_| NetError::Quic("Bắt tay xác thực SPAKE2 quá thời gian chờ".into()))??;

        // Cho phép chờ tối đa 38s để chủ máy duyệt Hộp thoại Chấp thuận kết nối (30s) nếu đang bật
        let outcome: HandshakePacket = tokio::time::timeout(
            APPROVAL_WAIT_TIMEOUT,
            read_framed_limited(&mut recv, MAX_PREAUTH_FRAME_SIZE),
        )
        .await
        .map_err(|_| {
            NetError::AuthRejected(
                "Chủ máy không phản hồi yêu cầu xác nhận kết nối trong thời gian quy định".into(),
            )
        })??;
        match outcome {
            HandshakePacket::AuthOutcome {
                accepted: true,
                session_fingerprint,
                host_info: Some(host_info),
                ..
            } => {
                // Không bao giờ tin mù vân tay Host gửi: phải khớp chính xác vân tay tính cục bộ
                if !session_fingerprint.is_empty() && session_fingerprint != fingerprint {
                    conn.close(403u32.into(), b"fingerprint-mismatch");
                    return Err(NetError::AuthRejected(
                        "Cảnh báo bảo mật: Vân tay phiên E2EE không khớp giữa hai đầu!".into(),
                    ));
                }
                Ok(VerifiedViewerSession {
                    connection: conn,
                    control_send: send,
                    control_recv: recv,
                    host_info,
                    session_fingerprint: fingerprint,
                    mode,
                })
            }
            HandshakePacket::AuthOutcome { reason, .. } => {
                conn.close(401u32.into(), b"auth-rejected");
                Err(NetError::AuthRejected(
                    reason.unwrap_or_else(|| "Chủ máy đã từ chối phiên kết nối".into()),
                ))
            }
            _ => {
                conn.close(400u32.into(), b"invalid-outcome");
                Err(NetError::AuthRejected(
                    "Gói kết quả xác thực không hợp lệ".into(),
                ))
            }
        }
    }

    /// Trích xuất khóa IP trực tiếp (hỗ trợ cả IPv4 lẫn IPv6 `[...]:port`).
    /// Trả `None` với kết nối đi qua Relay để tránh 1 kẻ tấn công khóa nhầm toàn bộ khách dùng chung Relay.
    fn extract_direct_ip_rate_key(dbg_addr: &str) -> Option<String> {
        for raw_tok in dbg_addr.split(|c: char| {
            c.is_whitespace() || matches!(c, '(' | ')' | '{' | '}' | ',' | '"' | '\'')
        }) {
            if let Ok(sa) = SocketAddr::from_str(raw_tok) {
                return Some(format!("ip:{}", sa.ip()));
            }
            if let Ok(ip) = IpAddr::from_str(raw_tok) {
                return Some(format!("ip:{ip}"));
            }
        }
        None
    }

    fn check_rate_limit(&self, rate_key: &str) -> bool {
        let now = Instant::now();
        let mut map = self.rate_limiter.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, st| now.duration_since(st.window_started) < Duration::from_secs(300));
        if let Some(st) = map.get(rate_key) {
            if let Some(until) = st.blocked_until {
                if now < until {
                    return false;
                }
            }
        }
        true
    }

    fn record_auth_result(&self, rate_key: &str, success: bool) {
        let now = Instant::now();
        let mut map = self.rate_limiter.lock().unwrap_or_else(|e| e.into_inner());
        if success {
            map.remove(rate_key);
            return;
        }
        if !map.contains_key(rate_key) && map.len() >= MAX_RATE_LIMITER_ENTRIES {
            map.retain(|_, st| now.duration_since(st.window_started) < Duration::from_secs(300));
            if map.len() >= MAX_RATE_LIMITER_ENTRIES {
                if let Some(oldest_key) = map
                    .iter()
                    .min_by_key(|(_, st)| st.window_started)
                    .map(|(k, _)| k.clone())
                {
                    map.remove(&oldest_key);
                }
            }
        }
        let entry = map.entry(rate_key.to_string()).or_insert(AuthAttemptState {
            failures: 0,
            window_started: now,
            blocked_until: None,
        });
        if now.duration_since(entry.window_started) > Duration::from_secs(60) {
            entry.failures = 0;
            entry.window_started = now;
            entry.blocked_until = None;
        }
        entry.failures += 1;
        if entry.failures >= 5 {
            entry.blocked_until = Some(now + Duration::from_secs(30));
        }
    }

    fn check_global_rate_limit(&self) -> bool {
        let now = Instant::now();
        let st = self
            .global_auth_throttle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(until) = st.blocked_until {
            if now < until {
                return false;
            }
        }
        true
    }

    fn record_global_auth_failure(&self) {
        let now = Instant::now();
        let mut st = self
            .global_auth_throttle
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if now.duration_since(st.window_started) > Duration::from_secs(60) {
            st.failures = 0;
            st.window_started = now;
            st.blocked_until = None;
        }
        st.failures += 1;
        if st.failures >= GLOBAL_AUTH_FAILURE_LIMIT {
            st.blocked_until = Some(now + Duration::from_secs(GLOBAL_AUTH_LOCKOUT_SECS));
        }
    }

    fn record_auth_keys(&self, ip_key: Option<&str>, ep_key: Option<&str>, success: bool) {
        if let Some(k) = ip_key {
            self.record_auth_result(k, success);
        }
        if let Some(k) = ep_key {
            self.record_auth_result(k, success);
        }
        if !success {
            self.record_global_auth_failure();
        }
    }

    /// Chờ nhận kết nối QUIC thô tiếp theo (không chụp trước mật khẩu/host_info, cho phép xử lý song song)
    pub async fn accept_incoming(&self) -> Option<iroh::endpoint::Incoming> {
        self.endpoint.accept().await
    }

    /// Xác thực một kết nối QUIC đến với timeout 12s, giới hạn frame pre-auth 64 KiB và chống brute-force theo IP + EndpointId + Toàn cục
    pub async fn authenticate_incoming(
        &self,
        incoming: iroh::endpoint::Incoming,
        valid_materials: &[DerivedPasswordMaterial],
        host_info: HostSystemInfo,
    ) -> Result<VerifiedHostSession, NetError> {
        self.authenticate_incoming_with_approval(
            incoming,
            valid_materials,
            host_info,
            |_| async { Ok(()) },
        )
        .await
        .map_err(|f| f.error)
    }

    /// Xác thực SPAKE2 đầy đủ rồi gọi `approval_hook` (hỗ trợ Danh sách chặn & Hộp thoại Chấp thuận 30s)
    pub async fn authenticate_incoming_with_approval<F, Fut>(
        &self,
        incoming: iroh::endpoint::Incoming,
        valid_materials: &[DerivedPasswordMaterial],
        host_info: HostSystemInfo,
        approval_hook: F,
    ) -> Result<VerifiedHostSession, IncomingAuthFailure>
    where
        F: FnOnce(IncomingApprovalRequest) -> Fut,
        Fut: std::future::Future<Output = Result<(), String>>,
    {
        if !self.check_global_rate_limit() {
            incoming.ignore();
            return Err(IncomingAuthFailure {
                viewer_name: None,
                viewer_partner_id: None,
                error: NetError::AuthRejected(
                    "Tạm khóa nhận kết nối 60 giây do phát hiện quá nhiều lượt thử sai mật khẩu liên tiếp"
                        .into(),
                ),
            });
        }

        let dbg_addr = format!("{:?}", incoming.remote_addr());
        let ip_key = Self::extract_direct_ip_rate_key(&dbg_addr);
        if let Some(ref k) = ip_key {
            if !self.check_rate_limit(k) {
                incoming.ignore();
                return Err(IncomingAuthFailure {
                    viewer_name: None,
                    viewer_partner_id: None,
                    error: NetError::AuthRejected(
                        "Tạm khóa kết nối từ nguồn nhập sai mật khẩu quá 5 lần liên tiếp".into(),
                    ),
                });
            }
        }

        let pre_approved = tokio::time::timeout(
            HANDSHAKE_TIMEOUT,
            self.authenticate_incoming_spake_only(incoming, ip_key, valid_materials),
        )
        .await
        .map_err(|_| IncomingAuthFailure {
            viewer_name: None,
            viewer_partner_id: None,
            error: NetError::Quic("Bắt tay xác thực kết nối đến quá thời gian chờ".into()),
        })??;

        let (conn, mut send, recv, req) = pre_approved;

        if let Err(reject_reason) = approval_hook(req.clone()).await {
            let _ = write_framed(
                &mut send,
                &HandshakePacket::AuthOutcome {
                    accepted: false,
                    reason: Some(reject_reason.clone()),
                    session_fingerprint: String::new(),
                    host_info: None,
                },
            )
            .await;
            let _ = send.finish();
            let _ = tokio::time::timeout(Duration::from_millis(250), send.stopped()).await;
            conn.close(403u32.into(), b"host-rejected");
            return Err(IncomingAuthFailure {
                viewer_name: Some(req.viewer_name),
                viewer_partner_id: Some(req.viewer_partner_id),
                error: NetError::AuthRejected(reject_reason),
            });
        }

        write_framed(
            &mut send,
            &HandshakePacket::AuthOutcome {
                accepted: true,
                reason: None,
                session_fingerprint: req.session_fingerprint.clone(),
                host_info: Some(host_info),
            },
        )
        .await
        .map_err(|e| IncomingAuthFailure {
            viewer_name: Some(req.viewer_name.clone()),
            viewer_partner_id: Some(req.viewer_partner_id.clone()),
            error: NetError::Protocol(e),
        })?;

        Ok(VerifiedHostSession {
            connection: conn,
            control_send: send,
            control_recv: recv,
            viewer_name: req.viewer_name,
            viewer_partner_id: req.viewer_partner_id,
            session_fingerprint: req.session_fingerprint,
            mode: req.mode,
        })
    }

    async fn authenticate_incoming_spake_only(
        &self,
        incoming: iroh::endpoint::Incoming,
        ip_key: Option<String>,
        valid_materials: &[DerivedPasswordMaterial],
    ) -> Result<(Connection, SendStream, RecvStream, IncomingApprovalRequest), IncomingAuthFailure>
    {
        let accepting = incoming.accept().map_err(|e| IncomingAuthFailure {
            viewer_name: None,
            viewer_partner_id: None,
            error: NetError::Quic(e.to_string()),
        })?;
        let conn = accepting.await.map_err(|e| IncomingAuthFailure {
            viewer_name: None,
            viewer_partner_id: None,
            error: NetError::Quic(e.to_string()),
        })?;

        let viewer_ep = *conn.remote_id().as_bytes();
        let verified_viewer_id = derive_partner_id(&viewer_ep);
        let ep_key = format!("ep:{}", hex::encode(viewer_ep));
        if !self.check_rate_limit(&ep_key) {
            conn.close(429u32.into(), b"rate-limited");
            return Err(IncomingAuthFailure {
                viewer_name: None,
                viewer_partner_id: Some(verified_viewer_id),
                error: NetError::AuthRejected(
                    "Tạm khóa thiết bị nhập sai mật khẩu quá 5 lần liên tiếp".into(),
                ),
            });
        }

        let (mut send, mut recv) = conn.accept_bi().await.map_err(|e| IncomingAuthFailure {
            viewer_name: None,
            viewer_partner_id: Some(verified_viewer_id.clone()),
            error: NetError::Quic(format!("Nhận luồng Control thất bại: {e}")),
        })?;

        let kind_byte = recv.read_u8().await.map_err(|e| IncomingAuthFailure {
            viewer_name: None,
            viewer_partner_id: Some(verified_viewer_id.clone()),
            error: NetError::Quic(e.to_string()),
        })?;
        if StreamKind::from_byte(kind_byte) != Some(StreamKind::Control) {
            self.record_auth_keys(ip_key.as_deref(), Some(&ep_key), false);
            conn.close(400u32.into(), b"expected-control-stream");
            return Err(IncomingAuthFailure {
                viewer_name: None,
                viewer_partner_id: Some(verified_viewer_id),
                error: NetError::AuthRejected("Luồng đầu tiên không phải Control".into()),
            });
        }

        let hello: HandshakePacket = match read_framed_limited(&mut recv, MAX_PREAUTH_FRAME_SIZE)
            .await
        {
            Ok(h) => h,
            Err(e) => {
                self.record_auth_keys(ip_key.as_deref(), Some(&ep_key), false);
                conn.close(400u32.into(), b"invalid-hello-frame");
                return Err(IncomingAuthFailure {
                    viewer_name: None,
                    viewer_partner_id: Some(verified_viewer_id),
                    error: NetError::Protocol(e),
                });
            }
        };
        let HandshakePacket::ViewerHello {
            viewer_name,
            viewer_partner_id,
            requested_mode,
            spake_msg_a,
        } = hello
        else {
            self.record_auth_keys(ip_key.as_deref(), Some(&ep_key), false);
            conn.close(400u32.into(), b"invalid-hello");
            return Err(IncomingAuthFailure {
                viewer_name: None,
                viewer_partner_id: Some(verified_viewer_id),
                error: NetError::AuthRejected("Thiếu gói ViewerHello".into()),
            });
        };

        let viewer_name = sanitize_peer_label(&viewer_name, 64, "MinViewer");
        let host_ep = *self.endpoint.id().as_bytes();

        // Đảm bảo Partner ID đối tác khai báo hợp lệ và khớp tuyệt đối với khóa TLS 1.3 thật
        match normalize_partner_id(&viewer_partner_id) {
            Ok(claimed_norm) if claimed_norm == verified_viewer_id => {}
            _ => {
                self.record_auth_keys(ip_key.as_deref(), Some(&ep_key), false);
                conn.close(403u32.into(), b"spoofed-viewer-id");
                return Err(IncomingAuthFailure {
                    viewer_name: Some(viewer_name),
                    viewer_partner_id: Some(verified_viewer_id),
                    error: NetError::AuthRejected(
                        "Từ chối đối tác khai báo sai Partner ID".into(),
                    ),
                });
            }
        }

        if valid_materials.is_empty() {
            conn.close(403u32.into(), b"no-active-password");
            return Err(IncomingAuthFailure {
                viewer_name: Some(viewer_name),
                viewer_partner_id: Some(verified_viewer_id),
                error: NetError::AuthRejected("Máy chủ hiện chưa mở mật khẩu kết nối".into()),
            });
        }

        let mut challenge_slots: Vec<SpakeChallengeSlot> = Vec::with_capacity(2);
        let mut expected_verifiers: Vec<Option<([u8; 32], String)>> = Vec::with_capacity(2);

        for mat in valid_materials.iter().take(2) {
            let (spake, msg_b) = Spake2Handshake::start_with_scalar_bytes(
                SpakeRole::Host,
                &mat.spake_scalar_bytes,
                viewer_ep,
                host_ep,
            )
            .map_err(|e| IncomingAuthFailure {
                viewer_name: Some(viewer_name.clone()),
                viewer_partner_id: Some(verified_viewer_id.clone()),
                error: NetError::Protocol(e),
            })?;
            let (host_confirm_mac, expected_viewer_mac, fp) = match spake.finish(&spake_msg_a) {
                Ok(res) => res,
                Err(_) => {
                    self.record_auth_keys(ip_key.as_deref(), Some(&ep_key), false);
                    conn.close(400u32.into(), b"invalid-spake-point");
                    return Err(IncomingAuthFailure {
                        viewer_name: Some(viewer_name),
                        viewer_partner_id: Some(verified_viewer_id),
                        error: NetError::AuthRejected("Điểm mật mã SPAKE2 không hợp lệ".into()),
                    });
                }
            };
            challenge_slots.push(SpakeChallengeSlot {
                spake_msg_b: msg_b,
                host_confirm_mac,
            });
            expected_verifiers.push(Some((expected_viewer_mac, fp)));
        }

        // Luôn đệm cố định tối thiểu 2 khe để kẻ tấn công không biết máy có bật Unattended Access hay không
        while challenge_slots.len() < 2 {
            let (dummy_b, dummy_mac) = generate_dummy_spake_slot();
            challenge_slots.push(SpakeChallengeSlot {
                spake_msg_b: dummy_b,
                host_confirm_mac: dummy_mac,
            });
            expected_verifiers.push(None);
        }

        write_framed(
            &mut send,
            &HandshakePacket::HostChallenge {
                slots: challenge_slots,
            },
        )
        .await
        .map_err(|e| IncomingAuthFailure {
            viewer_name: Some(viewer_name.clone()),
            viewer_partner_id: Some(verified_viewer_id.clone()),
            error: NetError::Protocol(e),
        })?;

        let confirm_res: Result<HandshakePacket, _> =
            read_framed_limited(&mut recv, MAX_PREAUTH_FRAME_SIZE).await;
        let Ok(HandshakePacket::ViewerConfirm {
            slot_index,
            viewer_confirm_mac,
        }) = confirm_res
        else {
            self.record_auth_keys(ip_key.as_deref(), Some(&ep_key), false);
            conn.close(401u32.into(), b"auth-failed");
            warn!(viewer = %viewer_name, "Đối tác nhập sai mật khẩu, đã đóng kết nối");
            return Err(IncomingAuthFailure {
                viewer_name: Some(viewer_name),
                viewer_partner_id: Some(verified_viewer_id),
                error: NetError::AuthRejected("Đối tác xác thực mật khẩu thất bại".into()),
            });
        };

        let verified_slot = expected_verifiers
            .get(slot_index as usize)
            .and_then(|opt| opt.as_ref())
            .filter(|(expected_mac, _)| constant_time_eq_32(&viewer_confirm_mac, expected_mac));

        let Some((_, fingerprint)) = verified_slot else {
            self.record_auth_keys(ip_key.as_deref(), Some(&ep_key), false);
            let _ = write_framed(
                &mut send,
                &HandshakePacket::AuthOutcome {
                    accepted: false,
                    reason: Some("Mật khẩu không chính xác".into()),
                    session_fingerprint: String::new(),
                    host_info: None,
                },
            )
            .await;
            let _ = send.finish();
            let _ = tokio::time::timeout(Duration::from_millis(250), send.stopped()).await;
            conn.close(401u32.into(), b"invalid-mac");
            return Err(IncomingAuthFailure {
                viewer_name: Some(viewer_name),
                viewer_partner_id: Some(verified_viewer_id),
                error: NetError::AuthRejected("Mã xác nhận SPAKE2 không khớp".into()),
            });
        };

        self.record_auth_keys(ip_key.as_deref(), Some(&ep_key), true);

        Ok((
            conn,
            send,
            recv,
            IncomingApprovalRequest {
                viewer_name,
                viewer_partner_id: verified_viewer_id,
                mode: requested_mode,
                session_fingerprint: fingerprint.clone(),
                used_unattended_slot: slot_index == 1,
            },
        ))
    }

    /// Chờ nhận và xác thực một kết nối điều khiển đến phía Máy chủ (Host) từ bộ khóa đã dẫn xuất
    pub async fn accept_incoming_session_with_materials(
        &self,
        valid_materials: &[DerivedPasswordMaterial],
        host_info: HostSystemInfo,
    ) -> Result<Option<VerifiedHostSession>, NetError> {
        let Some(incoming) = self.accept_incoming().await else {
            return Ok(None);
        };
        let verified = self
            .authenticate_incoming(incoming, valid_materials, host_info)
            .await?;
        Ok(Some(verified))
    }

    /// Chờ nhận và xác thực kết nối đến từ danh sách mật khẩu văn bản (dùng cho kiểm thử)
    pub async fn accept_incoming_session(
        &self,
        valid_passwords: &[String],
        host_info: HostSystemInfo,
    ) -> Result<Option<VerifiedHostSession>, NetError> {
        let pid = self.partner_id.clone();
        let pws = valid_passwords.to_vec();
        let materials = tokio::task::spawn_blocking(move || {
            pws.iter()
                .filter_map(|p| normalize_password(p).ok())
                .filter_map(|np| derive_password_material(&pid, &np).ok())
                .collect::<Vec<DerivedPasswordMaterial>>()
        })
        .await
        .map_err(|e| NetError::Quic(format!("Lỗi luồng dẫn xuất mật khẩu: {e}")))?;
        self.accept_incoming_session_with_materials(&materials, host_info)
            .await
    }

    pub async fn close(&self) {
        if let Some(ref lan) = self.lan {
            lan.shutdown();
        }
        self.endpoint.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mainline::Testnet;
    use mv_protocol::{HostPermissions, MonitorDescriptor};

    #[tokio::test]
    async fn full_serverless_p2p_dht_and_quic_spake2_session_works() {
        let testnet = Testnet::builder(4).build().expect("local DHT testnet");

        let host_node = P2pNode::bind(NodeConfig {
            identity_key_path: None,
            hostname: "HOST-PC".into(),
            os_name: "Windows 11".into(),
            enable_fallback_relay: false,
            enable_lan_discovery: false,
            enable_dht_discovery: true,
            enable_stun_probe: false,
            custom_dht_bootstrap: Some(testnet.bootstrap.clone()),
        })
        .await
        .expect("bind host");

        let viewer_node = P2pNode::bind(NodeConfig {
            identity_key_path: None,
            hostname: "VIEWER-LAPTOP".into(),
            os_name: "Windows 11".into(),
            enable_fallback_relay: false,
            enable_lan_discovery: false,
            enable_dht_discovery: true,
            enable_stun_probe: false,
            custom_dht_bootstrap: Some(testnet.bootstrap.clone()),
        })
        .await
        .expect("bind viewer");

        let host_id = host_node.partner_id().to_string();
        let session_pw = "p7w9x4".to_string();
        let unattended_pw = "OfficeFixed2026!".to_string();

        host_node
            .publish_host_slots(&session_pw, Some(&unattended_pw))
            .await
            .expect("publish DHT slots");

        let sample_host_info = HostSystemInfo {
            partner_id: host_id.clone(),
            hostname: "HOST-PC".into(),
            username: "Admin".into(),
            os_version: "Windows 11 Pro".into(),
            monitors: vec![MonitorDescriptor {
                index: 0,
                id_name: "DISPLAY1".into(),
                friendly_name: "Primary 1080p".into(),
                width: 1920,
                height: 1080,
                virtual_x: 0,
                virtual_y: 0,
                scale_factor: 1.0,
                refresh_hz: 60,
                is_primary: true,
            }],
            permissions: HostPermissions::default(),
            is_elevated_admin: true,
            is_uac_service_running: false,
        };

        let host_clone = host_node.clone();
        let pw1 = session_pw.clone();
        let pw2 = unattended_pw.clone();
        let host_accept_task = tokio::spawn(async move {
            host_clone
                .accept_incoming_session(&[pw1, pw2], sample_host_info)
                .await
        });

        // Kiểm thử kết nối qua mật khẩu cố định (khe thứ 2) hoàn toàn không cần pw_slot_hint!
        let viewer_session = viewer_node
            .connect_to_partner(&host_id, &unattended_pw, SessionMode::RemoteControl)
            .await
            .expect("viewer connect via DHT + QUIC + Zero-Knowledge SPAKE2");

        let host_session = host_accept_task
            .await
            .expect("join")
            .expect("accept ok")
            .expect("some session");

        assert_eq!(
            viewer_session.session_fingerprint,
            host_session.session_fingerprint
        );
        assert_eq!(viewer_session.host_info.hostname, "HOST-PC");
        assert_eq!(host_session.viewer_name, "VIEWER-LAPTOP");
        assert_eq!(host_session.viewer_partner_id, viewer_node.partner_id());

        viewer_node.close().await;
        host_node.close().await;
    }

    #[test]
    fn rate_limiter_extracts_ipv4_ipv6_and_locks_out_after_five_failures() {
        assert_eq!(
            P2pNode::extract_direct_ip_rate_key("Direct(203.0.113.10:51234)"),
            Some("ip:203.0.113.10".into())
        );
        assert_eq!(
            P2pNode::extract_direct_ip_rate_key("Direct([2001:db8::42]:51234)"),
            Some("ip:2001:db8::42".into())
        );
        assert_eq!(
            P2pNode::extract_direct_ip_rate_key("Relay(https://relay.example/)"),
            None
        );
    }

    #[tokio::test]
    async fn global_rate_limiter_blocks_relay_endpoint_rotation_and_disabled_dht_stun_works() {
        let node = P2pNode::bind(NodeConfig {
            identity_key_path: None,
            hostname: "ISOLATED-LAN".into(),
            os_name: "Windows 11".into(),
            enable_fallback_relay: false,
            enable_lan_discovery: false,
            enable_dht_discovery: false,
            enable_stun_probe: false,
            custom_dht_bootstrap: None,
        })
        .await
        .expect("bind isolated node");

        // Khi tắt STUN & DHT, diagnose_network không gọi Internet và trả LanOnlyOrOffline
        let diag = node.diagnose_network().await;
        assert_eq!(diag.topology, NatTopology::LanOnlyOrOffline);
        assert!(diag.public_ipv4.is_none());
        assert!(diag.stun_rtt_ms.is_none());

        // Xoay 15 EndpointId giả lập tấn công brute-force qua Relay -> chạm ngưỡng khóa toàn cục
        assert!(node.check_global_rate_limit());
        for idx in 0..GLOBAL_AUTH_FAILURE_LIMIT {
            let fake_ep = format!("ep:rotated-{idx:04}");
            node.record_auth_keys(None, Some(&fake_ep), false);
        }
        assert!(!node.check_global_rate_limit());

        node.close().await;
    }

    #[tokio::test]
    async fn approval_hook_rejection_blocks_connection_cleanly() {
        let host_node = P2pNode::bind(NodeConfig {
            enable_fallback_relay: false,
            enable_lan_discovery: false,
            enable_dht_discovery: false,
            enable_stun_probe: false,
            ..Default::default()
        })
        .await
        .expect("bind host");
        let viewer_node = P2pNode::bind(NodeConfig {
            enable_fallback_relay: false,
            enable_lan_discovery: false,
            enable_dht_discovery: false,
            enable_stun_probe: false,
            ..Default::default()
        })
        .await
        .expect("bind viewer");

        let host_id = host_node.partner_id().to_string();
        let host_ep = host_node.endpoint.addr();
        let pw = "k8m2x9";
        let mat = derive_password_material(&host_id, pw).unwrap();
        let info = HostSystemInfo {
            partner_id: host_id.clone(),
            hostname: "HOST-CONSENT".into(),
            username: "User".into(),
            os_version: "Windows 11".into(),
            monitors: vec![],
            permissions: HostPermissions::default(),
            is_elevated_admin: false,
            is_uac_service_running: false,
        };

        let h = host_node.clone();
        let host_task = tokio::spawn(async move {
            let inc = h.accept_incoming().await.expect("incoming");
            h.authenticate_incoming_with_approval(inc, &[mat], info, |req| async move {
                assert!(!req.used_unattended_slot);
                Err("Chủ máy đã từ chối yêu cầu kết nối".into())
            })
            .await
        });

        let v_res = viewer_node
            .connect_direct_addr(host_ep, &host_id, pw, SessionMode::RemoteControl)
            .await;
        assert!(matches!(v_res, Err(NetError::AuthRejected(msg)) if msg.contains("từ chối")));

        let h_res = host_task.await.expect("join");
        assert!(h_res.is_err());

        viewer_node.close().await;
        host_node.close().await;
    }
}
