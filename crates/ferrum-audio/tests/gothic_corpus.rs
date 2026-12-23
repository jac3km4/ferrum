#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_audio::decode_wav_pcm;
#[cfg(feature = "directmusic")]
use ferrum_audio::{AdaptiveMusicPlayer, Embellishment, MusicThemeSpec, TransitionTiming};

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_decode_gothic_wav_and_adpcm_files() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();

    let wav_paths: Vec<String> = vfs
        .iter_by_ext("WAV")
        .map(|e| e.path.as_str().to_owned())
        .collect();
    assert!(
        !wav_paths.is_empty(),
        "expected .WAV files in target/Gothic"
    );

    // Decode a representative spread across the entire corpus (every 25th file, ~300+ WAVs including ADPCM speech & SFX)
    let mut decoded = 0usize;
    let mut total_secs = 0.0f64;
    for path in wav_paths.iter().step_by(25) {
        let bytes = vfs.read_bytes(path).unwrap();
        let pcm = decode_wav_pcm(&bytes).expect("failed to decode Gothic WAV");
        assert!(pcm.sample_rate > 0);
        assert!(pcm.channels >= 1);
        assert!(pcm.samples.iter().all(|s| s.is_finite()));
        total_secs += f64::from(pcm.duration_secs());
        decoded += 1;
    }

    eprintln!(
        "Decoded {decoded} sampled Gothic WAV/ADPCM files (of {} total, {:.1}s audio)",
        wav_paths.len(),
        total_secs
    );
    assert!(decoded > 100);
}

#[cfg(feature = "directmusic")]
#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_directmusic_backend_renders_real_theme_pcm() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();
    let backend = ferrum_audio::DirectMusicBackend::from_vfs(vfs.clone()).unwrap();
    let mut player = AdaptiveMusicPlayer::new(backend);
    let theme = MusicThemeSpec {
        file: "ow_day_std.sgt".into(),
        volume: 0.85,
        ..MusicThemeSpec::default()
    };
    player.transition(&theme, TransitionTiming::Immediate, Embellishment::None);
    let mut peak = 0.0f32;
    let mut samples = vec![0.0f32; 44_100 * 2];
    for _ in 0..4 {
        player.render_stereo(&mut samples);
        for &s in &samples {
            assert!(s.is_finite());
            peak = peak.max(s.abs());
        }
    }
    eprintln!("DirectMusic rendered peak={peak:.4}");
    assert!(peak > 1.0e-4, "expected audible DirectMusic PCM");
}
