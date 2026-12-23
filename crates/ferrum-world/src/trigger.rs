//! Data-driven 13-variant `VOB` trigger graph, mover progression, and touch volumes.

use std::collections::{HashMap, HashSet};

use bevy_ecs::prelude::{
    Added, Changed, Component, Entity, Local, On, Or, Query, ReflectComponent, Res, ResMut,
    Resource, With,
};
use bevy_reflect::Reflect;
use bevy_time::{Fixed, Time};
use bevy_transform::components::Transform;
use compact_str::CompactString;
use ferrum_core::{Actor, LogicalTransform, TriggerKind, TriggerSignal, WorldObject};
use glam::Vec3;

use crate::archetype::TriggerVolume;

/// All 13 domain trigger behavior variants supported by the world trigger graph.
#[derive(Component, Clone, Debug, PartialEq)]
pub enum TriggerBehavior {
    Basic {
        target: CompactString,
        delay_secs: f32,
    },
    Mover {
        keyframe_count: u32,
        speed: f32,
        stay_open_secs: f32,
    },
    TriggerList {
        targets: Vec<(CompactString, f32)>,
    },
    CodeMaster {
        slaves: Vec<CompactString>,
        target: CompactString,
        failure_target: CompactString,
        order_relevant: bool,
    },
    Script {
        function_name: CompactString,
    },
    TouchDamage {
        damage: f32,
        repeat_delay_secs: f32,
    },
    WorldStart {
        target: CompactString,
    },
    MessageFilter {
        target: CompactString,
    },
    ChangeLevel {
        level_name: CompactString,
        start_vob: CompactString,
    },
    Earthquake {
        radius: f32,
        duration_secs: f32,
    },
    Untouch {
        target: CompactString,
    },
    MoverController {
        target: CompactString,
    },
    Delay {
        target: CompactString,
        delay_secs: f32,
    },
}

/// Runtime persistent state of a trigger entity.
#[derive(Component, Reflect, Debug, Clone)]
#[reflect(Component)]
pub struct TriggerState {
    pub active: bool,
    pub fire_count: u32,
    pub cooldown_remaining: f32,
    pub enabled: bool,
    pub code_slaves: Vec<bool>,
    pub code_count: usize,
}

impl Default for TriggerState {
    fn default() -> Self {
        Self {
            active: false,
            fire_count: 0,
            cooldown_remaining: 0.0,
            enabled: true,
            code_slaves: Vec::new(),
            code_count: 0,
        }
    }
}

/// Persistent mover keyframe progress for animated doors, gates, and drawbridges.
#[derive(Component, Reflect, Default, Debug, Clone)]
#[reflect(Component)]
pub struct MoverState {
    pub current_keyframe: u32,
    pub progress: f32,
    pub open: bool,
    pub stay_remaining: f32,
}

/// Typed gameplay output emitted by a fired trigger for game/scripting consumers.
#[derive(Clone, Debug, PartialEq)]
pub enum TriggerOutput {
    Signal {
        trigger: Entity,
        target: Entity,
        kind: TriggerKind,
    },
    Damage {
        trigger: Entity,
        target: Option<Entity>,
        amount: f32,
    },
    ScriptCall {
        trigger: Entity,
        function_name: CompactString,
        target: Option<Entity>,
    },
    Mover {
        trigger: Entity,
        open: bool,
        keyframe: u32,
        progress: f32,
    },
    Message {
        trigger: Entity,
        text: CompactString,
    },
    ChangeLevel {
        trigger: Entity,
        level_name: CompactString,
        start_vob: CompactString,
    },
    Earthquake {
        trigger: Entity,
        origin: Vec3,
        radius: f32,
        duration_secs: f32,
    },
}

/// Queue of gameplay outputs drained by scripts or the game shell.
#[derive(Resource, Default, Debug)]
pub struct TriggerOutputQueue(pub Vec<TriggerOutput>);

impl TriggerOutputQueue {
    pub fn drain(&mut self) -> std::vec::Drain<'_, TriggerOutput> {
        self.0.drain(..)
    }
}

/// Trigger scheduler state holding queued signals and delayed chain activations.
#[derive(Resource, Default, Debug)]
pub struct TriggerRuntime {
    queued: Vec<QueuedSignal>,
    delayed: Vec<DelayedSignal>,
    time_secs: f32,
}

