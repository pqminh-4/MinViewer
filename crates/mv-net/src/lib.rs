pub mod dht_slot;
pub mod endpoint;
pub mod lan_mdns;
pub mod nat_probe;

pub use dht_slot::MainlineDhtDirectory;
pub use endpoint::{
    IncomingApprovalRequest, IncomingAuthFailure, NodeConfig, P2pNode, VerifiedHostSession,
    VerifiedViewerSession,
};
pub use lan_mdns::LanDiscoveryService;
pub use nat_probe::{probe_network_diagnostics, NatTopology, NetworkDiagnostics};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum NetError {
    #[error("Lỗi giao thức bảo mật: {0}")]
    Protocol(#[from] mv_protocol::ProtocolError),

    #[error("Không tìm thấy thiết bị mang ID {0} trên mạng LAN hoặc Mainline DHT (kiểm tra lại ID/Mật khẩu hoặc kết nối mạng của đối tác)")]
    PeerNotFound(String),

    #[error("Mật khẩu phiên không chính xác hoặc bị đối tác từ chối kết nối: {0}")]
    AuthRejected(String),

    #[error("Lỗi khởi tạo hoặc kết nối QUIC P2P: {0}")]
    Quic(String),

    #[error("Lỗi lưu trữ khóa định danh cục bộ: {0}")]
    Storage(String),
}
