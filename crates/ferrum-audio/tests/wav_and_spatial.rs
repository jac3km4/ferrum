#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_ecs::prelude::Entity;
use ferrum_audio::{
    DecodedPcm, SfxTable, SfxVariant, SpatialAudioQueue, decode_wav_pcm, encode_pcm16_wav,
};
use glam::Vec3;

fn wrap_riff_wave(fmt_chunk: &[u8], data_chunk: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    let riff_size = (4 + 8 + fmt_chunk.len() + (fmt_chunk.len() & 1) + 8 + data_chunk.len()) as u32;
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");

    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&(fmt_chunk.len() as u32).to_le_bytes());
    out.extend_from_slice(fmt_chunk);
    if fmt_chunk.len() & 1 == 1 {
        out.push(0);
    }

    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_chunk.len() as u32).to_le_bytes());
    out.extend_from_slice(data_chunk);
    out
}

fn build_fmt(
    tag: u16,
    channels: u16,
    sample_rate: u32,
    block_align: u16,
    bits_per_sample: u16,
    extra: &[u8],
) -> Vec<u8> {
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&tag.to_le_bytes());
    fmt.extend_from_slice(&channels.to_le_bytes());
    fmt.extend_from_slice(&sample_rate.to_le_bytes());
    let byte_rate = sample_rate * u32::from(block_align);
    fmt.extend_from_slice(&byte_rate.to_le_bytes());
    fmt.extend_from_slice(&block_align.to_le_bytes());
    fmt.extend_from_slice(&bits_per_sample.to_le_bytes());
    if !extra.is_empty() {
        fmt.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        fmt.extend_from_slice(extra);
    }
    fmt
}

#[test]
fn decode_pcm_16bit_and_ieee_float() {
    // 16-bit PCM mono: 4 samples
    let fmt = build_fmt(0x0001, 1, 22050, 2, 16, &[]);
    let mut data = Vec::new();
    for s in [0i16, 16384, -16384, 32767] {
        data.extend_from_slice(&s.to_le_bytes());
    }
    let wav = wrap_riff_wave(&fmt, &data);
    let pcm = decode_wav_pcm(&wav).unwrap();
    assert_eq!(pcm.sample_rate, 22050);
    assert_eq!(pcm.channels, 1);
    assert_eq!(pcm.frame_count(), 4);
    assert!((pcm.samples[1] - 0.5).abs() < 1e-4);
    assert!((pcm.samples[2] + 0.5).abs() < 1e-4);

    // 32-bit IEEE float stereo: 2 frames
    let fmt_f = build_fmt(0x0003, 2, 44100, 8, 32, &[]);
    let mut data_f = Vec::new();
    for s in [0.25f32, -0.25, 0.75, -0.75] {
        data_f.extend_from_slice(&s.to_le_bytes());
    }
    let wav_f = wrap_riff_wave(&fmt_f, &data_f);
    let pcm_f = decode_wav_pcm(&wav_f).unwrap();
    assert_eq!(pcm_f.channels, 2);
    assert_eq!(pcm_f.frame_count(), 2);
    assert!((pcm_f.samples[2] - 0.75).abs() < 1e-6);
}

#[test]
fn encode_pcm16_wav_roundtrips_decoded_adpcm_samples() {
    let pcm = DecodedPcm {
        sample_rate: 22050,
        channels: 2,
        samples: vec![0.0, 0.5, -0.5, 0.25, -0.25, 0.75, -0.75, 1.0],
    };
    let encoded = encode_pcm16_wav(&pcm);
    let decoded = decode_wav_pcm(&encoded).unwrap();
    assert_eq!(decoded.sample_rate, 22050);
    assert_eq!(decoded.channels, 2);
    assert_eq!(decoded.samples.len(), pcm.samples.len());
    for (a, b) in pcm.samples.iter().zip(&decoded.samples) {
        assert!((a - b).abs() < 1e-3, "roundtrip mismatch {a} vs {b}");
    }
}

