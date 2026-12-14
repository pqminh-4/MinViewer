use arboard::{Clipboard, ImageData};
use mv_protocol::ClipboardPacket;
use std::borrow::Cow;
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use xxhash_rust::xxh3::xxh3_64;

const MAX_CLIPBOARD_TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_CLIPBOARD_RAW_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_CLIPBOARD_PNG_BYTES: usize = 8 * 1024 * 1024;

/// Mã băm nội dung do chính ứng dụng MinViewer ghi cục bộ (ví dụ: Copy Mật khẩu / Partner ID)
/// để `ClipboardBridge` tuyệt đối không đồng bộ mật khẩu nhạy cảm sang máy đối tác.
static LAST_INTERNAL_CLIPBOARD_HASH: AtomicU64 = AtomicU64::new(0);

/// Ghi nhận chuỗi do ứng dụng tự copy cục bộ để ngăn rò rỉ sang máy đối tác qua Clipboard Sync
pub fn mark_internal_clipboard_text(text: &str) {
    if !text.is_empty() {
        LAST_INTERNAL_CLIPBOARD_HASH.store(xxh3_64(text.as_bytes()), Ordering::Relaxed);
    }
}

#[cfg(windows)]
fn os_clipboard_sequence_number() -> Option<u32> {
    #[link(name = "user32")]
    extern "system" {
        fn GetClipboardSequenceNumber() -> u32;
    }
    let seq = unsafe { GetClipboardSequenceNumber() };
    if seq == 0 {
        None
    } else {
        Some(seq)
    }
}

#[cfg(not(windows))]
fn os_clipboard_sequence_number() -> Option<u32> {
    None
}

/// Bộ cầu nối đồng bộ Clipboard hai chiều (Văn bản Unicode & Hình ảnh PNG) có chống lặp và chống rò rỉ trước phiên
pub struct ClipboardBridge {
    clipboard: Option<Clipboard>,
    last_seen_hash: Option<u64>,
    last_seq_num: Option<u32>,
}

impl Default for ClipboardBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardBridge {
    pub fn new() -> Self {
        let mut bridge = Self {
            clipboard: Clipboard::new().ok(),
            last_seen_hash: None,
            last_seq_num: None,
        };
        // Khởi tạo trạng thái từ clipboard hiện có để KHÔNG tự động gửi dữ liệu nhạy cảm có sẵn trước khi kết nối
        bridge.seed_from_current();
        bridge
    }

    fn ensure_clipboard(&mut self) -> Option<&mut Clipboard> {
        if self.clipboard.is_none() {
            self.clipboard = Clipboard::new().ok();
        }
        self.clipboard.as_mut()
    }

    fn seed_from_current(&mut self) {
        self.last_seq_num = os_clipboard_sequence_number();
        let Some(cb) = self.clipboard.as_mut() else {
            return;
        };
        if let Ok(text) = cb.get_text() {
            if !text.is_empty() {
                self.last_seen_hash = Some(xxh3_64(text.as_bytes()));
                return;
            }
        }
        if let Ok(img) = cb.get_image() {
            if img.width > 0 && img.height > 0 && img.bytes.len() <= MAX_CLIPBOARD_RAW_IMAGE_BYTES {
                let h = xxh3_64(&img.bytes) ^ ((img.width as u64) << 32) ^ (img.height as u64);
                self.last_seen_hash = Some(h);
            }
        }
    }

    /// Kiểm tra xem Clipboard của hệ điều hành vừa có nội dung mới do người dùng Copy hay không
    pub fn poll_local_change(&mut self) -> Option<ClipboardPacket> {
        let cur_seq = os_clipboard_sequence_number();
        if let (Some(prev), Some(curr)) = (self.last_seq_num, cur_seq) {
            if prev == curr {
                return None;
            }
        }

        let last_seen = self.last_seen_hash;
        let cb = self.ensure_clipboard()?;

        // Ưu tiên kiểm tra văn bản Unicode không rỗng trước; nếu text rỗng thì cho phép kiểm tra ảnh
        if let Ok(text) = cb.get_text() {
            if !text.is_empty() {
                let h = xxh3_64(text.as_bytes());
                self.last_seq_num = cur_seq;
                if text.len() > MAX_CLIPBOARD_TEXT_BYTES {
                    self.last_seen_hash = Some(h);
                    return None;
                }
                if LAST_INTERNAL_CLIPBOARD_HASH.load(Ordering::Relaxed) == h {
                    self.last_seen_hash = Some(h);
                    return None;
                }
                if last_seen != Some(h) {
                    self.last_seen_hash = Some(h);
                    return Some(ClipboardPacket::Text {
                        origin_hash: h,
                        text,
                    });
                }
                return None;
            }
        }

        // Kiểm tra hình ảnh chụp màn hình / ảnh copy trên Clipboard (giới hạn <= 8MB PNG)
        if let Ok(img) = cb.get_image() {
            self.last_seq_num = cur_seq;
            if img.width > 0 && img.height > 0 && img.bytes.len() <= MAX_CLIPBOARD_RAW_IMAGE_BYTES {
                let h = xxh3_64(&img.bytes) ^ ((img.width as u64) << 32) ^ (img.height as u64);
                if last_seen != Some(h) {
                    // Luôn ghi nhận hash để tránh lặp nén lại ảnh vượt ngưỡng 8 MiB ở mỗi chu kỳ poll
                    self.last_seen_hash = Some(h);
                    if let Some(png_bytes) =
                        encode_rgba_to_png(img.width as u32, img.height as u32, &img.bytes)
                    {
                        if png_bytes.len() <= MAX_CLIPBOARD_PNG_BYTES {
                            return Some(ClipboardPacket::ImagePng {
                                origin_hash: h,
                                width: img.width as u32,
                                height: img.height as u32,
                                png_bytes,
                            });
                        }
                    }
                }
            }
            return None;
        }

        self.last_seq_num = cur_seq;
        None
    }