impl TriggerRuntime {
    /// Enqueues a trigger signal for processing during the next trigger tick.
    pub fn push_signal(&mut self, target: Entity, kind: TriggerKind, sender: Option<Entity>) {
        self.queued.push(QueuedSignal {
            target,
            kind,
            sender,
        });
    }

    /// Enqueues a delayed trigger signal (used for `delay_secs` chains).
    pub fn schedule_signal(
        &mut self,
        target: Entity,
        kind: TriggerKind,
        sender: Option<Entity>,
        delay_secs: f32,
    ) {
        if delay_secs <= 0.0 {
            self.push_signal(target, kind, sender);
        } else {
            self.delayed.push(DelayedSignal {
                target,
                kind,
                sender,
                due: self.time_secs + delay_secs,
            });
        }
    }

    /// Current simulation time for the trigger runtime.
    pub fn time_secs(&self) -> f32 {
        self.time_secs
    }

    /// Returns whether any queued (non-delayed) signals await processing.
    pub fn is_queue_empty(&self) -> bool {
        self.queued.is_empty()
    }

    /// Removes and returns all queued (non-delayed) signals.
    pub fn take_queued(&mut self) -> Vec<QueuedSignal> {
        std::mem::take(&mut self.queued)
    }

    /// Moves due delayed signals into the ready queue and advances scheduler time.
    pub fn advance_clock(&mut self, dt: f32) {
        self.time_secs += dt.max(0.0);
        let now = self.time_secs;
        let mut ready = Vec::new();
        self.delayed.retain(|d| {
            if d.due <= now {
                ready.push(QueuedSignal {
                    target: d.target,
                    kind: d.kind,
                    sender: d.sender,
                });
                false
            } else {
                true
            }
        });
        self.queued.extend(ready);
    }
}

/// Single pending trigger signal in the scheduler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueuedSignal {
    pub target: Entity,
    pub kind: TriggerKind,
    pub sender: Option<Entity>,
}

#[derive(Clone, Copy, Debug)]
struct DelayedSignal {
    target: Entity,
    kind: TriggerKind,
    sender: Option<Entity>,
    due: f32,
}

/// Observer bridging `TriggerSignal` events into [`TriggerRuntime`].
pub fn enqueue_trigger_signal(trigger: On<TriggerSignal>, mut runtime: ResMut<TriggerRuntime>) {
    runtime.push_signal(trigger.entity, trigger.kind, trigger.sender);
}

