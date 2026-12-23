#![allow(clippy::unwrap_used, clippy::expect_used)]
#![allow(clippy::assert_is_empty)]

#[cfg(feature = "directmusic")]
#[test]
fn directmusic_backend_reports_missing_theme_and_renders_silence_cleanly() {
    use ferrum_audio::{
        AdaptiveMusicBackend, DirectMusicBackend, Embellishment, MusicThemeSpec, TransitionTiming,
    };

    let mut backend = DirectMusicBackend::new(|_name: &str| None).unwrap();
    let theme = MusicThemeSpec {
        name: "MISSING".into(),
        file: "missing.sgt".into(),
        volume: 0.8,
        ..MusicThemeSpec::default()
    };
    backend.transition(&theme, TransitionTiming::Immediate, Embellishment::None);
    assert!(
        backend
            .last_error()
            .is_some_and(|error| error.contains("missing.sgt"))
    );
    let mut out = vec![0.5f32; 64];
    backend.render_stereo(&mut out);
    assert!(out.iter().all(|sample| *sample == 0.0));
    backend.stop();
    assert!(backend.diagnostics().is_empty());
}
