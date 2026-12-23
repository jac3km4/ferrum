//! Sample-accurate `DirectMusic` performance sequencer and PCM renderer.

use std::sync::Arc;

use crate::composer::compose_transition;
use crate::error::{DiagnosticLog, DmusicError};
use crate::format::segment::{ChordEvent, CommandEvent, PatternSelectMode, SubChord};
use crate::format::style::{Part, PartReference, Pattern};
use crate::harmony::{
    VariationTracker, embellishment_flag, evaluate_curve, music_value_to_midi, select_pattern,
};
use crate::loader::{LoadedSegment, ResolvedBand, ResolvedStyle};
use crate::queue::{ConflictPolicy, ControlEvent, ControlQueue, MusicEvent, MusicQueue};
use crate::synth::Synthesizer;
use crate::types::{
    ChannelId, MidiNote, MidiVelocity, MusicRng, MusicTime, PlayModeFlags, TimeSignature,
    align_time,
};

/// Transition boundary timing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimingBoundary {
    Immediate,
    Grid,
    Beat,
    #[default]
    Measure,
}

/// Transition embellishment style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Embellishment {
    #[default]
    None,
    Groove,
    Intro,
    Fill,
    Break,
    End,
    EndAndIntro,
}

impl Embellishment {
    /// Maps this embellishment to the corresponding `DirectMusic` command code.
    #[must_use]
    pub const fn command_code(self) -> u8 {
        match self {
            Self::None | Self::Groove => 0,
            Self::Fill => 1,
            Self::Intro => 2,
            Self::Break => 3,
            Self::End => 4,
            Self::EndAndIntro => 5,
        }
    }
}

/// Deterministic sequencer and PCM renderer.
#[derive(Debug)]
pub struct Performance {
    sample_rate: f32,
    synth: Synthesizer,
    control_queue: ControlQueue,
    music_queue: MusicQueue,
    rng: MusicRng,
    time: f64,
    tempo: f64,
    time_signature: TimeSignature,
    segment: Option<Arc<LoadedSegment>>,
    style: Option<Arc<ResolvedStyle>>,
    band: Option<Arc<ResolvedBand>>,
    chord: ChordEvent,
    groove: u8,
    groove_range: u8,
    variation: u32,
    variation_tracker: VariationTracker,
    diagnostics: DiagnosticLog,
}

impl Performance {
    /// Creates a deterministic 44.1 kHz-style performance at `sample_rate` Hz.
    pub fn new(sample_rate: u32) -> Result<Self, DmusicError> {
        Self::with_seed(sample_rate, 0x4D55_5349_4352_4E47)
    }

    /// Creates a performance with an explicit RNG seed.
    pub fn with_seed(sample_rate: u32, seed: u64) -> Result<Self, DmusicError> {
        let synth = Synthesizer::new(sample_rate)?;
        Ok(Self {
            sample_rate: sample_rate as f32,
            synth,
            control_queue: ControlQueue::new(),
            music_queue: MusicQueue::new(),
            rng: MusicRng::new(seed),
            time: 0.0,
            tempo: 100.0,
            time_signature: TimeSignature::default(),
            segment: None,
            style: None,
            band: None,
            chord: ChordEvent::default(),
            groove: 1,
            groove_range: 0,
            variation: 0,
            variation_tracker: VariationTracker::default(),
            diagnostics: DiagnosticLog::default(),
        })
    }

    /// Diagnostics collected during sequencing.
    #[must_use]
    pub fn diagnostics(&self) -> &DiagnosticLog {
        &self.diagnostics
    }

    /// Sets master output volume (`0..=1`).
    pub fn set_volume(&mut self, volume: f32) {
        self.synth.set_volume(volume);
    }

    fn current_tick(&mut self) -> u32 {
        self.time.max(0.0).round().min(f64::from(u32::MAX)) as u32
    }

    fn boundary_tick(&mut self, timing: TimingBoundary) -> u32 {
        let now = self.current_tick();
        match timing {
            TimingBoundary::Immediate => now,
            TimingBoundary::Grid => align_time(now, 0, self.time_signature.grid_ticks()),
            TimingBoundary::Beat => align_time(now, 0, self.time_signature.beat_ticks()),
            TimingBoundary::Measure => align_time(now, 0, self.time_signature.measure_ticks()),
        }
    }

