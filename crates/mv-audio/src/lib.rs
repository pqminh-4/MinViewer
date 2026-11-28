pub mod adpcm;
#[cfg(windows)]
pub mod windows_wasapi;

pub use adpcm::{
    decode_ima_adpcm_stereo, encode_ima_adpcm_stereo, encode_ima_adpcm_stereo_with_state,
    StereoAdpcmState,
};

use mv_protocol::AudioFramePacket;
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
