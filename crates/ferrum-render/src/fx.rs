//! Particle (`PFX`) and multi-stage spell/effect (`VFX`) components and lifecycle drivers.

use bevy_ecs::prelude::{Commands, Component, Entity, Local, Query, Res, Without};
use bevy_time::Time;
use compact_str::CompactString;
use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Attachment target for a spawned particle or visual effect.
#[derive(Clone, Debug)]
pub enum FxAnchor {
    WorldPos(Vec3),
    Entity(Entity),
    BoneSlot { entity: Entity, slot: CompactString },
}

/// Active particle emitter component driven by `ParticleFx.dat` definitions.
#[derive(Component, Clone, Debug)]
pub struct PfxEmitter {
    pub effect_name: CompactString,
    pub anchor: FxAnchor,
    pub elapsed_secs: f32,
    pub looping: bool,
    /// Optional finite emitter lifetime in seconds (non-looping PFX auto-despawns).
    pub lifetime_secs: Option<f32>,
}

impl PfxEmitter {
    /// Creates a looping or one-shot particle emitter.
    pub fn new(
        effect_name: impl Into<CompactString>,
        anchor: FxAnchor,
        looping: bool,
        lifetime_secs: Option<f32>,
    ) -> Self {
        Self {
            effect_name: effect_name.into(),
            anchor,
            elapsed_secs: 0.0,
            looping,
            lifetime_secs,
        }
    }
}

/// Canonical `VisualFx.dat` lifecycle stages for spell effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VfxStage {
    Open,
    Init,
    Invest,
    Cast,
    Collide,
    Done,
}

impl VfxStage {
    /// Numeric stable stage index matching [`VfxInstance::stage`].
    pub const fn index(self) -> u8 {
        match self {
            Self::Open => 0,
            Self::Init => 1,
            Self::Invest => 2,
            Self::Cast => 3,
            Self::Collide => 4,
            Self::Done => 5,
        }
    }

    /// Decodes a numeric stage index, clamping unknown values to [`VfxStage::Open`].
    pub const fn from_index(index: u8) -> Self {
        match index {
            0 => Self::Open,
            1 => Self::Init,
            2 => Self::Invest,
            3 => Self::Cast,
            4 => Self::Collide,
            _ => Self::Done,
        }
    }

    /// Suffix used in `VisualFx.dat` Daedalus symbol names (`<NAME>_KEY_<KEY>`).
    pub const fn key_suffix(self) -> Option<&'static str> {
        match self {
            Self::Open => Some("OPEN"),
            Self::Init => Some("INIT"),
            Self::Invest => Some("INVEST"),
            Self::Cast => Some("CAST"),
            Self::Collide => Some("COLLIDE"),
            Self::Done => None,
        }
    }
}

/// Pure parsed timing descriptor for one `VisualFx.dat` spell/effect definition.
#[derive(Clone, Debug, PartialEq)]
pub struct VfxDefinition {
    pub name: CompactString,
    pub stages: Vec<(VfxStage, f32)>,
    pub spell: bool,
    pub damage_scale: f32,
}

impl VfxDefinition {
    /// Creates a simple effect with stage durations in play order.
    pub fn new(name: impl Into<CompactString>, stages: Vec<(VfxStage, f32)>) -> Self {
        Self {
            name: name.into(),
            stages,
            spell: false,
            damage_scale: 1.0,
        }
    }

    /// Duration for `stage` in seconds, if that stage exists in this effect.
    pub fn stage_duration(&self, stage: VfxStage) -> Option<f32> {
        self.stages
            .iter()
            .find(|(s, _)| *s == stage)
            .map(|(_, d)| d.max(0.0))
    }
}

/// Event emitted while advancing an active VFX timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VfxTransition {
    pub from: VfxStage,
    pub to: VfxStage,
}

/// Active multi-stage visual effect component driven by `VisualFx.dat` definitions.
#[derive(Component, Clone, Debug)]
pub struct VfxInstance {
    pub effect_name: CompactString,
    pub caster: Entity,
    pub target: Option<Entity>,
    /// Current [`VfxStage::index`].
    pub stage: u8,
    pub elapsed_secs: f32,
    pub stage_elapsed_secs: f32,
}

impl VfxInstance {
    /// Starts a VFX instance at stage 0 (`Open`).
    pub fn new(
        effect_name: impl Into<CompactString>,
        caster: Entity,
        target: Option<Entity>,
    ) -> Self {
        Self {
            effect_name: effect_name.into(),
            caster,
            target,
            stage: 0,
            elapsed_secs: 0.0,
            stage_elapsed_secs: 0.0,
        }
    }

