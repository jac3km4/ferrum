//! Native DLS2 wavetable synthesizer with zero-allocation block rendering.

pub mod bank;
pub mod dsp;

use std::sync::Arc;

use crate::error::{DiagnosticLog, DmusicError};
use crate::types::{ChannelId, PresetKey};
use bank::{CompiledRegion, SoundBank};
use dsp::{Envelope, Lfo, LowpassBiquad, db_to_gain, pan_gains};

const BLOCK_SIZE: usize = 64;
const DEFAULT_MAX_VOICES: usize = 256;

#[derive(Clone, Debug)]
struct ChannelState {
    bank: Option<Arc<SoundBank>>,
    preset: PresetKey,
    volume: f32,
    pan: f32,
    pitch_wheel: i16,
    pitch_range_semitones: f32,
    transpose: i16,
    reset_volume: f32,
    reset_pan: f32,
    reset_pitch: i16,
}

impl Default for ChannelState {
    fn default() -> Self {
        Self {
            bank: None,
            preset: PresetKey::default(),
            volume: 1.0,
            pan: 0.0,
            pitch_wheel: 8192,
            pitch_range_semitones: 2.0,
            transpose: 0,
            reset_volume: 1.0,
            reset_pan: 0.0,
            reset_pitch: 8192,
        }
    }
}

#[derive(Clone, Debug)]
struct Voice {
    bank: Arc<SoundBank>,
    region: CompiledRegion,
    sample_pos: f64,
    channel: ChannelId,
    note: u8,
    velocity: u8,
    amp_env: Envelope,
    mod_env: Envelope,
    mod_lfo: Lfo,
    vib_lfo: Lfo,
    filter: LowpassBiquad,
    released: bool,
    finished: bool,
    age: u64,
}

/// Polyphonic wavetable synthesizer with deterministic block rendering.
#[derive(Debug)]
pub struct Synthesizer {
    sample_rate: f32,
    master_volume: f32,
    channels: Vec<ChannelState>,
    voices: Vec<Voice>,
    max_voices: usize,
    next_age: u64,
    diagnostics: DiagnosticLog,
}

impl Synthesizer {
    /// Creates a synthesizer at `sample_rate` Hz.
    pub fn new(sample_rate: u32) -> Result<Self, DmusicError> {
        if sample_rate == 0 {
            return Err(DmusicError::InvalidSampleRate { rate: sample_rate });
        }
        Ok(Self {
            sample_rate: sample_rate as f32,
            master_volume: 1.0,
            channels: Vec::new(),
            voices: Vec::with_capacity(64),
            max_voices: DEFAULT_MAX_VOICES,
            next_age: 0,
            diagnostics: DiagnosticLog::default(),
        })
    }

    /// Sets the number of polyphonic voices (for tests and resource limits).
    pub fn set_max_voices(&mut self, max_voices: usize) {
        self.max_voices = max_voices.max(1);
    }

    /// Master output volume (`0..=1`).
    pub fn set_volume(&mut self, volume: f32) {
        self.master_volume = volume.clamp(0.0, 1.0);
    }

    /// Diagnostics collected during synthesis.
    #[must_use]
    pub fn diagnostics(&self) -> &DiagnosticLog {
        &self.diagnostics
    }

    /// Assigns a band instrument to a performance channel.
    pub fn assign_channel(
        &mut self,
        channel: ChannelId,
        bank: Arc<SoundBank>,
        preset: PresetKey,
        pan: Option<f32>,
        volume: Option<f32>,
        transpose: Option<i16>,
    ) {
        let idx = channel.0 as usize;
        if self.channels.len() <= idx {
            self.channels.resize_with(idx + 1, ChannelState::default);
        }
        let chan = &mut self.channels[idx];
        let is_new = chan.bank.is_none();
        if is_new {
            chan.reset_volume = 1.0;
            chan.reset_pan = 0.0;
            chan.reset_pitch = 8192;
            chan.volume = 1.0;
            chan.pan = 0.0;
            chan.pitch_wheel = 8192;
            chan.transpose = 0;
        }
        chan.bank = Some(bank);
        chan.preset = preset;
        if let Some(pan) = pan {
            let p = (pan.clamp(0.0, 1.0) - 0.5).clamp(-0.5, 0.5);
            chan.pan = p;
            chan.reset_pan = p;
        }
        if let Some(volume) = volume {
            let v = volume.clamp(0.0, 1.0);
            chan.volume = v;
            chan.reset_volume = v;
        }
        if let Some(transpose) = transpose {
            chan.transpose = transpose;
        }
    }

