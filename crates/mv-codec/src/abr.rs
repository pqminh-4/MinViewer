use mv_protocol::QualityPreset;

/// Thông số điều tiết luồng hình ảnh thời gian thực theo độ trễ mạng
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamTuning {
    pub target_fps: u8,
    pub bitrate_bps: u32,
    pub jpeg_quality: u8,
}

/// Bộ điều khiển băng thông và tốc độ khung hình thích ứng (Adaptive Bitrate Controller)
pub struct AdaptiveBitrateController {
    preset: QualityPreset,
    user_fps_cap: Option<u8>,
    smoothed_rtt_ms: f32,
    tuning: StreamTuning,
}

impl AdaptiveBitrateController {
    pub fn new(preset: QualityPreset) -> Self {
        let mut ctrl = Self {
            preset,
            user_fps_cap: None,
            smoothed_rtt_ms: 20.0,
            tuning: StreamTuning {
                target_fps: 60,
                bitrate_bps: 4_000_000,
                jpeg_quality: 82,
            },
        };
        ctrl.recompute();
        ctrl
    }

    pub fn set_preset(&mut self, preset: QualityPreset) {
        self.preset = preset;
        self.recompute();
    }

    pub fn set_quality(&mut self, preset: QualityPreset, target_fps: u8) {
        self.preset = preset;
        self.user_fps_cap = Some(target_fps.clamp(10, 60));
        self.recompute();
    }

    pub fn on_rtt_sample(&mut self, rtt_ms: u32) -> StreamTuning {
        let sample = (rtt_ms as f32).clamp(1.0, 2000.0);
        self.smoothed_rtt_ms = self.smoothed_rtt_ms * 0.75 + sample * 0.25;
        self.recompute();
        self.tuning
    }

    pub fn tuning(&self) -> StreamTuning {
        self.tuning
    }

    fn recompute(&mut self) {
        let rtt = self.smoothed_rtt_ms;
        let mut next = match self.preset {
            QualityPreset::Speed => {
                if rtt > 150.0 {
                    StreamTuning {
                        target_fps: 24,
                        bitrate_bps: 1_000_000,
                        jpeg_quality: 55,
                    }
                } else {
                    StreamTuning {
                        target_fps: 30,
                        bitrate_bps: 1_800_000,
                        jpeg_quality: 68,
                    }
                }
            }
            QualityPreset::Balanced => {
                if rtt > 160.0 {
                    StreamTuning {
                        target_fps: 30,
                        bitrate_bps: 1_800_000,
                        jpeg_quality: 68,
                    }
                } else if rtt > 65.0 {
                    StreamTuning {
                        target_fps: 45,
                        bitrate_bps: 3_500_000,
                        jpeg_quality: 78,
                    }
                } else {
                    StreamTuning {
                        target_fps: 60,
                        bitrate_bps: 5_500_000,
                        jpeg_quality: 84,
                    }
                }
            }
            QualityPreset::UltraSharp => {
                if rtt > 140.0 {
                    StreamTuning {
                        target_fps: 30,
                        bitrate_bps: 4_500_000,
                        jpeg_quality: 88,
                    }
                } else {
                    StreamTuning {
                        target_fps: 60,
                        bitrate_bps: 10_000_000,
                        jpeg_quality: 94,
                    }
                }
            }
        };

        if let Some(cap_fps) = self.user_fps_cap {
            next.target_fps = next.target_fps.min(cap_fps);
        }
        self.tuning = next;
    }
}
