//! Non-reentrant event queue bridging ECS observers and UI actions into `SimSet::ScriptTick`.

use bevy_ecs::prelude::Resource;
use compact_str::CompactString;
use ferrum_core::{MaterialGroup, SectorId};
use ferrum_ui::{UiAction, UiPanel};
use ferrum_vm::InstanceId;
use glam::Vec3;

/// High-level hero input actions routed from the game shell to Luau gameplay policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeroAction {
    Interact,
    Attack,
    ToggleWeapon,
    LockpickLeft,
    LockpickRight,
    LockpickUp,
    LockpickCancel,
    TogglePanel(UiPanel),
}

/// Domain event queued by ECS observers and drained deterministically in `SimSet::ScriptTick`.
#[derive(Clone, Debug)]
pub enum ScriptEvent {
    Ui(UiAction),
    Damage {
        victim: InstanceId,
        attacker: Option<InstanceId>,
        amount: f32,
    },
    InputAction {
        action: HeroAction,
        actor: Option<InstanceId>,
    },
    AnimTag {
        actor: InstanceId,
        kind: CompactString,
        frame: u32,
    },
    ProjectileHit {
        owner: Option<InstanceId>,
        target: Option<InstanceId>,
        pos: Vec3,
        normal: Vec3,
        material: MaterialGroup,
    },
    SectorChanged {
        actor: InstanceId,
        from: Option<SectorId>,
        to: Option<SectorId>,
    },
    TriggerScript {
        fn_name: CompactString,
        sender: Option<InstanceId>,
        target: Option<InstanceId>,
    },
    LandingImpact {
        actor: InstanceId,
        fall_height: f32,
        material: MaterialGroup,
    },
}

/// Deterministic FIFO queue drained at the start of `SimSet::ScriptTick`.
#[derive(Resource, Debug, Default)]
pub struct ScriptEventQueue {
    events: Vec<ScriptEvent>,
}

impl ScriptEventQueue {
    pub fn push(&mut self, event: ScriptEvent) {
        self.events.push(event);
    }

    pub fn drain(&mut self) -> std::vec::Drain<'_, ScriptEvent> {
        self.events.drain(..)
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}
