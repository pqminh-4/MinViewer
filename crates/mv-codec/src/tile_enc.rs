use crate::{color::extract_bgra_rect_to_rgb, CodecError};
use jpeg_encoder::{ColorType, Encoder as JpegEncoder, SamplingFactor};
use mv_protocol::{QualityPreset, VideoTile};
use xxhash_rust::xxh3::xxh3_64;

const TILE_SIZE: usize = 64;

/// Bộ mã hóa vùng thay đổi (Dirty-Tile JPEG 4:4:4/4:2:0 & LZ4 Lossless) tối ưu cho văn bản sắc nét và băng thông 0 Kbps khi đứng yên
pub struct DirtyTileEncoder {
    preset: QualityPreset,
    last_width: u32,
    last_height: u32,
    prev_hashes: Vec<u64>,
    rgb_scratch: Vec<u8>,
    rgba_scratch: Vec<u8>,
}

impl DirtyTileEncoder {
    pub fn new(preset: QualityPreset) -> Self {
        Self {
            preset,
            last_width: 0,
            last_height: 0,
            prev_hashes: Vec::new(),
            rgb_scratch: Vec::with_capacity(TILE_SIZE * TILE_SIZE * 3),
            rgba_scratch: Vec::with_capacity(TILE_SIZE * TILE_SIZE * 4),
        }
    }

    pub fn set_preset(&mut self, preset: QualityPreset) {
        self.preset = preset;
    }

    pub fn reset_reference(&mut self) {
        self.prev_hashes.fill(0);
    }

    /// Phát hiện các ô 64x64 thay đổi, tự động gộp các ô liền kề theo chiều ngang (Horizontal Run-Length Merging)
    /// để giảm số lượng lần gọi giải mã phía trình xem và tiết kiệm tối đa kích thước header JPEG.
    pub fn encode_changed_tiles(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        stride: usize,
        force_full_frame: bool,
        quality: u8,
    ) -> Result<Option<(Vec<VideoTile>, bool)>, CodecError> {
        self.encode_changed_tiles_mode(bgra, width, height, stride, force_full_frame, quality, false)
    }

