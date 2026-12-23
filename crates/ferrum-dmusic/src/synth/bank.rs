//! Load-time compiler turning a parsed `DlsCollection` into a native `SoundBank`.

use compact_str::CompactString;

use crate::error::DiagnosticLog;
use crate::format::dls::{ArticulatorConnection, DlsCollection, DlsInstrument, DlsRegion};
use crate::synth::dsp::{EnvelopeParams, FilterParams, LfoParams, cents_to_hz, timecents_to_secs};
use crate::types::{Guid, PresetKey};
use crate::wave::decode_wave;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoopMode {
    #[default]
    None,
    Continuous,
    Sustain,
}

#[derive(Clone, Debug, Default)]
pub struct CompiledRegion {
    pub key_low: u8,
    pub key_high: u8,
    pub vel_low: u8,
    pub vel_high: u8,
    pub sample_start: usize,
    pub sample_end: usize,
    pub sample_rate: f32,
    pub loop_mode: LoopMode,
    pub loop_start: usize,
    pub loop_end: usize,
    pub unity_note: i16,
    pub fine_tune_cents: f32,
    pub scale_tuning_cents_per_key: f32,
    pub attenuation_db: f32,
    pub pan: f32,
    pub exclusive_group: u16,
    pub amp_env: EnvelopeParams,
    pub mod_env: EnvelopeParams,
    pub mod_lfo: LfoParams,
    pub vib_lfo: LfoParams,
    pub filter: FilterParams,
    pub mod_env_to_pitch_cents: f32,
    pub mod_env_to_filter_fc_cents: f32,
}

impl CompiledRegion {
    #[must_use]
    pub fn matches(&self, note: u8, velocity: u8) -> bool {
        (self.key_low..=self.key_high).contains(&note)
            && (self.vel_low..=self.vel_high).contains(&velocity)
    }
}

#[derive(Clone, Debug, Default)]
pub struct CompiledInstrument {
    pub name: CompactString,
    pub dls_bank: u32,
    pub patch: u8,
    pub regions: Box<[CompiledRegion]>,
}

#[derive(Clone, Debug, Default)]
pub struct SoundBank {
    pub guid: Guid,
    pub samples: Box<[f32]>,
    pub instruments: Box<[CompiledInstrument]>,
}

impl SoundBank {
    /// Finds an instrument by bank/patch, searching in reverse so later definitions override.
    #[must_use]
    pub fn find_instrument(&self, key: PresetKey) -> Option<usize> {
        self.instruments
            .iter()
            .rposition(|ins| (ins.dls_bank & 0x7F) == u32::from(key.bank) && ins.patch == key.patch)
    }
}

struct WaveSpan {
    start: usize,
    end: usize,
    sample_rate: f32,
}

/// Compiles all waves and instruments of a DLS collection into a dense playable bank.
pub fn compile_dls(dls: &DlsCollection, diagnostics: &mut DiagnosticLog) -> SoundBank {
    let mut samples: Vec<f32> = Vec::new();
    let mut spans: Vec<Option<WaveSpan>> = Vec::with_capacity(dls.waves.len());
    for (idx, wave) in dls.waves.iter().enumerate() {
        let start = samples.len();
        let decoded = decode_wave(wave).unwrap_or_else(|err| {
            diagnostics.record_once(
                format!("dls-wave-{idx}-decode"),
                format!("failed to decode DLS wave {idx}: {err}"),
            );
            Vec::new()
        });
        samples.extend_from_slice(&decoded);
        let end = samples.len();
        samples.push(0.0); // Linear interpolation pad sample.
        let span = if end > start && wave.sample_rate > 0 {
            Some(WaveSpan {
                start,
                end,
                sample_rate: wave.sample_rate as f32,
            })
        } else {
            None
        };
        spans.push(span);
    }

    let mut instruments = Vec::with_capacity(dls.instruments.len());
    for (ins_idx, instrument) in dls.instruments.iter().enumerate() {
        let regions = compile_instrument_regions(instrument, &spans, diagnostics);
        let name = if instrument.info.inam.is_empty() {
            CompactString::from(format!("instrument-{ins_idx}"))
        } else {
            instrument.info.inam.clone()
        };
        instruments.push(CompiledInstrument {
            name,
            dls_bank: instrument.bank,
            patch: (instrument.patch & 0xFF) as u8,
            regions: regions.into_boxed_slice(),
        });
    }

    SoundBank {
        guid: dls.guid,
        samples: samples.into_boxed_slice(),
        instruments: instruments.into_boxed_slice(),
    }
}