/// Advances all 13 trigger behaviors in response to queued signals.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn process_trigger_signals(
    time: Res<Time<Fixed>>,
    mut runtime: ResMut<TriggerRuntime>,
    mut outputs: ResMut<TriggerOutputQueue>,
    names: Query<(Entity, &WorldObject)>,
    mut triggers: Query<(
        Entity,
        &TriggerBehavior,
        &mut TriggerState,
        Option<&Transform>,
    )>,
    mut movers: Query<&mut MoverState>,
) {
    runtime.advance_clock(time.delta_secs());
    for (_, _, mut state, _) in &mut triggers {
        state.cooldown_remaining = (state.cooldown_remaining - time.delta_secs()).max(0.0);
    }

    // Fast path: most ticks have no trigger signals at all; avoid rebuilding the ~2,000
    // entry uppercase name map when the queue is empty.
    if runtime.queued.is_empty() {
        return;
    }

    let mut name_map: HashMap<String, Vec<Entity>> = HashMap::new();
    for (entity, obj) in &names {
        if !obj.name.is_empty() {
            name_map
                .entry(obj.name.to_ascii_uppercase())
                .or_default()
                .push(entity);
        }
    }

    let mut incoming = runtime.take_queued();
    let mut guard = 0usize;
    while !incoming.is_empty() && guard < 256 {
        guard += 1;
        let signal = incoming.remove(0);
        let Ok((trigger_entity, behavior, mut state, transform)) = triggers.get_mut(signal.target)
        else {
            continue;
        };
        if !state.enabled || state.cooldown_remaining > 0.0 {
            continue;
        }
        // Each trigger archetype reacts only to its native signal kind; otherwise an
        // OnUntrigger/OnUntouch broadcast would spuriously fire every basic/list/script trigger.
        let accepted_kind = match behavior {
            TriggerBehavior::TouchDamage { .. } => signal.kind == TriggerKind::OnTouch,
            TriggerBehavior::Untouch { .. } => signal.kind == TriggerKind::OnUntouch,
            _ => matches!(signal.kind, TriggerKind::OnTrigger | TriggerKind::OnTouch),
        };
        if !accepted_kind {
            continue;
        }

        let sender_name = signal
            .sender
            .and_then(|s| names.get(s).ok())
            .map(|(_, obj)| obj.name.to_ascii_uppercase());
        let trigger_pos = transform.map_or(Vec3::ZERO, |t| t.translation);
        let mut pending: Vec<(Entity, TriggerKind, Option<Entity>, f32)> = Vec::new();
        let mut local_outputs: Vec<TriggerOutput> = Vec::new();

        let resolve = |name: &str, map: &HashMap<String, Vec<Entity>>| -> Vec<Entity> {
            map.get(&name.to_ascii_uppercase())
                .cloned()
                .unwrap_or_default()
        };

        match behavior {
            TriggerBehavior::Basic { target, delay_secs }
            | TriggerBehavior::Delay { target, delay_secs } => {
                for dst in resolve(target.as_str(), &name_map) {
                    pending.push((
                        dst,
                        TriggerKind::OnTrigger,
                        Some(trigger_entity),
                        *delay_secs,
                    ));
                }
            }
            TriggerBehavior::TriggerList { targets } => {
                for (target, delay) in targets {
                    for dst in resolve(target.as_str(), &name_map) {
                        pending.push((dst, TriggerKind::OnTrigger, Some(trigger_entity), *delay));
                    }
                }
            }
            TriggerBehavior::CodeMaster {
                slaves,
                target,
                failure_target,
                order_relevant,
            } => {
                if state.code_slaves.len() != slaves.len() {
                    state.code_slaves = vec![false; slaves.len()];
                    state.code_count = 0;
                }
                if let Some(emitter) = sender_name.as_deref()
                    && let Some(idx) = slaves.iter().position(|s| s.eq_ignore_ascii_case(emitter))
                {
                    let accepted = if *order_relevant {
                        idx == state.code_count && !state.code_slaves[idx]
                    } else {
                        !state.code_slaves[idx]
                    };
                    if accepted {
                        state.code_slaves[idx] = true;
                        state.code_count += 1;
                        if state.code_slaves.iter().all(|&v| v) {
                            for dst in resolve(target.as_str(), &name_map) {
                                pending.push((
                                    dst,
                                    TriggerKind::OnTrigger,
                                    Some(trigger_entity),
                                    0.0,
                                ));
                            }
                            state.code_slaves.fill(false);
                            state.code_count = 0;
                        }
                    } else {
                        for dst in resolve(failure_target.as_str(), &name_map) {
                            pending.push((dst, TriggerKind::OnTrigger, Some(trigger_entity), 0.0));
                        }
                        state.code_slaves.fill(false);
                        state.code_count = 0;
                    }
                }
            }
            TriggerBehavior::Script { function_name } => {
                local_outputs.push(TriggerOutput::ScriptCall {
                    trigger: trigger_entity,
                    function_name: function_name.clone(),
                    target: signal.sender,
                });
            }
            TriggerBehavior::TouchDamage {
                damage,
                repeat_delay_secs,
            } => {
                state.cooldown_remaining = repeat_delay_secs.max(0.0);
                local_outputs.push(TriggerOutput::Damage {
                    trigger: trigger_entity,
                    target: signal.sender,
                    amount: *damage,
                });
            }
            TriggerBehavior::WorldStart { target } | TriggerBehavior::Untouch { target } => {
                for dst in resolve(target.as_str(), &name_map) {
                    pending.push((dst, TriggerKind::OnTrigger, Some(trigger_entity), 0.0));
                }
            }
            TriggerBehavior::MessageFilter { target } => {
                local_outputs.push(TriggerOutput::Message {
                    trigger: trigger_entity,
                    text: target.clone(),
                });
                for dst in resolve(target.as_str(), &name_map) {
                    pending.push((dst, TriggerKind::OnTrigger, Some(trigger_entity), 0.0));
                }
            }
            TriggerBehavior::ChangeLevel {
                level_name,
                start_vob,
            } => {
                local_outputs.push(TriggerOutput::ChangeLevel {
                    trigger: trigger_entity,
                    level_name: level_name.clone(),
                    start_vob: start_vob.clone(),
                });
            }
            TriggerBehavior::Earthquake {
                radius,
                duration_secs,
            } => {
                local_outputs.push(TriggerOutput::Earthquake {
                    trigger: trigger_entity,
                    origin: trigger_pos,
                    radius: *radius,
                    duration_secs: *duration_secs,
                });
            }
            TriggerBehavior::MoverController { target } => {
                for dst in resolve(target.as_str(), &name_map) {
                    if let Ok(mut mover) = movers.get_mut(dst) {
                        mover.open = !mover.open;
                        if mover.open {
                            mover.stay_remaining = 0.0;
                        }
                        local_outputs.push(TriggerOutput::Mover {
                            trigger: dst,
                            open: mover.open,
                            keyframe: mover.current_keyframe,
                            progress: mover.progress,
                        });
                    }
                }
            }
            TriggerBehavior::Mover {
                keyframe_count,
                stay_open_secs,
                ..
            } => {
                if let Ok(mut mover) = movers.get_mut(trigger_entity) {
                    mover.open = !mover.open;
                    if mover.open {
                        mover.stay_remaining = 0.0;
                        mover.progress = 0.0;
                        mover.current_keyframe = 0;
                    } else if *stay_open_secs > 0.0 {
                        mover.progress = 1.0;
                        mover.current_keyframe = keyframe_count.saturating_sub(1);
                    }
                    local_outputs.push(TriggerOutput::Mover {
                        trigger: trigger_entity,
                        open: mover.open,
                        keyframe: mover.current_keyframe,
                        progress: mover.progress,
                    });
                }
            }
        }

        if !local_outputs.is_empty() || !pending.is_empty() {
            state.active = true;
            state.fire_count = state.fire_count.saturating_add(1);
        }
        outputs.0.extend(local_outputs);
        for (dst, kind, sender, delay) in pending {
            if delay <= 0.0 {
                incoming.push(QueuedSignal {
                    target: dst,
                    kind,
                    sender,
                });
            } else {
                runtime.schedule_signal(dst, kind, sender, delay);
            }
        }
    }
    // Preserve unprocessed signals (only possible if the safety guard was hit).
    if !incoming.is_empty() {
        let mut existing = runtime.take_queued();
        existing.extend(incoming);
        for sig in existing {
            runtime.push_signal(sig.target, sig.kind, sig.sender);
        }
    }
}