    /// Áp dụng gói dữ liệu Clipboard nhận được từ đối tác vào hệ điều hành mà không kích hoạt vòng lặp phản hồi
    pub fn apply_remote_packet(&mut self, pkt: ClipboardPacket) {
        let last_seen = self.last_seen_hash;
        let Some(cb) = self.ensure_clipboard() else {
            return;
        };

        match pkt {
            ClipboardPacket::Text { origin_hash, text } => {
                if text.is_empty() || text.len() > MAX_CLIPBOARD_TEXT_BYTES {
                    return;
                }
                let h = xxh3_64(text.as_bytes());
                if last_seen == Some(h) || (origin_hash != 0 && last_seen == Some(origin_hash)) {
                    return;
                }
                let mut written = false;
                for _ in 0..3 {
                    if cb.set_text(text.clone()).is_ok() {
                        written = true;
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                if written {
                    self.last_seen_hash = Some(h);
                    self.last_seq_num = os_clipboard_sequence_number();
                }
            }
            ClipboardPacket::ImagePng {
                origin_hash,
                png_bytes,
                ..
            } => {
                if png_bytes.len() > MAX_CLIPBOARD_PNG_BYTES
                    || (origin_hash != 0 && last_seen == Some(origin_hash))
                {
                    return;
                }
                if let Some((w, h, rgba)) = decode_png_to_rgba(&png_bytes) {
                    let computed = xxh3_64(&rgba) ^ ((w as u64) << 32) ^ (h as u64);
                    if last_seen == Some(computed) {
                        return;
                    }
                    let mut written = false;
                    for _ in 0..3 {
                        if cb
                            .set_image(ImageData {
                                width: w as usize,
                                height: h as usize,
                                bytes: Cow::Borrowed(&rgba),
                            })
                            .is_ok()
                        {
                            written = true;
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(15));
                    }
                    if written {
                        self.last_seen_hash = Some(computed);
                        self.last_seq_num = os_clipboard_sequence_number();
                    }
                }
            }
        }
    }
}

fn encode_rgba_to_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
    }
    Some(out)
}

fn decode_png_to_rgba(png_bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    // Tự động chuyển đổi Palette/1-2-4-bit/tRNS và hạ 16-bit về 8-bit an toàn
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let info_hdr = reader.info();
    let rgba_size = (info_hdr.width as usize)
        .checked_mul(info_hdr.height as usize)?
        .checked_mul(4)?;
    if rgba_size == 0 || rgba_size > MAX_CLIPBOARD_RAW_IMAGE_BYTES {
        return None;
    }
    let out_len = reader.output_buffer_size();
    if out_len > MAX_CLIPBOARD_RAW_IMAGE_BYTES {
        return None;
    }
    let mut buf = vec![0u8; out_len];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    buf.truncate(info.buffer_size());

    match info.color_type {
        png::ColorType::Rgba => Some((info.width, info.height, buf)),
        png::ColorType::Rgb => {
            let mut rgba = Vec::with_capacity(rgba_size);
            for rgb in buf.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
            Some((info.width, info.height, rgba))
        }
        png::ColorType::Grayscale => {
            let mut rgba = Vec::with_capacity(rgba_size);
            for &g in &buf {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
            Some((info.width, info.height, rgba))
        }
        png::ColorType::GrayscaleAlpha => {
            let mut rgba = Vec::with_capacity(rgba_size);
            for ga in buf.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[ga[0], ga[0], ga[0], ga[1]]);
            }
            Some((info.width, info.height, rgba))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_clipboard_codec_roundtrip() {
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let png = encode_rgba_to_png(2, 2, &rgba).unwrap();
        let (w, h, decoded) = decode_png_to_rgba(&png).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(decoded, rgba);
    }
}