    /// Current decoded stage.
    pub fn current_stage(&self) -> VfxStage {
        VfxStage::from_index(self.stage)
    }

    /// Advances the VFX timeline against `definition` and returns completed stage transitions.
    pub fn advance(&mut self, dt: f32, definition: &VfxDefinition) -> Vec<VfxTransition> {
        let mut transitions = Vec::new();
        self.advance_into(dt, definition, &mut transitions);
        transitions
    }

    /// Advances the VFX timeline into a reusable transition buffer.
    pub fn advance_into(
        &mut self,
        dt: f32,
        definition: &VfxDefinition,
        transitions: &mut Vec<VfxTransition>,
    ) {
        transitions.clear();
        if dt <= 0.0 || !dt.is_finite() || self.current_stage() == VfxStage::Done {
            return;
        }
        self.elapsed_secs += dt;
        self.stage_elapsed_secs += dt;

        let next_in_definition = |from: VfxStage| -> VfxStage {
            let mut candidate = from;
            loop {
                if candidate == VfxStage::Done {
                    return VfxStage::Done;
                }
                let idx = candidate.index();
                if idx >= from.index() && definition.stage_duration(candidate).is_some() {
                    return candidate;
                }
                candidate = VfxStage::from_index(idx.saturating_add(1));
            }
        };

        let mut remaining = self.stage_elapsed_secs;
        let mut guard = 0u32;
        loop {
            guard += 1;
            if guard > 32 {
                break;
            }
            let current = self.current_stage();
            if current == VfxStage::Done {
                break;
            }
            let Some(duration) = definition.stage_duration(current) else {
                let next = next_in_definition(VfxStage::from_index(self.stage.saturating_add(1)));
                self.stage = next.index();
                self.stage_elapsed_secs = 0.0;
                if next == VfxStage::Done {
                    break;
                }
                continue;
            };
            if remaining < duration || duration <= 0.0 && remaining <= 0.0 {
                self.stage_elapsed_secs = remaining;
                break;
            }
            remaining -= duration;
            let next = next_in_definition(VfxStage::from_index(self.stage.saturating_add(1)));
            transitions.push(VfxTransition {
                from: current,
                to: next,
            });
            self.stage = next.index();
            self.stage_elapsed_secs = 0.0;
            if next == VfxStage::Done {
                break;
            }
        }
    }
}

/// Advances [`PfxEmitter`] lifetimes and despawns completed one-shot emitters.
pub fn advance_pfx_emitters(
    mut commands: Commands,
    time: Res<Time>,
    mut query: Query<(Entity, &mut PfxEmitter)>,
) {
    let dt = time.delta_secs();
    for (entity, mut emitter) in &mut query {
        emitter.elapsed_secs += dt;
        if !emitter.looping
            && emitter
                .lifetime_secs
                .is_some_and(|lifetime| emitter.elapsed_secs >= lifetime)
        {
            commands.entity(entity).despawn();
        }
    }
}

/// Marks a VFX component whose completed stage timeline was already reported.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VfxCompleted;

/// Advances active [`VfxInstance`] components using built-in fallback stage durations.
pub fn advance_vfx_instances(
    mut commands: Commands,
    time: Res<Time>,
    mut query: Query<(Entity, &mut VfxInstance), Without<VfxCompleted>>,
    mut transitions: Local<Vec<VfxTransition>>,
) {
    let dt = time.delta_secs();
    for (entity, mut vfx) in &mut query {
        let definition = fallback_vfx_definition(&vfx.effect_name);
        vfx.advance_into(dt, &definition, &mut transitions);
        if transitions.iter().any(|t| t.to == VfxStage::Done) {
            commands.entity(entity).insert(VfxCompleted);
        }
    }
}

/// Deterministic fallback stage timeline when `VisualFx.dat` is unavailable.
pub fn fallback_vfx_definition(name: &str) -> VfxDefinition {
    let upper = name.to_ascii_uppercase();
    let spell = upper.contains("SPELL") || upper.starts_with("FX_SPELL");
    VfxDefinition {
        name: CompactString::from(name),
        stages: vec![
            (VfxStage::Open, 0.05),
            (VfxStage::Invest, 0.30),
            (VfxStage::Cast, 0.15),
            (VfxStage::Collide, 0.25),
            (VfxStage::Done, 0.0),
        ],
        spell,
        damage_scale: 1.0,
    }
}