    /// Resets channel volume/pan/pitch to their reset values.
    pub fn reset_channels(&mut self) {
        for chan in &mut self.channels {
            if chan.bank.is_some() {
                chan.volume = chan.reset_volume;
                chan.pan = chan.reset_pan;
                chan.pitch_wheel = chan.reset_pitch;
            }
        }
    }

    /// Applies a MIDI control change to `channel`.
    pub fn control_change(
        &mut self,
        channel: ChannelId,
        control: u8,
        value: f32,
        reset: Option<f32>,
    ) {
        let idx = channel.0 as usize;
        let Some(chan) = self.channels.get_mut(idx) else {
            return;
        };
        if chan.bank.is_none() {
            return;
        }
        match control {
            7 | 11 => {
                let v = value.clamp(0.0, 1.0);
                chan.volume = v;
                chan.reset_volume = reset.map_or(v, |r| r.clamp(0.0, 1.0));
            }
            10 => {
                let p = (value.clamp(0.0, 1.0) - 0.5).clamp(-0.5, 0.5);
                chan.pan = p;
                chan.reset_pan = reset.map_or(p, |r| (r.clamp(0.0, 1.0) - 0.5).clamp(-0.5, 0.5));
            }
            other => {
                self.diagnostics.record_once(
                    format!("cc-{other}"),
                    format!("unknown MIDI control change {other}"),
                );
            }
        }
    }

    /// Applies pitch bend to `channel` (`0..=16383`, center `8192`).
    pub fn pitch_bend(&mut self, channel: ChannelId, value: i16, reset: Option<i16>) {
        let idx = channel.0 as usize;
        let Some(chan) = self.channels.get_mut(idx) else {
            return;
        };
        if chan.bank.is_none() {
            return;
        }
        let clamped = value.clamp(0, 16383);
        chan.pitch_wheel = clamped;
        chan.reset_pitch = reset.map_or(clamped, |v| v.clamp(0, 16383));
    }

