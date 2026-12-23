//! Transition segment composition for `DirectMusic` embellishments.

use std::sync::Arc;

use compact_str::CompactString;

use crate::error::DiagnosticLog;
use crate::format::segment::{ChordEvent, CommandEvent, PatternSelectMode};
use crate::loader::{LoadedEvent, LoadedSegment, ResolvedBand, ResolvedStyle};
use crate::performance::Embellishment;
use crate::queue::ControlEvent;

/// Composes a one-measure transition (with an upgraded `EndAndIntro` flow).
#[must_use]
pub fn compose_transition(
    outgoing_style: Arc<ResolvedStyle>,
    outgoing_band: Arc<ResolvedBand>,
    chord: ChordEvent,
    target: Arc<LoadedSegment>,
    embellishment: Embellishment,
    diagnostics: &mut DiagnosticLog,
) -> Arc<LoadedSegment> {
    if embellishment == Embellishment::None {
        return Arc::new(LoadedSegment {
            name: CompactString::from("Composed Transition"),
            repeats: 0,
            length: 0,
            play_start: 0,
            loop_start: 0,
            loop_end: 0,
            events: vec![LoadedEvent {
                time: 0,
                event: ControlEvent::SegmentChange {
                    segment: Some(target),
                    loop_index: 0,
                },
            }],
        });
    }

    let outgoing_measure = outgoing_style.time_signature().measure_ticks();
    let tempo = outgoing_style.tempo();
    let mut events = vec![
        LoadedEvent {
            time: 0,
            event: ControlEvent::TempoChange(tempo),
        },
        LoadedEvent {
            time: 0,
            event: ControlEvent::BandChange(Arc::clone(&outgoing_band)),
        },
        LoadedEvent {
            time: 0,
            event: ControlEvent::StyleChange(Arc::clone(&outgoing_style)),
        },
        LoadedEvent {
            time: 0,
            event: ControlEvent::ChordChange(chord.clone()),
        },
    ];

    if embellishment == Embellishment::EndAndIntro {
        events.push(LoadedEvent {
            time: 0,
            event: ControlEvent::Command(command_event(4)),
        });
        if let (Some(incoming_style), Some(incoming_band), Some(incoming_chord)) = (
            target.first_style(),
            target.first_band(),
            target.first_chord(),
        ) {
            let incoming_measure = incoming_style.time_signature().measure_ticks();
            let incoming_band = Arc::clone(incoming_band);
            let incoming_style = Arc::clone(incoming_style);
            let incoming_chord = incoming_chord.clone();
            // Keep incoming style alive while scheduling.
            events.push(LoadedEvent {
                time: outgoing_measure,
                event: ControlEvent::TempoChange(incoming_style.tempo()),
            });
            events.push(LoadedEvent {
                time: outgoing_measure,
                event: ControlEvent::BandChange(incoming_band),
            });
            events.push(LoadedEvent {
                time: outgoing_measure,
                event: ControlEvent::StyleChange(incoming_style),
            });
            events.push(LoadedEvent {
                time: outgoing_measure,
                event: ControlEvent::ChordChange(incoming_chord),
            });
            events.push(LoadedEvent {
                time: outgoing_measure,
                event: ControlEvent::Command(command_event(2)),
            });
            let total = outgoing_measure.saturating_add(incoming_measure);
            events.push(LoadedEvent {
                time: total,
                event: ControlEvent::SegmentChange {
                    segment: Some(target),
                    loop_index: 0,
                },
            });
            return Arc::new(LoadedSegment {
                name: CompactString::from("Composed Transition"),
                repeats: 0,
                length: total,
                play_start: 0,
                loop_start: 0,
                loop_end: 0,
                events,
            });
        }
        diagnostics.record_once(
            "end-and-intro-fallback",
            "EndAndIntro transition target lacks initial style/band/chord; falling back to End",
        );
        events.push(LoadedEvent {
            time: outgoing_measure,
            event: ControlEvent::SegmentChange {
                segment: Some(target),
                loop_index: 0,
            },
        });
    } else {
        events.push(LoadedEvent {
            time: 0,
            event: ControlEvent::Command(command_event(embellishment.command_code())),
        });
        events.push(LoadedEvent {
            time: outgoing_measure,
            event: ControlEvent::SegmentChange {
                segment: Some(target),
                loop_index: 0,
            },
        });
    }

    Arc::new(LoadedSegment {
        name: CompactString::from("Composed Transition"),
        repeats: 0,
        length: outgoing_measure,
        play_start: 0,
        loop_start: 0,
        loop_end: 0,
        events,
    })
}

fn command_event(command: u8) -> CommandEvent {
    CommandEvent {
        measure: 0,
        beat: 0,
        command,
        groove_level: 1,
        groove_range: 0,
        repeat_mode: PatternSelectMode::NoRepeat,
    }
}
