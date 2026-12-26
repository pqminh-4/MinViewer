use crate::{color::yuv420_to_rgba_into, CodecError};
use mv_protocol::{VideoCodec, VideoFramePacket};
use openh264::{
    decoder::{Decoder, DecoderConfig},
    formats::YUVSource,
    OpenH264API,
};
use zune_jpeg::{
    zune_core::{colorspace::ColorSpace, options::DecoderOptions},
    JpegDecoder,
};

/// Trần kích thước giải mã chống tấn công OOM DoS (tối đa 8K / 33.1M điểm ảnh ≈ 132 MiB RGBA)
pub const MAX_DECODE_WIDTH: u32 = 7680;
pub const MAX_DECODE_HEIGHT: u32 = 4320;
pub const MAX_DECODE_PIXELS: usize = 7680 * 4320;
const MAX_TILES_PER_FRAME: usize = 4096;

/// Khung hình RGBA8 đã giải mã hoàn chỉnh sẵn sàng hiển thị trực tiếp lên Slint `SharedPixelBuffer`.
#[derive(Debug, Clone)]
pub struct DecodedRgbaFrame {
    pub frame_seq: u64,
    pub monitor_index: u8,
    pub width: u32,
    pub height: u32,
    pub is_keyframe: bool,
    pub rgba: Vec<u8>,
}

/// Bộ giải mã video hợp nhất thuần Rust (H.264 Annex-B qua OpenH264 + Dirty-Tile JPEG qua zune-jpeg + LZ4).
/// Duy trì một bộ đệm RGBA8 liên tục nên các ô cập nhật từng phần (Dirty Tiles) được vẽ đè trực tiếp
/// mà không cần trình duyệt hay Canvas2D.
pub struct UnifiedVideoDecoder {
    h264: Option<Decoder>,
    width: u32,
    height: u32,
    rgba_buf: Vec<u8>,
    has_valid_frame: bool,
}

