use crate::{color::bgra_to_i420_into, CodecError};
use openh264::{
    encoder::{BitRate, Encoder, EncoderConfig, FrameRate, FrameType, RateControlMode, VuiConfig},
    formats::YUVSlices,
    OpenH264API, Timestamp,
};
use xxhash_rust::xxh3::xxh3_64;

/// Kích thước tối đa an toàn cho OpenH264 (Level 5.2 ~ 4096x2304); vượt mức này hệ thống tự dùng DirtyTilesJpeg
pub const MAX_H264_WIDTH: u32 = 4096;
pub const MAX_H264_HEIGHT: u32 = 2304;

/// Bộ mã hóa H.264 Annex-B độ trễ thấp (Không dùng B-frame, hỗ trợ ép IDR Keyframe tức thời & chuẩn màu BT.601)
pub struct LowLatencyH264Encoder {
    encoder: Encoder,
    width: u32,
    height: u32,
    bitrate_bps: u32,
    frame_step_ms: u64,
    next_ts_ms: u64,
    yuv_buf: Vec<u8>,
    last_frame_hash: Option<u64>,
}

impl LowLatencyH264Encoder {
    pub fn new(
        width: u32,
        height: u32,
        bitrate_bps: u32,
        max_fps: f32,
    ) -> Result<Self, CodecError> {
        if width == 0
            || height == 0
            || width > MAX_H264_WIDTH
            || height > MAX_H264_HEIGHT
            || !width.is_multiple_of(2)
            || !height.is_multiple_of(2)
        {
            return Err(CodecError::InvalidDimensions(width, height));
        }

        let clamped_fps = max_fps.clamp(10.0, 60.0);
        let api = OpenH264API::from_source();
        let cfg = EncoderConfig::new()
            .bitrate(BitRate::from_bps(bitrate_bps))
            .max_frame_rate(FrameRate::from_hz(clamped_fps))
            .rate_control_mode(RateControlMode::Bitrate)
            .skip_frames(true)
            .vui(VuiConfig::bt601());

        let encoder =
            Encoder::with_api_config(api, cfg).map_err(|e| CodecError::H264(e.to_string()))?;

        let y_len = (width * height) as usize;
        let uv_len = y_len / 4;
        let frame_step_ms = (1000.0 / clamped_fps).round().max(16.0) as u64;

        Ok(Self {
            encoder,
            width,
            height,
            bitrate_bps,
            frame_step_ms,
            next_ts_ms: 0,
            yuv_buf: vec![0u8; y_len + 2 * uv_len],
            last_frame_hash: None,
        })
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn bitrate_bps(&self) -> u32 {
        self.bitrate_bps
    }

    /// Chuyển đổi BGRA sang I420 và nén thành dòng bit H.264 Annex-B.
    /// Trả về `Ok(None)` nếu khung hình đứng yên không đổi và không có yêu cầu ép IDR.
    pub fn encode_bgra(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        stride: usize,
        force_idr: bool,
    ) -> Result<Option<(Vec<u8>, bool)>, CodecError> {
        if (width, height) != (self.width, self.height) || stride < (width as usize) * 4 {
            return Err(CodecError::InvalidDimensions(width, height));
        }

        let frame_hash = Self::quick_frame_hash(bgra, width as usize, height as usize, stride);
        if !force_idr && self.last_frame_hash == Some(frame_hash) {
            return Ok(None);
        }

        if force_idr {
            self.encoder.force_intra_frame();
        }

        bgra_to_i420_into(
            bgra,
            width as usize,
            height as usize,
            stride,
            &mut self.yuv_buf,
        );

        let w = width as usize;
        let h = height as usize;
        let y_size = w * h;
        let uv_size = y_size / 4;
        let (y, rest) = self.yuv_buf.split_at(y_size);
        let (u, v) = rest.split_at(uv_size);

        let yuv_slices = YUVSlices::new((y, u, v), (w, h), (w, w / 2, w / 2));
        let ts = Timestamp::from_millis(self.next_ts_ms);
        self.next_ts_ms = self.next_ts_ms.saturating_add(self.frame_step_ms);

        let bitstream = self
            .encoder
            .encode_at(&yuv_slices, ts)
            .map_err(|e| CodecError::H264(e.to_string()))?;

        let frame_type = bitstream.frame_type();
        if matches!(frame_type, FrameType::Skip | FrameType::Invalid) {
            return Ok(None);
        }
        self.last_frame_hash = Some(frame_hash);
        let is_idr = matches!(frame_type, FrameType::IDR | FrameType::I);
        Ok(Some((bitstream.to_vec(), is_idr)))
    }

    fn quick_frame_hash(bgra: &[u8], width: usize, height: usize, stride: usize) -> u64 {
        let mut h: u64 = 0x517C_C1B7_2722_0A95;
        for row in 0..height {
            let line = &bgra[row * stride..row * stride + width * 4];
            h = h.rotate_left(5) ^ xxh3_64(line);
        }
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h264_low_latency_encodes_1080p_idr_without_warnings_and_skips_idle() {
        let width = 1920u32;
        let height = 1080u32;
        let stride = (width * 4) as usize;
        let mut bgra = vec![0u8; stride * height as usize];
        for (i, px) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[0] = (i % 255) as u8;
            px[1] = ((i / 7) % 255) as u8;
            px[2] = ((i / 13) % 255) as u8;
            px[3] = 255;
        }

        let mut enc = LowLatencyH264Encoder::new(width, height, 5_500_000, 60.0).unwrap();
        let (nal, is_idr) = enc
            .encode_bgra(&bgra, width, height, stride, true)
            .unwrap()
            .expect("first 1080p frame must encode");
        assert!(is_idr);
        assert!(nal.starts_with(&[0, 0, 0, 1]) || nal.starts_with(&[0, 0, 1]));

        let idle = enc
            .encode_bgra(&bgra, width, height, stride, false)
            .unwrap();
        assert!(idle.is_none());
    }
}
