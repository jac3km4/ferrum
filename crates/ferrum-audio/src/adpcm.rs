//! Pure-Rust RIFF WAV + IMA-ADPCM (`0x0011`) and MS-ADPCM (`0x0002`) decoder.

use crate::error::AudioError;

const FMT_PCM: u16 = 0x0001;
const FMT_MS_ADPCM: u16 = 0x0002;
const FMT_IEEE_FLOAT: u16 = 0x0003;
const FMT_IMA_ADPCM: u16 = 0x0011;
const FMT_EXTENSIBLE: u16 = 0xFFFE;

/// Standard MS-ADPCM adaptation table indexed by 4-bit unsigned nibble (`0..16`).
const MS_ADAPTATION_TABLE: [i32; 16] = [
    230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
];

/// Default 7 MS-ADPCM predictor coefficient pairs `(coeff1, coeff2)`.
const MS_DEFAULT_COEFFS: [(i32, i32); 7] = [
    (256, 0),
    (512, -256),
    (0, 0),
    (192, 64),
    (240, 0),
    (460, -208),
    (392, -232),
];

/// Standard IMA-ADPCM step index adjustment table indexed by 4-bit nibble.
const IMA_INDEX_TABLE: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

/// Standard IMA-ADPCM 89-entry step size table.
const IMA_STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

/// Decoded interleaved floating-point PCM buffer ready for spatial playback.
#[derive(Clone, Debug, Default)]
pub struct DecodedPcm {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl DecodedPcm {
    /// Number of multi-channel sample frames.
    pub fn frame_count(&self) -> usize {
        self.samples
            .len()
            .checked_div(usize::from(self.channels))
            .unwrap_or(0)
    }

    /// Playback duration in seconds.
    pub fn duration_secs(&self) -> f32 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.frame_count() as f32 / self.sample_rate as f32
        }
    }
}

