use crate::{
    adpcm::{encode_ima_adpcm_stereo_with_state, StereoAdpcmState},
    AudioError,
};
use mv_protocol::{AudioCodec, AudioFramePacket};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, watch};
use tracing::debug;
use windows::Win32::{
    Media::Audio::{
        eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVE_FORMAT_PCM,
    },
    System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    },
};

const TARGET_SAMPLE_RATE: u32 = 48_000;
const TARGET_CHANNELS: u16 = 2;
/// Khung 20ms ở 48kHz = 960 cặp mẫu Stereo
const SAMPLES_PER_20MS_STEREO: usize = 960 * 2;

unsafe fn query_default_render_device_id(enumerator: &IMMDeviceEnumerator) -> Option<String> {
    let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
    let pwstr = dev.GetId().ok()?;
    let id = pwstr.to_string().ok();
    CoTaskMemFree(Some(pwstr.0 as *const _));
    id
}

/// Vòng giám sát tự động khôi phục khi thiết bị loa/tai nghe mặc định thay đổi và tạm nghỉ khi tắt tiếng
pub fn run_loopback_capture_supervisor(
    tx: mpsc::Sender<AudioFramePacket>,
    shutdown_rx: &mut watch::Receiver<bool>,
    capture_enabled: Arc<AtomicBool>,
) {
    unsafe {
        let com_inited = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        struct ComGuard(bool);
        impl Drop for ComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize() };
                }
            }
        }
        let _com = ComGuard(com_inited);

        let mut seq = 0u32;
        while !*shutdown_rx.borrow() && !tx.is_closed() {
            if !capture_enabled.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(60));
                continue;
            }

            match run_single_device_session(&tx, shutdown_rx, &capture_enabled, &mut seq) {
                Ok(()) => break,
                Err(e) => {
                    debug!("Thiết bị âm thanh thay đổi hoặc tạm ngắt ({e}), thử kết nối lại sau 500ms");
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
        }
    }
}

