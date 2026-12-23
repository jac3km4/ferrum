//! Asset resolver, loader caches, and fully resolved immutable playback assets.

use std::collections::HashMap;
use std::sync::Arc;

use compact_str::CompactString;

use crate::error::{DiagnosticLog, DmusicError};
use crate::format::band::{Band, BandInstrument};
use crate::format::common::Reference;
use crate::format::dls::DlsCollection;
use crate::format::segment::{Segment, SegmentEvent};
use crate::format::style::Style;
use crate::queue::ControlEvent;
use crate::synth::bank::{SoundBank, compile_dls};
use crate::types::{ChannelId, Guid, InstrumentFlags, PresetKey, TimeSignature};

/// Callback abstraction for locating `.sgt`/`.sty`/`.dls` file bytes.
pub trait ResourceResolver: Send + Sync {
    fn resolve(&self, name: &str) -> Option<Vec<u8>>;
}

impl<F> ResourceResolver for F
where
    F: Fn(&str) -> Option<Vec<u8>> + Send + Sync,
{
    fn resolve(&self, name: &str) -> Option<Vec<u8>> {
        self(name)
    }
}

#[derive(Clone, Debug)]
pub struct ResolvedBandInstrument {
    pub channel: ChannelId,
    pub bank: Arc<SoundBank>,
    pub preset: PresetKey,
    pub pan: Option<f32>,
    pub volume: Option<f32>,
    pub transpose: Option<i16>,
}

#[derive(Clone, Debug, Default)]
pub struct ResolvedBand {
    pub name: CompactString,
    pub instruments: Vec<ResolvedBandInstrument>,
}

#[derive(Clone, Debug)]
pub struct ResolvedStyle {
    pub style: Arc<Style>,
    pub name: CompactString,
    pub bands: Vec<Arc<ResolvedBand>>,
}

impl ResolvedStyle {
    #[must_use]
    pub fn time_signature(&self) -> TimeSignature {
        self.style.time_signature
    }

    #[must_use]
    pub fn tempo(&self) -> f64 {
        if self.style.tempo > 0.0 {
            self.style.tempo
        } else {
            100.0
        }
    }
}

#[derive(Clone, Debug)]
pub struct LoadedEvent {
    pub time: u32,
    pub event: ControlEvent,
}

#[derive(Clone, Debug)]
pub struct LoadedSegment {
    pub name: CompactString,
    pub repeats: u32,
    pub length: u32,
    pub play_start: u32,
    pub loop_start: u32,
    pub loop_end: u32,
    pub events: Vec<LoadedEvent>,
}

impl LoadedSegment {
    /// Finds the first style event in this segment.
    #[must_use]
    pub fn first_style(&self) -> Option<&Arc<ResolvedStyle>> {
        self.events.iter().find_map(|ev| match &ev.event {
            ControlEvent::StyleChange(style) => Some(style),
            _ => None,
        })
    }

    /// Finds the first band event in this segment.
    #[must_use]
    pub fn first_band(&self) -> Option<&Arc<ResolvedBand>> {
        self.events.iter().find_map(|ev| match &ev.event {
            ControlEvent::BandChange(band) => Some(band),
            _ => None,
        })
    }

    /// Finds the first chord event in this segment.
    #[must_use]
    pub fn first_chord(&self) -> Option<&crate::format::segment::ChordEvent> {
        self.events.iter().find_map(|ev| match &ev.event {
            ControlEvent::ChordChange(chord) => Some(chord),
            _ => None,
        })
    }
}

/// Caching loader resolving styles, DLS collections, and segments.
pub struct Loader {
    resolver: Box<dyn ResourceResolver>,
    banks_by_file: HashMap<String, Arc<SoundBank>>,
    banks_by_guid: HashMap<Guid, Arc<SoundBank>>,
    styles_by_key: HashMap<String, Arc<ResolvedStyle>>,
    styles_by_guid: HashMap<Guid, Arc<ResolvedStyle>>,
    segments: HashMap<String, Arc<LoadedSegment>>,
    diagnostics: DiagnosticLog,
}

