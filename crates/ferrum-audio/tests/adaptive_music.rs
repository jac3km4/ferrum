#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use ferrum_audio::{
    AdaptiveMusicBackend, AdaptiveMusicPlayer, AudioPlugin, CombatUrgency, Embellishment,
    MusicDirector, MusicTable, MusicThemeSpec, MusicTransitionEffect, TransitionTiming,
    compute_transition_effect, is_music_daytime, music_candidates, music_zone_tag,
    resolve_music_directive,
};
use ferrum_core::WorldClock;
use ferrum_testkit::TestApp;

fn theme(name: &str, file: &str, effect: MusicTransitionEffect) -> MusicThemeSpec {
    MusicThemeSpec {
        name: name.into(),
        file: file.into(),
        volume: 0.75,
        transition_effect: effect,
        transition_timing: TransitionTiming::Measure,
    }
}

#[test]
fn music_candidates_follow_gothic_zone_day_and_combat_fallback_order() {
    assert_eq!(music_zone_tag("OC_ZONE"), "ZONE");
    assert_eq!(music_zone_tag("OC"), "OC");
    assert!(is_music_daytime(8.0 * 3600.0));
    assert!(is_music_daytime(21.0 * 3600.0));
    assert!(!is_music_daytime(22.0 * 3600.0));
    assert!(!is_music_daytime(3.0 * 3600.0));

    let night_fight = music_candidates(Some("OC"), Some("DEF"), false, CombatUrgency::Fight);
    assert_eq!(
        night_fight,
        vec![
            "OC_NGT_FGT",
            "OC_NGT_STD",
            "OC_DAY_FGT",
            "OC_DAY_STD",
            "DEF_NGT_FGT",
            "DEF_NGT_STD",
            "DEF_DAY_FGT",
            "DEF_DAY_STD",
        ]
    );

    let threat = music_candidates(Some("OC"), None, true, CombatUrgency::Threat);
    assert_eq!(
        threat,
        vec![
            "OC_DAY_THR",
            "OC_DAY_FGT",
            "OC_DAY_STD",
            "DEF_DAY_THR",
            "DEF_DAY_FGT",
            "DEF_DAY_STD",
        ]
    );
}

#[test]
fn transition_effect_heuristics_match_combat_urgency_changes() {
    assert_eq!(
        compute_transition_effect(
            CombatUrgency::Fight,
            CombatUrgency::Standard,
            MusicTransitionEffect::Unknown
        ),
        MusicTransitionEffect::Intro
    );
    assert_eq!(
        compute_transition_effect(
            CombatUrgency::Threat,
            CombatUrgency::Standard,
            MusicTransitionEffect::Unknown
        ),
        MusicTransitionEffect::Groove
    );
    assert_eq!(
        compute_transition_effect(
            CombatUrgency::Threat,
            CombatUrgency::Fight,
            MusicTransitionEffect::Unknown
        ),
        MusicTransitionEffect::Fill
    );
    assert_eq!(
        compute_transition_effect(
            CombatUrgency::Fight,
            CombatUrgency::Threat,
            MusicTransitionEffect::Unknown
        ),
        MusicTransitionEffect::None
    );
    assert_eq!(
        compute_transition_effect(
            CombatUrgency::Standard,
            CombatUrgency::Standard,
            MusicTransitionEffect::Break
        ),
        MusicTransitionEffect::End
    );
    assert_eq!(
        compute_transition_effect(
            CombatUrgency::Standard,
            CombatUrgency::Standard,
            MusicTransitionEffect::Fill
        ),
        MusicTransitionEffect::Fill
    );
}