#[test]
fn decode_ima_adpcm_mono_and_stereo() {
    // Mono IMA-ADPCM: 4-byte header + 4 payload bytes (8 nibbles -> 1 + 8 = 9 frames)
    let extra = 9u16.to_le_bytes();
    let fmt = build_fmt(0x0011, 1, 22050, 8, 4, &extra);
    let mut block = Vec::new();
    block.extend_from_slice(&1000i16.to_le_bytes()); // predictor
    block.push(10); // step index
    block.push(0); // reserved
    block.extend_from_slice(&[0x12, 0x34, 0x9A, 0xBC]); // 8 nibbles
    let wav = wrap_riff_wave(&fmt, &block);
    let pcm = decode_wav_pcm(&wav).unwrap();
    assert_eq!(pcm.frame_count(), 9);
    assert!((pcm.samples[0] - (1000.0 / 32768.0)).abs() < 1e-4);
    assert!(
        pcm.samples
            .iter()
            .all(|s| s.is_finite() && (-1.0..=1.0).contains(s))
    );

    // Stereo IMA-ADPCM: 8-byte header + 8-byte interleaved word (8 stereo frames -> 1 + 8 = 9 frames)
    let fmt_s = build_fmt(0x0011, 2, 22050, 16, 4, &extra);
    let mut block_s = Vec::new();
    block_s.extend_from_slice(&500i16.to_le_bytes());
    block_s.extend_from_slice(&[5, 0]);
    block_s.extend_from_slice(&(-500i16).to_le_bytes());
    block_s.extend_from_slice(&[5, 0]);
    block_s.extend_from_slice(&[0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF]);
    let wav_s = wrap_riff_wave(&fmt_s, &block_s);
    let pcm_s = decode_wav_pcm(&wav_s).unwrap();
    assert_eq!(pcm_s.channels, 2);
    assert_eq!(pcm_s.frame_count(), 9);
    assert!(
        pcm_s
            .samples
            .iter()
            .all(|s| s.is_finite() && (-1.0..=1.0).contains(s))
    );
}

#[test]
fn decode_ms_adpcm_mono_and_stereo() {
    // Mono MS-ADPCM: 7-byte header + 3 payload bytes (6 nibbles -> 2 + 6 = 8 frames)
    let mut extra = Vec::new();
    extra.extend_from_slice(&8u16.to_le_bytes()); // samples_per_block
    extra.extend_from_slice(&0u16.to_le_bytes()); // use default 7 coeffs
    let fmt = build_fmt(0x0002, 1, 22050, 10, 4, &extra);
    let mut block = Vec::new();
    block.push(0); // predictor index
    block.extend_from_slice(&128i16.to_le_bytes()); // delta
    block.extend_from_slice(&2000i16.to_le_bytes()); // sample1
    block.extend_from_slice(&1000i16.to_le_bytes()); // sample2
    block.extend_from_slice(&[0x12, 0xF3, 0x08]); // 6 nibbles
    let wav = wrap_riff_wave(&fmt, &block);
    let pcm = decode_wav_pcm(&wav).unwrap();
    assert_eq!(pcm.frame_count(), 8);
    assert!((pcm.samples[0] - (1000.0 / 32768.0)).abs() < 1e-4);
    assert!((pcm.samples[1] - (2000.0 / 32768.0)).abs() < 1e-4);
    assert!(
        pcm.samples
            .iter()
            .all(|s| s.is_finite() && (-1.0..=1.0).contains(s))
    );
}

#[test]
fn sfx_table_and_spatial_audio_mix_and_voice_queue() {
    let mut table = SfxTable::default();
    table.insert(
        "Torch_Loop",
        SfxVariant {
            file: "TORCH_01.WAV".into(),
            pitch_offset: 0.0,
            pitch_variance: 2.0,
            volume: 0.8,
            looping: true,
            range: 15.0,
        },
    );
    let pick = table.pick_variant("torch_loop", 42).unwrap();
    assert_eq!(pick.file.as_str(), "TORCH_01.WAV");
    assert!(pick.pitch > 0.5 && pick.pitch < 2.0);
    assert!(pick.looping);

    let mut queue = SpatialAudioQueue::default();
    let speaker = Entity::from_bits(1);
    queue.play_voice(speaker, "DIA_DIEGO_01.WAV", Some(Vec3::ZERO), 1.5);
    assert!(queue.is_voice_playing(speaker));
    queue.advance(1.0);
    assert!(queue.is_voice_playing(speaker));
    queue.advance(0.6);
    assert!(!queue.is_voice_playing(speaker));
}
