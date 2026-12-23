#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_audio::decode_wav_pcm;

fn pcm16_wav(samples: &[i16]) -> Vec<u8> {
    let data_len = u32::try_from(samples.len() * 2).unwrap();
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&22_050u32.to_le_bytes());
    out.extend_from_slice(&44_100u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

#[test]
fn wav_parser_accepts_golden_and_rejects_every_truncation() {
    let bytes = pcm16_wav(&[0, 1000, -1000, 0]);
    let pcm = decode_wav_pcm(&bytes).unwrap();
    assert_eq!(pcm.sample_rate, 22_050);
    assert_eq!(pcm.samples.len(), 4);
    for len in ferrum_testkit::truncation_lengths(bytes.len()) {
        assert!(
            decode_wav_pcm(&bytes[..len]).is_err(),
            "truncated WAV at {len}/{} must be rejected",
            bytes.len()
        );
    }
}

#[test]
fn wav_parser_rejects_allocation_bomb_chunk_sizes() {
    let mut bomb = pcm16_wav(&[0; 4]);
    let data_len_pos = 40;
    bomb[data_len_pos..data_len_pos + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_wav_pcm(&bomb).is_err());
    let mut riff_bomb = pcm16_wav(&[0; 4]);
    riff_bomb[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    let _ = decode_wav_pcm(&riff_bomb);
}
