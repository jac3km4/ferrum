//! Audio subsystem: pure-Rust WAV/ADPCM decoding, spatial SFX, and adaptive music.

pub mod adpcm;
#[cfg(feature = "directmusic")]
pub mod dmusic;
pub mod error;
pub mod music;
#[cfg(feature = "audio-output")]
pub(crate) mod music_output;
#[cfg(feature = "audio-output")]
pub mod output;
pub mod sfx;
pub mod spatial;

use bevy_app::{App, Plugin, Update};
#[cfg(feature = "audio-output")]
use bevy_asset::AssetApp;
#[cfg(feature = "audio-output")]
use bevy_audio::AddAudioSource;
use bevy_ecs::schedule::IntoScheduleConfigs;
use ferrum_core::VisualSet;

pub use adpcm::{DecodedPcm, decode_wav_pcm, encode_pcm16_wav, is_pcm16_wav};
#[cfg(feature = "directmusic")]
pub use dmusic::DirectMusicBackend;
pub use error::AudioError;
pub use music::{
    AdaptiveMusicBackend, AdaptiveMusicPlayer, CombatUrgency, Embellishment, MusicDirective,
    MusicDirector, MusicTable, MusicThemeSpec, MusicTransitionEffect, NullMusicBackend,
    SharedMusicBackend, TransitionTiming, compute_transition_effect, effect_to_embellishment,
    is_music_daytime, music_candidates, music_zone_tag, resolve_music_directive,
    tick_adaptive_music,
};
pub use sfx::{SfxSelection, SfxTable, SfxVariant};
pub use spatial::{
    ActiveAudioClip, AudioChannel, AudioListenerState, SfxPlayRequest, SpatialAudioQueue,
    tick_spatial_audio,
};

/// Registers audio resources, spatial listener/emitter sync, and adaptive music direction.
#[derive(Debug, Default, Clone, Copy)]
pub struct AudioPlugin;

impl Plugin for AudioPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SfxTable>()
            .init_resource::<AudioListenerState>()
            .init_resource::<SpatialAudioQueue>()
            .init_resource::<MusicTable>()
            .init_resource::<MusicDirector>()
            .init_resource::<AdaptiveMusicPlayer>();
        #[cfg(feature = "audio-output")]
        {
            app.init_asset::<bevy_audio::AudioSource>();
        }
        app.add_systems(
            Update,
            (tick_spatial_audio, tick_adaptive_music).in_set(VisualSet::Audio),
        );
        #[cfg(feature = "audio-output")]
        {
            // Only register the custom stream source when Bevy's audio backend is present.
            // Headless tests using our plugin alone have no audio device/plugin.
            if app.is_plugin_added::<bevy_audio::AudioPlugin>() {
                app.add_audio_source::<music_output::AdaptiveMusicStream>();
                app.add_systems(
                    Update,
                    music_output::sync_adaptive_music_output
                        .in_set(VisualSet::Audio)
                        .after(tick_adaptive_music),
                );
            }
            output::add_audio_output_system(app);
        }
    }
}