fn compile_instrument_regions(
    instrument: &DlsInstrument,
    spans: &[Option<WaveSpan>],
    diagnostics: &mut DiagnosticLog,
) -> Vec<CompiledRegion> {
    let mut out = Vec::new();
    for (reg_idx, region) in instrument.regions.iter().enumerate() {
        let wave_idx = usize::try_from(region.link_table_index).unwrap_or(usize::MAX);
        let Some(Some(span)) = spans.get(wave_idx) else {
            diagnostics.record_once(
                format!("dls-region-{reg_idx}-wave"),
                format!(
                    "DLS region {reg_idx} references missing wave {}",
                    region.link_table_index
                ),
            );
            continue;
        };
        if let Some(compiled) = compile_region(region, instrument, span) {
            out.push(compiled);
        }
    }
    out
}

fn compile_region(
    region: &DlsRegion,
    instrument: &DlsInstrument,
    span: &WaveSpan,
) -> Option<CompiledRegion> {
    if span.end <= span.start {
        return None;
    }
    let (loop_mode, loop_start, loop_end) =
        if region.sample.looping && region.sample.loop_length > 0 {
            let raw_start = span
                .start
                .saturating_add(region.sample.loop_start as usize)
                .min(span.end);
            let raw_end = raw_start
                .saturating_add(region.sample.loop_length as usize)
                .min(span.end);
            if raw_end > raw_start {
                (
                    if region.sample.loop_with_release {
                        LoopMode::Sustain
                    } else {
                        LoopMode::Continuous
                    },
                    raw_start,
                    raw_end,
                )
            } else {
                (LoopMode::None, span.start, span.end)
            }
        } else {
            (LoopMode::None, span.start, span.end)
        };

    let key_low = region.range_low.min(127) as u8;
    let key_high = region.range_high.min(127) as u8;
    let mut vel_low = region.velocity_low.min(127) as u8;
    let mut vel_high = region.velocity_high.min(127) as u8;
    if vel_high <= vel_low {
        vel_low = 0;
        vel_high = 127;
    }

    let mut compiled = CompiledRegion {
        key_low: key_low.min(key_high),
        key_high: key_high.max(key_low),
        vel_low,
        vel_high,
        sample_start: span.start,
        sample_end: span.end,
        sample_rate: span.sample_rate,
        loop_mode,
        loop_start,
        loop_end,
        unity_note: i16::try_from(region.sample.unity_note).unwrap_or(60),
        fine_tune_cents: f32::from(region.sample.fine_tune),
        scale_tuning_cents_per_key: 100.0,
        attenuation_db: -(region.sample.gain as f32) / 65_536.0,
        pan: 0.0,
        exclusive_group: region.key_group,
        amp_env: EnvelopeParams {
            attack_secs: 0.002,
            decay_secs: 0.2,
            sustain_gain: 1.0,
            release_secs: 0.02,
            ..EnvelopeParams::default()
        },
        mod_env: EnvelopeParams::default(),
        mod_lfo: LfoParams::default(),
        vib_lfo: LfoParams::default(),
        filter: FilterParams {
            initial_fc_cents: 13_500.0,
            initial_q_db: 0.0,
        },
        mod_env_to_pitch_cents: 0.0,
        mod_env_to_filter_fc_cents: 0.0,
    };

    // Region articulators replace instrument articulators entirely (matching DLS2/TSF).
    let connections: Vec<&ArticulatorConnection> = if region.articulators.is_empty() {
        instrument
            .articulators
            .iter()
            .flat_map(|art| art.connections.iter())
            .collect()
    } else {
        region
            .articulators
            .iter()
            .flat_map(|art| art.connections.iter())
            .collect()
    };
    for connection in connections {
        apply_connection(&mut compiled, connection);
    }
    Some(compiled)
}

const SRC_NONE: u16 = 0;
const SRC_LFO: u16 = 1;
const SRC_KEY_VELOCITY: u16 = 2;
const SRC_KEY_NUMBER: u16 = 3;
const SRC_EG2: u16 = 5;
const SRC_VIBRATO: u16 = 9;
const DEST_ATTENUATION: u16 = 1;
const DEST_PITCH: u16 = 3;
const DEST_PAN: u16 = 4;
const DEST_EG1_ATTACK: u16 = 0x0206;
const DEST_EG1_DECAY: u16 = 0x0207;
const DEST_EG1_RELEASE: u16 = 0x0209;
const DEST_EG1_SUSTAIN: u16 = 0x020A;
const DEST_EG1_DELAY: u16 = 0x020B;
const DEST_EG1_HOLD: u16 = 0x020C;
const DEST_EG2_ATTACK: u16 = 0x030A;
const DEST_EG2_DECAY: u16 = 0x030B;
const DEST_EG2_RELEASE: u16 = 0x030D;
const DEST_EG2_SUSTAIN: u16 = 0x030E;
const DEST_EG2_DELAY: u16 = 0x030F;
const DEST_EG2_HOLD: u16 = 0x0310;
const DEST_FILTER_CUTOFF: u16 = 0x0500;
const DEST_FILTER_Q: u16 = 0x0501;
const DEST_LFO_FREQ: u16 = 0x0104;
const DEST_LFO_DELAY: u16 = 0x0105;
const DEST_VIB_FREQ: u16 = 0x0114;
const DEST_VIB_DELAY: u16 = 0x0115;