#[inline]
fn read_u16_le(bytes: &[u8], off: usize) -> Result<u16, AudioError> {
    let slice = bytes
        .get(off..off + 2)
        .ok_or(AudioError::Truncated { offset: off })?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

#[inline]
fn read_i16_le(bytes: &[u8], off: usize) -> Result<i16, AudioError> {
    let slice = bytes
        .get(off..off + 2)
        .ok_or(AudioError::Truncated { offset: off })?;
    Ok(i16::from_le_bytes([slice[0], slice[1]]))
}

#[inline]
fn read_u32_le(bytes: &[u8], off: usize) -> Result<u32, AudioError> {
    let slice = bytes
        .get(off..off + 4)
        .ok_or(AudioError::Truncated { offset: off })?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline]
fn i16_to_f32(s: i16) -> f32 {
    f32::from(s) / 32768.0
}

struct WavFormat {
    tag: u16,
    channels: u16,
    sample_rate: u32,
    block_align: u16,
    bits_per_sample: u16,
    samples_per_block: u16,
    ms_coeffs: Vec<(i32, i32)>,
}

fn parse_fmt_chunk(chunk: &[u8], chunk_offset: usize) -> Result<WavFormat, AudioError> {
    if chunk.len() < 16 {
        return Err(AudioError::InvalidWavHeader {
            offset: chunk_offset,
        });
    }

    let mut tag = read_u16_le(chunk, 0)?;
    let channels = read_u16_le(chunk, 2)?;
    let sample_rate = read_u32_le(chunk, 4)?;
    let block_align = read_u16_le(chunk, 12)?;
    let bits_per_sample = read_u16_le(chunk, 14)?;

    if channels == 0 || sample_rate == 0 {
        return Err(AudioError::InvalidWavHeader {
            offset: chunk_offset,
        });
    }

    let mut samples_per_block = 0u16;
    let mut ms_coeffs = MS_DEFAULT_COEFFS.to_vec();

    if chunk.len() >= 18 {
        let cb_size = usize::from(read_u16_le(chunk, 16)?);
        let extra = chunk.get(18..18 + cb_size).unwrap_or(&chunk[18..]);

        match tag {
            FMT_MS_ADPCM => {
                if extra.len() >= 4 {
                    samples_per_block = read_u16_le(extra, 0)?;
                    let num_coef = usize::from(read_u16_le(extra, 2)?);
                    if num_coef > 0 && extra.len() >= 4 + num_coef * 4 {
                        ms_coeffs.clear();
                        for i in 0..num_coef {
                            let c1 = i32::from(read_i16_le(extra, 4 + i * 4)?);
                            let c2 = i32::from(read_i16_le(extra, 6 + i * 4)?);
                            ms_coeffs.push((c1, c2));
                        }
                    }
                }
            }
            FMT_IMA_ADPCM => {
                if extra.len() >= 2 {
                    samples_per_block = read_u16_le(extra, 0)?;
                }
            }
            FMT_EXTENSIBLE if extra.len() >= 8 => {
                // SubFormat GUID starts at extra[6..22]; first u16 matches WAV format tag.
                tag = read_u16_le(extra, 6)?;
            }
            _ => {}
        }
    }

    Ok(WavFormat {
        tag,
        channels,
        sample_rate,
        block_align,
        bits_per_sample,
        samples_per_block,
        ms_coeffs,
    })
}

fn decode_pcm(fmt: &WavFormat, data: &[u8]) -> Result<Vec<f32>, AudioError> {
    match fmt.bits_per_sample {
        8 => Ok(data
            .iter()
            .map(|&b| (f32::from(b) - 128.0) / 128.0)
            .collect()),
        16 => {
            let (chunks, _) = data.as_chunks::<2>();
            let mut out = Vec::with_capacity(chunks.len());
            for &chunk in chunks {
                out.push(i16_to_f32(i16::from_le_bytes(chunk)));
            }
            Ok(out)
        }
        24 => {
            let (chunks, _) = data.as_chunks::<3>();
            let mut out = Vec::with_capacity(chunks.len());
            for &chunk in chunks {
                let sign = if chunk[2] & 0x80 != 0 { 0xFF } else { 0x00 };
                let val = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], sign]);
                out.push(val as f32 / 8_388_608.0);
            }
            Ok(out)
        }
        32 => {
            let (chunks, _) = data.as_chunks::<4>();
            let mut out = Vec::with_capacity(chunks.len());
            for &chunk in chunks {
                let val = i32::from_le_bytes(chunk);
                out.push((f64::from(val) / 2_147_483_648.0) as f32);
            }
            Ok(out)
        }
        _ => Err(AudioError::UnsupportedWavFormat { tag: fmt.tag }),
    }
}

fn decode_ieee_float(fmt: &WavFormat, data: &[u8]) -> Result<Vec<f32>, AudioError> {
    if fmt.bits_per_sample != 32 {
        return Err(AudioError::UnsupportedWavFormat { tag: fmt.tag });
    }
    let (chunks, _) = data.as_chunks::<4>();
    let mut out = Vec::with_capacity(chunks.len());
    for &chunk in chunks {
        let f = f32::from_le_bytes(chunk);
        out.push(f.clamp(-1.0, 1.0));
    }
    Ok(out)
}

#[inline]
fn decode_ms_nibble(
    nibble: u8,
    coeff: (i32, i32),
    delta: &mut i32,
    sample1: &mut i32,
    sample2: &mut i32,
) -> i16 {
    let signed = if nibble >= 8 {
        i32::from(nibble) - 16
    } else {
        i32::from(nibble)
    };
    let predictor = ((*sample1 * coeff.0 + *sample2 * coeff.1) / 256) + signed * *delta;
    let clamped = predictor.clamp(-32768, 32767);
    *sample2 = *sample1;
    *sample1 = clamped;
    *delta = ((*delta * MS_ADAPTATION_TABLE[usize::from(nibble & 0x0F)]) / 256).max(16);
    clamped as i16
}

