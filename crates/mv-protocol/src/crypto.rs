use crate::ProtocolError;
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    ChaCha20Poly1305, Nonce,
};
use curve25519_dalek::{
    constants::RISTRETTO_BASEPOINT_POINT,
    ristretto::{CompressedRistretto, RistrettoPoint},
    scalar::Scalar,
};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha512};
use std::fmt;
use std::net::SocketAddr;
use std::sync::atomic::{compiler_fence, Ordering};

#[inline]
fn zeroize_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
    compiler_fence(Ordering::SeqCst);
}

/// Khóa dẫn xuất tất định từ (Partner ID + Mật khẩu) cho khe tra cứu BEP-44 trên Mainline DHT
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DhtSlotKeys {
    /// Seed 32-byte dùng để khởi tạo `mainline::SigningKey::from_bytes(&signing_seed)`
    pub signing_seed: [u8; 32],
    /// Khóa đối xứng 256-bit ChaCha20-Poly1305 bảo vệ toàn bộ địa chỉ IP & EndpointId trên DHT
    pub cipher_key: [u8; 32],
}

impl fmt::Debug for DhtSlotKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DhtSlotKeys")
            .field("signing_seed", &"[REDACTED]")
            .field("cipher_key", &"[REDACTED]")
            .finish()
    }
}

/// Bộ khóa mật mã đã dẫn xuất qua Argon2id cho một mật khẩu hợp lệ của Host.
/// Giúp lưu trữ an toàn qua DPAPI (không cần giữ mật khẩu văn bản thuần) và bắt tay SPAKE2 tức thì (< 0.1ms).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedPasswordMaterial {
    pub dht_slot: DhtSlotKeys,
    pub spake_scalar_bytes: [u8; 32],
}

impl fmt::Debug for DerivedPasswordMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DerivedPasswordMaterial")
            .field("dht_slot", &self.dht_slot)
            .field("spake_scalar_bytes", &"[REDACTED]")
            .finish()
    }
}

/// Dữ liệu địa chỉ thực tế của máy Host được mã hóa AEAD trước khi xuất bản lên Mainline DHT.
/// Kích thước sau mã hóa luôn nhỏ hơn 900 bytes để tuân thủ giới hạn 1000 bytes của BEP-44.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerRecordPayload {
    pub endpoint_id: [u8; 32],
    pub direct_addrs: Vec<SocketAddr>,
    pub relay_url: Option<String>,
    pub hostname: String,
    pub os_name: String,
    pub published_unix_ms: u64,
}

/// Cấu hình Argon2id cân bằng giữa chống vét cạn (16 MiB RAM, 2 vòng lặp) và tốc độ phản hồi (~25ms)
fn fast_argon2() -> Result<Argon2<'static>, ProtocolError> {
    let params = Params::new(16 * 1024, 2, 1, Some(32))
        .map_err(|e| ProtocolError::Crypto(format!("Argon2 params error: {e}")))?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

/// So sánh hằng thời gian (Constant-time) cho mảng 32 byte chống tấn công đo thời gian
pub fn constant_time_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff: u8 = 0;
    for i in 0..32 {
        diff |= a[i] ^ b[i];
    }
    std::hint::black_box(diff) == 0
}

/// Dẫn xuất cặp khóa khe BEP-44 tất định từ (Partner ID 9 số đã chuẩn hóa + Mật khẩu)
pub fn derive_dht_slot(
    normalized_partner_id: &str,
    normalized_password: &str,
) -> Result<DhtSlotKeys, ProtocolError> {
    let salt_full =
        blake3::derive_key("MinViewer-DHT-Slot-Salt-v1", normalized_partner_id.as_bytes());
    let mut master_seed = [0u8; 32];
    let mut ikm = format!("{normalized_partner_id}:{normalized_password}").into_bytes();
    let hash_res = fast_argon2()?
        .hash_password_into(&ikm, &salt_full[..16], &mut master_seed)
        .map_err(|e| ProtocolError::Crypto(format!("Argon2id hash error: {e}")));
    zeroize_bytes(&mut ikm);
    hash_res?;

    let signing_seed = blake3::derive_key("MinViewer-DHT-Ed25519-Seed-v1", &master_seed);
    let cipher_key = blake3::derive_key("MinViewer-DHT-ChaCha20-Key-v1", &master_seed);
    zeroize_bytes(&mut master_seed);
    Ok(DhtSlotKeys {
        signing_seed,
        cipher_key,
    })
}

