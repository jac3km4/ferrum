#![cfg(feature = "audio-output")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;

use bevy_asset::{AssetPlugin, Assets};
use bevy_audio::AudioSource;
use bevy_ecs::prelude::Entity;
use ferrum_audio::{AudioPlugin, DecodedPcm, SfxPlayRequest, SpatialAudioQueue, encode_pcm16_wav};
use ferrum_testkit::{TempDirGuard, TestApp};
use ferrum_vfs::{OverwritePolicy, VfsRegistry};

fn tiny_pcm_wav() -> Vec<u8> {
    encode_pcm16_wav(&DecodedPcm {
        sample_rate: 22_050,
        channels: 1,
        samples: vec![0.0, 0.25, -0.25, 0.0],
    })
}

#[test]
fn voice_sources_evict_on_despawn_while_sfx_sources_stay_cached() {
    let temp = TempDirGuard::new("audio-output-evict");
    let wav = tiny_pcm_wav();
    fs::write(temp.path().join("SFX_TEST.WAV"), &wav).unwrap();
    fs::write(temp.path().join("VOICE_TEST.WAV"), &wav).unwrap();

    let mut registry = VfsRegistry::new();
    registry
        .mount_host_dir(temp.path(), OverwritePolicy::All)
        .unwrap();

    let mut test = TestApp::headless();
    test.app.add_plugins((AssetPlugin::default(), AudioPlugin));
    test.app.insert_resource(registry);
    {
        let mut queue = test.app.world_mut().resource_mut::<SpatialAudioQueue>();
        queue.play_sfx(SfxPlayRequest {
            file: "SFX_TEST.WAV".into(),
            position: None,
            range: 10.0,
            volume: 1.0,
            pitch: 1.0,
            looping: false,
            duration_secs: 0.05,
        });
        queue.play_voice(Entity::from_bits(1), "VOICE_TEST.WAV", None, 0.05);
    }

    // First update spawns both players and registers their temporary `AudioSource` assets.
    test.app.update();
    assert_eq!(test.app.world().resource::<Assets<AudioSource>>().len(), 2);

    // Advance past the minimum voice clip duration and despawn, plus one `PreUpdate`
    // for handle-drop tracking.
    test.step_ticks(8);
    assert_eq!(test.app.world().resource::<Assets<AudioSource>>().len(), 1);
}