fn apply_connection(region: &mut CompiledRegion, con: &ArticulatorConnection) {
    if con.control != 0 {
        return;
    }
    let amount = con.scale as f32 / 65_536.0;

    match (con.source, con.destination) {
        (SRC_LFO, DEST_PITCH) => region.mod_lfo.to_pitch_cents = amount.clamp(-1200.0, 1200.0),
        (SRC_LFO, DEST_ATTENUATION) => region.mod_lfo.to_volume_db = -amount.clamp(-60.0, 60.0),
        (SRC_LFO, DEST_FILTER_CUTOFF) => {
            region.mod_lfo.to_filter_fc_cents = amount.clamp(-1200.0, 1200.0);
        }
        (SRC_VIBRATO, DEST_PITCH) => region.vib_lfo.to_pitch_cents = amount.clamp(-1200.0, 1200.0),
        (SRC_EG2, DEST_PITCH) => region.mod_env_to_pitch_cents = amount.clamp(-1200.0, 1200.0),
        (SRC_EG2, DEST_FILTER_CUTOFF) => {
            region.mod_env_to_filter_fc_cents = amount.clamp(-1200.0, 1200.0);
        }
        (SRC_KEY_NUMBER, DEST_PITCH) => {
            region.scale_tuning_cents_per_key = amount.clamp(-100.0, 200.0);
        }
        (SRC_KEY_NUMBER, DEST_EG1_DECAY) => region.amp_env.key_to_decay_cents_per_key = amount,
        (SRC_KEY_NUMBER, DEST_EG1_HOLD) => region.amp_env.key_to_hold_cents_per_key = amount,
        (SRC_KEY_VELOCITY, DEST_EG1_ATTACK) => {
            region.amp_env.vel_to_attack_cents_per_velocity = amount;
        }
        (SRC_KEY_VELOCITY, DEST_EG2_ATTACK) => {
            region.mod_env.vel_to_attack_cents_per_velocity = amount;
        }
        (SRC_NONE, DEST_PITCH) => region.fine_tune_cents -= amount,
        (SRC_NONE, DEST_PAN) => region.pan = (amount / 100.0).clamp(-0.5, 0.5),
        (SRC_NONE, DEST_ATTENUATION) => region.attenuation_db += amount,
        (SRC_NONE, DEST_EG1_ATTACK) => region.amp_env.attack_secs = timecents_to_secs(amount),
        (SRC_NONE, DEST_EG1_DELAY) => region.amp_env.delay_secs = timecents_to_secs(amount),
        (SRC_NONE, DEST_EG1_HOLD) => region.amp_env.hold_secs = timecents_to_secs(amount),
        (SRC_NONE, DEST_EG1_DECAY) => region.amp_env.decay_secs = timecents_to_secs(amount),
        (SRC_NONE, DEST_EG1_RELEASE) => region.amp_env.release_secs = timecents_to_secs(amount),
        (SRC_NONE, DEST_EG1_SUSTAIN) => {
            let attenuation = (1000.0 - amount).clamp(0.0, 1000.0) / 1000.0;
            region.amp_env.sustain_gain = 1.0 - attenuation;
        }
        (SRC_NONE, DEST_EG2_ATTACK) => region.mod_env.attack_secs = timecents_to_secs(amount),
        (SRC_NONE, DEST_EG2_DELAY) => region.mod_env.delay_secs = timecents_to_secs(amount),
        (SRC_NONE, DEST_EG2_HOLD) => region.mod_env.hold_secs = timecents_to_secs(amount),
        (SRC_NONE, DEST_EG2_DECAY) => region.mod_env.decay_secs = timecents_to_secs(amount),
        (SRC_NONE, DEST_EG2_RELEASE) => region.mod_env.release_secs = timecents_to_secs(amount),
        (SRC_NONE, DEST_EG2_SUSTAIN) => {
            let attenuation = (1000.0 - amount).clamp(0.0, 1000.0) / 1000.0;
            region.mod_env.sustain_gain = 1.0 - attenuation;
        }
        (SRC_NONE, DEST_FILTER_CUTOFF) => region.filter.initial_fc_cents = amount,
        (SRC_NONE, DEST_FILTER_Q) => region.filter.initial_q_db = amount / 10.0,
        (SRC_NONE, DEST_LFO_FREQ) => region.mod_lfo.freq_hz = cents_to_hz(amount),
        (SRC_NONE, DEST_LFO_DELAY) => region.mod_lfo.delay_secs = timecents_to_secs(amount),
        (SRC_NONE, DEST_VIB_FREQ) => region.vib_lfo.freq_hz = cents_to_hz(amount),
        (SRC_NONE, DEST_VIB_DELAY) => region.vib_lfo.delay_secs = timecents_to_secs(amount),
        _ => {}
    }
}
