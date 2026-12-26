use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

const STUN_MAGIC_COOKIE: u32 = 0x2112_A442;
const STUN_BINDING_REQUEST: u16 = 0x0001;
const STUN_BINDING_RESPONSE: u16 = 0x0101;
const ATTR_MAPPED_ADDRESS: u16 = 0x0001;
const ATTR_XOR_MAPPED_ADDRESS: u16 = 0x0020;

/// Danh sách máy chủ Public STUN uy tín toàn cầu (không lưu trạng thái, chỉ phản hồi IP:Port của gói UDP)
pub const PUBLIC_STUN_SERVERS: &[&str] = &[
    "stun.cloudflare.com:3478",
    "stun.l.google.com:19302",
    "stun1.l.google.com:19302",
    "stun.nextcloud.com:443",
];

/// Phân loại môi trường NAT để hiển thị trực quan cho người dùng trên Dashboard
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NatTopology {
    /// IP Public trực tiếp hoặc có IPv6 toàn cầu định tuyến thẳng
    OpenDirect,
    /// Cone NAT / Endpoint-Independent Mapping — đục lỗ UDP P2P trực tiếp rất thuận lợi
    ConeNatFriendly,
    /// Symmetric NAT (mỗi đích đến bị cấp một cổng UDP khác nhau) — khó đục lỗ nếu cả 2 đầu đều Symmetric
    SymmetricStrict,
    /// Chưa xác định hoặc không có kết nối Internet (chỉ hoạt động nội bộ LAN)
    LanOnlyOrOffline,
}

/// Báo cáo chẩn đoán mạng hiện tại của máy tính
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkDiagnostics {
    pub topology: NatTopology,
    pub public_ipv4: Option<SocketAddr>,
    pub global_ipv6: Option<IpAddr>,
    pub local_ipv4s: Vec<IpAddr>,
    pub stun_rtt_ms: Option<u32>,
}

fn build_stun_binding_request(tx_id: &[u8; 12]) -> [u8; 20] {
    let mut pkt = [0u8; 20];
    pkt[0..2].copy_from_slice(&STUN_BINDING_REQUEST.to_be_bytes());
    pkt[2..4].copy_from_slice(&0u16.to_be_bytes());
    pkt[4..8].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
    pkt[8..20].copy_from_slice(tx_id);
    pkt
}

fn parse_stun_binding_response(buf: &[u8], expected_tx_id: &[u8; 12]) -> Option<SocketAddr> {
    if buf.len() < 20 {
        return None;
    }
    let msg_type = u16::from_be_bytes([buf[0], buf[1]]);
    let msg_len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
    let cookie = u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]);
    if msg_type != STUN_BINDING_RESPONSE
        || cookie != STUN_MAGIC_COOKIE
        || &buf[8..20] != expected_tx_id
    {
        return None;
    }
    if 20 + msg_len > buf.len() {
        return None;
    }
    let end = 20 + msg_len;
    let mut pos = 20;
    let mut fallback_mapped: Option<SocketAddr> = None;

    while pos + 4 <= end {
        let attr_type = u16::from_be_bytes([buf[pos], buf[pos + 1]]);
        let attr_len = u16::from_be_bytes([buf[pos + 2], buf[pos + 3]]) as usize;
        pos += 4;
        if pos + attr_len > end {
            break;
        }
        let val = &buf[pos..pos + attr_len];
        if attr_type == ATTR_XOR_MAPPED_ADDRESS && val.len() >= 8 {
            let family = val[1];
            let xport = u16::from_be_bytes([val[2], val[3]]) ^ ((STUN_MAGIC_COOKIE >> 16) as u16);
            if family == 0x01 {
                let cookie_bytes = STUN_MAGIC_COOKIE.to_be_bytes();
                let ip = Ipv4Addr::new(
                    val[4] ^ cookie_bytes[0],
                    val[5] ^ cookie_bytes[1],
                    val[6] ^ cookie_bytes[2],
                    val[7] ^ cookie_bytes[3],
                );
                return Some(SocketAddr::new(IpAddr::V4(ip), xport));
            } else if family == 0x02 && val.len() >= 20 {
                let mut mask = [0u8; 16];
                mask[0..4].copy_from_slice(&STUN_MAGIC_COOKIE.to_be_bytes());
                mask[4..16].copy_from_slice(expected_tx_id);
                let mut ip_bytes = [0u8; 16];
                for i in 0..16 {
                    ip_bytes[i] = val[4 + i] ^ mask[i];
                }
                return Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(ip_bytes)), xport));
            }
        } else if attr_type == ATTR_MAPPED_ADDRESS && val.len() >= 8 && val[1] == 0x01 {
            let port = u16::from_be_bytes([val[2], val[3]]);
            let ip = Ipv4Addr::new(val[4], val[5], val[6], val[7]);
            fallback_mapped = Some(SocketAddr::new(IpAddr::V4(ip), port));
        }
        let padded = (attr_len + 3) & !3;
        pos += padded;
    }

    fallback_mapped
}