    /// Schedules an immediate or boundary-aligned segment change.
    pub fn play_segment(&mut self, segment: Option<Arc<LoadedSegment>>, timing: TimingBoundary) {
        let at = self.boundary_tick(timing);
        self.control_queue.add_with_conflict(
            MusicTime(at),
            0,
            ControlEvent::SegmentChange {
                segment,
                loop_index: 0,
            },
            0,
            ConflictPolicy::Replace,
        );
    }

    /// Schedules a transition to `segment`, composing an embellishment segment if active.
    pub fn play_transition(
        &mut self,
        segment: Option<Arc<LoadedSegment>>,
        embellishment: Embellishment,
        timing: TimingBoundary,
    ) {
        let Some(target) = segment else {
            self.play_segment(None, timing);
            return;
        };
        let (Some(style), Some(band)) = (self.style.clone(), self.band.clone()) else {
            self.play_segment(Some(target), timing);
            return;
        };
        if embellishment == Embellishment::None {
            self.play_segment(Some(target), timing);
            return;
        }
        let chord = self.chord.clone();
        let transition = compose_transition(
            style,
            band,
            chord,
            target,
            embellishment,
            &mut self.diagnostics,
        );
        self.play_segment(Some(transition), timing);
    }

    /// Stops playback at the requested boundary.
    pub fn stop(&mut self, timing: TimingBoundary) {
        self.play_segment(None, timing);
    }

    /// Renders interleaved stereo `f32` samples into `out`.
    pub fn render_stereo(&mut self, out: &mut [f32]) -> Result<(), DmusicError> {
        if !out.len().is_multiple_of(2) {
            return Err(DmusicError::InvalidBufferLength {
                len: out.len(),
                channels: 2,
            });
        }
        if out.is_empty() {
            return Ok(());
        }
        out.fill(0.0);
        let total_frames = out.len() / 2;
        let mut rendered_frames = 0usize;
        while rendered_frames < total_frames {
            if self.handle_due_event() {
                continue;
            }
            let next_time = self.next_event_time();
            let ticks_per_frame =
                self.time_signature.ticks_per_second(self.tempo) / f64::from(self.sample_rate);
            if !ticks_per_frame.is_finite() || ticks_per_frame <= 0.0 {
                break;
            }
            let mut frames_to_render = total_frames - rendered_frames;
            if let Some(next_time) = next_time {
                let delta = f64::from(next_time.0) - self.time;
                if delta > 0.0 {
                    let needed = (delta / ticks_per_frame).ceil();
                    let needed = if needed.is_finite() && needed > 0.0 {
                        needed.min(total_frames as f64) as usize
                    } else {
                        frames_to_render
                    };
                    if needed > 0 {
                        frames_to_render = frames_to_render.min(needed);
                    }
                }
            }
            if frames_to_render == 0 {
                frames_to_render = 1;
            }
            let start = rendered_frames * 2;
            let end = start + frames_to_render * 2;
            self.synth.render_stereo(&mut out[start..end])?;
            self.time += frames_to_render as f64 * ticks_per_frame;
            rendered_frames += frames_to_render;
        }
        Ok(())
    }

    /// Renders mono `f32` samples into `out`.
    pub fn render_mono(&mut self, out: &mut [f32]) -> Result<(), DmusicError> {
        if out.is_empty() {
            return Ok(());
        }
        let mut stereo = vec![0.0f32; out.len() * 2];
        self.render_stereo(&mut stereo)?;
        for (idx, sample) in out.iter_mut().enumerate() {
            *sample = f32::midpoint(stereo[idx * 2], stereo[idx * 2 + 1]);
        }
        Ok(())
    }

    fn next_event_time(&self) -> Option<MusicTime> {
        let control = self.control_queue.peek().map(|event| event.time);
        let music = self.music_queue.peek().map(|event| event.time);
        match (control, music) {
            (Some(c), Some(m)) => Some(c.min(m)),
            (Some(c), None) => Some(c),
            (None, Some(m)) => Some(m),
            (None, None) => None,
        }
    }