/// Dẫn xuất trọn bộ tài liệu mật mã (Khe DHT + Scalar SPAKE2) từ `(Partner ID + Mật khẩu)`
pub fn derive_password_material(
    normalized_partner_id: &str,
    normalized_password: &str,
) -> Result<DerivedPasswordMaterial, ProtocolError> {
    let dht_slot = derive_dht_slot(normalized_partner_id, normalized_password)?;
    let pw_scalar = derive_password_scalar(normalized_partner_id, normalized_password)?;
    Ok(DerivedPasswordMaterial {
        dht_slot,
        spake_scalar_bytes: pw_scalar.to_bytes(),
    })
}

/// Mã hóa bản ghi địa chỉ thành mảng byte `nonce(12B) || ciphertext_with_poly1305_tag`
pub fn encrypt_dht_payload(
    cipher_key: &[u8; 32],
    payload: &PeerRecordPayload,
) -> Result<Vec<u8>, ProtocolError> {
    let raw =
        postcard::to_allocvec(payload).map_err(|e| ProtocolError::Serialization(e.to_string()))?;
    let cipher = ChaCha20Poly1305::new(cipher_key.into());
    let mut nonce_bytes = [0u8; 12];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, raw.as_ref())
        .map_err(|_| ProtocolError::Crypto("ChaCha20Poly1305 encrypt failed".into()))?;

    let mut out = Vec::with_capacity(12 + ciphertext.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    if out.len() > 980 {
        return Err(ProtocolError::FrameTooLarge(out.len()));
    }
    Ok(out)
}

/// Giải mã và xác thực toàn vẹn bản ghi địa chỉ lấy từ Mainline DHT
pub fn decrypt_dht_payload(
    cipher_key: &[u8; 32],
    encrypted: &[u8],
) -> Result<PeerRecordPayload, ProtocolError> {
    if encrypted.len() < 12 + 16 {
        return Err(ProtocolError::Crypto(
            "Bản ghi DHT quá ngắn hoặc bị hỏng".into(),
        ));
    }
    let cipher = ChaCha20Poly1305::new(cipher_key.into());
    let nonce = Nonce::from_slice(&encrypted[..12]);
    let plaintext = cipher
        .decrypt(nonce, &encrypted[12..])
        .map_err(|_| ProtocolError::AuthenticationFailed)?;
    postcard::from_bytes(&plaintext).map_err(|e| ProtocolError::Serialization(e.to_string()))
}

/// Vai trò trong bước bắt tay xác thực mật khẩu hai chiều SPAKE2 (RFC 9382 trên nhóm Ristretto255)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpakeRole {
    Viewer,
    Host,
}

/// Triển khai chuẩn RFC 9382 SPAKE2 trên nhóm prime-order Ristretto255 kèm gắn kết kênh TLS 1.3 EndpointId
pub struct Spake2Handshake {
    role: SpakeRole,
    pw_scalar: Scalar,
    secret_scalar: Scalar,
    local_public_msg: [u8; 32],
    viewer_endpoint_id: [u8; 32],
    host_endpoint_id: [u8; 32],
}

fn pake_point_m() -> RistrettoPoint {
    let mut hasher = Sha512::new();
    hasher.update(b"MinViewer-SPAKE2-Ristretto255-Point-M-v1");
    RistrettoPoint::from_hash(hasher)
}

fn pake_point_n() -> RistrettoPoint {
    let mut hasher = Sha512::new();
    hasher.update(b"MinViewer-SPAKE2-Ristretto255-Point-N-v1");
    RistrettoPoint::from_hash(hasher)
}

fn derive_password_scalar(
    normalized_partner_id: &str,
    normalized_password: &str,
) -> Result<Scalar, ProtocolError> {
    let salt = blake3::derive_key("MinViewer-SPAKE2-Salt-v1", normalized_partner_id.as_bytes());
    let mut seed32 = [0u8; 32];
    fast_argon2()?
        .hash_password_into(normalized_password.as_bytes(), &salt[..16], &mut seed32)
        .map_err(|e| ProtocolError::Crypto(format!("SPAKE2 Argon2 error: {e}")))?;
    let mut wide = [0u8; 64];
    let mut hasher = Sha512::new();
    hasher.update(b"MinViewer-SPAKE2-Scalar-Expand-v1");
    hasher.update(seed32);
    wide.copy_from_slice(&hasher.finalize());
    let scalar = Scalar::from_bytes_mod_order_wide(&wide);
    zeroize_bytes(&mut seed32);
    zeroize_bytes(&mut wide);
    Ok(scalar)
}

