//! 3D spatial attenuation, stereo panning, and active SFX/voice playback queue.

use bevy_ecs::prelude::{Entity, Res, ResMut, Resource};
use bevy_time::Time;
use compact_str::CompactString;
use glam::Vec3;

/// Active 3D audio listener pose and mixer bus volumes.
#[derive(Resource, Clone, Debug)]
pub struct AudioListenerState {
    pub position: Vec3,
    pub forward: Vec3,
    pub right: Vec3,
    pub master_volume: f32,
    pub sfx_volume: f32,
    pub voice_volume: f32,
}

impl Default for AudioListenerState {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            forward: Vec3::NEG_Z,
            right: Vec3::X,
            master_volume: 1.0,
            sfx_volume: 1.0,
            voice_volume: 1.0,
        }
    }
}

/// Playback category distinguishing spatial SFX from dialogue voices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioChannel {
    Sfx,
    Voice,
}

/// Active or queued 3D audio playback instance tracked by [`SpatialAudioQueue`].
#[derive(Clone, Debug)]
pub struct ActiveAudioClip {
    pub id: u64,
    pub channel: AudioChannel,
    pub speaker: Option<Entity>,
    pub file: CompactString,
    pub position: Option<Vec3>,
    pub range: f32,
    pub volume: f32,
    pub pitch: f32,
    pub looping: bool,
    pub remaining_secs: f32,
}

/// Tracks active spatial SFX and dialogue voice streams for both headless & live playback.
#[derive(Resource, Clone, Debug, Default)]
pub struct SpatialAudioQueue {
    next_id: u64,
    active: Vec<ActiveAudioClip>,
    pending_playback: Vec<ActiveAudioClip>,
}

/// Parameters for enqueueing a 2D or 3D spatial sound effect.
#[derive(Clone, Debug)]
pub struct SfxPlayRequest {
    pub file: CompactString,
    pub position: Option<Vec3>,
    pub range: f32,
    pub volume: f32,
    pub pitch: f32,
    pub looping: bool,
    pub duration_secs: f32,
}

/// Maximum pending playback clips kept for the output bridge when audio is not drained.
#[cfg(feature = "audio-output")]
const MAX_PENDING_PLAYBACK: usize = 64;

impl SpatialAudioQueue {
    #[cfg_attr(not(feature = "audio-output"), allow(clippy::unused_self))]
    fn push_pending(&mut self, clip: ActiveAudioClip) {
        #[cfg(feature = "audio-output")]
        {
            if self.pending_playback.len() >= MAX_PENDING_PLAYBACK {
                self.pending_playback.remove(0);
            }
            self.pending_playback.push(clip);
        }
        #[cfg(not(feature = "audio-output"))]
        {
            let _ = clip;
        }
    }

    /// Enqueues a spatial or 2D SFX clip and returns its unique handle ID.
    pub fn play_sfx(&mut self, req: SfxPlayRequest) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        let clip = ActiveAudioClip {
            id,
            channel: AudioChannel::Sfx,
            speaker: None,
            file: req.file,
            position: req.position,
            range: req.range,
            volume: req.volume,
            pitch: req.pitch,
            looping: req.looping,
            remaining_secs: req.duration_secs.max(0.05),
        };
        self.push_pending(clip.clone());
        self.active.push(clip);
        id
    }

    /// Starts a dialogue voice clip for `speaker` (replacing any prior voice on the same speaker).
    pub fn play_voice(
        &mut self,
        speaker: Entity,
        file: impl Into<CompactString>,
        position: Option<Vec3>,
        duration_secs: f32,
    ) -> u64 {
        self.stop_voice(speaker);
        self.next_id += 1;
        let id = self.next_id;
        let clip = ActiveAudioClip {
            id,
            channel: AudioChannel::Voice,
            speaker: Some(speaker),
            file: file.into(),
            position,
            range: 25.0,
            volume: 1.0,
            pitch: 1.0,
            looping: false,
            remaining_secs: duration_secs.max(0.1),
        };
        self.push_pending(clip.clone());
        self.active.push(clip);
        id
    }

    /// Returns `true` if `id` is still in the active clip set.
    #[must_use]
    pub fn is_clip_active(&self, id: u64) -> bool {
        self.active.iter().any(|clip| clip.id == id)
    }

    /// Stops any active voice clip owned by `speaker`, including queued playback.
    pub fn stop_voice(&mut self, speaker: Entity) {
        self.active
            .retain(|c| !(c.channel == AudioChannel::Voice && c.speaker == Some(speaker)));
        #[cfg(feature = "audio-output")]
        self.pending_playback
            .retain(|c| !(c.channel == AudioChannel::Voice && c.speaker == Some(speaker)));
    }

    /// Returns `true` if `speaker` currently has an active voice clip playing.
    pub fn is_voice_playing(&self, speaker: Entity) -> bool {
        self.active
            .iter()
            .any(|c| c.channel == AudioChannel::Voice && c.speaker == Some(speaker))
    }

    /// All currently active clips.
    pub fn active_clips(&self) -> &[ActiveAudioClip] {
        &self.active
    }

    /// Drains clips queued since the last call for backend audio playback.
    pub fn take_pending_playback(&mut self) -> Vec<ActiveAudioClip> {
        std::mem::take(&mut self.pending_playback)
    }

    /// Advances playback timers by `dt_secs` and removes completed non-looping clips.
    pub fn advance(&mut self, dt_secs: f32) {
        for clip in &mut self.active {
            if !clip.looping {
                clip.remaining_secs -= dt_secs;
            }
        }
        self.active.retain(|c| c.looping || c.remaining_secs > 0.0);
    }
}

/// Bevy system advancing active audio playback timers each frame.
pub fn tick_spatial_audio(time: Res<Time>, mut queue: ResMut<SpatialAudioQueue>) {
    queue.advance(time.delta_secs());
}