fn decode_ms_adpcm(fmt: &WavFormat, data: &[u8]) -> Result<Vec<f32>, AudioError> {
    let ch = usize::from(fmt.channels);
    if ch != 1 && ch != 2 {
        return Err(AudioError::UnsupportedWavFormat { tag: fmt.tag });
    }
    let block_align = usize::from(fmt.block_align);
    let header_len = 7 * ch;
    if block_align < header_len {
        return Err(AudioError::InvalidWavHeader { offset: 0 });
    }

    let default_samples = 2usize.saturating_add(((block_align - header_len) * 2) / ch);
    let samples_per_block = if fmt.samples_per_block > 0
        && usize::from(fmt.samples_per_block) <= default_samples.saturating_mul(2)
    {
        usize::from(fmt.samples_per_block)
    } else {
        default_samples
    };
    let num_blocks = data.len().div_ceil(block_align);
    let capacity = num_blocks
        .saturating_mul(samples_per_block)
        .saturating_mul(ch)
        .min(data.len().saturating_mul(8).max(1024));
    let mut out = Vec::with_capacity(capacity);

    for block in data.chunks(block_align) {
        if block.len() < header_len {
            break;
        }
        let mut coeffs = [(256i32, 0i32); 2];
        let mut delta = [16i32; 2];
        let mut sample1 = [0i32; 2];
        let mut sample2 = [0i32; 2];

        let mut pos = 0usize;
        for coeff in coeffs.iter_mut().take(ch) {
            let pred_idx = usize::from(block[pos]);
            *coeff = fmt
                .ms_coeffs
                .get(pred_idx)
                .copied()
                .unwrap_or(MS_DEFAULT_COEFFS[0]);
            pos += 1;
        }
        for d in delta.iter_mut().take(ch) {
            *d = i32::from(read_i16_le(block, pos)?).max(16);
            pos += 2;
        }
        for s1 in sample1.iter_mut().take(ch) {
            *s1 = i32::from(read_i16_le(block, pos)?);
            pos += 2;
        }
        for s2 in sample2.iter_mut().take(ch) {
            *s2 = i32::from(read_i16_le(block, pos)?);
            pos += 2;
        }

        // First two frames are sample2 then sample1.
        for &s2 in sample2.iter().take(ch) {
            out.push(i16_to_f32(s2 as i16));
        }
        for &s1 in sample1.iter().take(ch) {
            out.push(i16_to_f32(s1 as i16));
        }

        let mut produced_frames = 2usize;
        if ch == 1 {
            for &byte in &block[pos..] {
                if produced_frames >= samples_per_block {
                    break;
                }
                let hi = (byte >> 4) & 0x0F;
                let s_hi = decode_ms_nibble(
                    hi,
                    coeffs[0],
                    &mut delta[0],
                    &mut sample1[0],
                    &mut sample2[0],
                );
                out.push(i16_to_f32(s_hi));
                produced_frames += 1;
                if produced_frames >= samples_per_block {
                    break;
                }
                let lo = byte & 0x0F;
                let s_lo = decode_ms_nibble(
                    lo,
                    coeffs[0],
                    &mut delta[0],
                    &mut sample1[0],
                    &mut sample2[0],
                );
                out.push(i16_to_f32(s_lo));
                produced_frames += 1;
            }
        } else {
            for &byte in &block[pos..] {
                if produced_frames >= samples_per_block {
                    break;
                }
                let left_nibble = (byte >> 4) & 0x0F;
                let right_nibble = byte & 0x0F;
                let s_l = decode_ms_nibble(
                    left_nibble,
                    coeffs[0],
                    &mut delta[0],
                    &mut sample1[0],
                    &mut sample2[0],
                );
                let s_r = decode_ms_nibble(
                    right_nibble,
                    coeffs[1],
                    &mut delta[1],
                    &mut sample1[1],
                    &mut sample2[1],
                );
                out.push(i16_to_f32(s_l));
                out.push(i16_to_f32(s_r));
                produced_frames += 1;
            }
        }
    }

    Ok(out)
}