    /// Starts all matching regions for `note` on `channel`.
    pub fn note_on(&mut self, channel: ChannelId, note: u8, velocity: u8) {
        let idx = channel.0 as usize;
        let Some(chan) = self.channels.get(idx).cloned() else {
            return;
        };
        let Some(bank) = chan.bank else {
            return;
        };
        let Some(ins_idx) = bank.find_instrument(chan.preset) else {
            self.diagnostics.record_once(
                format!("missing-preset-{}-{}", chan.preset.bank, chan.preset.patch),
                format!(
                    "instrument patch {}:{} not found in DLS bank",
                    chan.preset.bank, chan.preset.patch
                ),
            );
            return;
        };
        let note = note.min(127);
        let velocity = velocity.min(127);
        if velocity == 0 {
            self.note_off(channel, note);
            return;
        }
        let regions: Vec<CompiledRegion> = bank
            .instruments
            .get(ins_idx)
            .map(|ins| {
                ins.regions
                    .iter()
                    .filter(|region| region.matches(note, velocity))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        for region in regions {
            if region.exclusive_group != 0 {
                for voice in &mut self.voices {
                    if voice.channel == channel
                        && voice.region.exclusive_group == region.exclusive_group
                    {
                        voice.amp_env.end_quick();
                        voice.released = true;
                    }
                }
            }
            let amp_env = Envelope::new(region.amp_env, self.sample_rate, true);
            let mod_env = Envelope::new(region.mod_env, self.sample_rate, false);
            let mod_lfo = Lfo::new(region.mod_lfo, self.sample_rate);
            let vib_lfo = Lfo::new(region.vib_lfo, self.sample_rate);
            let mut filter = LowpassBiquad::default();
            let fc = dsp::cents_to_hz(region.filter.initial_fc_cents);
            filter.set(fc, region.filter.initial_q_db, self.sample_rate);
            let voice = Voice {
                bank: Arc::clone(&bank),
                sample_pos: region.sample_start as f64,
                region,
                channel,
                note,
                velocity,
                amp_env,
                mod_env,
                mod_lfo,
                vib_lfo,
                filter,
                released: false,
                finished: false,
                age: self.next_age,
            };
            self.next_age = self.next_age.wrapping_add(1);
            self.push_voice(voice);
        }
    }

    fn push_voice(&mut self, voice: Voice) {
        if self.voices.len() >= self.max_voices {
            // Prefer stealing the furthest-along released voice; otherwise the oldest voice.
            let mut steal_idx = 0usize;
            let mut best_score = -1.0f32;
            for (i, v) in self.voices.iter().enumerate() {
                let release_bias = if v.released {
                    10.0 + (1.0 - v.amp_env.value())
                } else {
                    0.0
                };
                let score = release_bias + (v.age as f32) * 1.0e-9;
                if score > best_score {
                    best_score = score;
                    steal_idx = i;
                }
            }
            if let Some(slot) = self.voices.get_mut(steal_idx) {
                *slot = voice;
            }
        } else {
            self.voices.push(voice);
        }
    }

    /// Releases all voices matching `channel` and `note`.
    pub fn note_off(&mut self, channel: ChannelId, note: u8) {
        for voice in &mut self.voices {
            if voice.channel == channel && voice.note == note && !voice.released {
                voice.amp_env.release();
                voice.mod_env.release();
                voice.released = true;
            }
        }
    }

    /// Releases all voices on a channel, or all channels when `None`.
    pub fn all_notes_off(&mut self, channel: Option<ChannelId>) {
        for voice in &mut self.voices {
            if channel.is_none_or(|ch| voice.channel == ch) && !voice.released {
                voice.amp_env.release();
                voice.mod_env.release();
                voice.released = true;
            }
        }
    }

    /// Renders interleaved stereo `f32` samples into `out`.
    pub fn render_stereo(&mut self, out: &mut [f32]) -> Result<(), DmusicError> {
        if !out.len().is_multiple_of(2) {
            return Err(DmusicError::InvalidBufferLength {
                len: out.len(),
                channels: 2,
            });
        }
        out.fill(0.0);
        let total_frames = out.len() / 2;
        if total_frames == 0 || self.voices.is_empty() {
            return Ok(());
        }
        let mut frame_offset = 0usize;
        while frame_offset < total_frames {
            let frames = (total_frames - frame_offset).min(BLOCK_SIZE);
            let start = frame_offset * 2;
            let end = start + frames * 2;
            let out_block = &mut out[start..end];
            let master = self.master_volume;
            let sample_rate = self.sample_rate;
            let channels = &self.channels;
            for voice in &mut self.voices {
                if voice.finished || voice.amp_env.is_done() {
                    voice.finished = true;
                    continue;
                }
                let region = &voice.region.clone();
                let chan = channels
                    .get(voice.channel.0 as usize)
                    .cloned()
                    .unwrap_or_default();
                let env_gain = voice.amp_env.advance(frames as u32);
                let mod_env_value = voice.mod_env.advance(frames as u32);
                let mod_lfo = voice.mod_lfo.advance(frames as u32);
                let vib_lfo = voice.vib_lfo.advance(frames as u32);
                if voice.amp_env.is_done() {
                    voice.finished = true;
                    continue;
                }
                let bend_cents = (f32::from(chan.pitch_wheel) - 8192.0) / 8192.0
                    * chan.pitch_range_semitones
                    * 100.0;
                let pitch_cents = (f32::from(voice.note) + f32::from(chan.transpose)
                    - f32::from(region.unity_note))
                    * region.scale_tuning_cents_per_key
                    + region.fine_tune_cents
                    + bend_cents
                    + mod_lfo * region.mod_lfo.to_pitch_cents
                    + vib_lfo * region.vib_lfo.to_pitch_cents
                    + mod_env_value * region.mod_env_to_pitch_cents;
                let pitch_ratio = 2.0f32.powf(pitch_cents / 1200.0);
                let step = f64::from(region.sample_rate / sample_rate * pitch_ratio);
                let velocity_gain = (f32::from(voice.velocity) / 127.0).powi(2);
                let atten = if region.attenuation_db.abs() > 1.0e-4 {
                    db_to_gain(-region.attenuation_db)
                } else {
                    1.0
                };
                let lfo_vol = if region.mod_lfo.to_volume_db.abs() > 1.0e-3 {
                    db_to_gain(mod_lfo * region.mod_lfo.to_volume_db)
                } else {
                    1.0
                };
                let gain = env_gain * velocity_gain * atten * lfo_vol * chan.volume * master;
                let (left_gain, right_gain) = pan_gains(region.pan + chan.pan);
                let left_gain = left_gain * gain;
                let right_gain = right_gain * gain;

                // Dynamic low-pass cutoff block update.
                let fc_cents = region.filter.initial_fc_cents
                    + mod_lfo * region.mod_lfo.to_filter_fc_cents
                    + mod_env_value * region.mod_env_to_filter_fc_cents;
                let fc = dsp::cents_to_hz(fc_cents);
                voice
                    .filter
                    .set(fc, region.filter.initial_q_db, sample_rate);

                let samples: &[f32] = &voice.bank.samples;
                if samples.len() < 2 {
                    voice.finished = true;
                    continue;
                }
                let loop_active = match region.loop_mode {
                    bank::LoopMode::None => false,
                    bank::LoopMode::Continuous => true,
                    bank::LoopMode::Sustain => !voice.released,
                };
                let loop_start = region.loop_start;
                let loop_end = region.loop_end;
                let loop_len = loop_end.saturating_sub(loop_start);
                for frame in 0..frames {
                    if voice.finished {
                        break;
                    }
                    if voice.sample_pos >= region.sample_end as f64 {
                        if loop_active && loop_len > 0 {
                            let overflow = voice.sample_pos - loop_start as f64;
                            voice.sample_pos =
                                loop_start as f64 + overflow.rem_euclid(loop_len as f64);
                        } else {
                            voice.finished = true;
                            break;
                        }
                    } else if loop_active && loop_len > 0 && voice.sample_pos >= loop_end as f64 {
                        let overflow = voice.sample_pos - loop_start as f64;
                        voice.sample_pos = loop_start as f64 + overflow.rem_euclid(loop_len as f64);
                    }
                    let pos = voice.sample_pos.max(0.0);
                    let idx = pos.floor() as usize;
                    let frac = (pos - idx as f64) as f32;
                    let s0 = samples.get(idx).copied().unwrap_or(0.0);
                    let s1 = samples.get(idx + 1).copied().unwrap_or(s0);
                    let raw = voice.filter.process(s0 + (s1 - s0) * frac);
                    out_block[frame * 2] += raw * left_gain;
                    out_block[frame * 2 + 1] += raw * right_gain;
                    voice.sample_pos += step;
                }
            }
            frame_offset += frames;
        }
        self.voices
            .retain(|voice| !voice.finished && !voice.amp_env.is_done());
        for sample in out.iter_mut() {
            if !sample.is_finite() {
                *sample = 0.0;
            }
        }
        Ok(())
    }
}
