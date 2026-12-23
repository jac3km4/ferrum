//! Typed deterministic event queues with conflict resolution.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::Arc;

use crate::format::segment::{ChordEvent, CommandEvent};
use crate::loader::{LoadedSegment, ResolvedBand, ResolvedStyle};
use crate::types::{ChannelId, MidiNote, MidiVelocity, MusicTime};

/// Scheduling policy when a conflicting event exists within the 10-tick window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictPolicy {
    Keep,
    Replace,
    Append,
}

/// Control-track event ordered by `(time, priority, seq)`.
#[derive(Clone, Debug)]
pub enum ControlEvent {
    SegmentChange {
        segment: Option<Arc<LoadedSegment>>,
        loop_index: u32,
    },
    StyleChange(Arc<ResolvedStyle>),
    BandChange(Arc<ResolvedBand>),
    TempoChange(f64),
    ChordChange(ChordEvent),
    Command(CommandEvent),
}

impl ControlEvent {
    #[must_use]
    pub fn priority(&self) -> u8 {
        match self {
            Self::SegmentChange { .. } => 0,
            Self::StyleChange(_) => 1,
            Self::BandChange(_) => 2,
            Self::TempoChange(_) => 3,
            Self::ChordChange(_) => 4,
            Self::Command(_) => 5,
        }
    }

    #[must_use]
    pub fn kind(&self) -> u8 {
        self.priority()
    }
}

/// Pattern/music event ordered by `(time, priority, seq)`.
#[derive(Clone, Debug)]
pub enum MusicEvent {
    NoteOn {
        channel: ChannelId,
        note: MidiNote,
        velocity: MidiVelocity,
    },
    NoteOff {
        channel: ChannelId,
        note: MidiNote,
    },
    ControlChange {
        channel: ChannelId,
        control: u8,
        value: f32,
        reset: Option<f32>,
    },
    PitchBend {
        channel: ChannelId,
        value: i16,
        reset: Option<i16>,
    },
    AutoRepeatCommand(CommandEvent),
}

impl MusicEvent {
    #[must_use]
    pub fn priority(&self) -> u8 {
        match self {
            Self::AutoRepeatCommand(_) => 5,
            Self::NoteOn { .. } => 0,
            Self::NoteOff { .. } => 1,
            Self::ControlChange { .. } => 2,
            Self::PitchBend { .. } => 3,
        }
    }

    #[must_use]
    pub fn kind(&self) -> u8 {
        match self {
            Self::NoteOn { .. } => 0,
            Self::NoteOff { .. } => 1,
            Self::ControlChange { control, .. } => 2 + (*control).min(120),
            Self::PitchBend { .. } => 200,
            Self::AutoRepeatCommand(_) => 201,
        }
    }
}

/// One scheduled event with deterministic tie-breaking.
#[derive(Clone, Debug)]
pub struct Scheduled<E> {
    pub time: MusicTime,
    pub priority: u8,
    pub seq: u64,
    pub event: E,
}

impl<E> PartialEq for Scheduled<E> {
    fn eq(&self, other: &Self) -> bool {
        self.time == other.time && self.priority == other.priority && self.seq == other.seq
    }
}

impl<E> Eq for Scheduled<E> {}

impl<E> PartialOrd for Scheduled<E> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<E> Ord for Scheduled<E> {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reverse ordering for BinaryHeap min-heap semantics.
        other
            .time
            .cmp(&self.time)
            .then_with(|| other.priority.cmp(&self.priority))
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

/// Deterministic priority queue keyed by `(time, priority, seq)`.
#[derive(Clone, Debug)]
pub struct EventQueue<E> {
    heap: BinaryHeap<Scheduled<E>>,
    next_seq: u64,
}

impl<E> Default for EventQueue<E> {
    fn default() -> Self {
        Self {
            heap: BinaryHeap::new(),
            next_seq: 0,
        }
    }
}

impl<E> EventQueue<E> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.heap.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    pub fn len(&self) -> usize {
        self.heap.len()
    }

    pub fn push(&mut self, time: MusicTime, priority: u8, event: E) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.heap.push(Scheduled {
            time,
            priority,
            seq,
            event,
        });
    }

    pub fn peek(&self) -> Option<&Scheduled<E>> {
        self.heap.peek()
    }

    pub fn pop(&mut self) -> Option<Scheduled<E>> {
        self.heap.pop()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Scheduled<E>> {
        self.heap.iter()
    }
}

impl<E: Clone> EventQueue<E> {
    /// Adds an event applying the 10-tick same-kind conflict policy.
    pub fn add_with_conflict(
        &mut self,
        time: MusicTime,
        priority: u8,
        event: E,
        kind: u8,
        policy: ConflictPolicy,
    ) where
        E: HasKind,
    {
        if policy != ConflictPolicy::Append {
            let mut found: Option<usize> = None;
            for (idx, item) in self.heap.iter().enumerate() {
                if item.event.kind() == kind && item.time.0.abs_diff(time.0) < 10 {
                    found = Some(idx);
                    break;
                }
            }
            if found.is_some() {
                if policy == ConflictPolicy::Keep {
                    return;
                }
                let mut items: Vec<Scheduled<E>> = self.heap.drain().collect();
                if let Some(item) = items
                    .iter_mut()
                    .find(|item| item.event.kind() == kind && item.time.0.abs_diff(time.0) < 10)
                {
                    item.time = time;
                    item.event = event;
                    item.priority = priority;
                    item.seq = self.next_seq;
                    self.next_seq = self.next_seq.wrapping_add(1);
                }
                for item in items {
                    self.heap.push(item);
                }
                return;
            }
        }
        self.push(time, priority, event);
    }
}

/// Trait exposing conflict class for queued events.
pub trait HasKind {
    fn kind(&self) -> u8;
}

impl HasKind for ControlEvent {
    fn kind(&self) -> u8 {
        ControlEvent::kind(self)
    }
}

impl HasKind for MusicEvent {
    fn kind(&self) -> u8 {
        MusicEvent::kind(self)
    }
}

/// Control event queue convenience wrapper.
pub type ControlQueue = EventQueue<ControlEvent>;

/// Music event queue convenience wrapper.
pub type MusicQueue = EventQueue<MusicEvent>;