    /// Nén các ô thay đổi bằng LZ4 Lossless (siêu nhanh, chữ sắc nét 100% không suy hao cho mạng LAN)
    pub fn encode_changed_tiles_lz4(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        stride: usize,
        force_full_frame: bool,
    ) -> Result<Option<(Vec<VideoTile>, bool)>, CodecError> {
        self.encode_changed_tiles_mode(bgra, width, height, stride, force_full_frame, 100, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_changed_tiles_mode(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        stride: usize,
        force_full_frame: bool,
        quality: u8,
        use_lz4: bool,
    ) -> Result<Option<(Vec<VideoTile>, bool)>, CodecError> {
        let w = width as usize;
        let h = height as usize;
        let cols = w.div_ceil(TILE_SIZE);
        let rows = h.div_ceil(TILE_SIZE);

        let is_new_dim = self.last_width != width || self.last_height != height;
        if is_new_dim {
            self.last_width = width;
            self.last_height = height;
            self.prev_hashes = vec![0u64; cols * rows];
        }

        let full = force_full_frame || is_new_dim;
        if full {
            let tile = if use_lz4 {
                self.encode_rect_lz4(bgra, stride, 0, 0, w, h)
            } else {
                self.encode_rect_jpeg(bgra, stride, 0, 0, w, h, quality)?
            };
            for r in 0..rows {
                for c in 0..cols {
                    let idx = r * cols + c;
                    self.prev_hashes[idx] = Self::hash_tile(bgra, stride, w, h, c, r);
                }
            }
            return Ok(Some((vec![tile], true)));
        }

        // Thu thập hash mới nhưng CHỈ cập nhật `prev_hashes` sau khi nén thành công để tránh lệch trạng thái khi lỗi
        let mut dirty_flags = vec![false; cols * rows];
        let mut pending_hashes: Vec<(usize, u64)> = Vec::new();
        for r in 0..rows {
            for c in 0..cols {
                let idx = r * cols + c;
                let h_val = Self::hash_tile(bgra, stride, w, h, c, r);
                if h_val != self.prev_hashes[idx] {
                    pending_hashes.push((idx, h_val));
                    dirty_flags[idx] = true;
                }
            }
        }

        let dirty_count = pending_hashes.len();
        if dirty_count == 0 {
            return Ok(None);
        }

        if dirty_count * 100 >= (cols * rows) * 60 {
            let tile = if use_lz4 {
                self.encode_rect_lz4(bgra, stride, 0, 0, w, h)
            } else {
                self.encode_rect_jpeg(bgra, stride, 0, 0, w, h, quality)?
            };
            for (idx, h_val) in pending_hashes {
                self.prev_hashes[idx] = h_val;
            }
            return Ok(Some((vec![tile], true)));
        }

        let mut tiles = Vec::new();
        for r in 0..rows {
            let mut c = 0;
            while c < cols {
                if !dirty_flags[r * cols + c] {
                    c += 1;
                    continue;
                }
                let start_c = c;
                while c < cols && dirty_flags[r * cols + c] {
                    c += 1;
                }
                let rx = start_c * TILE_SIZE;
                let ry = r * TILE_SIZE;
                let rw = ((c * TILE_SIZE).min(w)) - rx;
                let rh = ((ry + TILE_SIZE).min(h)) - ry;
                let tile = if use_lz4 {
                    self.encode_rect_lz4(bgra, stride, rx, ry, rw, rh)
                } else {
                    self.encode_rect_jpeg(bgra, stride, rx, ry, rw, rh, quality)?
                };
                tiles.push(tile);
            }
        }

        for (idx, h_val) in pending_hashes {
            self.prev_hashes[idx] = h_val;
        }
        Ok(Some((tiles, false)))
    }

    fn hash_tile(
        bgra: &[u8],
        stride: usize,
        frame_w: usize,
        frame_h: usize,
        col: usize,
        row: usize,
    ) -> u64 {
        let x = col * TILE_SIZE;
        let y = row * TILE_SIZE;
        let w = TILE_SIZE.min(frame_w - x);
        let h = TILE_SIZE.min(frame_h - y);
        let mut acc: u64 = 0x9E37_79B9_7F4A_7C15;
        for dy in 0..h {
            let line = &bgra[(y + dy) * stride + x * 4..(y + dy) * stride + (x + w) * 4];
            let line_h = xxh3_64(line);
            acc = acc
                .rotate_left(13)
                .wrapping_mul(0xBF58_476D_1CE4_E5B9)
                ^ line_h.wrapping_add(dy as u64);
        }
        acc
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_rect_jpeg(
        &mut self,
        bgra: &[u8],
        stride: usize,
        rx: usize,
        ry: usize,
        rw: usize,
        rh: usize,
        quality: u8,
    ) -> Result<VideoTile, CodecError> {
        extract_bgra_rect_to_rgb(bgra, stride, rx, ry, rw, rh, &mut self.rgb_scratch);
        let mut jpeg_bytes = Vec::with_capacity((rw * rh) / 3 + 512);
        let mut encoder = JpegEncoder::new(&mut jpeg_bytes, quality);

        // Chế độ UltraSharp giữ nguyên Chroma 4:4:4 để chữ code / Excel không bị nhòe viền màu!
        let sampling = match self.preset {
            QualityPreset::UltraSharp => SamplingFactor::R_4_4_4,
            QualityPreset::Balanced => SamplingFactor::R_4_2_2,
            QualityPreset::Speed => SamplingFactor::R_4_2_0,
        };
        encoder.set_sampling_factor(sampling);
        encoder
            .encode(&self.rgb_scratch, rw as u16, rh as u16, ColorType::Rgb)
            .map_err(|e| CodecError::Tile(e.to_string()))?;

        Ok(VideoTile {
            x: rx as u16,
            y: ry as u16,
            width: rw as u16,
            height: rh as u16,
            payload: jpeg_bytes,
        })
    }

    fn encode_rect_lz4(
        &mut self,
        bgra: &[u8],
        stride: usize,
        rx: usize,
        ry: usize,
        rw: usize,
        rh: usize,
    ) -> VideoTile {
        let needed = rw * rh * 4;
        self.rgba_scratch.clear();
        if self.rgba_scratch.capacity() < needed {
            self.rgba_scratch.reserve(needed);
        }
        for row in 0..rh {
            let line = &bgra[(ry + row) * stride + rx * 4..(ry + row) * stride + (rx + rw) * 4];
            for px in line.as_chunks::<4>().0 {
                self.rgba_scratch.push(px[2]); // R
                self.rgba_scratch.push(px[1]); // G
                self.rgba_scratch.push(px[0]); // B
                self.rgba_scratch.push(255); // A
            }
        }
        let payload = lz4_flex::compress(&self.rgba_scratch);
        VideoTile {
            x: rx as u16,
            y: ry as u16,
            width: rw as u16,
            height: rh as u16,
            payload,
        }
    }
}

/// Giải nén một ô `VideoTile` nén bằng LZ4 (do `encode_changed_tiles_lz4` tạo) sang bộ đệm RGBA8 nguyên gốc.
pub fn decompress_lz4_tile_rgba(tile: &VideoTile) -> Result<Vec<u8>, CodecError> {
    const MAX_TILE_BYTES: usize = 64 * 1024 * 1024;
    let w = usize::from(tile.width);
    let h = usize::from(tile.height);
    if w == 0 || h == 0 {
        return Err(CodecError::InvalidDimensions(w as u32, h as u32));
    }
    let expected_len = w
        .checked_mul(h)
        .and_then(|px| px.checked_mul(4))
        .filter(|&len| len <= MAX_TILE_BYTES)
        .ok_or(CodecError::InvalidDimensions(w as u32, h as u32))?;
    let rgba = lz4_flex::decompress(&tile.payload, expected_len)
        .map_err(|e| CodecError::Tile(format!("Giải nén LZ4 tile thất bại: {e}")))?;
    if rgba.len() != expected_len {
        return Err(CodecError::Tile(format!(
            "Kích thước tile LZ4 không khớp: nhận {} byte, kỳ vọng {} byte",
            rgba.len(),
            expected_len
        )));
    }
    Ok(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lz4_tile_roundtrip_preserves_exact_rgba_pixels() {
        let width = 8u32;
        let height = 4u32;
        let stride = (width as usize) * 4;
        let mut bgra = vec![0u8; stride * (height as usize)];
        for y in 0..height as usize {
            for x in 0..width as usize {
                let off = y * stride + x * 4;
                bgra[off] = (x * 20) as u8; // B
                bgra[off + 1] = (y * 50) as u8; // G
                bgra[off + 2] = ((x + y) * 15) as u8; // R
                bgra[off + 3] = 255; // A
            }
        }

        let mut enc = DirtyTileEncoder::new(QualityPreset::UltraSharp);
        let (tiles, is_full) = enc
            .encode_changed_tiles_lz4(&bgra, width, height, stride, true)
            .unwrap()
            .expect("keyframe should produce tiles");
        assert!(is_full);
        assert_eq!(tiles.len(), 1);

        let rgba = decompress_lz4_tile_rgba(&tiles[0]).unwrap();
        assert_eq!(rgba.len(), (width * height * 4) as usize);
        for y in 0..height as usize {
            for x in 0..width as usize {
                let off = (y * width as usize + x) * 4;
                assert_eq!(rgba[off], ((x + y) * 15) as u8);
                assert_eq!(rgba[off + 1], (y * 50) as u8);
                assert_eq!(rgba[off + 2], (x * 20) as u8);
                assert_eq!(rgba[off + 3], 255);
            }
        }
    }
}
