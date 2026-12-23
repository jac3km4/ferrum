#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferrum_dmusic::format::dls::DlsCollection;
use ferrum_dmusic::format::segment::Segment;
use ferrum_dmusic::format::style::Style;
use ferrum_dmusic::synth::bank::compile_dls;
use ferrum_dmusic::{DiagnosticLog, Embellishment, Loader, Performance, TimingBoundary};

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_parses_every_music_file_and_renders_themes() {
    let Some(vfs) = ferrum_testkit::shared_gothic_vfs() else {
        panic!("target/Gothic music corpus unavailable");
    };
    let mut sgt_count = 0usize;
    for entry in vfs.iter_by_ext("SGT") {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        Segment::parse(&bytes).unwrap_or_else(|err| panic!("{}: {err}", entry.path));
        sgt_count += 1;
    }
    assert!(sgt_count > 0);
    let mut sty_count = 0usize;
    for entry in vfs.iter_by_ext("STY") {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        Style::parse(&bytes).unwrap_or_else(|err| panic!("{}: {err}", entry.path));
        sty_count += 1;
    }
    assert!(sty_count > 0);
    let mut dls_count = 0usize;
    for entry in vfs.iter_by_ext("DLS") {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        let dls =
            DlsCollection::parse(&bytes).unwrap_or_else(|err| panic!("{}: {err}", entry.path));
        let mut diagnostics = DiagnosticLog::default();
        let bank = compile_dls(&dls, &mut diagnostics);
        assert!(!dls.instruments.is_empty());
        assert!(!bank.instruments.is_empty(), "{}", entry.path);
        dls_count += 1;
    }
    assert!(dls_count > 0);

    let resolver_vfs = vfs.clone();
    let mut loader = Loader::new(move |name: &str| {
        resolver_vfs
            .read_by_basename(name)
            .or_else(|_| resolver_vfs.read_bytes(name))
            .ok()
    });
    let themes = [
        "ow_day_std.sgt",
        "oc_day_fgt.sgt",
        "menu.sgt",
        "olm_day_std.sgt",
        "psi_ngt_std.sgt",
    ];
    let mut rendered_segments = 0usize;
    let mut previous = None;
    let mut peak = 0.0f32;
    let mut performance = Performance::with_seed(44_100, 0x00C0_FFEE).unwrap();
    for (index, theme) in themes.iter().enumerate() {
        let segment = loader
            .load_segment(theme)
            .unwrap_or_else(|err| panic!("failed loading {theme}: {err}"));
        assert!(
            !segment.events.is_empty(),
            "{theme} must have control events"
        );
        if index == 0 || previous.is_none() {
            performance.play_segment(Some(segment.clone()), TimingBoundary::Immediate);
        } else {
            let embellishment = match index % 6 {
                0 => Embellishment::Fill,
                1 => Embellishment::Intro,
                2 => Embellishment::Break,
                3 => Embellishment::End,
                4 => Embellishment::EndAndIntro,
                _ => Embellishment::Groove,
            };
            let timing = match index % 3 {
                0 => TimingBoundary::Beat,
                1 => TimingBoundary::Measure,
                _ => TimingBoundary::Immediate,
            };
            performance.play_transition(Some(segment.clone()), embellishment, timing);
        }
        let mut buffer = vec![0.0f32; 44_100 * 2];
        let mut theme_peak = 0.0f32;
        for _ in 0..4 {
            performance.render_stereo(&mut buffer).unwrap();
            for &sample in &buffer {
                assert!(sample.is_finite());
                theme_peak = theme_peak.max(sample.abs());
                peak = peak.max(sample.abs());
            }
        }
        assert!(
            theme_peak > 1.0e-4,
            "{theme} rendered silent (peak={theme_peak})"
        );
        previous = Some(segment);
        rendered_segments += 1;
    }
    assert_eq!(rendered_segments, themes.len());
    eprintln!("Parsed {sgt_count} SGT, {sty_count} STY, {dls_count} DLS; rendered peak={peak:.4}");
}
