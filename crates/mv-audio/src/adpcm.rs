//! Bộ nén/giải nén âm thanh Stereo IMA-ADPCM 4-bit độ trễ bằng 0 (nén 4:1 từ PCM 16-bit Stereo).
//! Bảo toàn trạng thái `step_index` liên khung trong header 8 byte để loại bỏ hoàn toàn méo tiếng 50Hz
//! ở biên gói 20ms, đồng thời mỗi gói vẫn tự giải mã độc lập nếu mạng rơi gói UDP Datagram.

const INDEX_TABLE: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

const STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

/// Trạng thái bước lượng tử hóa duy trì liên tục giữa các khung 20ms liên tiếp
#[derive(Default, Debug, Clone, Copy)]
pub struct StereoAdpcmState {
    pub left_step_index: u8,
    pub right_step_index: u8,
}

#[derive(Default, Clone, Copy)]
struct AdpcmChannelState {
    predictor: i32,
    step_index: i32,
}

impl AdpcmChannelState {
    fn encode_sample(&mut self, sample: i16) -> u8 {
        let step = STEP_TABLE[self.step_index as usize];
        let mut diff = (sample as i32) - self.predictor;
        let mut nibble: u8 = 0;
        if diff < 0 {
            nibble = 8;
            diff = -diff;
        }
        let mut vpdiff = step >> 3;
        if diff >= step {
            nibble |= 4;
            diff -= step;
            vpdiff += step;
        }
        if diff >= (step >> 1) {
            nibble |= 2;
            diff -= step >> 1;
            vpdiff += step >> 1;
        }
        if diff >= (step >> 2) {
            nibble |= 1;
            vpdiff += step >> 2;
        }

        if (nibble & 8) != 0 {
            self.predictor = (self.predictor - vpdiff).clamp(-32768, 32767);
        } else {
            self.predictor = (self.predictor + vpdiff).clamp(-32768, 32767);
        }
        self.step_index = (self.step_index + INDEX_TABLE[nibble as usize]).clamp(0, 88);
        nibble
    }

    fn decode_nibble(&mut self, nibble: u8) -> i16 {
        let step = STEP_TABLE[self.step_index as usize];
        let mut vpdiff = step >> 3;
        if (nibble & 4) != 0 {
            vpdiff += step;
        }
        if (nibble & 2) != 0 {
            vpdiff += step >> 1;
        }
        if (nibble & 1) != 0 {
            vpdiff += step >> 2;
        }

        if (nibble & 8) != 0 {
            self.predictor = (self.predictor - vpdiff).clamp(-32768, 32767);
        } else {
            self.predictor = (self.predictor + vpdiff).clamp(-32768, 32767);
        }
        self.step_index = (self.step_index + INDEX_TABLE[(nibble & 0x0F) as usize]).clamp(0, 88);
        self.predictor as i16
    }
}

/// Nén mảng mẫu Stereo 16-bit (`[L0, R0, L1, R1, ...]`) kèm trạng thái `step_index` liên khung.
/// Header 8 byte: `frames(u16 LE) + l0(i16 LE) + r0(i16 LE) + step_l(u8) + step_r(u8)`.
pub fn encode_ima_adpcm_stereo_with_state(
    interleaved_lr_pcm: &[i16],
    state: &mut StereoAdpcmState,
) -> Vec<u8> {
    let frames = (interleaved_lr_pcm.len() / 2).min(u16::MAX as usize);
    if frames == 0 {
        return Vec::new();
    }

    let init_step_l = state.left_step_index.min(88);
    let init_step_r = state.right_step_index.min(88);

    let mut left = AdpcmChannelState {
        predictor: interleaved_lr_pcm[0] as i32,
        step_index: init_step_l as i32,
    };
    let mut right = AdpcmChannelState {
        predictor: interleaved_lr_pcm[1] as i32,
        step_index: init_step_r as i32,
    };

    let mut out = Vec::with_capacity(8 + frames);
    out.extend_from_slice(&(frames as u16).to_le_bytes());
    out.extend_from_slice(&(left.predictor as i16).to_le_bytes());
    out.extend_from_slice(&(right.predictor as i16).to_le_bytes());
    out.push(init_step_l);
    out.push(init_step_r);

    for pair in interleaved_lr_pcm.as_chunks::<2>().0.iter().skip(1) {
        let nl = left.encode_sample(pair[0]) & 0x0F;
        let nr = right.encode_sample(pair[1]) & 0x0F;
        out.push(nl | (nr << 4));
    }

    state.left_step_index = left.step_index as u8;
    state.right_step_index = right.step_index as u8;
    out
}