#[test]
fn music_table_selects_zone_then_default_and_night_fallback() {
    let mut table = MusicTable::default();
    table.insert(theme(
        "OC_DAY_STD",
        "oc_day_std.sgt",
        MusicTransitionEffect::End,
    ));
    table.insert(theme(
        "OC_NGT_FGT",
        "oc_ngt_fgt.sgt",
        MusicTransitionEffect::Fill,
    ));
    table.insert(theme(
        "DEF_DAY_STD",
        "def_day_std.sgt",
        MusicTransitionEffect::End,
    ));
    assert_eq!(table.len(), 3);
    assert!(table.get("oc_day_std").is_some());

    let mut director = MusicDirector {
        zone_prefix: Some("OC".into()),
        default_prefix: Some("DEF".into()),
        ..MusicDirector::default()
    };
    let day = resolve_music_directive(&table, &director, 12.0 * 3600.0).unwrap();
    assert_eq!(day.theme.name, "OC_DAY_STD");
    assert_eq!(day.embellishment, Embellishment::End);

    director.urgency = CombatUrgency::Fight;
    let night_fight = resolve_music_directive(&table, &director, 23.0 * 3600.0).unwrap();
    assert_eq!(night_fight.theme.name, "OC_NGT_FGT");
    assert_eq!(night_fight.embellishment, Embellishment::Fill);

    director.zone_prefix = Some("UNKNOWN".into());
    director.urgency = CombatUrgency::Standard;
    let fallback = resolve_music_directive(&table, &director, 12.0 * 3600.0).unwrap();
    assert_eq!(fallback.theme.name, "DEF_DAY_STD");

    director.forced_theme = Some("DEF_DAY_STD".into());
    director.forced_timing = Some(TransitionTiming::Immediate);
    let forced = resolve_music_directive(&table, &director, 23.0 * 3600.0).unwrap();
    assert_eq!(forced.theme.name, "DEF_DAY_STD");
    assert_eq!(forced.timing, TransitionTiming::Immediate);

    director.forced_theme = None;
    director.forced_timing = None;
    director.enabled = false;
    assert!(resolve_music_directive(&table, &director, 12.0 * 3600.0).is_none());
}

#[derive(Default)]
struct RecordedTransitions {
    transitions: Vec<(String, TransitionTiming, Embellishment)>,
    volume: f32,
}

struct RecordingBackend(Arc<Mutex<RecordedTransitions>>);

impl AdaptiveMusicBackend for RecordingBackend {
    fn transition(&mut self, theme: &MusicThemeSpec, timing: TransitionTiming, emb: Embellishment) {
        self.0
            .lock()
            .unwrap()
            .transitions
            .push((theme.name.to_string(), timing, emb));
    }

    fn set_volume(&mut self, volume: f32) {
        self.0.lock().unwrap().volume = volume;
    }

    fn render_stereo(&mut self, out: &mut [f32]) {
        out.fill(0.25);
    }
}

#[test]
fn audio_plugin_ticks_music_director_on_clock_and_urgency_changes() {
    let recorded = Arc::new(Mutex::new(RecordedTransitions::default()));
    let backend = RecordingBackend(recorded.clone());
    let mut test = TestApp::headless();
    #[cfg(feature = "audio-output")]
    test.app.add_plugins(bevy_asset::AssetPlugin::default());
    test.app.add_plugins(AudioPlugin);
    test.app.insert_resource(MusicDirector {
        zone_prefix: Some("OC".into()),
        ..MusicDirector::default()
    });
    let mut table = MusicTable::default();
    table.insert(theme(
        "OC_DAY_STD",
        "oc_day_std.sgt",
        MusicTransitionEffect::End,
    ));
    table.insert(theme(
        "OC_NGT_FGT",
        "oc_ngt_fgt.sgt",
        MusicTransitionEffect::Fill,
    ));
    test.app.insert_resource(table);
    test.app.insert_resource(AdaptiveMusicPlayer::new(backend));

    test.step_ticks(2);
    {
        let rec = recorded.lock().unwrap();
        assert_eq!(rec.transitions.len(), 1);
        assert_eq!(rec.transitions[0].0, "OC_DAY_STD");
    }
    {
        let mut player = test.app.world_mut().resource_mut::<AdaptiveMusicPlayer>();
        let mut samples = [0.0f32; 8];
        player.render_stereo(&mut samples);
        assert!(samples.iter().all(|&s| (s - 0.25).abs() < 1e-6));
        assert_eq!(player.current_theme(), Some("OC_DAY_STD"));
    }

    // Switch to night + fight urgency: should transition once to OC_NGT_FGT.
    test.app
        .world_mut()
        .resource_mut::<WorldClock>()
        .seconds_of_day = 23.0 * 3600.0;
    test.app.world_mut().resource_mut::<MusicDirector>().urgency = CombatUrgency::Fight;
    test.step_ticks(2);
    {
        let rec = recorded.lock().unwrap();
        assert_eq!(rec.transitions.len(), 2);
        assert_eq!(rec.transitions[1].0, "OC_NGT_FGT");
    }
}
