//! Bevy audio playback bridge pumping queued spatial effects and voices into `AudioPlayer`s.

#![cfg(feature = "audio-output")]

use std::collections::HashMap;

use bevy_app::Update;
use bevy_asset::{Assets, Handle};
use bevy_audio::{AudioPlayer, AudioSource, PlaybackMode, PlaybackSettings, Volume};
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_transform::components::Transform;
use compact_str::CompactString;
use ferrum_vfs::VfsRegistry;

use crate::adpcm::is_pcm16_wav;
use crate::spatial::{AudioChannel, AudioListenerState, SpatialAudioQueue, tick_spatial_audio};
use crate::{decode_wav_pcm, encode_pcm16_wav};

/// Links a spawned Bevy audio entity back to its [`SpatialAudioQueue`] clip id.
#[derive(Component, Clone, Copy, Debug)]
struct AudioClipTag(u64);

/// Maximum queued one-shot clips drained per frame so a burst cannot stall `Update`.
const MAX_CLIPS_PER_FRAME: usize = 8;

/// Spawns real Bevy [`AudioPlayer`] entities for newly queued spatial SFX and dialogue voices.
#[allow(clippy::implicit_hasher)]
pub fn pump_audio_output(
    mut commands: Commands,
    vfs: Option<Res<VfsRegistry>>,
    mut queue: ResMut<SpatialAudioQueue>,
    listener: Option<Res<AudioListenerState>>,
    mut sources: ResMut<Assets<AudioSource>>,
    mut source_cache: Local<HashMap<CompactString, Handle<AudioSource>>>,
) {
    let mut pending = queue.take_pending_playback();
    if pending.is_empty() {
        return;
    }
    let Some(vfs) = vfs else {
        return;
    };
    if pending.len() > MAX_CLIPS_PER_FRAME {
        // Preserve dialogue voices ahead of periodic SFX bursts.
        let mut voices = Vec::new();
        let mut sfx = Vec::new();
        for clip in pending.drain(..) {
            if clip.channel == AudioChannel::Voice {
                voices.push(clip);
            } else {
                sfx.push(clip);
            }
        }
        let remaining = MAX_CLIPS_PER_FRAME.saturating_sub(voices.len());
        if sfx.len() > remaining {
            sfx.drain(..sfx.len() - remaining);
        }
        pending = voices.into_iter().chain(sfx).collect();
    }
    for clip in pending {
        let cache_key = CompactString::new(clip.file.to_ascii_uppercase());
        let is_voice = clip.channel == AudioChannel::Voice;
        let handle = if !is_voice && let Some(cached) = source_cache.get(&cache_key) {
            cached.clone()
        } else {
            let Ok(raw_bytes) = vfs.read_by_basename(clip.file.as_str()) else {
                continue;
            };
            // Bevy's WAV decoder only handles PCM/float; decode Gothic IMA/MS ADPCM once and
            // reuse the resulting source handle across repeat SFX plays.
            let bytes = if is_pcm16_wav(&raw_bytes) {
                raw_bytes
            } else {
                decode_wav_pcm(&raw_bytes).map_or(raw_bytes, |pcm| encode_pcm16_wav(&pcm))
            };
            let created = sources.add(AudioSource {
                bytes: bytes.into(),
            });
            // Voice sources are intentionally left uncached: once the player entity despawns,
            // dropping its sole strong handle lets `Assets::track_assets` evict it automatically.
            if !is_voice {
                source_cache.insert(cache_key, created.clone());
            }
            created
        };
        let bus = listener.as_deref().map_or(1.0, |listener| {
            let channel = match clip.channel {
                AudioChannel::Voice => listener.voice_volume,
                AudioChannel::Sfx => listener.sfx_volume,
            };
            listener.master_volume * channel
        });
        let mut settings = PlaybackSettings {
            mode: if clip.looping {
                PlaybackMode::Loop
            } else {
                PlaybackMode::Despawn
            },
            volume: Volume::Linear((clip.volume * bus).clamp(0.0, 1.0)),
            speed: clip.pitch.max(0.1),
            spatial: clip.position.is_some(),
            ..Default::default()
        };
        if clip.position.is_none() {
            settings.spatial = false;
        }
        let mut entity =
            commands.spawn((AudioPlayer::new(handle), settings, AudioClipTag(clip.id)));
        if let Some(position) = clip.position {
            entity.insert(Transform::from_translation(position));
        }
    }
}

/// Despawns Bevy audio entities whose clip was stopped from the queue (e.g. `stop_voice`).
fn despawn_stopped_audio_players(
    mut commands: Commands,
    queue: Res<SpatialAudioQueue>,
    players: Query<(Entity, &AudioClipTag)>,
) {
    for (entity, tag) in &players {
        if !queue.is_clip_active(tag.0) {
            commands.entity(entity).try_despawn();
        }
    }
}

/// Registers audio output pumping in `Update`.
pub fn add_audio_output_system(app: &mut bevy_app::App) {
    app.add_systems(
        Update,
        (pump_audio_output, despawn_stopped_audio_players)
            .chain()
            .in_set(ferrum_core::VisualSet::Audio)
            .after(tick_spatial_audio),
    );
}
