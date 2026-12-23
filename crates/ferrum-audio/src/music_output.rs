//! Streams adaptive music backends (including `DirectMusic`) through Bevy's audio sink.

use std::num::{NonZeroU16, NonZeroU32};

use bevy_asset::{Asset, Assets, Handle};
use bevy_audio::{AudioPlayer, Decodable, PlaybackSettings, Sample, Source};
use bevy_ecs::prelude::{Commands, Entity, Local, Res, ResMut, Resource};
use bevy_reflect::TypePath;

use crate::music::{AdaptiveMusicPlayer, SharedMusicBackend, lock_music_backend};

const STEREO_CHANNELS: u16 = 2;
const SAMPLE_RATE: u32 = 44_100;
/// Render block size in stereo frames (2048 samples = ~23 ms at 44.1 kHz).
const STREAM_FRAMES: usize = 1024;
const STREAM_SAMPLES: usize = STREAM_FRAMES * 2;

/// Streamable asset wrapping the adaptive music backend shared with [`AdaptiveMusicPlayer`].
#[derive(Asset, TypePath)]
pub(crate) struct AdaptiveMusicStream {
    backend: SharedMusicBackend,
}

/// Infinite rodio source rendering the shared backend on the audio thread.
pub(crate) struct AdaptiveMusicStreamDecoder {
    backend: SharedMusicBackend,
    buffer: Vec<Sample>,
    cursor: usize,
}

impl Iterator for AdaptiveMusicStreamDecoder {
    type Item = Sample;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor >= self.buffer.len() {
            lock_music_backend(&self.backend).render_stereo(&mut self.buffer);
            self.cursor = 0;
        }
        let sample = self.buffer.get(self.cursor).copied().unwrap_or(0.0);
        self.cursor += 1;
        Some(sample)
    }
}

impl Source for AdaptiveMusicStreamDecoder {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> bevy_audio::ChannelCount {
        NonZeroU16::new(STEREO_CHANNELS).unwrap_or(NonZeroU16::MIN)
    }

    fn sample_rate(&self) -> bevy_audio::SampleRate {
        NonZeroU32::new(SAMPLE_RATE).unwrap_or(NonZeroU32::MIN)
    }

    fn total_duration(&self) -> Option<std::time::Duration> {
        None
    }
}

impl Decodable for AdaptiveMusicStream {
    type Decoder = AdaptiveMusicStreamDecoder;

    fn decoder(&self) -> Self::Decoder {
        AdaptiveMusicStreamDecoder {
            backend: std::sync::Arc::clone(&self.backend),
            buffer: vec![0.0; STREAM_SAMPLES],
            cursor: STREAM_SAMPLES,
        }
    }
}

#[derive(Default, Resource)]
pub(crate) struct MusicOutputState {
    entity: Option<Entity>,
    handle: Option<Handle<AdaptiveMusicStream>>,
    backend: Option<SharedMusicBackend>,
}

/// Keeps a looping Bevy audio stream alive while a music theme is active and tears it down
/// when the director stops so stopped playback releases the audio sink immediately.
pub(crate) fn sync_adaptive_music_output(
    mut commands: Commands,
    player: Res<AdaptiveMusicPlayer>,
    mut streams: ResMut<Assets<AdaptiveMusicStream>>,
    mut state: Local<MusicOutputState>,
) {
    let backend = player.shared_backend();
    let active = player.current_theme().is_some();
    let backend_changed = state
        .backend
        .as_ref()
        .is_some_and(|current| !std::sync::Arc::ptr_eq(current, &backend));

    if !active || backend_changed {
        if let Some(entity) = state.entity.take() {
            commands.entity(entity).try_despawn();
        }
        if let Some(handle) = state.handle.take() {
            streams.remove(&handle);
        }
        state.backend = None;
    }

    if active && state.entity.is_none() {
        let handle = streams.add(AdaptiveMusicStream {
            backend: std::sync::Arc::clone(&backend),
        });
        let entity = commands
            .spawn((
                AudioPlayer::<AdaptiveMusicStream>(handle.clone()),
                PlaybackSettings {
                    spatial: false,
                    ..PlaybackSettings::ONCE
                },
            ))
            .id();
        state.entity = Some(entity);
        state.handle = Some(handle);
        state.backend = Some(backend);
    }
}