/// Advances active mover/door/drawbridge keyframes and auto-closes timed movers.
pub fn advance_movers(
    time: Res<Time<Fixed>>,
    mut query: Query<(Entity, &TriggerBehavior, &mut MoverState)>,
    mut outputs: ResMut<TriggerOutputQueue>,
) {
    let dt = time.delta_secs();
    for (entity, behavior, mut mover) in &mut query {
        let TriggerBehavior::Mover {
            keyframe_count,
            speed,
            stay_open_secs,
        } = behavior
        else {
            continue;
        };
        let frames = (*keyframe_count).max(1);
        let duration = (frames.saturating_sub(1)).max(1) as f32;
        let rate = speed.max(0.01) / duration;
        if mover.open {
            if mover.progress < 1.0 {
                mover.progress = (mover.progress + dt * rate).min(1.0);
                mover.current_keyframe =
                    ((mover.progress * duration).floor() as u32).min(frames - 1);
                outputs.0.push(TriggerOutput::Mover {
                    trigger: entity,
                    open: true,
                    keyframe: mover.current_keyframe,
                    progress: mover.progress,
                });
            } else if *stay_open_secs > 0.0 {
                mover.stay_remaining += dt;
                if mover.stay_remaining >= *stay_open_secs {
                    mover.open = false;
                    mover.stay_remaining = 0.0;
                    outputs.0.push(TriggerOutput::Mover {
                        trigger: entity,
                        open: false,
                        keyframe: mover.current_keyframe,
                        progress: mover.progress,
                    });
                }
            }
        } else if mover.progress > 0.0 {
            mover.progress = (mover.progress - dt * rate).max(0.0);
            mover.current_keyframe = ((mover.progress * duration).floor() as u32).min(frames - 1);
            outputs.0.push(TriggerOutput::Mover {
                trigger: entity,
                open: false,
                keyframe: mover.current_keyframe,
                progress: mover.progress,
            });
        }
    }
}

/// Tracks current (volume, actor) overlaps for [`TriggerVolume`] entities.
#[derive(Resource, Default, Debug)]
pub struct TriggerVolumeContacts {
    active: HashSet<(Entity, Entity)>,
}

