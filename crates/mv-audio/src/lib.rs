pub mod adpcm;
#[cfg(windows)]
pub mod windows_wasapi;
#[cfg(all(windows, feature = "native-render"))]
pub mod windows_wasapi_render;

pub use adpcm::{
    decode_ima_adpcm_stereo, encode_ima_adpcm_stereo, encode_ima_adpcm_stereo_with_state,
    StereoAdpcmState,
};

use mv_protocol::{AudioCodec, AudioFramePacket};
#[cfg(feature = "native-render")]
use std::sync::atomic::Ordering;
use std::sync::{atomic::AtomicBool, Arc};
use thiserror::Error;
use tokio::sync::{mpsc, watch};

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("Không tìm thấy thiết bị phát âm thanh mặc định để thu Loopback: {0}")]
    NoAudioEndpoint(String),

    #[error("Lỗi hệ thống âm thanh: {0}")]
    Platform(String),
}

/// Giải mã một `AudioFramePacket` sang chuỗi mẫu Stereo PCM 16-bit (`[L0, R0, L1, R1, ...]`).
pub fn decode_audio_packet_to_stereo_pcm(pkt: &AudioFramePacket) -> Vec<i16> {
    match pkt.codec {
        AudioCodec::ImaAdpcmStereo => decode_ima_adpcm_stereo(&pkt.data),
        AudioCodec::PcmI16Stereo => {
            let mut out = Vec::with_capacity(pkt.data.len() / 2);
            for chunk in pkt.data.as_chunks::<2>().0 {
                out.push(i16::from_le_bytes(*chunk));
            }
            // Bảo đảm số mẫu chẵn (cặp L/R)
            if out.len() % 2 != 0 {
                out.pop();
            }
            out
        }
        AudioCodec::Opus => Vec::new(),
    }
}

/// Bộ phát âm thanh từ xa thuần Rust chạy trên luồng WASAPI riêng biệt (dành cho UI native).
#[cfg(feature = "native-render")]
pub struct RemoteAudioPlayer {
    tx: mpsc::Sender<AudioFramePacket>,
    muted: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
}

#[cfg(feature = "native-render")]
impl RemoteAudioPlayer {
    pub fn spawn(initially_muted: bool) -> Self {
        let (tx, rx) = mpsc::channel(48);
        let muted = Arc::new(AtomicBool::new(initially_muted));
        let shutdown = Arc::new(AtomicBool::new(false));

        #[cfg(windows)]
        {
            let m = muted.clone();
            let s = shutdown.clone();
            let _ = std::thread::Builder::new()
                .name("mv-wasapi-render".into())
                .spawn(move || {
                    windows_wasapi_render::run_wasapi_render_supervisor(rx, m, s);
                });
        }
        #[cfg(not(windows))]
        {
            let _ = rx;
        }

        Self {
            tx,
            muted,
            shutdown,
        }
    }

    pub fn push_packet(&self, pkt: AudioFramePacket) {
        if self.muted.load(Ordering::Relaxed) {
            return;
        }
        let _ = self.tx.try_send(pkt);
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

#[cfg(feature = "native-render")]
impl Drop for RemoteAudioPlayer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }
}

/// Khởi chạy luồng thu âm thanh hệ thống thời gian thực (WASAPI Loopback trên Windows)
/// có tự động tạm nghỉ khi tắt tiếng và tự kết nối lại khi người dùng cắm/rút tai nghe.
pub fn spawn_system_audio_loopback(
    mut shutdown_rx: watch::Receiver<bool>,
    capture_enabled: Arc<AtomicBool>,
) -> mpsc::Receiver<AudioFramePacket> {
    let (tx, rx) = mpsc::channel(32);
    #[cfg(windows)]
    {
        std::thread::Builder::new()
            .name("mv-wasapi-loopback".into())
            .spawn(move || {
                windows_wasapi::run_loopback_capture_supervisor(tx, &mut shutdown_rx, capture_enabled);
            })
            .ok();
    }
    #[cfg(not(windows))]
    {
        let _ = (tx, &mut shutdown_rx, capture_enabled);
    }
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_audio_packet_handles_adpcm_and_pcm() {
        let raw_samples: Vec<i16> = (0..1920)
            .map(|i| ((i as f32 * 0.1).sin() * 12000.0) as i16)
            .collect();
        let encoded = encode_ima_adpcm_stereo(&raw_samples);
        let adpcm_pkt = AudioFramePacket {
            seq: 1,
            timestamp_us: 100,
            sample_rate: 48_000,
            channels: 2,
            codec: AudioCodec::ImaAdpcmStereo,
            data: encoded,
        };
        let dec_adpcm = decode_audio_packet_to_stereo_pcm(&adpcm_pkt);
        assert_eq!(dec_adpcm.len(), raw_samples.len());

        let mut pcm_bytes = Vec::with_capacity(8);
        for s in [100i16, -200, 300, -400] {
            pcm_bytes.extend_from_slice(&s.to_le_bytes());
        }
        let pcm_pkt = AudioFramePacket {
            seq: 2,
            timestamp_us: 200,
            sample_rate: 48_000,
            channels: 2,
            codec: AudioCodec::PcmI16Stereo,
            data: pcm_bytes,
        };
        assert_eq!(
            decode_audio_packet_to_stereo_pcm(&pcm_pkt),
            vec![100, -200, 300, -400]
        );
    }
}