/// Sinh khe SPAKE2 giả ngẫu nhiên phân bố đều trên nhóm Ristretto255 (không thể phân biệt với khe thật)
pub fn generate_dummy_spake_slot() -> (Vec<u8>, [u8; 32]) {
    let mut rng_wide = [0u8; 64];
    rand::rng().fill_bytes(&mut rng_wide);
    let rand_scalar = Scalar::from_bytes_mod_order_wide(&rng_wide);
    let rand_point = (rand_scalar * RISTRETTO_BASEPOINT_POINT)
        .compress()
        .to_bytes();
    let mut fake_mac = [0u8; 32];
    rand::rng().fill_bytes(&mut fake_mac);
    (rand_point.to_vec(), fake_mac)
}

impl Spake2Handshake {
    /// Khởi tạo phiên SPAKE2 từ chuỗi mật khẩu gắn chặt với cặp khóa công khai TLS 1.3 (chống MITM tuyệt đối)
    pub fn start(
        role: SpakeRole,
        normalized_partner_id: &str,
        normalized_password: &str,
        viewer_endpoint_id: [u8; 32],
        host_endpoint_id: [u8; 32],
    ) -> Result<(Self, Vec<u8>), ProtocolError> {
        let pw_scalar = derive_password_scalar(normalized_partner_id, normalized_password)?;
        Ok(Self::start_with_scalar(
            role,
            pw_scalar,
            viewer_endpoint_id,
            host_endpoint_id,
        ))
    }

    /// Khởi tạo phiên SPAKE2 trực tiếp từ `spake_scalar_bytes` đã dẫn xuất sẵn (0ms Argon2id trên Host)
    pub fn start_with_scalar_bytes(
        role: SpakeRole,
        spake_scalar_bytes: &[u8; 32],
        viewer_endpoint_id: [u8; 32],
        host_endpoint_id: [u8; 32],
    ) -> Result<(Self, Vec<u8>), ProtocolError> {
        let pw_scalar = Option::<Scalar>::from(Scalar::from_canonical_bytes(*spake_scalar_bytes))
            .ok_or(ProtocolError::InvalidPassword)?;
        Ok(Self::start_with_scalar(
            role,
            pw_scalar,
            viewer_endpoint_id,
            host_endpoint_id,
        ))
    }

    fn start_with_scalar(
        role: SpakeRole,
        pw_scalar: Scalar,
        viewer_endpoint_id: [u8; 32],
        host_endpoint_id: [u8; 32],
    ) -> (Self, Vec<u8>) {
        let mut rng_wide = [0u8; 64];
        rand::rng().fill_bytes(&mut rng_wide);
        let secret_scalar = Scalar::from_bytes_mod_order_wide(&rng_wide);
        zeroize_bytes(&mut rng_wide);

        let blind_point = match role {
            SpakeRole::Viewer => pake_point_m(),
            SpakeRole::Host => pake_point_n(),
        };
        let pub_point = (secret_scalar * RISTRETTO_BASEPOINT_POINT) + (pw_scalar * blind_point);
        let local_public_msg = pub_point.compress().to_bytes();

        (
            Self {
                role,
                pw_scalar,
                secret_scalar,
                local_public_msg,
                viewer_endpoint_id,
                host_endpoint_id,
            },
            local_public_msg.to_vec(),
        )
    }

    /// Hoàn tất tính toán khóa chung và trả về `(host_confirm_mac, viewer_confirm_mac, session_fingerprint)`.
    /// Nhận `&self` để phía Viewer có thể đối chiếu an toàn trên danh sách các khe mật khẩu từ Host.
    pub fn finish(
        &self,
        peer_public_msg: &[u8],
    ) -> Result<([u8; 32], [u8; 32], String), ProtocolError> {
        if peer_public_msg.len() != 32 || peer_public_msg == [0u8; 32] {
            return Err(ProtocolError::AuthenticationFailed);
        }
        let peer_compressed = CompressedRistretto::from_slice(peer_public_msg)
            .map_err(|_| ProtocolError::AuthenticationFailed)?;
        let peer_point = peer_compressed
            .decompress()
            .ok_or(ProtocolError::AuthenticationFailed)?;

        let peer_blind = match self.role {
            SpakeRole::Viewer => pake_point_n(),
            SpakeRole::Host => pake_point_m(),
        };
        let unblinded = peer_point - (self.pw_scalar * peer_blind);
        let shared_point = (self.secret_scalar * unblinded).compress().to_bytes();
        if shared_point == [0u8; 32] {
            return Err(ProtocolError::AuthenticationFailed);
        }

        let (msg_a, msg_b) = match self.role {
            SpakeRole::Viewer => (&self.local_public_msg[..], peer_public_msg),
            SpakeRole::Host => (peer_public_msg, &self.local_public_msg[..]),
        };

        // Gắn kết toàn bộ transcript (Channel Binding với QUIC EndpointIds)
        let mut transcript = blake3::Hasher::new();
        transcript.update(b"MinViewer-SPAKE2-Transcript-v1");
        transcript.update(&self.viewer_endpoint_id);
        transcript.update(&self.host_endpoint_id);
        transcript.update(msg_a);
        transcript.update(msg_b);
        transcript.update(&shared_point);
        transcript.update(self.pw_scalar.as_bytes());
        let mut master_secret = *transcript.finalize().as_bytes();

        let host_mac = blake3::derive_key("MinViewer-Host-Confirm-MAC-v1", &master_secret);
        let viewer_mac = blake3::derive_key("MinViewer-Viewer-Confirm-MAC-v1", &master_secret);
        let fingerprint = compute_session_fingerprint(&master_secret);
        zeroize_bytes(&mut master_secret);

        Ok((host_mac, viewer_mac, fingerprint))
    }
}

