use crate::{color::extract_bgra_rect_to_rgb, CodecError};
use jpeg_encoder::{ColorType, Encoder as JpegEncoder, SamplingFactor};
use mv_protocol::{QualityPreset, VideoTile};
use xxhash_rust::xxh3::xxh3_64;

const TILE_SIZE: usize = 64;

/// Bộ mã hóa vùng thay đổi (Dirty-Tile 4:4:4 / 4:2:0) tối ưu cho văn bản sắc nét và băng thông 0 Kbps khi đứng yên
pub struct DirtyTileEncoder {
    preset: QualityPreset,
    grid_cols: usize,
    grid_rows: usize,
    last_width: u32,
    last_height: u32,
    prev_hashes: Vec<u64>,
    rgb_scratch: Vec<u8>,
}

impl DirtyTileEncoder {
    pub fn new(preset: QualityPreset) -> Self {
        Self {
            preset,
            grid_cols: 0,
            grid_rows: 0,
            last_width: 0,
            last_height: 0,
            prev_hashes: Vec::new(),
            rgb_scratch: Vec::with_capacity(TILE_SIZE * TILE_SIZE * 3),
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
        let w = width as usize;
        let h = height as usize;
        let cols = w.div_ceil(TILE_SIZE);
        let rows = h.div_ceil(TILE_SIZE);

        let is_new_dim = self.last_width != width || self.last_height != height;
        if is_new_dim {
            self.last_width = width;
            self.last_height = height;
            self.grid_cols = cols;
            self.grid_rows = rows;
            self.prev_hashes.assign(vec![0u64; cols * rows]);
        }

        let full = force_full_frame || is_new_dim;
        if full {
            let tile = self.encode_rect(bgra, stride, 0, 0, w, h, quality)?;
            // Cập nhật bảng hash tham chiếu
            for r in 0..rows {
                for c in 0..cols {
                    let idx = r * cols + c;
                    self.prev_hashes[idx] = Self::hash_tile(bgra, stride, w, h, c, r);
                }
            }
            return Ok(Some((vec![tile], true)));
        }

        // Đánh dấu những ô có sự thay đổi pixel thực sự
        let mut dirty_flags = vec![false; cols * rows];
        let mut dirty_count = 0usize;
        for r in 0..rows {
            for c in 0..cols {
                let idx = r * cols + c;
                let h_val = Self::hash_tile(bgra, stride, w, h, c, r);
                if h_val != self.prev_hashes[idx] {
                    self.prev_hashes[idx] = h_val;
                    dirty_flags[idx] = true;
                    dirty_count += 1;
                }
            }
        }

        if dirty_count == 0 {
            return Ok(None);
        }

        // Nếu hơn 60% màn hình thay đổi (ví dụ đang cuộn trang web lớn hoặc xem video), gộp thành 1 khung toàn màn hình
        if dirty_count * 100 >= (cols * rows) * 60 {
            let tile = self.encode_rect(bgra, stride, 0, 0, w, h, quality)?;
            return Ok(Some((vec![tile], true)));
        }

        // Gộp các ô bẩn liên tiếp trên cùng một hàng thành một dải chữ nhật lớn hơn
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
                tiles.push(self.encode_rect(bgra, stride, rx, ry, rw, rh, quality)?);
            }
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
            acc = acc.rotate_left(7) ^ xxh3_64(line);
        }
        acc
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_rect(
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
}

trait VecAssignExt<T> {
    fn assign(&mut self, values: Vec<T>);
}

impl<T> VecAssignExt<T> for Vec<T> {
    fn assign(&mut self, values: Vec<T>) {
        *self = values;
    }
}