    fn handle_due_event(&mut self) -> bool {
        let control_time = self.control_queue.peek().map(|event| event.time);
        let music_time = self.music_queue.peek().map(|event| event.time);
        let choose_control = match (control_time, music_time) {
            (Some(c), Some(m)) => c <= m,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => return false,
        };
        let due_time = if choose_control {
            control_time
        } else {
            music_time
        };
        let Some(due_time) = due_time else {
            return false;
        };
        if f64::from(due_time.0) > self.time + 1.0e-6 {
            return false;
        }
        if choose_control {
            if let Some(scheduled) = self.control_queue.pop() {
                self.handle_control_event(scheduled.event);
            }
        } else if let Some(scheduled) = self.music_queue.pop() {
            self.handle_music_event(scheduled.event);
        }
        true
    }

    fn handle_control_event(&mut self, event: ControlEvent) {
        match event {
            ControlEvent::SegmentChange {
                segment,
                loop_index,
            } => self.handle_segment_change(segment, loop_index),
            ControlEvent::StyleChange(style) => {
                self.time_signature = style.time_signature();
                self.style = Some(style);
            }
            ControlEvent::BandChange(band) => {
                for inst in &band.instruments {
                    self.synth.assign_channel(
                        inst.channel,
                        Arc::clone(&inst.bank),
                        inst.preset,
                        inst.pan,
                        inst.volume,
                        inst.transpose,
                    );
                }
                self.band = Some(band);
            }
            ControlEvent::TempoChange(tempo) => {
                if tempo.is_finite() && tempo > 0.0 {
                    self.tempo = tempo;
                }
            }
            ControlEvent::ChordChange(chord) => self.chord = chord,
            ControlEvent::Command(command) => self.handle_command(&command),
        }
    }

    fn handle_segment_change(&mut self, segment: Option<Arc<LoadedSegment>>, loop_index: u32) {
        self.control_queue.clear();
        self.music_queue.clear();
        self.synth.all_notes_off(None);
        let Some(segment) = segment else {
            self.segment = None;
            self.style = None;
            self.band = None;
            self.time = 0.0;
            return;
        };
        self.time = 0.0;
        self.segment = Some(Arc::clone(&segment));
        let start = if loop_index != 0 {
            segment.loop_start
        } else {
            segment.play_start
        };
        let end = if loop_index != 0 && segment.loop_end != 0 {
            segment.loop_end
        } else {
            segment.length
        };
        for loaded in &segment.events {
            let time = if loaded.time == u32::MAX {
                start
            } else {
                loaded.time
            };
            if time < start || time > end {
                continue;
            }
            let at = MusicTime(time.saturating_sub(start));
            let priority = loaded.event.priority();
            let kind = loaded.event.kind();
            self.control_queue.add_with_conflict(
                at,
                priority,
                loaded.event.clone(),
                kind,
                ConflictPolicy::Replace,
            );
        }
        let default_command = CommandEvent {
            measure: 0,
            beat: 0,
            command: 0,
            groove_level: 1,
            groove_range: 0,
            repeat_mode: PatternSelectMode::Random,
        };
        self.control_queue.add_with_conflict(
            MusicTime(0),
            5,
            ControlEvent::Command(default_command),
            5,
            ConflictPolicy::Keep,
        );
        if loop_index < segment.repeats {
            let repeat_time = segment.length.max(1);
            self.control_queue.add_with_conflict(
                MusicTime(repeat_time),
                0,
                ControlEvent::SegmentChange {
                    segment: Some(Arc::clone(&segment)),
                    loop_index: loop_index.saturating_add(1),
                },
                0,
                ConflictPolicy::Keep,
            );
        }
    }

    fn handle_music_event(&mut self, event: MusicEvent) {
        match event {
            MusicEvent::NoteOn {
                channel,
                note,
                velocity,
            } => self.synth.note_on(channel, note.0, velocity.0),
            MusicEvent::NoteOff { channel, note } => self.synth.note_off(channel, note.0),
            MusicEvent::ControlChange {
                channel,
                control,
                value,
                reset,
            } => self.synth.control_change(channel, control, value, reset),
            MusicEvent::PitchBend {
                channel,
                value,
                reset,
            } => self.synth.pitch_bend(channel, value, reset),
            MusicEvent::AutoRepeatCommand(command) => self.handle_command(&command),
        }
    }

