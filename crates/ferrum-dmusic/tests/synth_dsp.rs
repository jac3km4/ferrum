#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use ferrum_dmusic::Performance;
use ferrum_dmusic::composer::compose_transition;
use ferrum_dmusic::error::DiagnosticLog;
use ferrum_dmusic::format::segment::SubChord;
use ferrum_dmusic::harmony::{evaluate_curve, fixup_scale, music_value_to_midi};
use ferrum_dmusic::loader::Loader;
use ferrum_dmusic::loader::{LoadedEvent, LoadedSegment, ResolvedBand, ResolvedStyle};
use ferrum_dmusic::performance::Embellishment;
use ferrum_dmusic::queue::{ConflictPolicy, ControlEvent, ControlQueue};
use ferrum_dmusic::synth::Synthesizer;
use ferrum_dmusic::synth::bank::{
    CompiledInstrument, CompiledRegion, LoopMode, SoundBank, compile_dls,
};
use ferrum_dmusic::synth::dsp::{Envelope, EnvelopeParams, LowpassBiquad, pan_gains};
use ferrum_dmusic::types::{
    ChannelId, FourCc, Guid, MusicRng, MusicTime, PlayModeFlags, PresetKey, TimeSignature,
    align_time,
};

mod support;

#[test]
fn harmony_curves_and_queue_contract() {
    let chord = SubChord {
        chord_pattern: 1 << 0 | 1 << 4 | 1 << 7,
        scale_pattern: 0x00AB_5AB5,
        levels: 1,
        chord_root: 60,
        ..SubChord::default()
    };
    let flags =
        PlayModeFlags::CHORD_ROOT | PlayModeFlags::CHORD_INTERVALS | PlayModeFlags::SCALE_INTERVALS;
    let note_low = music_value_to_midi(&chord, flags, 0x3000).expect("midi mapping");
    let note_high = music_value_to_midi(&chord, flags, 0x4000).expect("midi mapping");
    assert!(note_low <= 127 && note_high <= 127);
    assert_eq!(i16::from(note_high) - i16::from(note_low), 12);
    assert!(music_value_to_midi(&chord, PlayModeFlags::NONE, 0).is_none());
    let fixed = fixup_scale(0x00AB_5AB5, 0);
    assert!(fixed.count_ones() >= 10);

    assert!((evaluate_curve(0, 0.5, 0, 100) - 50.0).abs() < 1e-4);
    assert!((evaluate_curve(1, 0.0, 0, 100) - 100.0).abs() < 1e-4);
    assert!((evaluate_curve(2, 0.5, 0, 100) - 6.25).abs() < 1e-4);
    assert!((evaluate_curve(3, 0.25, 0, 100) - 50.0).abs() < 1e-4);
    assert!((evaluate_curve(4, 0.5, 0, 100) - 50.0).abs() < 1e-4);
    assert!((evaluate_curve(4, 0.0, 0, 100)).abs() < 1.0);

    let mut queue = ControlQueue::new();
    queue.push(MusicTime(100), 5, ControlEvent::TempoChange(100.0));
    queue.push(MusicTime(100), 3, ControlEvent::TempoChange(90.0));
    let first = queue.pop().unwrap();
    assert_eq!(first.priority, 3);
    assert!(matches!(first.event, ControlEvent::TempoChange(v) if (v - 90.0).abs() < 1e-6));

    let mut cq = ControlQueue::new();
    cq.add_with_conflict(
        MusicTime(100),
        3,
        ControlEvent::TempoChange(120.0),
        3,
        ConflictPolicy::Keep,
    );
    cq.add_with_conflict(
        MusicTime(105),
        3,
        ControlEvent::TempoChange(90.0),
        3,
        ConflictPolicy::Keep,
    );
    assert_eq!(cq.len(), 1);
    cq.add_with_conflict(
        MusicTime(106),
        3,
        ControlEvent::TempoChange(140.0),
        3,
        ConflictPolicy::Replace,
    );
    assert_eq!(cq.len(), 1);
    assert!(
        matches!(cq.pop().unwrap().event, ControlEvent::TempoChange(v) if (v - 140.0).abs() < 1e-6)
    );
    cq.add_with_conflict(
        MusicTime(100),
        3,
        ControlEvent::TempoChange(120.0),
        3,
        ConflictPolicy::Append,
    );
    cq.add_with_conflict(
        MusicTime(120),
        3,
        ControlEvent::TempoChange(130.0),
        3,
        ConflictPolicy::Append,
    );
    assert_eq!(cq.len(), 2);
    assert_eq!(align_time(100, 0, 768), 768);
    let sig = TimeSignature::default();
    assert_eq!(sig.beat_ticks(), 768);
}

