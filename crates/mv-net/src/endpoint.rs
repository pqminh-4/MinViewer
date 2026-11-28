use crate::{
    dht_slot::MainlineDhtDirectory,
    lan_mdns::LanDiscoveryService,
    nat_probe::{detect_local_ips, probe_network_diagnostics, NetworkDiagnostics},
    NetError,
};
use iroh::{
    endpoint::{presets, Connection, RecvStream, SendStream},
    Endpoint, EndpointAddr, EndpointId, PublicKey, RelayMode, RelayUrl, SecretKey, TransportAddr,
};
use mv_protocol::{
    constant_time_eq_32, derive_partner_id, derive_password_material, generate_dummy_spake_slot,
    normalize_partner_id, normalize_password, read_framed, write_framed, DerivedPasswordMaterial,
    HandshakePacket, HostSystemInfo, LanPeerAnnouncement, PeerRecordPayload, SessionMode,
    Spake2Handshake, SpakeChallengeSlot, SpakeRole, StreamKind, MINVIEWER_ALPN,
};
use rand::RngCore;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::{debug, info, warn};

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
            custom_dht_bootstrap: None,
        }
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
    lan: Option<LanDiscoveryService>,
    dht: Option<MainlineDhtDirectory>,
    rate_limiter: Arc<Mutex<HashMap<String, AuthAttemptState>>>,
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

        let initial_addrs = Self::collect_endpoint_local_addrs(&endpoint);

        let lan = if config.enable_lan_discovery {
            let ann = LanPeerAnnouncement {
                partner_id: partner_id.clone(),
                hostname: config.hostname.clone(),
                os_name: config.os_name.clone(),
                endpoint_id_hex: hex::encode(endpoint.id().as_bytes()),
                quic_addrs: initial_addrs,
                announced_unix_ms: 0,
                signature_hex: String::new(),
            };
            Some(LanDiscoveryService::start(secret_key, ann).await)
        } else {
            None
        };

        let dht = match &config.custom_dht_bootstrap {
            Some(boot) => MainlineDhtDirectory::with_bootstrap(boot).ok(),
            None => MainlineDhtDirectory::connect_global().ok(),
        };

        info!(
            partner_id = %partner_id,
            endpoint_id = %endpoint.id(),
            relay_coordination = config.enable_fallback_relay,
            "Khởi chạy thành công nút mạng MinViewer P2P"
        );

        Ok(Self {
            endpoint,
            partner_id,
            hostname: Arc::new(RwLock::new(config.hostname)),
            os_name: config.os_name,
            relay_enabled: config.enable_fallback_relay,
            lan,
            dht,
            rate_limiter: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Ghép toàn bộ giao diện mạng LAN/VPN thực tế của máy với đúng cổng UDP đang lắng nghe của `iroh::Endpoint`
    fn collect_endpoint_local_addrs(endpoint: &Endpoint) -> Vec<SocketAddr> {
        let mut addrs: Vec<SocketAddr> = endpoint.addr().ip_addrs().copied().collect();
        let bound_ports: Vec<u16> = endpoint
            .bound_sockets()
            .into_iter()
            .map(|s| s.port())
            .filter(|&p| p > 0)
            .collect();
        let (local_v4s, global_v6) = detect_local_ips();

        for &port in &bound_ports {
            for &ip in &local_v4s {
                let cand = SocketAddr::new(ip, port);
                if !addrs.contains(&cand) {
                    addrs.push(cand);
                }
            }
            if let Some(ip6) = global_v6 {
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
                    let arr: [u8; 32] = raw.try_into().expect("32 bytes");
                    return Ok(SecretKey::from_bytes(&arr));
                }
            }
        }
        let mut seed = [0u8; 32];
        rand::rng().fill_bytes(&mut seed);
        let sk = SecretKey::from_bytes(&seed);
        if let Some(p) = path {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(p, sk.to_bytes());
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
        self.hostname.read().expect("lock").clone()
    }

    /// Cập nhật nóng tên thiết bị trên cả nút P2P và dịch vụ quảng bá LAN
    pub fn set_hostname(&self, new_hostname: String) {
        let trimmed = new_hostname.trim();
        if trimmed.is_empty() {
            return;
        }
        *self.hostname.write().expect("lock") = trimmed.to_string();
        if let Some(ref lan) = self.lan {
            lan.update_hostname(trimmed.to_string());
        }
    }

    /// Lấy danh sách các thiết bị MinViewer đang trực tuyến trong cùng mạng LAN
    pub fn list_lan_peers(&self) -> Vec<LanPeerAnnouncement> {
        self.lan
            .as_ref()
            .map(|l| l.list_online_peers())
            .unwrap_or_default()
    }

    /// Thực hiện chẩn đoán loại NAT hiện tại
    pub async fn diagnose_network(&self) -> NetworkDiagnostics {
        probe_network_diagnostics().await
    }

    /// Thu thập danh sách địa chỉ thực tế từ `iroh::Endpoint` (tuyệt đối không chèn cổng chết từ socket STUN tạm)
    pub async fn gather_candidate_addrs(&self) -> Vec<SocketAddr> {
        if self.relay_enabled {
            let _ = tokio::time::timeout(Duration::from_millis(2000), self.endpoint.online()).await;
        }
        let lan_safe_addrs = Self::collect_endpoint_local_addrs(&self.endpoint);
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
        let addrs = self.gather_candidate_addrs().await;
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
            hostname: self.hostname(),
            os_name: self.os_name.clone(),
            published_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
        };

        dht.publish_peer_slot_with_keys(&session_material.dht_slot, &record)
            .await?;

        if let Some(unatt_mat) = unattended_material {
            if let Err(e) = dht
                .publish_peer_slot_with_keys(&unatt_mat.dht_slot, &record)
                .await
            {
                warn!("Xuất bản khe DHT cho mật khẩu cố định chưa hoàn tất: {e}");
                return Err(format!(
                    "Đã xuất bản mật khẩu phiên nhưng khe mật khẩu cố định gặp lỗi: {e}"
                ));
            }
        }
        Ok(())
    }

    /// Xuất bản trạng thái sẵn sàng nhận điều khiển từ mật khẩu văn bản (tiện ích cho kiểm thử & CLI)
    pub async fn publish_host_slots(
        &self,
        session_password: &str,
        unattended_password: Option<&str>,
    ) -> Result<(), String> {
        let norm_pw = normalize_password(session_password).map_err(|e| e.to_string())?;
        let sess_mat =
            derive_password_material(&self.partner_id, &norm_pw).map_err(|e| e.to_string())?;
        let unatt_mat = match unattended_password {
            Some(pw) if pw.trim().len() >= 6 => {
                let np = normalize_password(pw).map_err(|e| e.to_string())?;
                Some(derive_password_material(&self.partner_id, &np).map_err(|e| e.to_string())?)
            }
            _ => None,
        };
        self.publish_host_materials(&sess_mat, unatt_mat.as_ref())
            .await
    }

    /// Kết nối tới đối tác chỉ bằng **Partner ID 9 số + Mật khẩu**
    pub async fn connect_to_partner(
        &self,
        target_partner_id: &str,
        password: &str,
        mode: SessionMode,
    ) -> Result<VerifiedViewerSession, NetError> {
        let norm_id = normalize_partner_id(target_partner_id)?;
        let norm_pw = normalize_password(password)?;

        let endpoint_addr = self.resolve_endpoint_addr(&norm_id, &norm_pw).await?;

        debug!(target_id = %norm_id, ?endpoint_addr, "Đã tìm thấy địa chỉ đối tác, bắt đầu kết nối QUIC P2P");
        let conn = self
            .endpoint
            .connect(endpoint_addr, MINVIEWER_ALPN)
            .await
            .map_err(|e| {
                NetError::Quic(format!("Không thể thiết lập đường truyền QUIC P2P: {e}"))
            })?;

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
        let conn = self
            .endpoint
            .connect(endpoint_addr, MINVIEWER_ALPN)
            .await
            .map_err(|e| NetError::Quic(e.to_string()))?;
        self.perform_viewer_handshake(conn, &norm_id, &norm_pw, mode)
            .await
    }

    async fn resolve_endpoint_addr(
        &self,
        norm_id: &str,
        norm_pw: &str,
    ) -> Result<EndpointAddr, NetError> {
        // 1. Ưu tiên kiểm tra LAN có xác thực chữ ký & ràng buộc khóa công khai
        if let Some(ref lan) = self.lan {
            if let Some(lan_peer) = lan.resolve_partner(norm_id, Duration::from_millis(320)).await {
                if let Ok(raw_bytes) = hex::decode(&lan_peer.endpoint_id_hex) {
                    if let Ok(arr) = <[u8; 32]>::try_from(raw_bytes.as_slice()) {
                        if derive_partner_id(&arr) == norm_id {
                            if let Ok(pk) = PublicKey::from_bytes(&arr) {
                                let addrs = lan_peer.quic_addrs.into_iter().map(TransportAddr::Ip);
                                return Ok(EndpointAddr::from_parts(pk, addrs));
                            }
                        }
                    }
                }
            }
        }

        // 2. Tra cứu khe mã hóa BEP-44 trên mạng BitTorrent Mainline DHT xuyên Internet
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
        let viewer_ep = *self.endpoint.id().as_bytes();
        let host_ep = *conn.remote_id().as_bytes();

        // Chốt chặn MITM cấp mật mã: Khóa TLS 1.3 của đối tác bắt buộc phải dẫn xuất ra đúng Partner ID mục tiêu
        if derive_partner_id(&host_ep) != norm_target_id {
            conn.close(403u32.into(), b"endpoint-id-mismatch");
            return Err(NetError::AuthRejected(
                "Cảnh báo bảo mật: Khóa định danh của máy đích không khớp với Partner ID!".into(),
            ));
        }

        let (spake, msg_a) =
            Spake2Handshake::start(SpakeRole::Viewer, norm_target_id, norm_pw, viewer_ep, host_ep)?;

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

        let challenge: HandshakePacket = read_framed(&mut recv).await?;
        let HandshakePacket::HostChallenge { slots } = challenge else {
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

        let outcome: HandshakePacket = read_framed(&mut recv).await?;
        match outcome {
            HandshakePacket::AuthOutcome {
                accepted: true,
                session_fingerprint,
                host_info: Some(host_info),
                ..
            } => Ok(VerifiedViewerSession {
                connection: conn,
                control_send: send,
                control_recv: recv,
                host_info,
                session_fingerprint: if session_fingerprint.is_empty() {
                    fingerprint
                } else {
                    session_fingerprint
                },
                mode,
            }),
            HandshakePacket::AuthOutcome { reason, .. } => Err(NetError::AuthRejected(
                reason.unwrap_or_else(|| "Chủ máy đã từ chối phiên kết nối".into()),
            )),
            _ => Err(NetError::AuthRejected(
                "Gói kết quả xác thực không hợp lệ".into(),
            )),
        }
    }

    fn extract_rate_limit_key(incoming: &iroh::endpoint::Incoming) -> String {
        let dbg_addr = format!("{:?}", incoming.remote_addr());
        if let Some(ip) = dbg_addr
            .split(|c: char| !c.is_ascii_hexdigit() && c != '.' && c != ':')
            .filter_map(|tok| SocketAddr::from_str(tok).ok().map(|sa| sa.ip()))
            .next()
        {
            ip.to_string()
        } else {
            dbg_addr
        }
    }

    fn check_rate_limit(&self, rate_key: &str) -> bool {
        let now = Instant::now();
        let mut map = self.rate_limiter.lock().expect("lock");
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
        let mut map = self.rate_limiter.lock().expect("lock");
        if success {
            map.remove(rate_key);
            return;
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

    /// Chờ nhận và xác thực một kết nối điều khiển đến phía Máy chủ (Host) từ bộ khóa đã dẫn xuất
    pub async fn accept_incoming_session_with_materials(
        &self,
        valid_materials: &[DerivedPasswordMaterial],
        host_info: HostSystemInfo,
    ) -> Result<Option<VerifiedHostSession>, NetError> {
        let Some(incoming) = self.endpoint.accept().await else {
            return Ok(None);
        };
        let rate_key = Self::extract_rate_limit_key(&incoming);
        if !self.check_rate_limit(&rate_key) {
            incoming.ignore();
            return Err(NetError::AuthRejected(
                "Tạm khóa kết nối từ nguồn nhập sai mật khẩu quá 5 lần liên tiếp".into(),
            ));
        }

        let accepting = incoming
            .accept()
            .map_err(|e| NetError::Quic(e.to_string()))?;
        let conn = accepting
            .await
            .map_err(|e| NetError::Quic(e.to_string()))?;

        let (mut send, mut recv) = conn
            .accept_bi()
            .await
            .map_err(|e| NetError::Quic(format!("Nhận luồng Control thất bại: {e}")))?;

        let kind_byte = recv
            .read_u8()
            .await
            .map_err(|e| NetError::Quic(e.to_string()))?;
        if StreamKind::from_byte(kind_byte) != Some(StreamKind::Control) {
            conn.close(400u32.into(), b"expected-control-stream");
            return Err(NetError::AuthRejected(
                "Luồng đầu tiên không phải Control".into(),
            ));
        }

        let hello: HandshakePacket = read_framed(&mut recv).await?;
        let HandshakePacket::ViewerHello {
            viewer_name,
            viewer_partner_id,
            requested_mode,
            spake_msg_a,
        } = hello
        else {
            conn.close(400u32.into(), b"invalid-hello");
            return Err(NetError::AuthRejected("Thiếu gói ViewerHello".into()));
        };

        let viewer_ep = *conn.remote_id().as_bytes();
        let host_ep = *self.endpoint.id().as_bytes();

        // Đảm bảo Partner ID của người điều khiển trong Nhật ký bảo mật luôn khớp khóa TLS 1.3 thật
        let verified_viewer_id = derive_partner_id(&viewer_ep);
        if let Ok(claimed_norm) = normalize_partner_id(&viewer_partner_id) {
            if claimed_norm != verified_viewer_id {
                conn.close(403u32.into(), b"spoofed-viewer-id");
                return Err(NetError::AuthRejected(
                    "Từ chối đối tác khai báo sai Partner ID".into(),
                ));
            }
        }

        if valid_materials.is_empty() {
            conn.close(403u32.into(), b"no-active-password");
            return Err(NetError::AuthRejected(
                "Máy chủ hiện chưa mở mật khẩu kết nối".into(),
            ));
        }

        let mut challenge_slots: Vec<SpakeChallengeSlot> = Vec::with_capacity(2);
        let mut expected_verifiers: Vec<Option<([u8; 32], String)>> = Vec::with_capacity(2);

        for mat in valid_materials.iter().take(2) {
            let (spake, msg_b) = Spake2Handshake::start_with_scalar_bytes(
                SpakeRole::Host,
                &mat.spake_scalar_bytes,
                viewer_ep,
                host_ep,
            )?;
            let (host_confirm_mac, expected_viewer_mac, fp) = match spake.finish(&spake_msg_a) {
                Ok(res) => res,
                Err(_) => {
                    self.record_auth_result(&rate_key, false);
                    conn.close(400u32.into(), b"invalid-spake-point");
                    return Err(NetError::AuthRejected(
                        "Điểm mật mã SPAKE2 không hợp lệ".into(),
                    ));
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
        .await?;

        let confirm_res: Result<HandshakePacket, _> = read_framed(&mut recv).await;
        let Ok(HandshakePacket::ViewerConfirm {
            slot_index,
            viewer_confirm_mac,
        }) = confirm_res
        else {
            self.record_auth_result(&rate_key, false);
            conn.close(401u32.into(), b"auth-failed");
            warn!(viewer = %viewer_name, "Đối tác nhập sai mật khẩu, đã đóng kết nối");
            return Err(NetError::AuthRejected(
                "Đối tác xác thực mật khẩu thất bại".into(),
            ));
        };

        let verified_slot = expected_verifiers
            .get(slot_index as usize)
            .and_then(|opt| opt.as_ref())
            .filter(|(expected_mac, _)| constant_time_eq_32(&viewer_confirm_mac, expected_mac));

        let Some((_, fingerprint)) = verified_slot else {
            self.record_auth_result(&rate_key, false);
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
            conn.close(401u32.into(), b"invalid-mac");
            return Err(NetError::AuthRejected(
                "Mã xác nhận SPAKE2 không khớp".into(),
            ));
        };

        self.record_auth_result(&rate_key, true);
        let fingerprint = fingerprint.clone();

        write_framed(
            &mut send,
            &HandshakePacket::AuthOutcome {
                accepted: true,
                reason: None,
                session_fingerprint: fingerprint.clone(),
                host_info: Some(host_info),
            },
        )
        .await?;

        Ok(Some(VerifiedHostSession {
            connection: conn,
            control_send: send,
            control_recv: recv,
            viewer_name,
            viewer_partner_id: verified_viewer_id,
            session_fingerprint: fingerprint,
            mode: requested_mode,
        }))
    }

    /// Chờ nhận và xác thực kết nối đến từ danh sách mật khẩu văn bản (dùng cho kiểm thử)
    pub async fn accept_incoming_session(
        &self,
        valid_passwords: &[String],
        host_info: HostSystemInfo,
    ) -> Result<Option<VerifiedHostSession>, NetError> {
        let materials: Vec<DerivedPasswordMaterial> = valid_passwords
            .iter()
            .filter_map(|p| normalize_password(p).ok())
            .filter_map(|np| derive_password_material(&self.partner_id, &np).ok())
            .collect();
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
}
