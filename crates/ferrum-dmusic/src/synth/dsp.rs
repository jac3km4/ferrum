//! Core DSP primitives: DAHDSR envelopes, triangle LFOs, low-pass biquad, and unit conversions.

use std::f32::consts::PI;

use crate::format::dls::DlsWaveSample;

/// Unit conversion from timecents to seconds (`2^(tc/1200)` seconds).
#[must_use]
pub fn timecents_to_secs(timecents: f32) -> f32 {
    2.0f32.powf(timecents / 1200.0).max(0.0001)
}

/// Unit conversion from cents to Hz relative to C0.
#[must_use]
pub fn cents_to_hz(cents: f32) -> f32 {
    8.176 * 2.0f32.powf(cents / 1200.0)
}

/// Decibels to linear gain.
#[must_use]
pub fn db_to_gain(db: f32) -> f32 {
    10.0f32.powf(db / 20.0)
}

/// Linear gain to decibels.
#[must_use]
pub fn gain_to_db(gain: f32) -> f32 {
    if gain <= 1.0e-8 {
        -80.0
    } else {
        20.0 * gain.log10()
    }
}

/// Constant-power pan law; `pan` is clamped to `-0.5..=0.5`.
#[must_use]
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-0.5, 0.5);
    ((0.5 - p).sqrt(), (0.5 + p).sqrt())
}

/// DAHDSR envelope parameter set.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EnvelopeParams {
    pub delay_secs: f32,
    pub attack_secs: f32,
    pub hold_secs: f32,
    pub decay_secs: f32,
    pub sustain_gain: f32,
    pub release_secs: f32,
    pub key_to_decay_cents_per_key: f32,
    pub key_to_hold_cents_per_key: f32,
    pub vel_to_attack_cents_per_velocity: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LfoParams {
    pub delay_secs: f32,
    pub freq_hz: f32,
    pub to_pitch_cents: f32,
    pub to_volume_db: f32,
    pub to_filter_fc_cents: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FilterParams {
    pub initial_fc_cents: f32,
    pub initial_q_db: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EnvelopeStage {
    Delay,
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    Done,
}

/// Six-stage DAHDSR envelope with exponential amplitude decay and linear modulation decay.
#[derive(Clone, Debug)]
pub struct Envelope {
    params: EnvelopeParams,
    stage: EnvelopeStage,
    stage_samples: u32,
    stage_pos: u32,
    value: f32,
    start_value: f32,
    release_samples: u32,
    exponential: bool,
    sample_rate: f32,
}

impl Envelope {
    /// Creates an envelope for a note at `sample_rate`.
    #[must_use]
    pub fn new(params: EnvelopeParams, sample_rate: f32, exponential: bool) -> Self {
        let mut env = Self {
            params,
            stage: EnvelopeStage::Delay,
            stage_samples: secs_to_samples(params.delay_secs, sample_rate),
            stage_pos: 0,
            value: 0.0,
            start_value: 0.0,
            release_samples: secs_to_samples(params.release_secs, sample_rate).max(1),
            exponential,
            sample_rate,
        };
        if env.stage_samples == 0 {
            env.enter_attack();
        }
        env
    }

    /// Returns the current envelope gain.
    #[must_use]
    pub fn value(&self) -> f32 {
        self.value
    }

    /// Returns true once the release has completed.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.stage == EnvelopeStage::Done
    }

    /// Starts the release stage.
    pub fn release(&mut self) {
        if self.stage == EnvelopeStage::Release || self.stage == EnvelopeStage::Done {
            return;
        }
        self.start_value = self.value;
        self.stage = EnvelopeStage::Release;
        self.stage_pos = 0;
        self.stage_samples = self.release_samples.max(1);
    }

    /// Starts a fast 10 ms release for voice stealing/exclusive key groups.
    pub fn end_quick(&mut self) {
        if self.stage == EnvelopeStage::Done {
            return;
        }
        self.start_value = self.value;
        self.stage = EnvelopeStage::Release;
        self.stage_pos = 0;
        self.stage_samples = (self.sample_rate * 0.01).max(1.0) as u32;
    }

    /// Advances the envelope by `samples` frames and returns the new gain.
    pub fn advance(&mut self, samples: u32) -> f32 {
        let mut remaining = samples;
        while remaining > 0 && self.stage != EnvelopeStage::Done {
            let until = self.stage_samples.saturating_sub(self.stage_pos).max(1);
            let step = remaining.min(until);
            self.stage_pos += step;
            remaining -= step;
            self.recompute();
            if self.stage_pos >= self.stage_samples {
                self.next_stage();
            }
        }
        self.value
    }

    fn recompute(&mut self) {
        let phase = if self.stage_samples == 0 {
            1.0
        } else {
            (self.stage_pos as f32 / self.stage_samples as f32).clamp(0.0, 1.0)
        };
        match self.stage {
            EnvelopeStage::Attack => self.value = phase,
            EnvelopeStage::Hold => self.value = 1.0,
            EnvelopeStage::Decay => {
                let sustain = self.params.sustain_gain.clamp(0.0, 1.0);
                if self.exponential {
                    self.value = sustain + (1.0 - sustain) * (-9.226 * phase).exp();
                } else {
                    self.value = 1.0 - phase * (1.0 - sustain);
                }
            }
            EnvelopeStage::Sustain => self.value = self.params.sustain_gain.clamp(0.0, 1.0),
            EnvelopeStage::Release => {
                if self.exponential {
                    self.value = self.start_value * (-9.226 * phase).exp();
                } else {
                    self.value = self.start_value * (1.0 - phase);
                }
            }
            EnvelopeStage::Delay | EnvelopeStage::Done => self.value = 0.0,
        }
    }

    fn next_stage(&mut self) {
        match self.stage {
            EnvelopeStage::Delay => self.enter_attack(),
            EnvelopeStage::Attack => self.enter_stage(EnvelopeStage::Hold, self.params.hold_secs),
            EnvelopeStage::Hold => self.enter_stage(EnvelopeStage::Decay, self.params.decay_secs),
            EnvelopeStage::Decay => {
                self.stage = EnvelopeStage::Sustain;
                self.value = self.params.sustain_gain.clamp(0.0, 1.0);
            }
            EnvelopeStage::Sustain | EnvelopeStage::Done => {}
            EnvelopeStage::Release => {
                self.stage = EnvelopeStage::Done;
                self.value = 0.0;
            }
        }
    }

    fn enter_attack(&mut self) {
        self.enter_stage(EnvelopeStage::Attack, self.params.attack_secs);
    }

    fn enter_stage(&mut self, stage: EnvelopeStage, secs: f32) {
        self.stage = stage;
        self.stage_pos = 0;
        self.stage_samples = secs_to_samples(secs, self.sample_rate);
        if self.stage_samples == 0 && !matches!(stage, EnvelopeStage::Sustain | EnvelopeStage::Done)
        {
            self.next_stage();
        }
    }
}

fn secs_to_samples(secs: f32, sample_rate: f32) -> u32 {
    if !secs.is_finite() || secs <= 0.0 {
        return 0;
    }
    (secs * sample_rate).clamp(0.0, u32::MAX as f32) as u32
}

/// Triangle LFO with start delay.
#[derive(Clone, Debug)]
pub struct Lfo {
    params: LfoParams,
    phase: f32,
    delay_remaining: u32,
    sample_rate: f32,
}

impl Lfo {
    #[must_use]
    pub fn new(params: LfoParams, sample_rate: f32) -> Self {
        let delay_remaining = if params.delay_secs > 0.0 {
            (params.delay_secs * sample_rate).max(0.0) as u32
        } else {
            0
        };
        Self {
            params,
            phase: 0.0,
            delay_remaining,
            sample_rate,
        }
    }

    /// Advances `samples` frames and returns the bipolar LFO output in `-1..=1`.
    pub fn advance(&mut self, samples: u32) -> f32 {
        if self.delay_remaining > 0 {
            let consumed = self.delay_remaining.min(samples);
            self.delay_remaining -= consumed;
            if self.delay_remaining > 0 {
                return 0.0;
            }
        }
        let freq = if self.params.freq_hz > 0.0 {
            self.params.freq_hz
        } else {
            5.0
        };
        self.phase += freq * samples as f32 / self.sample_rate.max(1.0);
        self.phase = self.phase.rem_euclid(1.0);
        // Triangle from 0 -> 1 -> 0 -> -1 -> 0, centered like DirectMusic's LFO.
        let p = self.phase;
        if p < 0.25 {
            p * 4.0
        } else if p < 0.75 {
            1.0 - (p - 0.25) * 4.0
        } else {
            -1.0 + (p - 0.75) * 4.0
        }
    }
}

/// Direct Form II transposed resonant low-pass biquad.
#[derive(Clone, Debug, Default)]
pub struct LowpassBiquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
    bypass: bool,
}