#[inline]
fn decode_ima_nibble(nibble: u8, predictor: &mut i32, step_index: &mut i32) -> i16 {
    let step = IMA_STEP_TABLE[*step_index as usize];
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
        *predictor -= diff;
    } else {
        *predictor += diff;
    }
    *predictor = (*predictor).clamp(-32768, 32767);
    *step_index = (*step_index + IMA_INDEX_TABLE[usize::from(nibble & 0x0F)]).clamp(0, 88);
    *predictor as i16
}

fn decode_ima_adpcm(fmt: &WavFormat, data: &[u8]) -> Result<Vec<f32>, AudioError> {
    let ch = usize::from(fmt.channels);
    if ch != 1 && ch != 2 {
        return Err(AudioError::UnsupportedWavFormat { tag: fmt.tag });
    }
    let block_align = usize::from(fmt.block_align);
    let header_len = 4 * ch;
    if block_align < header_len {
        return Err(AudioError::InvalidWavHeader { offset: 0 });
    }

    let default_samples = 1usize.saturating_add(((block_align - header_len) * 2) / ch);
    let samples_per_block = if fmt.samples_per_block > 0
        && usize::from(fmt.samples_per_block) <= default_samples.saturating_mul(2)
    {
        usize::from(fmt.samples_per_block)
    } else {
        default_samples
    };
    let num_blocks = data.len().div_ceil(block_align);
    let capacity = num_blocks
        .saturating_mul(samples_per_block)
        .saturating_mul(ch)
        .min(data.len().saturating_mul(8).max(1024));
    let mut out = Vec::with_capacity(capacity);

    for block in data.chunks(block_align) {
        if block.len() < header_len {
            break;
        }
        let mut predictor = [0i32; 2];
        let mut step_index = [0i32; 2];

        for c in 0..ch {
            let off = c * 4;
            predictor[c] = i32::from(read_i16_le(block, off)?);
            step_index[c] = i32::from(block[off + 2]).clamp(0, 88);
        }

        // First frame comes directly from block header predictors.
        for &pred in predictor.iter().take(ch) {
            out.push(i16_to_f32(pred as i16));
        }

        let mut produced_frames = 1usize;
        let payload = &block[header_len..];

        if ch == 1 {
            for &byte in payload {
                if produced_frames >= samples_per_block {
                    break;
                }
                let lo = byte & 0x0F;
                let s0 = decode_ima_nibble(lo, &mut predictor[0], &mut step_index[0]);
                out.push(i16_to_f32(s0));
                produced_frames += 1;
                if produced_frames >= samples_per_block {
                    break;
                }
                let hi = (byte >> 4) & 0x0F;
                let s1 = decode_ima_nibble(hi, &mut predictor[0], &mut step_index[0]);
                out.push(i16_to_f32(s1));
                produced_frames += 1;
            }
        } else {
            // Stereo IMA-ADPCM interleaves 4-byte (8-sample) words per channel.
            for group in payload.chunks(8) {
                if group.len() < 8 || produced_frames >= samples_per_block {
                    break;
                }
                let mut left = [0.0f32; 8];
                let mut right = [0.0f32; 8];
                for i in 0..4 {
                    let b_l = group[i];
                    left[i * 2] = i16_to_f32(decode_ima_nibble(
                        b_l & 0x0F,
                        &mut predictor[0],
                        &mut step_index[0],
                    ));
                    left[i * 2 + 1] = i16_to_f32(decode_ima_nibble(
                        (b_l >> 4) & 0x0F,
                        &mut predictor[0],
                        &mut step_index[0],
                    ));

                    let b_r = group[4 + i];
                    right[i * 2] = i16_to_f32(decode_ima_nibble(
                        b_r & 0x0F,
                        &mut predictor[1],
                        &mut step_index[1],
                    ));
                    right[i * 2 + 1] = i16_to_f32(decode_ima_nibble(
                        (b_r >> 4) & 0x0F,
                        &mut predictor[1],
                        &mut step_index[1],
                    ));
                }
                for i in 0..8 {
                    if produced_frames >= samples_per_block {
                        break;
                    }
                    out.push(left[i]);
                    out.push(right[i]);
                    produced_frames += 1;
                }
            }
        }
    }

    Ok(out)
}