fn is_usable_lan_v4(v4: Ipv4Addr) -> bool {
    !v4.is_loopback() && !v4.is_unspecified() && !v4.is_link_local() && !v4.is_multicast()
}

fn is_global_unicast_v6(v6: Ipv6Addr) -> bool {
    let segs = v6.segments();
    let seg0 = segs[0];
    !v6.is_loopback()
        && !v6.is_unspecified()
        && !v6.is_multicast()
        && v6.to_ipv4_mapped().is_none()
        && (seg0 & 0xffc0) != 0xfe80 // Link-local
        && (seg0 & 0xffc0) != 0xfec0 // Deprecated site-local
        && (seg0 & 0xfe00) != 0xfc00 // Unique local (ULA)
        && !(seg0 == 0x2001 && segs[1] == 0x0db8) // Documentation
}

/// Dò đầy đủ danh sách IP nội bộ (bao gồm cả Ethernet phụ, Wi-Fi, VPN như Tailscale/ZeroTier/Radmin) và IPv6 toàn cầu
pub fn detect_local_ips() -> (Vec<IpAddr>, Option<IpAddr>) {
    let mut v4s: Vec<IpAddr> = Vec::new();
    let mut global_v6: Option<IpAddr> = None;

    // 1. Dò qua các tuyến định tuyến phổ biến (Default Internet + Private Subnets + CGNAT/Tailscale)
    for probe_dst in [
        "1.1.1.1:80",
        "192.168.1.1:80",
        "10.0.0.1:80",
        "172.16.0.1:80",
        "100.100.100.100:80",
    ] {
        if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(probe_dst).is_ok() {
                if let Ok(local) = sock.local_addr() {
                    if let IpAddr::V4(v4) = local.ip() {
                        if is_usable_lan_v4(v4) && !v4s.contains(&IpAddr::V4(v4)) {
                            v4s.push(IpAddr::V4(v4));
                        }
                    }
                }
            }
        }
    }

    // 2. Bổ sung toàn bộ giao diện mạng hoạt động qua phân giải tên máy cục bộ của OS
    if let Ok(host) = std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")) {
        if let Ok(addrs) = (host.as_str(), 0u16).to_socket_addrs() {
            for sa in addrs {
                match sa.ip() {
                    IpAddr::V4(v4) if is_usable_lan_v4(v4) => {
                        let ip = IpAddr::V4(v4);
                        if !v4s.contains(&ip) {
                            v4s.push(ip);
                        }
                    }
                    IpAddr::V6(v6) if global_v6.is_none() && is_global_unicast_v6(v6) => {
                        global_v6 = Some(IpAddr::V6(v6));
                    }
                    _ => {}
                }
            }
        }
    }

    if global_v6.is_none() {
        if let Ok(sock6) = std::net::UdpSocket::bind("[::]:0") {
            if sock6.connect("[2606:4700:4700::1111]:80").is_ok() {
                if let Ok(local6) = sock6.local_addr() {
                    if let IpAddr::V6(v6) = local6.ip() {
                        if is_global_unicast_v6(v6) {
                            global_v6 = Some(IpAddr::V6(v6));
                        }
                    }
                }
            }
        }
    }

    (v4s, global_v6)
}