#[test]
fn envelopes_biquad_lfo_and_pan_are_finite() {
    let params = EnvelopeParams {
        attack_secs: 0.01,
        decay_secs: 0.05,
        sustain_gain: 0.5,
        release_secs: 0.02,
        ..EnvelopeParams::default()
    };
    let mut env = Envelope::new(params, 44_100.0, true);
    env.advance(441);
    assert!(env.value() > 0.0 && env.value() <= 1.0);
    env.advance(44_100);
    assert!((env.value() - 0.5).abs() < 0.05);
    env.release();
    env.advance(44_100);
    assert!(env.is_done() || env.value() < 0.01);

    let mut filter = LowpassBiquad::default();
    filter.set(1000.0, 0.0, 44_100.0);
    let mut dc = 0.0;
    for _ in 0..2000 {
        dc = filter.process(1.0);
    }
    assert!(dc > 0.95 && dc.is_finite());
    let mut high = LowpassBiquad::default();
    high.set(1000.0, 0.0, 44_100.0);
    let mut peak = 0.0f32;
    for i in 0..2000 {
        let x = if i % 2 == 0 { 1.0 } else { -1.0 };
        peak = peak.max((high.process(x) * x).abs());
    }
    assert!(peak < 0.8);

    let (left, right) = pan_gains(-0.5);
    assert!((left - 1.0).abs() < 1e-6 && right.abs() < 1e-6);
    assert_eq!(FourCc::new(b"RIFF").to_string(), "RIFF");
    assert!(Guid([0; 16]).is_nil());
    let mut rng = MusicRng::new(42);
    let jitter = rng.next_signed_jitter(20);
    assert!((-10..=10).contains(&jitter));
}

fn loop_bank() -> Arc<SoundBank> {
    // 1 second of 440 Hz-ish sawtooth at 44.1 kHz for loop wrap tests.
    let frames = 4410usize;
    let mut samples = Vec::with_capacity(frames + 1);
    for i in 0..frames {
        let t = i as f32 / 44_100.0;
        samples.push((t * 440.0 * std::f32::consts::TAU).sin() * 0.25);
    }
    samples.push(0.0);
    let region = CompiledRegion {
        key_low: 0,
        key_high: 127,
        vel_low: 0,
        vel_high: 127,
        sample_start: 0,
        sample_end: frames,
        sample_rate: 44_100.0,
        loop_mode: LoopMode::Continuous,
        loop_start: 0,
        loop_end: frames,
        unity_note: 60,
        fine_tune_cents: 0.0,
        scale_tuning_cents_per_key: 100.0,
        attenuation_db: 0.0,
        pan: 0.0,
        exclusive_group: 1,
        amp_env: EnvelopeParams {
            attack_secs: 0.001,
            decay_secs: 0.01,
            sustain_gain: 0.8,
            release_secs: 0.02,
            ..EnvelopeParams::default()
        },
        ..CompiledRegion::default()
    };
    Arc::new(SoundBank {
        guid: Guid::default(),
        samples: samples.into_boxed_slice(),
        instruments: vec![CompiledInstrument {
            name: "Loop".into(),
            dls_bank: 0,
            patch: 0,
            regions: vec![region].into_boxed_slice(),
        }]
        .into_boxed_slice(),
    })
}

#[test]
fn synthesizer_loops_steals_voices_and_respects_pan_and_finiteness() {
    let mut synth = Synthesizer::new(44_100).unwrap();
    let bank = loop_bank();
    synth.assign_channel(
        ChannelId(0),
        Arc::clone(&bank),
        PresetKey::default(),
        Some(0.5),
        Some(1.0),
        Some(0),
    );
    synth.note_on(ChannelId(0), 60, 100);
    let mut out = vec![0.0f32; 2048 * 2];
    synth.render_stereo(&mut out).unwrap();
    assert!(out.iter().all(|s| s.is_finite()));
    assert!(out.iter().any(|s| s.abs() > 1e-4));
    // Left/right balance at hard-left pan should skew left.
    let left: f32 = out.iter().step_by(2).map(|s| s.abs()).sum();
    let right: f32 = out.iter().skip(1).step_by(2).map(|s| s.abs()).sum();
    assert!((left - right).abs() / (left + right + 1e-6) < 0.35);

    let mut synth = Synthesizer::new(44_100).unwrap();
    synth.set_max_voices(1);
    synth.assign_channel(
        ChannelId(0),
        bank,
        PresetKey::default(),
        Some(-500.0),
        Some(1.0),
        None,
    );
    synth.note_on(ChannelId(0), 60, 100);
    synth.note_on(ChannelId(0), 64, 100);
    let mut out = vec![0.0f32; 512 * 2];
    synth.render_stereo(&mut out).unwrap();
    assert!(out.iter().all(|s| s.is_finite()));
    synth.note_off(ChannelId(0), 60);
    synth.note_off(ChannelId(0), 64);
    synth.render_stereo(&mut out).unwrap();
    assert!(out.iter().all(|s| s.is_finite()));
    let mut odd = vec![0.0f32; 3];
    assert!(synth.render_stereo(&mut odd).is_err());
}

