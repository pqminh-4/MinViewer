use mainline::{async_dht::AsyncDht, Dht, MutableItem, SigningKey};
use mv_protocol::{
    decrypt_dht_payload, derive_dht_slot, encrypt_dht_payload, normalize_partner_id,
    normalize_password, DhtSlotKeys, PeerRecordPayload, ProtocolError,
};
use std::net::Ipv4Addr;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::{debug, warn};

/// Muối định danh cố định cho bản ghi BEP-44 của MinViewer trên Mainline DHT
const MINVIEWER_DHT_SALT: &[u8] = b"mv-dht-v1";

/// Bộ quản lý xuất bản và tra cứu địa chỉ kết nối P2P mã hóa trên mạng BitTorrent Mainline DHT (BEP-44)
#[derive(Clone)]
pub struct MainlineDhtDirectory {
    dht: AsyncDht,
}

impl MainlineDhtDirectory {
    /// Kết nối vào mạng BitTorrent Mainline DHT công cộng toàn cầu (không dùng server trung gian riêng)
    pub fn connect_global() -> Result<Self, String> {
        let dht = Dht::client()
            .map_err(|e| format!("Không thể khởi tạo client Mainline DHT: {e}"))?
            .as_async();
        Ok(Self { dht })
    }

    /// Khởi tạo node DHT với danh sách bootstrap tùy chỉnh (chỉ bind loopback khi toàn bộ bootstrap là localhost)
    pub fn with_bootstrap(bootstrap_nodes: &[String]) -> Result<Self, String> {
        let all_local = !bootstrap_nodes.is_empty()
            && bootstrap_nodes.iter().all(|n| {
                let lower = n.trim().to_ascii_lowercase();
                lower.starts_with("127.") || lower.starts_with("localhost:")
            });
        let bind_ip = if all_local {
            Ipv4Addr::LOCALHOST
        } else {
            Ipv4Addr::UNSPECIFIED
        };
        let dht = Dht::builder()
            .bootstrap(bootstrap_nodes)
            .bind_address(bind_ip)
            .build()
            .map_err(|e| format!("Không thể khởi tạo node DHT tùy chỉnh: {e}"))?
            .as_async();
        Ok(Self { dht })
    }

    /// Xuất bản bản ghi địa chỉ sử dụng trực tiếp bộ khóa khe DHT đã dẫn xuất sẵn (hỗ trợ DPAPI Unattended)
    pub async fn publish_peer_slot_with_keys(
        &self,
        slot_keys: &DhtSlotKeys,
        record: &PeerRecordPayload,
    ) -> Result<(), String> {
        let encrypted =
            encrypt_dht_payload(&slot_keys.cipher_key, record).map_err(|e| e.to_string())?;
        let signer = SigningKey::from_bytes(&slot_keys.signing_seed);
        let pub_key_bytes = signer.verifying_key().to_bytes();

        let now_seq = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;

        let seq = match self
            .dht
            .get_mutable_most_recent(&pub_key_bytes, Some(MINVIEWER_DHT_SALT))
            .await
        {
            Some(existing) => {
                let prev_seq = existing.seq();
                now_seq.max(prev_seq.saturating_add(1))
            }
            None => now_seq,
        };

        let item = MutableItem::new(signer, &encrypted, seq, Some(MINVIEWER_DHT_SALT));
        // Bỏ CAS cứng vì mạng DHT có node churn mang seq cũ; BEP-44 đã tự đảm bảo seq tăng đơn điệu
        match self.dht.put_mutable(item, None).await {
            Ok(outcome) => {
                debug!(
                    target_id = %outcome.target,
                    stored_at = outcome.stored_at,
                    "Đã xuất bản khe P2P mã hóa lên Mainline DHT"
                );
                Ok(())
            }
            Err(e) => {
                warn!("Xuất bản khe Mainline DHT gặp cảnh báo: {e}");
                Err(format!("Xuất bản DHT chưa hoàn tất: {e}"))
            }
        }
    }

    /// Xuất bản bản ghi địa chỉ của máy Host được mã hóa bằng `(partner_id + password)` lên Mainline DHT
    pub async fn publish_peer_slot(
        &self,
        partner_id: &str,
        password: &str,
        record: &PeerRecordPayload,
    ) -> Result<(), String> {
        let norm_id = normalize_partner_id(partner_id).map_err(|e| e.to_string())?;
        let norm_pw = normalize_password(password).map_err(|e| e.to_string())?;
        let slot_keys = tokio::task::spawn_blocking(move || derive_dht_slot(&norm_id, &norm_pw))
            .await
            .map_err(|e| format!("Lỗi luồng dẫn xuất khóa DHT: {e}"))?
            .map_err(|e| e.to_string())?;
        self.publish_peer_slot_with_keys(&slot_keys, record).await
    }

    /// Tra cứu và giải mã bản ghi kết nối của máy đối tác từ Mainline DHT chỉ bằng `(partner_id + password)`
    pub async fn resolve_peer_slot(
        &self,
        partner_id: &str,
        password: &str,
    ) -> Result<Option<PeerRecordPayload>, ProtocolError> {
        let norm_id = normalize_partner_id(partner_id)?;
        let norm_pw = normalize_password(password)?;
        let slot_keys = tokio::task::spawn_blocking(move || derive_dht_slot(&norm_id, &norm_pw))
            .await
            .map_err(|e| ProtocolError::Crypto(format!("Lỗi luồng dẫn xuất khóa DHT: {e}")))??;

        let signer = SigningKey::from_bytes(&slot_keys.signing_seed);
        let pub_key_bytes = signer.verifying_key().to_bytes();

        let Some(item) = self
            .dht
            .get_mutable_most_recent(&pub_key_bytes, Some(MINVIEWER_DHT_SALT))
            .await
        else {
            return Ok(None);
        };

        let decrypted = decrypt_dht_payload(&slot_keys.cipher_key, item.value())?;
        Ok(Some(decrypted))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mainline::Testnet;
    use mv_protocol::derive_partner_id;

    #[tokio::test]
    async fn mainline_bep44_encrypted_slot_publish_and_resolve_works() {
        let testnet = Testnet::builder(4)
            .build()
            .expect("create local DHT testnet");
        let host_dht = MainlineDhtDirectory::with_bootstrap(&testnet.bootstrap).unwrap();
        let viewer_dht = MainlineDhtDirectory::with_bootstrap(&testnet.bootstrap).unwrap();

        let host_ep_id = [77u8; 32];
        let partner_id = derive_partner_id(&host_ep_id);
        let password = "m8k3x9";

        let record = PeerRecordPayload {
            endpoint_id: host_ep_id,
            direct_addrs: vec!["127.0.0.1:50123".parse().unwrap()],
            relay_url: None,
            hostname: "WIN11-WORKSTATION".into(),
            os_name: "Windows 11".into(),
            published_unix_ms: 1_760_000_123_000,
        };

        host_dht
            .publish_peer_slot(&partner_id, password, &record)
            .await
            .expect("publish to DHT testnet");

        let resolved = viewer_dht
            .resolve_peer_slot(&partner_id, password)
            .await
            .expect("resolve query ok")
            .expect("record found");

        assert_eq!(resolved, record);

        let wrong = viewer_dht
            .resolve_peer_slot(&partner_id, "wrong7")
            .await
            .expect("query ok");
        assert!(wrong.is_none());
    }
}