impl Loader {
    /// Creates a loader backed by `resolver`.
    pub fn new<R: ResourceResolver + 'static>(resolver: R) -> Self {
        Self {
            resolver: Box::new(resolver),
            banks_by_file: HashMap::new(),
            banks_by_guid: HashMap::new(),
            styles_by_key: HashMap::new(),
            styles_by_guid: HashMap::new(),
            segments: HashMap::new(),
            diagnostics: DiagnosticLog::default(),
        }
    }

    /// Diagnostics collected during parsing/compilation.
    #[must_use]
    pub fn diagnostics(&self) -> &DiagnosticLog {
        &self.diagnostics
    }

    /// Resolves all cached assets (diagnostic helper).
    #[must_use]
    pub fn cached_segment_count(&self) -> usize {
        self.segments.len()
    }

    fn resolve(&self, name: &str) -> Result<Vec<u8>, DmusicError> {
        self.resolver
            .resolve(name)
            .ok_or_else(|| DmusicError::ResourceNotFound {
                name: name.to_string(),
            })
    }

    /// Loads and resolves a segment by filename, caching the result.
    pub fn load_segment(&mut self, name: &str) -> Result<Arc<LoadedSegment>, DmusicError> {
        let key = name.to_ascii_lowercase();
        if let Some(segment) = self.segments.get(&key) {
            return Ok(Arc::clone(segment));
        }
        let bytes = self.resolve(name)?;
        let parsed = Segment::parse(&bytes)?;
        let mut events = Vec::with_capacity(parsed.events.len());
        for event in parsed.events {
            let loaded = match event {
                SegmentEvent::Tempo { time, tempo } => LoadedEvent {
                    time,
                    event: ControlEvent::TempoChange(tempo),
                },
                SegmentEvent::Command { time, command } => LoadedEvent {
                    time,
                    event: ControlEvent::Command(command),
                },
                SegmentEvent::Chord { time, chord } => LoadedEvent {
                    time,
                    event: ControlEvent::ChordChange(chord),
                },
                SegmentEvent::Style { time, reference } => LoadedEvent {
                    time,
                    event: ControlEvent::StyleChange(self.load_style(&reference)?),
                },
                SegmentEvent::Band { time, band } => LoadedEvent {
                    time,
                    event: ControlEvent::BandChange(self.resolve_band(&band)),
                },
            };
            events.push(loaded);
        }
        let loaded = Arc::new(LoadedSegment {
            name: if parsed.info.unam.is_empty() {
                CompactString::from(name)
            } else {
                parsed.info.unam
            },
            repeats: parsed.repeats,
            length: parsed.length,
            play_start: parsed.play_start,
            loop_start: parsed.loop_start,
            loop_end: parsed.loop_end,
            events,
        });
        self.segments.insert(key, Arc::clone(&loaded));
        Ok(loaded)
    }

    fn load_style(&mut self, reference: &Reference) -> Result<Arc<ResolvedStyle>, DmusicError> {
        if !reference.guid.is_nil()
            && let Some(style) = self.styles_by_guid.get(&reference.guid)
        {
            return Ok(Arc::clone(style));
        }
        let key = if reference.file.is_empty() {
            reference.name.to_ascii_lowercase().to_string()
        } else {
            reference.file.to_ascii_lowercase().to_string()
        };
        if let Some(style) = self.styles_by_key.get(&key) {
            return Ok(Arc::clone(style));
        }
        let bytes = if reference.file.is_empty() {
            self.resolve(reference.name.as_str())?
        } else {
            self.resolve(reference.file.as_str())?
        };
        let parsed = Arc::new(Style::parse(&bytes)?);
        let mut bands = Vec::with_capacity(parsed.bands.len());
        for band in &parsed.bands {
            bands.push(self.resolve_band(band));
        }
        let style = Arc::new(ResolvedStyle {
            name: if parsed.info.unam.is_empty() {
                CompactString::from(key.as_str())
            } else {
                parsed.info.unam.clone()
            },
            style: parsed,
            bands,
        });
        self.styles_by_key.insert(key, Arc::clone(&style));
        if !reference.guid.is_nil() {
            self.styles_by_guid
                .insert(reference.guid, Arc::clone(&style));
        }
        Ok(style)
    }

    fn resolve_band(&mut self, band: &Band) -> Arc<ResolvedBand> {
        let mut instruments = Vec::new();
        for inst in &band.instruments {
            if !inst
                .options
                .intersects(InstrumentFlags::VALID_PATCH | InstrumentFlags::VALID_BANKSELECT)
            {
                continue;
            }
            let Some(file) = band.effective_dls_file(inst) else {
                continue;
            };
            let file = file.to_string();
            let Some(sound_bank) = self.load_bank(file.as_str(), &inst.reference) else {
                continue;
            };
            let preset = PresetKey::from_patch(inst.patch);
            if sound_bank.find_instrument(preset).is_none() {
                self.diagnostics.record_once(
                    format!(
                        "missing-band-inst-{}-{}-{}",
                        band.info.unam, preset.bank, preset.patch
                    ),
                    format!(
                        "band '{}' references missing DLS instrument {}:{} in {}",
                        band.info.unam, preset.bank, preset.patch, file
                    ),
                );
                continue;
            }
            instruments.push(ResolvedBandInstrument {
                channel: ChannelId(inst.channel),
                bank: sound_bank,
                preset,
                pan: inst
                    .options
                    .contains(InstrumentFlags::VALID_PAN)
                    .then_some(f32::from(inst.pan) / 127.0),
                volume: inst
                    .options
                    .contains(InstrumentFlags::VALID_VOLUME)
                    .then_some(f32::from(inst.volume) / 127.0),
                transpose: inst
                    .options
                    .contains(InstrumentFlags::VALID_TRANSPOSE)
                    .then_some(inst.transpose),
            });
        }
        let _ = BandInstrument::default;
        Arc::new(ResolvedBand {
            name: band.info.unam.clone(),
            instruments,
        })
    }

    fn load_bank(&mut self, file: &str, reference: &Reference) -> Option<Arc<SoundBank>> {
        if !reference.guid.is_nil()
            && let Some(bank) = self.banks_by_guid.get(&reference.guid)
        {
            return Some(Arc::clone(bank));
        }
        let key = file.to_ascii_lowercase();
        if let Some(bank) = self.banks_by_file.get(&key) {
            return Some(Arc::clone(bank));
        }
        let bytes = match self.resolve(file) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.diagnostics.record_once(
                    format!("missing-dls-{key}"),
                    format!("DLS collection '{file}' unavailable: {err}"),
                );
                return None;
            }
        };
        let parsed = match DlsCollection::parse(&bytes) {
            Ok(parsed) => parsed,
            Err(err) => {
                self.diagnostics.record_once(
                    format!("invalid-dls-{key}"),
                    format!("failed to parse DLS collection '{file}': {err}"),
                );
                return None;
            }
        };
        let bank = Arc::new(compile_dls(&parsed, &mut self.diagnostics));
        self.banks_by_file.insert(key, Arc::clone(&bank));
        if !parsed.guid.is_nil() {
            self.banks_by_guid.insert(parsed.guid, Arc::clone(&bank));
        }
        Some(bank)
    }
}

impl std::fmt::Debug for Loader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loader")
            .field("banks", &self.banks_by_file.len())
            .field("styles", &self.styles_by_key.len())
            .field("segments", &self.segments.len())
            .finish_non_exhaustive()
    }
}