impl Default for UnifiedVideoDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl UnifiedVideoDecoder {
    pub fn new() -> Self {
        Self {
            h264: None,
            width: 0,
            height: 0,
            rgba_buf: Vec::new(),
            has_valid_frame: false,
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn reset(&mut self) {
        self.h264 = None;
        self.width = 0;
        self.height = 0;
        self.rgba_buf.clear();
        self.has_valid_frame = false;
    }

    /// Tham chiếu trực tiếp tới bộ đệm RGBA8 hiện tại (0 cấp phát thêm nếu người gọi tự copy sang `SharedPixelBuffer`).
    pub fn current_rgba(&self) -> Option<(u32, u32, &[u8])> {
        if self.has_valid_frame && self.width > 0 && self.height > 0 {
            Some((self.width, self.height, &self.rgba_buf))
        } else {
            None
        }
    }

    /// Giải mã một `VideoFramePacket` và cập nhật bộ đệm RGBA8 nội bộ.
    /// Trả về `Ok(true)` nếu có khung hình mới sẵn sàng hiển thị, `Ok(false)` nếu bộ giải mã đang chờ keyframe.
    pub fn decode_into_buffer(&mut self, pkt: &VideoFramePacket) -> Result<bool, CodecError> {
        let w = pkt.frame_width as u32;
        let h = pkt.frame_height as u32;
        let pixels = (w as usize).saturating_mul(h as usize);
        if w == 0
            || h == 0
            || w > MAX_DECODE_WIDTH
            || h > MAX_DECODE_HEIGHT
            || pixels > MAX_DECODE_PIXELS
        {
            return Err(CodecError::InvalidDimensions(w, h));
        }

        match pkt.codec {
            VideoCodec::H264AnnexB => self.decode_h264(pkt),
            VideoCodec::DirtyTilesJpeg => {
                // Giải phóng DPB H.264 cũ khi chuyển sang chế độ Tiles để tránh trạng thái rác khi quay lại H.264
                self.h264 = None;
                self.decode_dirty_jpeg(pkt)
            }
            VideoCodec::DirtyTilesLz4 => {
                self.h264 = None;
                self.decode_dirty_lz4(pkt)
            }
        }
    }

    /// Tiện ích giải mã và nhân bản thành `DecodedRgbaFrame` độc lập để gửi qua kênh bất đồng bộ sang UI thread.
    pub fn decode_packet(
        &mut self,
        pkt: &VideoFramePacket,
    ) -> Result<Option<DecodedRgbaFrame>, CodecError> {
        if !self.decode_into_buffer(pkt)? {
            return Ok(None);
        }
        Ok(Some(DecodedRgbaFrame {
            frame_seq: pkt.frame_seq,
            monitor_index: pkt.monitor_index,
            width: self.width,
            height: self.height,
            is_keyframe: pkt.is_keyframe,
            rgba: self.rgba_buf.clone(),
        }))
    }

    fn ensure_framebuffer(&mut self, width: u32, height: u32) {
        let needed = (width as usize) * (height as usize) * 4;
        if self.width != width || self.height != height || self.rgba_buf.len() != needed {
            self.width = width;
            self.height = height;
            self.rgba_buf.clear();
            self.rgba_buf.resize(needed, 0);
            // Alpha mặc định = 255 để không bị trong suốt trước khi tile đầu tiên phủ kín
            for px in self.rgba_buf.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
    }

    fn decode_h264(&mut self, pkt: &VideoFramePacket) -> Result<bool, CodecError> {
        if pkt.bitstream.is_empty() {
            return Ok(false);
        }

        if self.h264.is_none() {
            let api = OpenH264API::from_source();
            let cfg = DecoderConfig::new();
            let dec = Decoder::with_api_config(api, cfg)
                .map_err(|e| CodecError::H264(format!("Khởi tạo OpenH264 decoder thất bại: {e}")))?;
            self.h264 = Some(dec);
        }

        let dec = self.h264.as_mut().expect("h264 decoder initialized");
        let maybe_yuv = match dec.decode(&pkt.bitstream) {
            Ok(v) => v,
            Err(e) => {
                self.h264 = None;
                return Err(CodecError::H264(format!("Giải mã H.264 thất bại: {e}")));
            }
        };

        let Some(yuv) = maybe_yuv else {
            return Ok(false);
        };

        let (dw, dh) = yuv.dimensions();
        let dpixels = dw.saturating_mul(dh);
        if dw == 0
            || dh == 0
            || dw > MAX_DECODE_WIDTH as usize
            || dh > MAX_DECODE_HEIGHT as usize
            || dpixels > MAX_DECODE_PIXELS
        {
            return Err(CodecError::InvalidDimensions(dw as u32, dh as u32));
        }
        let (ys, us, vs) = yuv.strides();
        self.width = dw as u32;
        self.height = dh as u32;
        yuv420_to_rgba_into(
            yuv.y(),
            yuv.u(),
            yuv.v(),
            ys,
            us,
            vs,
            dw,
            dh,
            &mut self.rgba_buf,
        );
        self.has_valid_frame = true;
        Ok(true)
    }

    fn decode_dirty_jpeg(&mut self, pkt: &VideoFramePacket) -> Result<bool, CodecError> {
        let fw = pkt.frame_width as u32;
        let fh = pkt.frame_height as u32;
        self.ensure_framebuffer(fw, fh);

        if pkt.tiles.is_empty() {
            return Ok(self.has_valid_frame);
        }

        if pkt.tiles.len() > MAX_TILES_PER_FRAME {
            return Err(CodecError::Tile(format!(
                "Quá nhiều ô JPEG trong 1 khung ({} > {MAX_TILES_PER_FRAME})",
                pkt.tiles.len()
            )));
        }

        let fw_usize = fw as usize;
        let fh_usize = fh as usize;
        let opts = DecoderOptions::default()
            .jpeg_set_out_colorspace(ColorSpace::RGBA)
            .set_max_width(MAX_DECODE_WIDTH as usize)
            .set_max_height(MAX_DECODE_HEIGHT as usize);

        for tile in &pkt.tiles {
            if tile.payload.is_empty() || tile.width == 0 || tile.height == 0 {
                continue;
            }
            let mut dec = JpegDecoder::new_with_options(&tile.payload[..], opts);
            let decoded = dec
                .decode()
                .map_err(|e| CodecError::Tile(format!("Giải mã JPEG tile lỗi: {e:?}")))?;
            let (tw, th) = dec
                .dimensions()
                .unwrap_or((tile.width as usize, tile.height as usize));

            let Some(min_bytes) = tw.checked_mul(th).and_then(|px| px.checked_mul(4)) else {
                return Err(CodecError::InvalidDimensions(tw as u32, th as u32));
            };
            if decoded.len() < min_bytes {
                return Err(CodecError::Tile(format!(
                    "Bộ đệm JPEG tile không đủ byte ({} < {})",
                    decoded.len(),
                    min_bytes
                )));
            }

            let dst_x = tile.x as usize;
            let dst_y = tile.y as usize;
            if dst_x >= fw_usize || dst_y >= fh_usize {
                continue;
            }
            let copy_w = tw.min(fw_usize - dst_x);
            let copy_h = th.min(fh_usize - dst_y);

            if dst_x == 0 && dst_y == 0 && copy_w == fw_usize && copy_h == fh_usize && tw == fw_usize
            {
                self.rgba_buf.copy_from_slice(&decoded[..fw_usize * fh_usize * 4]);
            } else {
                let row_bytes = copy_w * 4;
                for row in 0..copy_h {
                    let src_off = row * tw * 4;
                    let dst_off = ((dst_y + row) * fw_usize + dst_x) * 4;
                    self.rgba_buf[dst_off..dst_off + row_bytes]
                        .copy_from_slice(&decoded[src_off..src_off + row_bytes]);
                }
            }
        }

        self.has_valid_frame = true;
        Ok(true)
    }

    fn decode_dirty_lz4(&mut self, pkt: &VideoFramePacket) -> Result<bool, CodecError> {
        let fw = pkt.frame_width as u32;
        let fh = pkt.frame_height as u32;
        self.ensure_framebuffer(fw, fh);

        if pkt.tiles.is_empty() {
            return Ok(self.has_valid_frame);
        }

        if pkt.tiles.len() > MAX_TILES_PER_FRAME {
            return Err(CodecError::Tile(format!(
                "Quá nhiều ô LZ4 trong 1 khung ({} > {MAX_TILES_PER_FRAME})",
                pkt.tiles.len()
            )));
        }

        let fw_usize = fw as usize;
        let fh_usize = fh as usize;

        for tile in &pkt.tiles {
            if tile.payload.is_empty() || tile.width == 0 || tile.height == 0 {
                continue;
            }
            let tw = tile.width as usize;
            let th = tile.height as usize;
            if tw > fw_usize || th > fh_usize {
                return Err(CodecError::InvalidDimensions(tw as u32, th as u32));
            }
            let Some(expected) = tw.checked_mul(th).and_then(|px| px.checked_mul(4)) else {
                return Err(CodecError::InvalidDimensions(tw as u32, th as u32));
            };
            if expected > MAX_DECODE_PIXELS * 4 {
                return Err(CodecError::InvalidDimensions(tw as u32, th as u32));
            }
            let raw = lz4_flex::decompress(&tile.payload, expected)
                .map_err(|e| CodecError::Tile(format!("Giải nén LZ4 tile lỗi: {e}")))?;
            if raw.len() < expected {
                return Err(CodecError::Tile(format!(
                    "Dữ liệu LZ4 thiếu byte ({} < {})",
                    raw.len(),
                    expected
                )));
            }

            let dst_x = tile.x as usize;
            let dst_y = tile.y as usize;
            if dst_x >= fw_usize || dst_y >= fh_usize {
                continue;
            }
            let copy_w = tw.min(fw_usize - dst_x);
            let copy_h = th.min(fh_usize - dst_y);
            let row_bytes = copy_w * 4;

            for row in 0..copy_h {
                let src_off = row * tw * 4;
                let dst_off = ((dst_y + row) * fw_usize + dst_x) * 4;
                self.rgba_buf[dst_off..dst_off + row_bytes]
                    .copy_from_slice(&raw[src_off..src_off + row_bytes]);
            }
        }

        self.has_valid_frame = true;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{color::composite_cursor_rgba, UnifiedVideoEncoder};
    use mv_protocol::QualityPreset;

    #[test]
    fn h264_encode_decode_roundtrip_produces_valid_rgba() {
        let w = 320u32;
        let h = 180u32;
        let stride = (w * 4) as usize;
        let mut bgra = vec![0u8; stride * h as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let off = y * stride + x * 4;
                bgra[off] = 220; // B
                bgra[off + 1] = 110; // G
                bgra[off + 2] = 40; // R
                bgra[off + 3] = 255;
            }
        }

        let mut enc = UnifiedVideoEncoder::new(VideoCodec::H264AnnexB, QualityPreset::Balanced);
        let pkt = enc
            .encode_bgra_frame(&bgra, w, h, stride, 0, 1000)
            .unwrap()
            .expect("H.264 IDR frame must be produced");

        let mut dec = UnifiedVideoDecoder::new();
        let frame = dec
            .decode_packet(&pkt)
            .unwrap()
            .expect("H.264 decoder must output RGBA frame");
        assert_eq!(frame.width, w);
        assert_eq!(frame.height, h);
        assert_eq!(frame.rgba.len(), (w * h * 4) as usize);

        // Kiểm tra pixel ở giữa có màu gần giống R=40, G=110, B=220
        let mid = ((h as usize / 2) * w as usize + (w as usize / 2)) * 4;
        assert!((frame.rgba[mid] as i32 - 40).abs() < 25);
        assert!((frame.rgba[mid + 1] as i32 - 110).abs() < 25);
        assert!((frame.rgba[mid + 2] as i32 - 220).abs() < 25);
        assert_eq!(frame.rgba[mid + 3], 255);
    }

    #[test]
    fn dirty_tiles_jpeg_full_and_partial_roundtrip_updates_only_changed_rect() {
        let w = 256u32;
        let h = 128u32;
        let stride = (w * 4) as usize;
        let mut bgra = vec![0u8; stride * h as usize];
        // Nền xanh lá đậm (B=20, G=180, R=30)
        for px in bgra.as_chunks_mut::<4>().0 {
            px[0] = 20;
            px[1] = 180;
            px[2] = 30;
            px[3] = 255;
        }

        let mut enc =
            UnifiedVideoEncoder::new(VideoCodec::DirtyTilesJpeg, QualityPreset::UltraSharp);
        let pkt1 = enc
            .encode_bgra_frame(&bgra, w, h, stride, 0, 1000)
            .unwrap()
            .expect("initial full tile");
        assert!(pkt1.is_keyframe);

        let mut dec = UnifiedVideoDecoder::new();
        let f1 = dec.decode_packet(&pkt1).unwrap().unwrap();
        assert_eq!(f1.width, w);
        assert_eq!(f1.height, h);

        // Chỉ đổi màu 1 vùng 64x64 góc trên bên trái sang đỏ tươi (B=15, G=20, R=240)
        for y in 0..64usize {
            for x in 0..64usize {
                let off = y * stride + x * 4;
                bgra[off] = 15;
                bgra[off + 1] = 20;
                bgra[off + 2] = 240;
                bgra[off + 3] = 255;
            }
        }
        let pkt2 = enc
            .encode_bgra_frame(&bgra, w, h, stride, 0, 2000)
            .unwrap()
            .expect("partial dirty tile");
        assert!(!pkt2.is_keyframe);
        assert_eq!(pkt2.tiles.len(), 1);

        let f2 = dec.decode_packet(&pkt2).unwrap().unwrap();
        // Vùng (16, 16) đã chuyển đỏ
        let changed = (16 * w as usize + 16) * 4;
        assert!(f2.rgba[changed] > 200);
        assert!(f2.rgba[changed + 1] < 50);

        // Vùng (200, 100) vẫn giữ nguyên xanh lá từ khung 1
        let untouched = (100 * w as usize + 200) * 4;
        assert!(f2.rgba[untouched + 1] > 150);
        assert!(f2.rgba[untouched] < 60);
    }

    #[test]
    fn cursor_alpha_compositing_blends_and_clips_safely() {
        let mut frame = vec![0u8; 8 * 8 * 4];
        for px in frame.as_chunks_mut::<4>().0 {
            px[0] = 100;
            px[1] = 100;
            px[2] = 100;
            px[3] = 255;
        }
        // Con trỏ 2x2: pixel (0,0) trắng đục, (1,0) đỏ 50% alpha, (0,1) trong suốt, (1,1) xanh đục
        let cursor = [
            255, 255, 255, 255, 200, 0, 0, 128, 0, 0, 0, 0, 0, 0, 255, 255,
        ];
        composite_cursor_rgba(&mut frame, 8, 8, &cursor, 2, 2, 6, 6);
        let p00 = (6 * 8 + 6) * 4;
        assert_eq!(&frame[p00..p00 + 4], &[255, 255, 255, 255]);
        let p10 = (6 * 8 + 7) * 4;
        assert!((frame[p10] as i32 - 150).abs() <= 2);
        let p01 = (7 * 8 + 6) * 4;
        assert_eq!(&frame[p01..p01 + 4], &[100, 100, 100, 255]);
        let p11 = (7 * 8 + 7) * 4;
        assert_eq!(&frame[p11..p11 + 4], &[0, 0, 255, 255]);

        // Vẽ ngoài biên không gây panic
        composite_cursor_rgba(&mut frame, 8, 8, &cursor, 2, 2, -1, 7);
    }

    #[test]
    fn dirty_tiles_lz4_lossless_roundtrip_is_pixel_exact() {
        let w = 256u32;
        let h = 128u32;
        let stride = (w * 4) as usize;
        let mut bgra = vec![0u8; stride * h as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let off = y * stride + x * 4;
                bgra[off] = (x & 0xFF) as u8; // B
                bgra[off + 1] = (y & 0xFF) as u8; // G
                bgra[off + 2] = ((x ^ y) & 0xFF) as u8; // R
                bgra[off + 3] = 255;
            }
        }

        let mut enc =
            UnifiedVideoEncoder::new(VideoCodec::DirtyTilesLz4, QualityPreset::UltraSharp);
        let pkt = enc
            .encode_bgra_frame(&bgra, w, h, stride, 0, 1000)
            .unwrap()
            .expect("LZ4 keyframe");
        assert_eq!(pkt.codec, VideoCodec::DirtyTilesLz4);

        let mut dec = UnifiedVideoDecoder::new();
        let out = dec.decode_packet(&pkt).unwrap().expect("decoded LZ4 frame");
        assert_eq!(out.width, w);
        assert_eq!(out.height, h);
        // Pixel-exact kiểm chứng chuyển đổi BGRA -> RGBA không tổn hao
        let idx = (42 * w as usize + 73) * 4;
        assert_eq!(out.rgba[idx], (73 ^ 42) as u8);
        assert_eq!(out.rgba[idx + 1], 42);
        assert_eq!(out.rgba[idx + 2], 73);
        assert_eq!(out.rgba[idx + 3], 255);
    }

    #[test]
    fn decoder_rejects_oversized_oom_dos_dimensions() {
        let mut dec = UnifiedVideoDecoder::new();
        let malicious = VideoFramePacket {
            frame_seq: 1,
            capture_ts_us: 0,
            monitor_index: 0,
            codec: VideoCodec::DirtyTilesLz4,
            is_keyframe: true,
            frame_width: 65535,
            frame_height: 65535,
            bitstream: Vec::new(),
            tiles: Vec::new(),
        };
        assert!(matches!(
            dec.decode_packet(&malicious),
            Err(CodecError::InvalidDimensions(65535, 65535))
        ));
    }
}
