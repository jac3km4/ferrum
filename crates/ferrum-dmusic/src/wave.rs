//! Pure-Rust DLS wave decoder for PCM, MS-ADPCM, and IMA-ADPCM payloads.

use crate::error::DmusicError;
use crate::format::dls::{ADPCM_COEFF1, ADPCM_COEFF2, DlsWave, wave_is_playable};

const MS_ADAPTATION_TABLE: [i32; 16] = [
    230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
];
const IMA_STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const IMA_INDEX_TABLE: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

/// Decodes a DLS wave into normalized mono `f32` samples.
pub fn decode_wave(wave: &DlsWave) -> Result<Vec<f32>, DmusicError> {
    if !wave_is_playable(wave) {
        return Err(DmusicError::UnsupportedWaveFormat {
            format: wave.format,
            bits_per_sample: wave.bits_per_sample,
        });
    }
    if wave.sample_rate == 0 {
        return Err(DmusicError::InvalidSampleRate {
            rate: wave.sample_rate,
        });
    }
    let samples = match wave.format {
        1 => decode_pcm(wave)?,
        2 => decode_ms_adpcm(wave),
        0x11 => decode_ima_adpcm(wave),
        format => {
            return Err(DmusicError::UnsupportedWaveFormat {
                format,
                bits_per_sample: wave.bits_per_sample,
            });
        }
    };
    Ok(samples
        .into_iter()
        .map(|sample| if sample.is_finite() { sample } else { 0.0 })
        .collect())
}

fn decode_pcm(wave: &DlsWave) -> Result<Vec<f32>, DmusicError> {
    let bytes = &wave.pcm;
    let channels = usize::from(wave.channels.max(1));
    let mut samples = Vec::new();
    match wave.bits_per_sample {
        8 => {
            let frames = bytes.len() / channels;
            samples.reserve(frames);
            for frame in 0..frames {
                let mut sum = 0.0f32;
                for ch in 0..channels {
                    let raw = f32::from(bytes[frame * channels + ch]);
                    sum += (raw - 128.0) / 128.0;
                }
                samples.push(sum / channels as f32);
            }
        }
        16 => {
            let stride = channels * 2;
            let frames = bytes.len() / stride;
            samples.reserve(frames);
            for frame in 0..frames {
                let mut sum = 0.0f32;
                for ch in 0..channels {
                    let idx = frame * stride + ch * 2;
                    let raw = i16::from_le_bytes([bytes[idx], bytes[idx + 1]]);
                    sum += f32::from(raw) / 32_767.0;
                }
                samples.push(sum / channels as f32);
            }
        }
        24 => {
            let stride = channels * 3;
            let frames = bytes.len() / stride;
            samples.reserve(frames);
            for frame in 0..frames {
                let mut sum = 0.0f32;
                for ch in 0..channels {
                    let idx = frame * stride + ch * 3;
                    let raw =
                        i32::from_le_bytes([0, bytes[idx], bytes[idx + 1], bytes[idx + 2]]) >> 8;
                    sum += raw as f32 / 8_388_607.0;
                }
                samples.push(sum / channels as f32);
            }
        }
        bits => {
            return Err(DmusicError::UnsupportedWaveFormat {
                format: wave.format,
                bits_per_sample: bits,
            });
        }
    }
    Ok(samples)
}

fn decode_ms_adpcm(wave: &DlsWave) -> Vec<f32> {
    let block_align = usize::from(wave.block_align);
    if block_align < 8 || wave.channels == 0 {
        return Vec::new();
    }
    let coeff1 = if wave.coefficient_table_0 == [0; 7] {
        ADPCM_COEFF1
    } else {
        wave.coefficient_table_0
    };
    let coeff2 = if wave.coefficient_table_1 == [0; 7] {
        ADPCM_COEFF2
    } else {
        wave.coefficient_table_1
    };
    let mut out = Vec::new();
    let block_count = wave.pcm.len() / block_align;
    for block_idx in 0..block_count {
        let base = block_idx * block_align;
        let block = &wave.pcm[base..base + block_align];
        let predictor = usize::from(block[0].min(6));
        let mut delta = i32::from(i16::from_le_bytes([block[1], block[2]])).max(16);
        let mut sample_a = i32::from(i16::from_le_bytes([block[3], block[4]]));
        let mut sample_b = i32::from(i16::from_le_bytes([block[5], block[6]]));
        let c1 = i32::from(coeff1[predictor]);
        let c2 = i32::from(coeff2[predictor]);
        out.push(sample_b as f32 / 32_767.0);
        out.push(sample_a as f32 / 32_767.0);
        for &byte in &block[7..] {
            for nibble in [((byte >> 4) & 0x0F), (byte & 0x0F)] {
                let signed = if nibble & 8 != 0 {
                    i32::from(nibble) - 16
                } else {
                    i32::from(nibble)
                };
                let mut pred = (c1 * sample_a + c2 * sample_b) / 256 + signed * delta;
                pred = pred.clamp(-32_768, 32_767);
                out.push(pred as f32 / 32_767.0);
                sample_b = sample_a;
                sample_a = pred;
                let idx = usize::from(nibble.min(15));
                delta = ((MS_ADAPTATION_TABLE[idx] * delta) / 256).max(16);
            }
        }
    }
    out
}

fn decode_ima_adpcm(wave: &DlsWave) -> Vec<f32> {
    let block_align = usize::from(wave.block_align);
    if block_align < 8 || wave.channels == 0 {
        return Vec::new();
    }
    let header_size = 4 * usize::from(wave.channels.max(1));
    if block_align <= header_size {
        return Vec::new();
    }
    let mut out = Vec::new();
    let block_count = wave.pcm.len() / block_align;
    for block_idx in 0..block_count {
        let base = block_idx * block_align;
        let block = &wave.pcm[base..base + block_align];
        let mut sample = i32::from(i16::from_le_bytes([block[0], block[1]]));
        let mut step_index = i32::from(block[2]).clamp(0, 88);
        out.push(sample as f32 / 32_767.0);
        for &byte in &block[header_size..] {
            for nibble in [(byte & 0x0F), ((byte >> 4) & 0x0F)] {
                let step = IMA_STEP_TABLE[step_index.clamp(0, 88) as usize];
                let mut diff = step >> 3;
                if nibble & 1 != 0 {
                    diff += step >> 2;
                }
                if nibble & 2 != 0 {
                    diff += step >> 1;
                }
                if nibble & 4 != 0 {
                    diff += step;
                }
                if nibble & 8 != 0 {
                    sample -= diff;
                } else {
                    sample += diff;
                }
                sample = sample.clamp(-32_768, 32_767);
                out.push(sample as f32 / 32_767.0);
                step_index =
                    (step_index + IMA_INDEX_TABLE[usize::from(nibble.min(15))]).clamp(0, 88);
            }
        }
    }
    out
}
