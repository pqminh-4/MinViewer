use arboard::{Clipboard, ImageData};
use mv_protocol::ClipboardPacket;
use std::borrow::Cow;
use std::io::Cursor;
use xxhash_rust::xxh3::xxh3_64;

const MAX_CLIPBOARD_TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_CLIPBOARD_RAW_IMAGE_BYTES: usize = 32 * 1024 * 1024;
const MAX_CLIPBOARD_PNG_BYTES: usize = 8 * 1024 * 1024;

/// Bộ cầu nối đồng bộ Clipboard hai chiều (Văn bản Unicode & Hình ảnh PNG) có chống lặp vô hạn
pub struct ClipboardBridge {
    clipboard: Option<Clipboard>,
    last_seen_hash: u64,
}

impl Default for ClipboardBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardBridge {
    pub fn new() -> Self {
        Self {
            clipboard: Clipboard::new().ok(),
            last_seen_hash: 0,
        }
    }

    /// Kiểm tra xem Clipboard của hệ điều hành vừa có nội dung mới do người dùng Copy hay không
    pub fn poll_local_change(&mut self) -> Option<ClipboardPacket> {
        let cb = self.clipboard.as_mut()?;

        // Ưu tiên kiểm tra văn bản Unicode trước (nếu quá 2MB thì dừng ngay, không rơi nhầm sang nhánh đọc ảnh)
        if let Ok(text) = cb.get_text() {
            if text.is_empty() || text.len() > MAX_CLIPBOARD_TEXT_BYTES {
                return None;
            }
            let h = xxh3_64(text.as_bytes());
            if h != self.last_seen_hash {
                self.last_seen_hash = h;
                return Some(ClipboardPacket::Text {
                    origin_hash: h,
                    text,
                });
            }
            return None;
        }

        // Kiểm tra hình ảnh chụp màn hình / ảnh copy trên Clipboard (giới hạn <= 8MB PNG)
        if let Ok(img) = cb.get_image() {
            if img.width > 0 && img.height > 0 && img.bytes.len() <= MAX_CLIPBOARD_RAW_IMAGE_BYTES {
                let h = xxh3_64(&img.bytes) ^ ((img.width as u64) << 32) ^ (img.height as u64);
                if h != self.last_seen_hash {
                    if let Some(png_bytes) =
                        encode_rgba_to_png(img.width as u32, img.height as u32, &img.bytes)
                    {
                        if png_bytes.len() <= MAX_CLIPBOARD_PNG_BYTES {
                            self.last_seen_hash = h;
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
        }

        None
    }

    /// Áp dụng gói dữ liệu Clipboard nhận được từ đối tác vào hệ điều hành mà không kích hoạt vòng lặp phản hồi
    pub fn apply_remote_packet(&mut self, pkt: ClipboardPacket) {
        let Some(cb) = self.clipboard.as_mut() else {
            return;
        };

        match pkt {
            ClipboardPacket::Text { origin_hash, text } => {
                if text.len() > MAX_CLIPBOARD_TEXT_BYTES {
                    return;
                }
                let h = xxh3_64(text.as_bytes());
                if h == self.last_seen_hash || origin_hash == self.last_seen_hash {
                    return;
                }
                self.last_seen_hash = h;
                let _ = cb.set_text(text);
            }
            ClipboardPacket::ImagePng {
                origin_hash,
                png_bytes,
                ..
            } => {
                if png_bytes.len() > MAX_CLIPBOARD_PNG_BYTES || origin_hash == self.last_seen_hash {
                    return;
                }
                if let Some((w, h, rgba)) = decode_png_to_rgba(&png_bytes) {
                    let computed = xxh3_64(&rgba) ^ ((w as u64) << 32) ^ (h as u64);
                    self.last_seen_hash = computed;
                    let _ = cb.set_image(ImageData {
                        width: w as usize,
                        height: h as usize,
                        bytes: Cow::Owned(rgba),
                    });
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
    let decoder = png::Decoder::new(Cursor::new(png_bytes));
    let mut reader = decoder.read_info().ok()?;
    let out_len = reader.output_buffer_size();
    if out_len > MAX_CLIPBOARD_RAW_IMAGE_BYTES {
        return None;
    }
    let mut buf = vec![0u8; out_len];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());

    match info.color_type {
        png::ColorType::Rgba => Some((info.width, info.height, buf)),
        png::ColorType::Rgb => {
            let mut rgba = Vec::with_capacity((info.width * info.height * 4) as usize);
            for rgb in buf.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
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