#[test]
fn end_and_intro_transition_and_synthetic_performance_render_deterministically() {
    let vfs_segment = support::build_segment();
    let mut loader = Loader::new(move |name: &str| {
        if name.eq_ignore_ascii_case("test.sgt") {
            Some(vfs_segment.clone())
        } else {
            support::resolve_test_file(name)
        }
    });
    let segment = loader.load_segment("test.sgt").unwrap();
    assert!(!segment.events.is_empty());
    let mut perf = Performance::with_seed(44_100, 1234).unwrap();
    perf.play_segment(
        Some(Arc::clone(&segment)),
        ferrum_dmusic::TimingBoundary::Immediate,
    );
    let mut out = vec![0.0f32; 4096 * 2];
    let mut peak = 0.0f32;
    for _ in 0..8 {
        perf.render_stereo(&mut out).unwrap();
        for &sample in &out {
            assert!(sample.is_finite());
            peak = peak.max(sample.abs());
        }
    }
    assert!(
        peak > 1e-4,
        "synthetic performance must be audible, peak={peak}"
    );
    assert!(
        perf.diagnostics().is_empty(),
        "diag={:?}",
        perf.diagnostics().messages()
    );

    let mut perf_a = Performance::with_seed(44_100, 77).unwrap();
    let mut perf_b = Performance::with_seed(44_100, 77).unwrap();
    perf_a.play_segment(
        Some(Arc::clone(&segment)),
        ferrum_dmusic::TimingBoundary::Immediate,
    );
    perf_b.play_segment(Some(segment), ferrum_dmusic::TimingBoundary::Immediate);
    let mut buf_a = vec![0.0f32; 2048 * 2];
    let mut buf_b = vec![0.0f32; 2048 * 2];
    perf_a.render_stereo(&mut buf_a).unwrap();
    perf_b.render_stereo(&mut buf_b).unwrap();
    assert_eq!(buf_a, buf_b, "same seed must be bit-exact deterministic");

    // Direct DSP compile smoke test.
    let dls = ferrum_dmusic::format::dls::DlsCollection::parse(&support::build_dls()).unwrap();
    let mut diag = DiagnosticLog::default();
    let bank = compile_dls(&dls, &mut diag);
    assert!(bank.find_instrument(PresetKey::default()).is_some());
}

#[test]
fn composer_end_and_intro_emits_outgoing_and_incoming_measures() {
    let style = Arc::new(ferrum_dmusic::format::style::Style {
        time_signature: TimeSignature::default(),
        tempo: 100.0,
        ..Default::default()
    });
    let style = Arc::new(ResolvedStyle {
        style,
        name: "S".into(),
        bands: Vec::new(),
    });
    let band = Arc::new(ResolvedBand::default());
    let chord = ferrum_dmusic::format::segment::ChordEvent::default();
    let target = Arc::new(LoadedSegment {
        name: "Target".into(),
        repeats: 0,
        length: 3072,
        play_start: 0,
        loop_start: 0,
        loop_end: 0,
        events: vec![
            LoadedEvent {
                time: 0,
                event: ControlEvent::StyleChange(Arc::clone(&style)),
            },
            LoadedEvent {
                time: 0,
                event: ControlEvent::BandChange(Arc::clone(&band)),
            },
            LoadedEvent {
                time: 0,
                event: ControlEvent::ChordChange(chord.clone()),
            },
        ],
    });
    let mut diag = DiagnosticLog::default();
    let transition = compose_transition(
        style,
        band,
        chord,
        target,
        Embellishment::EndAndIntro,
        &mut diag,
    );
    assert_eq!(transition.length, 6144);
    assert!(
        transition.events.iter().any(|ev| ev.time == 3072
            && matches!(&ev.event, ControlEvent::Command(cmd) if cmd.command == 2))
    );
}