/// Nén một gói độc lập với trạng thái khởi tạo mặc định
pub fn encode_ima_adpcm_stereo(interleaved_lr_pcm: &[i16]) -> Vec<u8> {
    let mut st = StereoAdpcmState::default();
    encode_ima_adpcm_stereo_with_state(interleaved_lr_pcm, &mut st)
}

/// Giải nén gói IMA-ADPCM Stereo trở lại mảng mẫu xen kẽ PCM 16-bit (`[L0, R0, L1, R1, ...]`)
pub fn decode_ima_adpcm_stereo(encoded: &[u8]) -> Vec<i16> {
    if encoded.len() < 8 {
        return Vec::new();
    }
    let frames = u16::from_le_bytes([encoded[0], encoded[1]]) as usize;
    let l0 = i16::from_le_bytes([encoded[2], encoded[3]]);
    let r0 = i16::from_le_bytes([encoded[4], encoded[5]]);
    let step_l = (encoded[6] as i32).clamp(0, 88);
    let step_r = (encoded[7] as i32).clamp(0, 88);

    if frames == 0 {
        return Vec::new();
    }

    // Chặn cấp phát bộ nhớ phồng to từ trường `frames` giả mạo lớn hơn dữ liệu thực có trong gói
    let max_possible_frames = 1usize.saturating_add(encoded.len().saturating_sub(8));
    let actual_frames = frames.min(max_possible_frames);
    let mut out = Vec::with_capacity(actual_frames * 2);
    out.push(l0);
    out.push(r0);

    let mut left = AdpcmChannelState {
        predictor: l0 as i32,
        step_index: step_l,
    };
    let mut right = AdpcmChannelState {
        predictor: r0 as i32,
        step_index: step_r,
    };

    for &byte in encoded[8..].iter().take(actual_frames.saturating_sub(1)) {
        let nl = byte & 0x0F;
        let nr = (byte >> 4) & 0x0F;
        out.push(left.decode_nibble(nl));
        out.push(right.decode_nibble(nr));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_adpcm_multi_frame_state_continuity_eliminates_boundary_distortion() {
        let mut state = StereoAdpcmState::default();

        // Tạo 2 khung liên tiếp sóng hình sin biên độ lớn (24000) ở tần số cao 2000Hz
        let mut frame1 = Vec::with_capacity(960 * 2);
        let mut frame2 = Vec::with_capacity(960 * 2);
        for i in 0..1920 {
            let t = i as f32 / 48_000.0;
            let l = (f32::sin(2.0 * std::f32::consts::PI * 2000.0 * t) * 24000.0) as i16;
            let r = (f32::cos(2.0 * std::f32::consts::PI * 1500.0 * t) * 22000.0) as i16;
            if i < 960 {
                frame1.push(l);
                frame1.push(r);
            } else {
                frame2.push(l);
                frame2.push(r);
            }
        }

        let _pkt1 = encode_ima_adpcm_stereo_with_state(&frame1, &mut state);
        assert!(state.left_step_index > 20);

        // Khung 2 thừa hưởng step_index cao ngay từ mẫu đầu tiên -> không bị méo đầu khung!
        let pkt2 = encode_ima_adpcm_stereo_with_state(&frame2, &mut state);
        assert!(pkt2.len() <= 968);

        let decoded2 = decode_ima_adpcm_stereo(&pkt2);
        assert_eq!(decoded2.len(), frame2.len());

        // Kiểm tra ngay 16 cặp mẫu đầu tiên của khung 2 (vùng trước đây bị slew-rate limiting nặng)
        let boundary_err: f64 = frame2[..32]
            .iter()
            .zip(decoded2[..32].iter())
            .map(|(&a, &b)| (a as f64 - b as f64).abs())
            .sum::<f64>()
            / 32.0;
        assert!(
            boundary_err < 900.0,
            "boundary_err too high: {boundary_err}"
        );
    }
}
