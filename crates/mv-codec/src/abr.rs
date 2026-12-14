use mv_protocol::QualityPreset;

/// Thông số điều tiết luồng hình ảnh thời gian thực theo độ trễ mạng
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamTuning {
    pub target_fps: u8,
    pub bitrate_bps: u32,
    pub jpeg_quality: u8,
}

/// Bộ điều khiển băng thông và tốc độ khung hình thích ứng (Adaptive Bitrate Controller) có trễ chống dao động (hysteresis)
pub struct AdaptiveBitrateController {
    preset: QualityPreset,
    user_fps_cap: Option<u8>,
    smoothed_rtt_ms: f32,
    tier: u8,
    tuning: StreamTuning,
}

impl AdaptiveBitrateController {
    pub fn new(preset: QualityPreset) -> Self {
        let mut ctrl = Self {
            preset,
            user_fps_cap: None,
            smoothed_rtt_ms: 20.0,
            tier: 0,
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
        self.tier = 0;
        self.recompute();
    }

    pub fn set_quality(&mut self, preset: QualityPreset, target_fps: u8) {
        self.preset = preset;
        self.user_fps_cap = Some(target_fps.clamp(10, 60));
        self.tier = 0;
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
        // Hysteresis ±10ms tránh dao động liên tục làm khởi tạo lại bộ mã hóa OpenH264 khi RTT mấp mé ngưỡng
        let mut next = match self.preset {
            QualityPreset::Speed => {
                self.tier = match self.tier {
                    0 if rtt > 155.0 => 1,
                    1 if rtt < 135.0 => 0,
                    t => t,
                };
                if self.tier >= 1 {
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
                self.tier = match self.tier {
                    0 if rtt > 165.0 => 2,
                    0 if rtt > 70.0 => 1,
                    1 if rtt > 165.0 => 2,
                    1 if rtt < 55.0 => 0,
                    2 if rtt < 55.0 => 0,
                    2 if rtt < 145.0 => 1,
                    t => t,
                };
                match self.tier {
                    2 => StreamTuning {
                        target_fps: 30,
                        bitrate_bps: 1_800_000,
                        jpeg_quality: 68,
                    },
                    1 => StreamTuning {
                        target_fps: 45,
                        bitrate_bps: 3_500_000,
                        jpeg_quality: 78,
                    },
                    _ => StreamTuning {
                        target_fps: 60,
                        bitrate_bps: 5_500_000,
                        jpeg_quality: 84,
                    },
                }
            }
            QualityPreset::UltraSharp => {
                self.tier = match self.tier {
                    0 if rtt > 145.0 => 1,
                    1 if rtt < 125.0 => 0,
                    t => t,
                };
                if self.tier >= 1 {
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
