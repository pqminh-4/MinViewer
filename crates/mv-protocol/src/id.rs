use crate::ProtocolError;
use rand::Rng;

/// Bảng ký tự sinh mật khẩu phiên rõ ràng, loại bỏ các ký tự dễ nhầm lẫn (0/O, 1/I/l)
const PASSWORD_ALPHABET: &[u8] = b"23456789abcdefghjkmnpqrstuvwxyz";

/// Tính chữ số kiểm tra Luhn cho chuỗi 8 chữ số đầu tiên
fn compute_luhn_check_digit(eight_digits: &[u8; 8]) -> u8 {
    let mut sum: u32 = 0;
    // Duyệt từ phải sang trái trên 8 chữ số, vị trí ngoài cùng bên phải (index 7) nhân đôi trong Luhn khi kèm check digit
    for (idx, &d) in eight_digits.iter().rev().enumerate() {
        let mut val = (d - b'0') as u32;
        if idx % 2 == 0 {
            val *= 2;
            if val > 9 {
                val -= 9;
            }
        }
        sum += val;
    }
    ((10 - (sum % 10)) % 10) as u8
}

/// Dẫn xuất tất định Partner ID 9 chữ số từ khóa định danh 32-byte (Ed25519 PublicKey / EndpointId).
/// Chữ số đầu luôn nằm trong khoảng 1..=9 và chữ số thứ 9 là Luhn Checksum chống gõ nhầm.
pub fn derive_partner_id(endpoint_id: &[u8; 32]) -> String {
    let derived = blake3::derive_key("MinViewer-Partner-ID-v1", endpoint_id);
    let raw_u64 = u64::from_le_bytes([
        derived[0], derived[1], derived[2], derived[3], derived[4], derived[5], derived[6],
        derived[7],
    ]);
    // Sinh số 8 chữ số trong đoạn 10_000_000 ..= 99_999_999
    let base_8 = 10_000_000u64 + (raw_u64 % 90_000_000u64);
    let base_str = format!("{base_8:08}");
    let b = base_str.as_bytes();
    let bytes = [b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]];
    let check = compute_luhn_check_digit(&bytes);
    format!("{base_str}{check}")
}

/// Định dạng chuỗi 9 chữ số thành dạng dễ đọc `XXX XXX XXX` giống UltraViewer / TeamViewer
pub fn format_partner_id(raw_or_formatted: &str) -> String {
    let digits: String = raw_or_formatted
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    if digits.len() == 9 {
        format!("{} {} {}", &digits[0..3], &digits[3..6], &digits[6..9])
    } else {
        raw_or_formatted.trim().to_string()
    }
}

/// Chuẩn hóa và kiểm tra tính hợp lệ (bao gồm Luhn checksum) của Partner ID 9 số.
/// Chỉ chấp nhận chữ số ASCII cùng các ký tự phân tách hợp lệ (` `, `-`, `_`).
pub fn normalize_partner_id(input: &str) -> Result<String, ProtocolError> {
    if input
        .chars()
        .any(|c| !c.is_ascii_digit() && !matches!(c, ' ' | '-' | '_' | '\t' | '\r' | '\n'))
    {
        return Err(ProtocolError::InvalidPartnerId(input.to_string()));
    }
    let digits: String = input.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 9 || digits.starts_with('0') {
        return Err(ProtocolError::InvalidPartnerId(input.to_string()));
    }
    let b = digits.as_bytes();
    let first_eight = [b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]];
    let expected_check = compute_luhn_check_digit(&first_eight);
    let actual_check = b[8] - b'0';
    if expected_check != actual_check {
        return Err(ProtocolError::InvalidPartnerId(input.to_string()));
    }
    Ok(digits)
}

/// Kiểm tra nhanh Partner ID có hợp lệ hay không
pub fn validate_partner_id(input: &str) -> bool {
    normalize_partner_id(input).is_ok()
}

/// Chuẩn hóa mật khẩu phiên (bỏ khoảng trắng hai đầu, giữ nguyên chữ hoa/thường, yêu cầu 4..=128 ký tự Unicode)
pub fn normalize_password(password: &str) -> Result<String, ProtocolError> {
    let trimmed = password.trim();
    let char_count = trimmed.chars().count();
    if !(4..=128).contains(&char_count) {
        return Err(ProtocolError::InvalidPassword);
    }
    Ok(trimmed.to_string())
}

/// Sinh mật khẩu phiên ngẫu nhiên an toàn gồm 6 ký tự dễ đọc (ví dụ: `k9p4x2`)
pub fn generate_session_password() -> String {
    let mut rng = rand::rng();
    (0..6)
        .map(|_| {
            let idx = rng.random_range(0..PASSWORD_ALPHABET.len());
            PASSWORD_ALPHABET[idx] as char
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partner_id_generation_and_luhn_validation() {
        let sample_key = [42u8; 32];
        let id = derive_partner_id(&sample_key);
        assert_eq!(id.len(), 9);
        assert!(!id.starts_with('0'));

        let formatted = format_partner_id(&id);
        assert_eq!(formatted.len(), 11);
        assert_eq!(normalize_partner_id(&formatted).unwrap(), id);

        // Đổi 1 chữ số bất kỳ phải bị phát hiện lỗi gõ nhầm ngay lập tức
        let mut corrupted = id.clone().into_bytes();
        corrupted[3] = if corrupted[3] == b'5' { b'6' } else { b'5' };
        let corrupted_str = String::from_utf8(corrupted).unwrap();
        assert!(normalize_partner_id(&corrupted_str).is_err());
    }

    #[test]
    fn session_password_entropy_and_format() {
        let pw1 = generate_session_password();
        let pw2 = generate_session_password();
        assert_eq!(pw1.len(), 6);
        assert_ne!(pw1, pw2);
        assert!(normalize_password(&pw1).is_ok());
        assert!(normalize_password("12").is_err());
        // 2 ký tự UTF-8 nhiều byte (6 bytes) vẫn phải bị từ chối vì < 4 ký tự
        assert!(normalize_password("ệệ").is_err());
        // Mật khẩu quá dài (>128 ký tự) phải bị từ chối chống DoS Argon2id
        assert!(normalize_password(&"a".repeat(129)).is_err());
    }

    #[test]
    fn partner_id_rejects_leading_zero_and_junk_chars() {
        let sample_key = [42u8; 32];
        let id = derive_partner_id(&sample_key);
        let dashed = format!("{}-{}-{}", &id[0..3], &id[3..6], &id[6..9]);
        assert_eq!(normalize_partner_id(&dashed).unwrap(), id);
        assert!(normalize_partner_id(&format!("abc{id}")).is_err());
        assert!(normalize_partner_id("012345674").is_err());
    }
}