    fn handle_command(&mut self, command: &CommandEvent) {
        if command.command == 0 {
            self.groove = command.groove_level;
            self.groove_range = command.groove_range;
            if command.groove_range != 0 {
                let jitter = self.rng.next_signed_jitter(u32::from(command.groove_range));
                self.groove = (i32::from(self.groove) + jitter).clamp(0, 100) as u8;
            }
        } else if command.command == 5 {
            self.diagnostics.record_once(
                "command-end-and-intro",
                "EndAndIntro command received outside transition composer",
            );
        }
        let Some(style) = self.style.clone() else {
            self.diagnostics.record_once(
                "pattern-without-style",
                "command received without an active style",
            );
            return;
        };
        let embellishment = embellishment_flag(command.command);
        let Some(pattern) =
            select_pattern(&style.style, self.groove, embellishment, &mut self.rng).cloned()
        else {
            return;
        };
        self.play_pattern(&style, &pattern);
    }

    fn play_pattern(&mut self, style: &ResolvedStyle, pattern: &Pattern) {
        self.music_queue.clear();
        self.synth.all_notes_off(None);
        self.synth.reset_channels();
        let base_time = self.current_tick();
        let mut variations: Vec<Option<u32>> = vec![None; 256];
        for pref in &pattern.parts {
            let Some(part) = style.style.find_part(pref) else {
                self.diagnostics.record_once(
                    format!("part-missing-{}", pref.logical_part_id),
                    format!("part reference {:?} could not be resolved", pref.part_id),
                );
                continue;
            };
            let lock = usize::from(pref.variation_lock_id).min(255);
            let selected = if pref.variation_lock_id == 0 || variations[lock].is_none() {
                let value = self.variation_tracker.next(
                    lock,
                    pref.random_variation,
                    self.variation,
                    &mut self.rng,
                );
                variations[lock] = Some(value);
                value
            } else {
                variations[lock].unwrap_or(0)
            };
            let variation_count = part.valid_variation_count();
            if variation_count == 0 {
                self.diagnostics.record_once(
                    format!("empty-variation-{}", pref.logical_part_id),
                    format!("part {} has no valid variations", pref.logical_part_id),
                );
                continue;
            }
            let variation_id = 1u32 << ((selected as usize) % variation_count);
            let subchord = choose_subchord(&self.chord, pref);
            generate_part_events(
                part,
                pref,
                &subchord,
                variation_id,
                base_time,
                &mut self.rng,
                &mut self.music_queue,
                &mut self.diagnostics,
            );
        }

        let pattern_length = self
            .time_signature
            .measure_ticks()
            .saturating_mul(u32::from(pattern.length_measures.max(1)));
        let repeat = CommandEvent {
            measure: 0,
            beat: 0,
            command: 0,
            groove_level: self.groove,
            groove_range: self.groove_range,
            repeat_mode: PatternSelectMode::Random,
        };
        self.music_queue.add_with_conflict(
            MusicTime(base_time.saturating_add(pattern_length)),
            5,
            MusicEvent::AutoRepeatCommand(repeat),
            201,
            ConflictPolicy::Keep,
        );
        self.variation = self.variation.wrapping_add(1);
    }
}

fn choose_subchord(chord: &ChordEvent, pref: &PartReference) -> SubChord {
    let Some(first) = chord.subchords.first() else {
        return SubChord {
            chord_pattern: 1,
            levels: 1,
            ..SubChord::default()
        };
    };
    let bit = 1u32
        .checked_shl(u32::from(pref.subchord_level))
        .unwrap_or(0);
    for sub in &chord.subchords {
        if sub.levels & bit != 0 {
            return sub.clone();
        }
    }
    first.clone()
}

