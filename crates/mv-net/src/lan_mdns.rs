use iroh::{PublicKey, SecretKey, Signature};
use mv_protocol::{derive_partner_id, LanPeerAnnouncement};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;
use tokio::sync::watch;

/// Địa chỉ Multicast nội bộ dành riêng cho phát hiện thiết bị MinViewer trong LAN
pub const LAN_MULTICAST_IPV4: Ipv4Addr = Ipv4Addr::new(239, 255, 77, 88);
pub const LAN_DISCOVERY_PORT: u16 = 45888;
const PEER_TTL: Duration = Duration::from_secs(14);
const MAX_CACHED_LAN_PEERS: usize = 256;
const MAX_LAN_CLOCK_SKEW_MS: u64 = 90_000;
const MIN_QUERY_REPLY_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Serialize, Deserialize)]
enum LanWirePacket {
    Announce(LanPeerAnnouncement),
    Query { target_partner_id: Option<String> },
}

#[derive(Debug, Clone)]
struct CachedLanPeer {
    info: LanPeerAnnouncement,
    last_seen: Instant,
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Ký số bản ghi quảng bá LAN bằng khóa định danh Ed25519 của thiết bị
pub fn sign_lan_announcement(secret_key: &SecretKey, ann: &mut LanPeerAnnouncement) {
    ann.announced_unix_ms = now_unix_ms();
    let transcript = ann.signing_transcript();
    let sig = secret_key.sign(&transcript);
    ann.signature_hex = hex::encode(sig.to_bytes());
}

/// Xác thực chữ ký Ed25519, độ tươi thời gian (chống phát lại) và ràng buộc tất định `derive_partner_id(pubkey) == partner_id`
pub fn verify_lan_announcement(ann: &LanPeerAnnouncement) -> bool {
    // Chặn ký tự điều khiển / NUL gây mơ hồ transcript và giới hạn độ dài trường
    if ann.partner_id.len() != 9
        || ann.hostname.len() > 128
        || ann.os_name.len() > 128
        || ann.quic_addrs.is_empty()
        || ann.quic_addrs.len() > 16
        || ann.partner_id.bytes().any(|b| b == 0)
        || ann.hostname.chars().any(|c| c.is_control())
        || ann.os_name.chars().any(|c| c.is_control())
        || ann.quic_addrs.iter().any(|a| a.port() == 0 || a.ip().is_unspecified())
    {
        return false;
    }
    let now_ms = now_unix_ms();
    if ann.announced_unix_ms.abs_diff(now_ms) > MAX_LAN_CLOCK_SKEW_MS {
        return false;
    }
    let Ok(pk_bytes) = hex::decode(&ann.endpoint_id_hex) else {
        return false;
    };
    let Ok(pk_arr) = <[u8; 32]>::try_from(pk_bytes.as_slice()) else {
        return false;
    };
    if derive_partner_id(&pk_arr) != ann.partner_id {
        return false;
    }
    let Ok(pk) = PublicKey::from_bytes(&pk_arr) else {
        return false;
    };
    let Ok(sig_bytes) = hex::decode(&ann.signature_hex) else {
        return false;
    };
    let Ok(sig_arr) = <[u8; 64]>::try_from(sig_bytes.as_slice()) else {
        return false;
    };
    let sig = Signature::from_bytes(&sig_arr);
    let transcript = ann.signing_transcript();
    pk.verify(&transcript, &sig).is_ok()
}

/// Bộ phát hiện thiết bị tự động trong mạng LAN/VPN không cần cấu hình (UDP Multicast + Broadcast có xác thực chữ ký)
#[derive(Clone)]
pub struct LanDiscoveryService {
    secret_key: SecretKey,
    local_info: Arc<RwLock<LanPeerAnnouncement>>,
    peers: Arc<RwLock<HashMap<String, CachedLanPeer>>>,
    shutdown_tx: watch::Sender<bool>,
}

impl LanDiscoveryService {
    /// Khởi chạy dịch vụ quảng bá và lắng nghe các máy MinViewer khác trong cùng mạng LAN
    pub async fn start(secret_key: SecretKey, mut initial_info: LanPeerAnnouncement) -> Self {
        sign_lan_announcement(&secret_key, &mut initial_info);
        let local_info = Arc::new(RwLock::new(initial_info));
        let peers: Arc<RwLock<HashMap<String, CachedLanPeer>>> =
            Arc::new(RwLock::new(HashMap::new()));
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let service = Self {
            secret_key: secret_key.clone(),
            local_info: local_info.clone(),
            peers: peers.clone(),
            shutdown_tx,
        };

        let bind_addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, LAN_DISCOVERY_PORT);
        let std_sock = match Self::create_reusable_udp(bind_addr)
            .or_else(|_| std::net::UdpSocket::bind("0.0.0.0:0"))
        {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("Không thể mở socket UDP LAN Discovery: {e}");
                return service;
            }
        };
        let _ = std_sock.set_nonblocking(true);
        let _ = std_sock.set_broadcast(true);
        let _ = std_sock.join_multicast_v4(&LAN_MULTICAST_IPV4, &Ipv4Addr::UNSPECIFIED);