async fn query_single_stun(sock: &UdpSocket, host_port: &str) -> Option<(SocketAddr, u32)> {
    let target = tokio::time::timeout(
        Duration::from_millis(1200),
        tokio::net::lookup_host(host_port),
    )
    .await
    .ok()?
    .ok()?
    .find(|a| a.is_ipv4())?;

    // Sinh Transaction ID 96-bit ngẫu nhiên theo chuẩn RFC 5389 §6 cho mỗi truy vấn
    let mut tx_id = [0u8; 12];
    rand::rng().fill_bytes(&mut tx_id);
    let req = build_stun_binding_request(&tx_id);
    let started = Instant::now();
    sock.send_to(&req, target).await.ok()?;

    let deadline = tokio::time::Instant::now() + Duration::from_millis(1200);
    let mut recv_buf = [0u8; 512];
    loop {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            return None;
        }
        let rem = deadline - now;
        let (n, _) = tokio::time::timeout(rem, sock.recv_from(&mut recv_buf))
            .await
            .ok()?
            .ok()?;

        // Bỏ qua các gói UDP đến trễ mang tx_id cũ từ máy chủ STUN trước đó
        if let Some(mapped) = parse_stun_binding_response(&recv_buf[..n], &tx_id) {
            let rtt_ms = started.elapsed().as_millis() as u32;
            return Some((mapped, rtt_ms));
        }
    }
}

/// Thực hiện chẩn đoán NAT bất đồng bộ qua 2 máy chủ STUN độc lập trên cùng một cổng UDP
pub async fn probe_network_diagnostics() -> NetworkDiagnostics {
    let (local_ipv4s, global_ipv6) = tokio::task::spawn_blocking(detect_local_ips)
        .await
        .unwrap_or_default();

    let Ok(sock) = UdpSocket::bind("0.0.0.0:0").await else {
        return NetworkDiagnostics {
            topology: NatTopology::LanOnlyOrOffline,
            public_ipv4: None,
            global_ipv6,
            local_ipv4s,
            stun_rtt_ms: None,
        };
    };

    let mut mapped_results = Vec::new();
    let mut best_rtt: Option<u32> = None;

    for server in PUBLIC_STUN_SERVERS {
        if let Some((addr, rtt)) = query_single_stun(&sock, server).await {
            best_rtt = Some(best_rtt.map_or(rtt, |prev| prev.min(rtt)));
            mapped_results.push(addr);
            if mapped_results.len() >= 2 {
                break;
            }
        }
    }

    if mapped_results.is_empty() {
        return NetworkDiagnostics {
            topology: NatTopology::LanOnlyOrOffline,
            public_ipv4: None,
            global_ipv6,
            local_ipv4s,
            stun_rtt_ms: best_rtt,
        };
    }

    let first = mapped_results[0];
    let is_public_local = local_ipv4s.contains(&first.ip());

    let topology = if is_public_local {
        NatTopology::OpenDirect
    } else if mapped_results.len() >= 2
        && (mapped_results[0].ip() != mapped_results[1].ip()
            || mapped_results[0].port() != mapped_results[1].port())
    {
        NatTopology::SymmetricStrict
    } else if mapped_results.len() >= 2 {
        NatTopology::ConeNatFriendly
    } else {
        // Chỉ 1 STUN phản hồi -> giả định Cone thận trọng thay vì khẳng định OpenDirect
        NatTopology::ConeNatFriendly
    };

    NetworkDiagnostics {
        topology,
        public_ipv4: Some(first),
        global_ipv6,
        local_ipv4s,
        stun_rtt_ms: best_rtt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stun_xor_mapped_address_parser_and_tx_id_filter_work() {
        let tx_id = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let ip = [203u8, 0, 113, 45];
        let port: u16 = 54321;
        let cookie = STUN_MAGIC_COOKIE.to_be_bytes();
        let xport = (port ^ ((STUN_MAGIC_COOKIE >> 16) as u16)).to_be_bytes();
        let xip = [
            ip[0] ^ cookie[0],
            ip[1] ^ cookie[1],
            ip[2] ^ cookie[2],
            ip[3] ^ cookie[3],
        ];

        let mut resp = Vec::new();
        resp.extend_from_slice(&STUN_BINDING_RESPONSE.to_be_bytes());
        resp.extend_from_slice(&12u16.to_be_bytes());
        resp.extend_from_slice(&cookie);
        resp.extend_from_slice(&tx_id);
        resp.extend_from_slice(&ATTR_XOR_MAPPED_ADDRESS.to_be_bytes());
        resp.extend_from_slice(&8u16.to_be_bytes());
        resp.push(0x00);
        resp.push(0x01);
        resp.extend_from_slice(&xport);
        resp.extend_from_slice(&xip);

        let parsed = parse_stun_binding_response(&resp, &tx_id).unwrap();
        assert_eq!(parsed, "203.0.113.45:54321".parse().unwrap());

        let other_tx = [9u8; 12];
        assert!(parse_stun_binding_response(&resp, &other_tx).is_none());
    }
}
