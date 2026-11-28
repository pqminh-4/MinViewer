pub mod crypto;
pub mod id;
pub mod messages;

pub use crypto::{
    compute_session_fingerprint, constant_time_eq_32, decrypt_dht_payload, derive_dht_slot,
    derive_password_material, encrypt_dht_payload, generate_dummy_spake_slot,
    DerivedPasswordMaterial, DhtSlotKeys, PeerRecordPayload, Spake2Handshake, SpakeRole,
};
pub use id::{
    derive_partner_id, format_partner_id, generate_session_password, normalize_partner_id,
    normalize_password, validate_partner_id,
};
pub use messages::*;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("Mã ID đối tác không hợp lệ (cần đúng 9 chữ số chuẩn kiểm tra): {0}")]
    InvalidPartnerId(String),

    #[error("Mật khẩu phiên không hợp lệ (tối thiểu 4 ký tự)")]
    InvalidPassword,

    #[error("Lỗi mã hóa / giải mã gói tin bảo mật: {0}")]
    Crypto(String),

    #[error("Xác thực mật khẩu hai chiều SPAKE2 thất bại (sai mật khẩu hoặc cảnh báo giả mạo)")]
    AuthenticationFailed,

    #[error("Lỗi đóng gói / giải mã giao thức nhị phân: {0}")]
    Serialization(String),

    #[error("Kích thước khung dữ liệu vượt ngưỡng an toàn ({0} bytes)")]
    FrameTooLarge(usize),

    #[error("Luồng kết nối đã đóng hoặc thiếu dữ liệu: {0}")]
    Io(#[from] std::io::Error),
}