unsafe fn run_single_device_session(
    tx: &mpsc::Sender<AudioFramePacket>,
    shutdown_rx: &mut watch::Receiver<bool>,
    capture_enabled: &Arc<AtomicBool>,
    seq: &mut u32,
) -> Result<(), AudioError> {
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|e| AudioError::Platform(format!("MMDeviceEnumerator: {e}")))?;

    let device = enumerator
        .GetDefaultAudioEndpoint(eRender, eConsole)
        .map_err(|e| AudioError::NoAudioEndpoint(e.to_string()))?;

    let active_device_id = device.GetId().ok().and_then(|pwstr| {
        let s = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const _));
        s
    });

    let audio_client: IAudioClient = device
        .Activate(CLSCTX_ALL, None)
        .map_err(|e| AudioError::Platform(format!("IAudioClient Activate: {e}")))?;

    let block_align = TARGET_CHANNELS * 2;
    let wfx = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: TARGET_CHANNELS,
        nSamplesPerSec: TARGET_SAMPLE_RATE,
        nAvgBytesPerSec: TARGET_SAMPLE_RATE * (block_align as u32),
        nBlockAlign: block_align,
        wBitsPerSample: 16,
        cbSize: 0,
    };

    let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

    audio_client
        .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &wfx, None)
        .map_err(|e| AudioError::Platform(format!("IAudioClient Initialize: {e}")))?;

    let capture_client: IAudioCaptureClient = audio_client
        .GetService()
        .map_err(|e| AudioError::Platform(format!("IAudioCaptureClient: {e}")))?;

    audio_client
        .Start()
        .map_err(|e| AudioError::Platform(format!("IAudioClient Start: {e}")))?;

    struct StopGuard<'a>(&'a IAudioClient);
    impl Drop for StopGuard<'_> {
        fn drop(&mut self) {
            unsafe {
                let _ = self.0.Stop();
            }
        }
    }
    let _stop_guard = StopGuard(&audio_client);

    let mut pcm_accumulator: Vec<i16> = Vec::with_capacity(SAMPLES_PER_20MS_STEREO * 2);
    let mut adpcm_state = StereoAdpcmState::default();
    let mut consecutive_silent_packets = 0u32;
    let mut paused = false;
    let mut last_device_check = Instant::now();

    while !*shutdown_rx.borrow() {
        if tx.is_closed() {
            return Ok(());
        }

        // Phát hiện đổi thiết bị đầu ra mặc định (VD: Loa -> Tai nghe Bluetooth/HDMI) để tự động chuyển luồng thu
        if last_device_check.elapsed() >= Duration::from_millis(500) {
            last_device_check = Instant::now();
            if let (Some(ref orig), Some(cur)) = (
                &active_device_id,
                query_default_render_device_id(&enumerator),
            ) {
                if orig != &cur {
                    return Err(AudioError::Platform(
                        "Thiết bị âm thanh mặc định đã thay đổi".into(),
                    ));
                }
            }
        }

        // Tạm dừng phần cứng WASAPI khi tắt tiếng hoặc tắt quyền nghe âm thanh (0% CPU)
        if !capture_enabled.load(Ordering::Relaxed) {
            if !paused {
                let _ = audio_client.Stop();
                let _ = audio_client.Reset();
                pcm_accumulator.clear();
                adpcm_state = StereoAdpcmState::default();
                paused = true;
            }
            std::thread::sleep(Duration::from_millis(60));
            continue;
        } else if paused {
            let _ = audio_client.Reset();
            audio_client
                .Start()
                .map_err(|e| AudioError::Platform(format!("IAudioClient Restart: {e}")))?;
            paused = false;
        }

        let mut packet_frames = capture_client
            .GetNextPacketSize()
            .map_err(|e| AudioError::Platform(format!("GetNextPacketSize: {e}")))?;

        if packet_frames == 0 {
            std::thread::sleep(Duration::from_millis(8));
            continue;
        }

        while packet_frames > 0 {
            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut num_frames = 0u32;
            let mut buf_flags = 0u32;

            capture_client
                .GetBuffer(&mut data_ptr, &mut num_frames, &mut buf_flags, None, None)
                .map_err(|e| AudioError::Platform(format!("GetBuffer: {e}")))?;

            let sample_count = (num_frames as usize) * (TARGET_CHANNELS as usize);
            let is_silent = (buf_flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0;

            let mut active_audio = false;
            if !is_silent && !data_ptr.is_null() && sample_count > 0 {
                let slice = std::slice::from_raw_parts(data_ptr as *const i16, sample_count);
                active_audio = slice.iter().any(|&s| s.unsigned_abs() > 6);
                if active_audio {
                    consecutive_silent_packets = 0;
                    pcm_accumulator.extend_from_slice(slice);
                }
            }

            if !active_audio {
                consecutive_silent_packets = consecutive_silent_packets.saturating_add(1);
                // Xả sạch các mẫu lẻ còn sót sau ~30ms im lặng để không nối cứng vào câu nói mới
                if consecutive_silent_packets >= 3 && !pcm_accumulator.is_empty() {
                    pcm_accumulator.clear();
                    adpcm_state = StereoAdpcmState::default();
                }
            }

            let _ = capture_client.ReleaseBuffer(num_frames);
            packet_frames = capture_client
                .GetNextPacketSize()
                .map_err(|e| AudioError::Platform(format!("GetNextPacketSize: {e}")))?;

            while pcm_accumulator.len() >= SAMPLES_PER_20MS_STEREO {
                let chunk: Vec<i16> = pcm_accumulator.drain(..SAMPLES_PER_20MS_STEREO).collect();
                let compressed = encode_ima_adpcm_stereo_with_state(&chunk, &mut adpcm_state);
                *seq = seq.wrapping_add(1);
                let ts_us = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_micros() as u64;

                let pkt = AudioFramePacket {
                    seq: *seq,
                    timestamp_us: ts_us,
                    sample_rate: TARGET_SAMPLE_RATE,
                    channels: TARGET_CHANNELS as u8,
                    codec: AudioCodec::ImaAdpcmStereo,
                    data: compressed,
                };
                let _ = tx.try_send(pkt);
            }
        }
    }

    Ok(())
}