#[allow(clippy::too_many_arguments)]
fn generate_part_events(
    part: &Part,
    pref: &PartReference,
    subchord: &SubChord,
    variation_id: u32,
    base_time: u32,
    rng: &mut MusicRng,
    music_queue: &mut MusicQueue,
    diagnostics: &mut DiagnosticLog,
) {
    let channel = ChannelId(u32::from(pref.logical_part_id));
    for note in &part.notes {
        if note.variation & variation_id == 0 {
            continue;
        }
        let flags = if note.play_mode_flags == PlayModeFlags::NONE {
            part.play_mode_flags
        } else {
            note.play_mode_flags
        };
        let midi = if flags.is_empty() {
            note.music_value
        } else if let Some(midi) = music_value_to_midi(subchord, flags, note.music_value) {
            u16::from(midi)
        } else {
            diagnostics.record_once(
                format!("music-value-{}", note.music_value),
                format!("unable to convert music value {} to MIDI", note.music_value),
            );
            continue;
        };
        if midi > 127 {
            continue;
        }
        let base_offset = i64::from(
            part.time_signature
                .grid_offset_ticks(note.grid_start, note.time_offset),
        );
        let offset = base_offset + i64::from(rng.next_signed_jitter(note.time_range));
        let offset = offset.clamp(0, i64::from(u32::MAX)) as u32;
        let duration = (i64::from(note.duration)
            + i64::from(rng.next_signed_jitter(note.duration_range)))
        .max(1) as u32;
        let velocity = (i32::from(note.velocity)
            + rng.next_signed_jitter(u32::from(note.velocity_range)))
        .clamp(1, 127) as u8;
        let start = base_time.saturating_add(offset);
        let end = start.saturating_add(duration);
        music_queue.push(
            MusicTime(start),
            0,
            MusicEvent::NoteOn {
                channel,
                note: MidiNote(midi as u8),
                velocity: MidiVelocity(velocity),
            },
        );
        music_queue.push(
            MusicTime(end),
            1,
            MusicEvent::NoteOff {
                channel,
                note: MidiNote(midi as u8),
            },
        );
    }

    for curve in &part.curves {
        if curve.variation & variation_id == 0 {
            continue;
        }
        let start = base_time.saturating_add(
            part.time_signature
                .grid_offset_ticks(curve.grid_start, curve.time_offset),
        );
        if curve.event_type == 4 {
            if !(0..=127).contains(&curve.start_value) || !(0..=127).contains(&curve.end_value) {
                diagnostics.record_once(
                    format!(
                        "cc-curve-range-{}-{}-{}",
                        curve.cc_data, curve.start_value, curve.end_value
                    ),
                    "control-change curve out of 0..=127 range",
                );
                continue;
            }
            if curve.duration == 0 {
                continue;
            }
            let mut prev_value: Option<f32> = None;
            let steps = curve.duration / 5;
            for k in 0..steps {
                let offset = k * 5;
                let phase = offset as f32 / curve.duration as f32;
                let value =
                    (evaluate_curve(curve.curve_shape, phase, curve.start_value, curve.end_value)
                        / 127.0)
                        .clamp(0.0, 1.0);
                if prev_value == Some(value) {
                    continue;
                }
                prev_value = Some(value);
                let reset = if curve.flags & 1 != 0 {
                    Some((f32::from(curve.reset_value) / 127.0).clamp(0.0, 1.0))
                } else {
                    None
                };
                music_queue.push(
                    MusicTime(start.saturating_add(offset)),
                    2,
                    MusicEvent::ControlChange {
                        channel,
                        control: curve.cc_data,
                        value,
                        reset,
                    },
                );
            }
        } else if curve.event_type == 3 {
            if curve.duration == 0 {
                continue;
            }
            let mut prev_bend = i32::from(curve.start_value);
            let steps = curve.duration / 5;
            for k in 0..steps {
                let offset = k * 5;
                let phase = offset as f32 / curve.duration as f32;
                let value =
                    evaluate_curve(curve.curve_shape, phase, curve.start_value, curve.end_value)
                        .round()
                        .clamp(-8192.0, 8191.0) as i16;
                if i32::from(value) == prev_bend {
                    continue;
                }
                prev_bend = i32::from(value);
                let reset = if curve.flags & 1 != 0 {
                    Some(curve.reset_value)
                } else {
                    None
                };
                music_queue.push(
                    MusicTime(start.saturating_add(offset)),
                    3,
                    MusicEvent::PitchBend {
                        channel,
                        value,
                        reset,
                    },
                );
            }
        } else {
            diagnostics.record_once(
                format!("curve-type-{}", curve.event_type),
                format!("curve type {} not implemented", curve.event_type),
            );
        }
    }
}