impl LowpassBiquad {
    /// Configures filter coefficients for cutoff frequency `fc` and Q in dB.
    pub fn set(&mut self, fc: f32, q_db: f32, sample_rate: f32) {
        let nyquist = sample_rate * 0.5;
        if !fc.is_finite() || fc <= 0.0 || fc >= nyquist * 0.999 {
            self.bypass = true;
            return;
        }
        self.bypass = false;
        let q = 10.0f32.powf(q_db.clamp(-30.0, 30.0) / 20.0) * 0.5;
        let k = (PI * fc / sample_rate).tan();
        let norm = 1.0 / (1.0 + k / q.max(0.0001) + k * k);
        self.b0 = k * k * norm;
        self.b1 = 2.0 * self.b0;
        self.b2 = self.b0;
        self.a1 = 2.0 * (k * k - 1.0) * norm;
        self.a2 = (1.0 - k / q.max(0.0001) + k * k) * norm;
    }

    /// Processes one sample.
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        if self.bypass {
            return x;
        }
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        if y.is_finite() { y } else { 0.0 }
    }
}

/// Applies DLS wsmp sample tuning/loop fields into region defaults.
#[must_use]
pub fn sample_fine_tune_ratio(sample: &DlsWaveSample) -> f32 {
    2.0f32.powf(f32::from(sample.fine_tune) / 1200.0)
}