        if let Ok(sock) = UdpSocket::from_std(std_sock) {
            let sock = Arc::new(sock);
            let sock_tx = sock.clone();
            let local_tx = local_info.clone();
            let sk_tx = secret_key.clone();
            let peers_clean = peers.clone();
            let mut stop_tx = shutdown_rx.clone();

            // Vòng lặp phát tín hiệu định kỳ mỗi 3.5 giây & dọn dẹp thiết bị ngoại tuyến
            tokio::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_millis(3500));
                loop {
                    tokio::select! {
                        _ = ticker.tick() => {
                            let mut info = local_tx.read().unwrap_or_else(|e| e.into_inner()).clone();
                            sign_lan_announcement(&sk_tx, &mut info);
                            Self::broadcast_packet(&sock_tx, &LanWirePacket::Announce(info)).await;
                            let now = Instant::now();
                            peers_clean
                                .write()
                                .unwrap_or_else(|e| e.into_inner())
                                .retain(|_, entry| now.duration_since(entry.last_seen) <= PEER_TTL);
                        }
                        _ = stop_tx.changed() => {
                            break;
                        }
                    }
                }
            });

            // Vòng lặp nhận gói tin LAN (kiểm chứng chữ ký Ed25519 trước khi lưu)
            let sk_reply = secret_key;
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let mut last_query_reply = Instant::now() - MIN_QUERY_REPLY_INTERVAL;
                loop {
                    tokio::select! {
                        recv_res = sock.recv_from(&mut buf) => {
                            let Ok((n, src_addr)) = recv_res else { continue; };
                            let Ok(pkt) = postcard::from_bytes::<LanWirePacket>(&buf[..n]) else { continue; };
                            match pkt {
                                LanWirePacket::Announce(ann) => {
                                    let my_id = local_info
                                        .read()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .partner_id
                                        .clone();
                                    if ann.partner_id == my_id {
                                        continue;
                                    }
                                    if !verify_lan_announcement(&ann) {
                                        continue;
                                    }
                                    // Chỉ tin danh sách địa chỉ đã ký số trong ann.quic_addrs (không chèn src_addr chưa ký)
                                    let now = Instant::now();
                                    let mut map = peers.write().unwrap_or_else(|e| e.into_inner());
                                    if !map.contains_key(&ann.partner_id) && map.len() >= MAX_CACHED_LAN_PEERS {
                                        map.retain(|_, entry| now.duration_since(entry.last_seen) <= PEER_TTL);
                                        if map.len() >= MAX_CACHED_LAN_PEERS {
                                            continue;
                                        }
                                    }
                                    map.insert(
                                        ann.partner_id.clone(),
                                        CachedLanPeer {
                                            info: ann,
                                            last_seen: now,
                                        },
                                    );
                                }
                                LanWirePacket::Query { target_partner_id } => {
                                    if last_query_reply.elapsed() < MIN_QUERY_REPLY_INTERVAL {
                                        continue;
                                    }
                                    let mut info = local_info
                                        .read()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .clone();
                                    let should_reply = match target_partner_id {
                                        Some(ref t) => t == &info.partner_id,
                                        None => true,
                                    };
                                    if should_reply {
                                        last_query_reply = Instant::now();
                                        sign_lan_announcement(&sk_reply, &mut info);
                                        if let Ok(bytes) = postcard::to_allocvec(&LanWirePacket::Announce(info)) {
                                            let _ = sock.send_to(&bytes, src_addr).await;
                                        }
                                    }
                                }
                            }
                        }
                        _ = shutdown_rx.changed() => {
                            break;
                        }
                    }
                }
            });
        }

        service
    }

    fn create_reusable_udp(addr: SocketAddrV4) -> std::io::Result<std::net::UdpSocket> {
        let socket = socket2::Socket::new(
            socket2::Domain::IPV4,
            socket2::Type::DGRAM,
            Some(socket2::Protocol::UDP),
        )?;
        socket.set_reuse_address(true)?;
        socket.bind(&SocketAddr::V4(addr).into())?;
        Ok(socket.into())
    }

    async fn broadcast_packet(sock: &UdpSocket, pkt: &LanWirePacket) {
        let Ok(bytes) = postcard::to_allocvec(pkt) else {
            return;
        };
        let multicast_target = SocketAddrV4::new(LAN_MULTICAST_IPV4, LAN_DISCOVERY_PORT);
        let broadcast_target = SocketAddrV4::new(Ipv4Addr::BROADCAST, LAN_DISCOVERY_PORT);
        let _ = sock.send_to(&bytes, multicast_target).await;
        let _ = sock.send_to(&bytes, broadcast_target).await;
    }

    /// Cập nhật địa chỉ QUIC mới nhất của máy hiện tại và ký lại bản ghi
    pub fn update_local_addrs(&self, addrs: Vec<SocketAddr>) {
        if let Ok(mut guard) = self.local_info.write() {
            guard.quic_addrs = addrs;
            sign_lan_announcement(&self.secret_key, &mut guard);
        }
    }

    /// Cập nhật nóng tên thiết bị hiển thị trong mạng LAN mà không cần khởi động lại ứng dụng
    pub fn update_hostname(&self, hostname: String) {
        if let Ok(mut guard) = self.local_info.write() {
            guard.hostname = hostname;
            sign_lan_announcement(&self.secret_key, &mut guard);
        }
    }

    /// Lấy danh sách các máy MinViewer đang trực tuyến trong mạng LAN
    pub fn list_online_peers(&self) -> Vec<LanPeerAnnouncement> {
        let now = Instant::now();
        self.peers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|p| now.duration_since(p.last_seen) <= PEER_TTL)
            .map(|p| p.info.clone())
            .collect()
    }

    /// Tìm kiếm nhanh một Partner ID cụ thể trong mạng LAN (chỉ chấp nhận gói có chữ ký hợp lệ & còn TTL)
    pub async fn resolve_partner(
        &self,
        normalized_partner_id: &str,
        wait_timeout: Duration,
    ) -> Option<LanPeerAnnouncement> {
        let now = Instant::now();
        if let Some(found) = self
            .peers
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(normalized_partner_id)
            .filter(|c| now.duration_since(c.last_seen) <= PEER_TTL)
            .map(|c| c.info.clone())
        {
            return Some(found);
        }

        if let Ok(q_sock) = UdpSocket::bind("0.0.0.0:0").await {
            let _ = q_sock.set_broadcast(true);
            let pkt = LanWirePacket::Query {
                target_partner_id: Some(normalized_partner_id.to_string()),
            };
            Self::broadcast_packet(&q_sock, &pkt).await;
            if let Ok(bytes) = postcard::to_allocvec(&pkt) {
                let _ = q_sock
                    .send_to(
                        &bytes,
                        SocketAddrV4::new(Ipv4Addr::LOCALHOST, LAN_DISCOVERY_PORT),
                    )
                    .await;
            }
            let mut buf = [0u8; 2048];
            let deadline = Instant::now() + wait_timeout;
            while Instant::now() < deadline {
                let rem = deadline.saturating_duration_since(Instant::now());
                let Ok(Ok((n, _src))) = tokio::time::timeout(rem, q_sock.recv_from(&mut buf)).await
                else {
                    break;
                };
                if let Ok(LanWirePacket::Announce(ann)) =
                    postcard::from_bytes::<LanWirePacket>(&buf[..n])
                {
                    if ann.partner_id == normalized_partner_id && verify_lan_announcement(&ann) {
                        return Some(ann);
                    }
                }
            }
        }
        None
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_lan_announcement_rejects_spoofed_partner_id_and_tampering() {
        let sk = SecretKey::from_bytes(&[11u8; 32]);
        let pk_bytes = *sk.public().as_bytes();
        let real_id = derive_partner_id(&pk_bytes);

        let mut ann = LanPeerAnnouncement {
            partner_id: real_id,
            hostname: "OFFICE-PC".into(),
            os_name: "Windows 11".into(),
            endpoint_id_hex: hex::encode(pk_bytes),
            quic_addrs: vec!["192.168.1.20:51234".parse().unwrap()],
            announced_unix_ms: 0,
            signature_hex: String::new(),
        };
        sign_lan_announcement(&sk, &mut ann);
        assert!(verify_lan_announcement(&ann));

        // Giả mạo hostname sau khi ký -> phải bị từ chối
        let mut tampered = ann.clone();
        tampered.hostname = "HACKER-PC".into();
        assert!(!verify_lan_announcement(&tampered));

        // Kẻ tấn công dùng khóa riêng khác nhưng mạo danh Partner ID của nạn nhân -> bị từ chối ngay
        let attacker_sk = SecretKey::from_bytes(&[99u8; 32]);
        let mut spoofed = ann.clone();
        spoofed.endpoint_id_hex = hex::encode(attacker_sk.public().as_bytes());
        sign_lan_announcement(&attacker_sk, &mut spoofed);
        assert!(!verify_lan_announcement(&spoofed));
    }
}