impl TriggerVolumeContacts {
    pub fn contains(&self, volume: Entity, actor: Entity) -> bool {
        self.active.contains(&(volume, actor))
    }

    pub fn len(&self) -> usize {
        self.active.len()
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }
}

/// Detects actors entering/leaving [`TriggerVolume`] boxes and emits `OnTouch`/`OnUntouch`.
#[allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::implicit_hasher
)]
pub fn detect_trigger_volumes(
    mut runtime: ResMut<TriggerRuntime>,
    mut contacts: ResMut<TriggerVolumeContacts>,
    volumes: Query<(Entity, &TriggerVolume, Option<&TriggerBehavior>)>,
    actors: Query<
        (Entity, Option<&LogicalTransform>, &Transform),
        (
            With<Actor>,
            Or<(
                Added<Actor>,
                Added<LogicalTransform>,
                Changed<LogicalTransform>,
                Changed<Transform>,
            )>,
        ),
    >,
    live_actors: Query<(), With<Actor>>,
    mut current_scratch: Local<HashSet<(Entity, Entity)>>,
    mut moved_scratch: Local<HashSet<Entity>>,
    mut volume_bounds: Local<Vec<(Entity, Vec3, Vec3, bool)>>,
    mut live_volumes: Local<HashSet<Entity>>,
) {
    volume_bounds.clear();
    let mut union_min = Vec3::splat(f32::INFINITY);
    let mut union_max = Vec3::splat(f32::NEG_INFINITY);
    for (volume_entity, volume, behavior) in &volumes {
        // `VobData::bounds`/trigger bounds are already world-space (`bbox3DWS`); adding the
        // entity transform again would shift every trigger volume to `2 * pos`.
        let min = volume.bounds.min;
        let max = volume.bounds.max;
        union_min = union_min.min(min);
        union_max = union_max.max(max);
        let repeats = matches!(behavior, Some(TriggerBehavior::TouchDamage { .. }));
        volume_bounds.push((volume_entity, min, max, repeats));
    }

    live_volumes.clear();
    live_volumes.extend(volume_bounds.iter().map(|&(volume, _, _, _)| volume));
    let current = &mut *current_scratch;
    current.clear();
    let moved = &mut *moved_scratch;
    moved.clear();
    moved.extend(actors.iter().map(|(entity, _, _)| entity));
    // Stationary actors were already tested when they last changed; keep their contacts
    // only while both the actor and the trigger volume still exist.
    for &(volume, actor) in &contacts.active {
        if live_volumes.contains(&volume) && !moved.contains(&actor) && live_actors.contains(actor)
        {
            current.insert((volume, actor));
        }
    }

    if !volume_bounds.is_empty() {
        for (actor_entity, logical, visual) in &actors {
            let pos = logical.map_or(visual.translation, |l| l.0.translation);
            if pos.x < union_min.x
                || pos.x > union_max.x
                || pos.y < union_min.y
                || pos.y > union_max.y
                || pos.z < union_min.z
                || pos.z > union_max.z
            {
                continue;
            }
            for &(volume_entity, min, max, repeats) in &volume_bounds {
                if pos.x >= min.x
                    && pos.x <= max.x
                    && pos.y >= min.y
                    && pos.y <= max.y
                    && pos.z >= min.z
                    && pos.z <= max.z
                {
                    let key = (volume_entity, actor_entity);
                    let was_active = contacts.active.contains(&key);
                    if current.insert(key) && (!was_active || repeats) {
                        runtime.push_signal(
                            volume_entity,
                            TriggerKind::OnTouch,
                            Some(actor_entity),
                        );
                    }
                }
            }
        }
    }
    // Stationary actors inside a repeating damage volume still receive periodic OnTouch.
    for &(volume, actor) in &contacts.active {
        if current.contains(&(volume, actor))
            && !moved.contains(&actor)
            && volume_bounds
                .iter()
                .any(|&(v, _, _, repeats)| v == volume && repeats)
        {
            runtime.push_signal(volume, TriggerKind::OnTouch, Some(actor));
        }
    }
    for &(volume, actor) in &contacts.active {
        if !current.contains(&(volume, actor)) {
            runtime.push_signal(volume, TriggerKind::OnUntouch, Some(actor));
        }
    }
    contacts.active.clear();
    std::mem::swap(&mut contacts.active, current);
}
