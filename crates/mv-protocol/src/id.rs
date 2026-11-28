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
    let raw_u64 = u64::from_le_bytes(derived[0..8].try_into().expect("8 bytes"));
    // Sinh số 8 chữ số trong đoạn 10_000_000 ..= 99_999_999
    let base_8 = 10_000_000u64 + (raw_u64 % 90_000_000u64);
    let base_str = format!("{base_8:08}");
    let bytes: [u8; 8] = base_str.as_bytes().try_into().expect("8 digits");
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

/// Chuẩn hóa và kiểm tra tính hợp lệ (bao gồm Luhn checksum) của Partner ID 9 số
pub fn normalize_partner_id(input: &str) -> Result<String, ProtocolError> {
    let digits: String = input.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 9 || digits.starts_with('0') {
        return Err(ProtocolError::InvalidPartnerId(input.to_string()));
    }
    let bytes = digits.as_bytes();
    let first_eight: [u8; 8] = bytes[0..8].try_into().expect("8 digits");
    let expected_check = compute_luhn_check_digit(&first_eight);
    let actual_check = bytes[8] - b'0';
    if expected_check != actual_check {
        return Err(ProtocolError::InvalidPartnerId(input.to_string()));
    }
    Ok(digits)
}

/// Kiểm tra nhanh Partner ID có hợp lệ hay không
pub fn validate_partner_id(input: &str) -> bool {
    normalize_partner_id(input).is_ok()
}

/// Chuẩn hóa mật khẩu phiên (bỏ khoảng trắng hai đầu, chuyển chữ thường cho mật khẩu tạm thời nếu cần phân biệt rõ)
pub fn normalize_password(password: &str) -> Result<String, ProtocolError> {
    let trimmed = password.trim();
    if trimmed.len() < 4 {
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
    }
}
