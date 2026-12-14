use crate::{decode_audio_packet_to_stereo_pcm, AudioError};
use mv_protocol::AudioFramePacket;
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use tracing::debug;
use windows::Win32::{
    Media::Audio::{
        eConsole, eRender, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVE_FORMAT_PCM,
    },
    System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    },
};

const RENDER_SAMPLE_RATE: u32 = 48_000;
const RENDER_CHANNELS: u16 = 2;
/// Giới hạn hàng đợi jitter tối đa 160ms (48000 * 0.16 * 2 kênh = 15_360 mẫu i16) để giữ độ trễ cực thấp.
const MAX_QUEUED_SAMPLES: usize = 15_360;
/// Nếu hàng đợi bị nghẽn do mạng giật, xả bớt về ngưỡng 60ms (~5_760 mẫu i16).
const TRIM_TARGET_SAMPLES: usize = 5_760;
/// Pre-roll jitter 40ms (48000 * 0.04 * 2 kênh = 3_840 mẫu i16) chống giật tiếng khi vừa bắt đầu phát hoặc hồi phục sau im lặng
const PREROLL_SAMPLES: usize = 3_840;

unsafe fn query_default_render_device_id(enumerator: &IMMDeviceEnumerator) -> Option<String> {
    let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
    let pwstr = dev.GetId().ok()?;
    let id = pwstr.to_string().ok();
    CoTaskMemFree(Some(pwstr.0 as *const _));
    id
}