/// Encodes normalized interleaved PCM samples into a standard 16-bit RIFF WAV buffer that
/// Bevy's `bevy_audio` WAV source can play directly (including decoded IMA/MS ADPCM SFX).
#[must_use]
pub fn encode_pcm16_wav(pcm: &DecodedPcm) -> Vec<u8> {
    let channels = pcm.channels.max(1);
    let sample_rate = pcm.sample_rate.max(1);
    let block_align = u32::from(channels) * 2;
    let byte_rate = sample_rate.saturating_mul(block_align);
    let data_len = u32::try_from(pcm.samples.len().saturating_mul(2)).unwrap_or(u32::MAX);
    let riff_len = 36u32.saturating_add(data_len);
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&FMT_PCM.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&u16::try_from(block_align).unwrap_or(u16::MAX).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &sample in &pcm.samples {
        let value = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// Returns `true` when `bytes` is already a 16-bit PCM RIFF WAV that Bevy can play directly.
#[must_use]
pub fn is_pcm16_wav(bytes: &[u8]) -> bool {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return false;
    }
    let mut pos = 12usize;
    let mut pcm16 = false;
    let mut has_data = false;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let payload_start = pos + 8;
        let payload_end = payload_start.saturating_add(size).min(bytes.len());
        if id == b"fmt " && payload_start + 16 <= bytes.len() {
            let tag = u16::from_le_bytes([bytes[payload_start], bytes[payload_start + 1]]);
            let bits = u16::from_le_bytes([bytes[payload_start + 14], bytes[payload_start + 15]]);
            pcm16 = tag == FMT_PCM && bits == 16;
        } else if id == b"data" {
            has_data = payload_end >= payload_start;
        }
        let padded_size = size.saturating_add(size & 1);
        pos = payload_start.saturating_add(padded_size);
    }
    pcm16 && has_data
}

/// Decodes PCM, IEEE-Float, IMA-ADPCM (`0x0011`), or MS-ADPCM (`0x0002`) RIFF WAV bytes into
/// interleaved normalized `f32` PCM samples.
pub fn decode_wav_pcm(bytes: &[u8]) -> Result<DecodedPcm, AudioError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(AudioError::InvalidWavHeader { offset: 0 });
    }

    let mut pos = 12usize;
    let mut format: Option<WavFormat> = None;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = read_u32_le(bytes, pos + 4)? as usize;
        let payload_start = pos + 8;
        let payload_end = payload_start
            .checked_add(size)
            .ok_or(AudioError::Truncated { offset: pos })?;
        if payload_end > bytes.len() {
            return Err(AudioError::Truncated {
                offset: bytes.len(),
            });
        }
        let payload = &bytes[payload_start..payload_end];

        match id {
            b"fmt " => {
                format = Some(parse_fmt_chunk(payload, pos)?);
            }
            b"data" => {
                data_slice = Some(payload);
            }
            _ => {}
        }

        // RIFF chunks are padded to 2-byte boundaries.
        let padded_size = size.saturating_add(size & 1);
        pos = payload_start.saturating_add(padded_size);
        if format.is_some() && data_slice.is_some() {
            break;
        }
    }

    let fmt = format.ok_or(AudioError::InvalidWavHeader { offset: 12 })?;
    let data = data_slice.ok_or(AudioError::Truncated {
        offset: bytes.len(),
    })?;

    let samples = match fmt.tag {
        FMT_PCM => decode_pcm(&fmt, data)?,
        FMT_IEEE_FLOAT => decode_ieee_float(&fmt, data)?,
        FMT_MS_ADPCM => decode_ms_adpcm(&fmt, data)?,
        FMT_IMA_ADPCM => decode_ima_adpcm(&fmt, data)?,
        tag => return Err(AudioError::UnsupportedWavFormat { tag }),
    };

    Ok(DecodedPcm {
        sample_rate: fmt.sample_rate,
        channels: fmt.channels,
        samples,
    })
}