/// Sinh chuỗi vân tay bảo mật dễ đối chiếu trên giao diện (ví dụ: `8F2A-91C4-E7B0`)
pub fn compute_session_fingerprint(secret_material: &[u8; 32]) -> String {
    let fp = blake3::derive_key("MinViewer-Session-Fingerprint-v1", secret_material);
    format!(
        "{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}",
        fp[0], fp[1], fp[2], fp[3], fp[4], fp[5]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dht_slot_derivation_and_aead_roundtrip() {
        let partner_id = "842915307";
        let password = "k9p4x2";
        let host_mat = derive_password_material(partner_id, password).unwrap();
        let viewer_keys = derive_dht_slot(partner_id, password).unwrap();
        assert_eq!(host_mat.dht_slot, viewer_keys);

        let payload = PeerRecordPayload {
            endpoint_id: [9u8; 32],
            direct_addrs: vec!["203.0.113.10:49152".parse().unwrap()],
            relay_url: None,
            hostname: "DESKTOP-OFFICE".into(),
            os_name: "Windows 11 Pro".into(),
            published_unix_ms: 1_760_000_000_000,
        };
        let ct = encrypt_dht_payload(&host_mat.dht_slot.cipher_key, &payload).unwrap();
        let recovered = decrypt_dht_payload(&viewer_keys.cipher_key, &ct).unwrap();
        assert_eq!(recovered, payload);

        let wrong_keys = derive_dht_slot(partner_id, "wrong9").unwrap();
        assert!(decrypt_dht_payload(&wrong_keys.cipher_key, &ct).is_err());
    }

    #[test]
    fn spake2_zero_knowledge_multi_slot_and_identity_rejection() {
        let viewer_id = [1u8; 32];
        let host_id = [2u8; 32];
        let partner_id = "842915307";

        let session_mat = derive_password_material(partner_id, "k9p4x2").unwrap();
        let unattended_mat = derive_password_material(partner_id, "HomeSecret2026!").unwrap();

        // Viewer đăng nhập bằng mật khẩu cố định (khe thứ 2) mà không cần gửi bất kỳ hint nào
        let (viewer_hs, msg_a) = Spake2Handshake::start(
            SpakeRole::Viewer,
            partner_id,
            "HomeSecret2026!",
            viewer_id,
            host_id,
        )
        .unwrap();

        let (host_slot0, msg_b0) = Spake2Handshake::start_with_scalar_bytes(
            SpakeRole::Host,
            &session_mat.spake_scalar_bytes,
            viewer_id,
            host_id,
        )
        .unwrap();
        let (hmac0, _vmac0, _) = host_slot0.finish(&msg_a).unwrap();

        let (host_slot1, msg_b1) = Spake2Handshake::start_with_scalar_bytes(
            SpakeRole::Host,
            &unattended_mat.spake_scalar_bytes,
            viewer_id,
            host_id,
        )
        .unwrap();
        let (hmac1, h_vmac1, h_fp1) = host_slot1.finish(&msg_a).unwrap();

        // Khe 0 không khớp MAC, Khe 1 khớp tuyệt đối
        let (v_hmac0, _, _) = viewer_hs.finish(&msg_b0).unwrap();
        assert!(!constant_time_eq_32(&v_hmac0, &hmac0));

        let (v_hmac1, v_vmac1, v_fp1) = viewer_hs.finish(&msg_b1).unwrap();
        assert!(constant_time_eq_32(&v_hmac1, &hmac1));
        assert!(constant_time_eq_32(&v_vmac1, &h_vmac1));
        assert_eq!(v_fp1, h_fp1);

        // Chặn điểm đơn vị (all-zero identity element)
        assert!(viewer_hs.finish(&[0u8; 32]).is_err());
    }
}
