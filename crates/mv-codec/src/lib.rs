pub mod abr;
pub mod color;
pub mod h264_enc;
pub mod tile_enc;

pub use abr::{AdaptiveBitrateController, StreamTuning};
pub use h264_enc::{LowLatencyH264Encoder, MAX_H264_HEIGHT, MAX_H264_WIDTH};
pub use tile_enc::DirtyTileEncoder;

use mv_protocol::{QualityPreset, VideoCodec, VideoFramePacket};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CodecError {
    #[error("Kích thước khung hình không hợp lệ ({0}x{1})")]
    InvalidDimensions(u32, u32),

    #[error("Lỗi bộ mã hóa H.264: {0}")]
    H264(String),

    #[error("Lỗi bộ mã hóa Tile JPEG/LZ4: {0}")]
    Tile(String),
}

/// Bộ điều phối mã hóa video hợp nhất (Hỗ trợ cả H.264 Annex-B Low-Latency & 4:4:4 Dirty-Tile siêu nét)
pub struct UnifiedVideoEncoder {
    preferred_codec: VideoCodec,
    preset: QualityPreset,
    h264: Option<LowLatencyH264Encoder>,
    tiles: DirtyTileEncoder,
    abr: AdaptiveBitrateController,
    frame_seq: u64,
    force_next_keyframe: bool,
}

impl UnifiedVideoEncoder {
    pub fn new(preferred_codec: VideoCodec, preset: QualityPreset) -> Self {
        Self {
            preferred_codec,
            preset,
            h264: None,
            tiles: DirtyTileEncoder::new(preset),
            abr: AdaptiveBitrateController::new(preset),
            frame_seq: 0,
            force_next_keyframe: true,
        }
    }

    pub fn set_preset(&mut self, preset: QualityPreset) {
        self.preset = preset;
        self.tiles.set_preset(preset);
        self.abr.set_preset(preset);
        self.h264 = None;
        self.force_next_keyframe = true;
    }

    pub fn set_quality(&mut self, preset: QualityPreset, target_fps: u8) {
        self.preset = preset;
        self.tiles.set_preset(preset);
        self.abr.set_quality(preset, target_fps);
        self.h264 = None;
        self.force_next_keyframe = true;
    }

    pub fn set_preferred_codec(&mut self, codec: VideoCodec) {
        if self.preferred_codec != codec {
            self.preferred_codec = codec;
            self.force_next_keyframe = true;
        }
    }

    pub fn request_keyframe(&mut self) {
        self.force_next_keyframe = true;
        self.tiles.reset_reference();
    }

    pub fn report_network_rtt(&mut self, rtt_ms: u32) -> StreamTuning {
        let next_tuning = self.abr.on_rtt_sample(rtt_ms);
        if let Some(ref enc) = self.h264 {
            let cur_br = enc.bitrate_bps();
            let diff = cur_br.abs_diff(next_tuning.bitrate_bps);
            // Tái cấu hình bộ mã hóa H.264 nếu ABR điều chỉnh băng thông lệch trên 25%
            if diff * 4 > cur_br {
                self.h264 = None;
                self.force_next_keyframe = true;
            }
        }
        next_tuning
    }

    pub fn current_tuning(&self) -> StreamTuning {
        self.abr.tuning()
    }

    /// Mã hóa khung hình BGRA vừa chụp thành gói `VideoFramePacket` tối ưu băng thông.
    pub fn encode_bgra_frame(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        stride: usize,
        monitor_index: u8,
        capture_ts_us: u64,
    ) -> Result<Option<VideoFramePacket>, CodecError> {
        if width == 0
            || height == 0
            || width > u16::MAX as u32
            || height > u16::MAX as u32
            || bgra.len() < stride * (height as usize - 1) + (width as usize * 4)
        {
            return Err(CodecError::InvalidDimensions(width, height));
        }

        let force_kf = self.force_next_keyframe;
        self.force_next_keyframe = false;

        match self.preferred_codec {
            VideoCodec::H264AnnexB => {
                let h264_supported = width <= MAX_H264_WIDTH
                    && height <= MAX_H264_HEIGHT
                    && width.is_multiple_of(2)
                    && height.is_multiple_of(2);

                if h264_supported {
                    let mut newly_created = false;
                    if self
                        .h264
                        .as_ref()
                        .is_none_or(|enc| enc.dimensions() != (width, height))
                    {
                        self.h264 = LowLatencyH264Encoder::new(
                            width,
                            height,
                            self.abr.tuning().bitrate_bps,
                            self.abr.tuning().target_fps as f32,
                        )
                        .ok();
                        newly_created = true;
                    }
                    if let Some(ref mut enc) = self.h264 {
                        if let Some((nal_bytes, is_idr)) = enc.encode_bgra(
                            bgra,
                            width,
                            height,
                            stride,
                            force_kf || newly_created,
                        )? {
                            self.frame_seq += 1;
                            return Ok(Some(VideoFramePacket {
                                frame_seq: self.frame_seq,
                                capture_ts_us,
                                monitor_index,
                                frame_width: width as u16,
                                frame_height: height as u16,
                                is_keyframe: is_idr,
                                codec: VideoCodec::H264AnnexB,
                                bitstream: nal_bytes,
                                tiles: Vec::new(),
                            }));
                        } else {
                            return Ok(None);
                        }
                    }
                }
                // Tự động chuyển sang DirtyTilesJpeg sắc nét nếu màn hình siêu rộng ghép nhiều màn > 4K hoặc lẻ pixel
                self.encode_tiles_internal(
                    bgra,
                    width,
                    height,
                    stride,
                    monitor_index,
                    capture_ts_us,
                    force_kf,
                )
            }
            VideoCodec::DirtyTilesJpeg | VideoCodec::DirtyTilesLz4 => self.encode_tiles_internal(
                bgra,
                width,
                height,
                stride,
                monitor_index,
                capture_ts_us,
                force_kf,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_tiles_internal(
        &mut self,
        bgra: &[u8],
        width: u32,
        height: u32,
        stride: usize,
        monitor_index: u8,
        capture_ts_us: u64,
        force_kf: bool,
    ) -> Result<Option<VideoFramePacket>, CodecError> {
        let tuning = self.abr.tuning();
        let Some((tiles, is_full)) = self.tiles.encode_changed_tiles(
            bgra,
            width,
            height,
            stride,
            force_kf,
            tuning.jpeg_quality,
        )?
        else {
            return Ok(None);
        };
        self.frame_seq += 1;
        Ok(Some(VideoFramePacket {
            frame_seq: self.frame_seq,
            capture_ts_us,
            monitor_index,
            frame_width: width as u16,
            frame_height: height as u16,
            is_keyframe: is_full,
            codec: VideoCodec::DirtyTilesJpeg,
            bitstream: Vec::new(),
            tiles,
        }))
    }
}