/// Luồng giám sát phát âm thanh WASAPI thuần Windows (tự khôi phục khi đổi thiết bị loa/tai nghe, 0% CPU khi im lặng).
pub fn run_wasapi_render_supervisor(
    mut rx: mpsc::Receiver<AudioFramePacket>,
    muted: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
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

        while !shutdown.load(Ordering::Relaxed) {
            if muted.load(Ordering::Relaxed) {
                // Xả bỏ gói cũ trong lúc tắt tiếng để khi bật lại không bị phát tiếng cũ
                while rx.try_recv().is_ok() {}
                std::thread::sleep(Duration::from_millis(40));
                continue;
            }

            match run_single_render_session(&mut rx, &muted, &shutdown) {
                Ok(()) => break,
                Err(e) => {
                    debug!("Thiết bị phát WASAPI thay đổi hoặc chưa sẵn sàng ({e}), thử lại sau 500ms");
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
        }
    }
}

unsafe fn run_single_render_session(
    rx: &mut mpsc::Receiver<AudioFramePacket>,
    muted: &Arc<AtomicBool>,
    shutdown: &Arc<AtomicBool>,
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

    let block_align = RENDER_CHANNELS * 2;
    let wfx = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: RENDER_CHANNELS,
        nSamplesPerSec: RENDER_SAMPLE_RATE,
        nAvgBytesPerSec: RENDER_SAMPLE_RATE * (block_align as u32),
        nBlockAlign: block_align,
        wBitsPerSample: 16,
        cbSize: 0,
    };

    let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    // Bộ đệm 100ms (1_000_000 đơn vị 100ns)
    audio_client
        .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &wfx, None)
        .map_err(|e| AudioError::Platform(format!("IAudioClient Render Initialize: {e}")))?;

    let buffer_frames = audio_client
        .GetBufferSize()
        .map_err(|e| AudioError::Platform(format!("GetBufferSize: {e}")))?;

    let render_client: IAudioRenderClient = audio_client
        .GetService()
        .map_err(|e| AudioError::Platform(format!("IAudioRenderClient: {e}")))?;

    audio_client
        .Start()
        .map_err(|e| AudioError::Platform(format!("IAudioClient Render Start: {e}")))?;

    struct StopGuard<'a>(&'a IAudioClient);
    impl Drop for StopGuard<'_> {
        fn drop(&mut self) {
            unsafe {
                let _ = self.0.Stop();
            }
        }
    }
    let _stop_guard = StopGuard(&audio_client);

    let mut sample_queue: VecDeque<i16> = VecDeque::with_capacity(MAX_QUEUED_SAMPLES);
    let mut paused = false;
    let mut priming = true;
    let mut last_seq: Option<u32> = None;
    let mut last_device_check = Instant::now();

    while !shutdown.load(Ordering::Relaxed) {
        // Phát hiện đổi loa/tai nghe mặc định trên Windows để tự động chuyển đầu ra ngay
        if last_device_check.elapsed() >= Duration::from_millis(500) {
            last_device_check = Instant::now();
            if let (Some(ref orig), Some(cur)) = (
                &active_device_id,
                query_default_render_device_id(&enumerator),
            ) {
                if orig != &cur {
                    return Err(AudioError::Platform(
                        "Thiết bị phát âm thanh mặc định đã thay đổi".into(),
                    ));
                }
            }
        }

        if muted.load(Ordering::Relaxed) {
            if !paused {
                let _ = audio_client.Stop();
                let _ = audio_client.Reset();
                sample_queue.clear();
                priming = true;
                last_seq = None;
                paused = true;
            }
            while rx.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(40));
            continue;
        } else if paused {
            let _ = audio_client.Reset();
            audio_client
                .Start()
                .map_err(|e| AudioError::Platform(format!("IAudioClient Render Restart: {e}")))?;
            paused = false;
        }

        // Hút toàn bộ gói âm thanh đã đến trong kênh và bỏ gói cũ đến muộn (out-of-order datagram)
        loop {
            match rx.try_recv() {
                Ok(pkt) => {
                    if let Some(prev) = last_seq {
                        let diff = pkt.seq.wrapping_sub(prev);
                        if diff == 0 || diff > 0x8000_0000 {
                            continue;
                        }
                    }
                    last_seq = Some(pkt.seq);
                    let pcm = decode_audio_packet_to_stereo_pcm(&pkt);
                    if !pcm.is_empty() {
                        sample_queue.extend(pcm);
                    }
                }
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => return Ok(()),
            }
        }

        // Cắt bớt mẫu quá cũ nếu hàng đợi phình to do nghẽn mạng
        if sample_queue.len() > MAX_QUEUED_SAMPLES {
            let to_drop = (sample_queue.len() - TRIM_TARGET_SAMPLES) & !1;
            sample_queue.drain(..to_drop);
        }

        if priming {
            if sample_queue.len() < PREROLL_SAMPLES {
                std::thread::sleep(Duration::from_millis(8));
                continue;
            }
            priming = false;
        }

        let available_pcm_frames = (sample_queue.len() / (RENDER_CHANNELS as usize)) as u32;
        if available_pcm_frames == 0 {
            priming = true;
            std::thread::sleep(Duration::from_millis(8));
            continue;
        }

        let padding = audio_client
            .GetCurrentPadding()
            .map_err(|e| AudioError::Platform(format!("GetCurrentPadding: {e}")))?;
        let free_frames = buffer_frames.saturating_sub(padding);

        if free_frames == 0 {
            std::thread::sleep(Duration::from_millis(4));
            continue;
        }

        let write_frames = available_pcm_frames.min(free_frames);
        let data_ptr = render_client
            .GetBuffer(write_frames)
            .map_err(|e| AudioError::Platform(format!("Render GetBuffer: {e}")))?;

        let sample_count = (write_frames as usize) * (RENDER_CHANNELS as usize);
        let dst = std::slice::from_raw_parts_mut(data_ptr as *mut i16, sample_count);
        for slot in dst.iter_mut() {
            *slot = sample_queue.pop_front().unwrap_or(0);
        }

        render_client
            .ReleaseBuffer(write_frames, 0)
            .map_err(|e| AudioError::Platform(format!("Render ReleaseBuffer: {e}")))?;

        std::thread::sleep(Duration::from_millis(4));
    }

    Ok(())
}
