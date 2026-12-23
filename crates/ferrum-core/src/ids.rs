//! Strongly typed domain identifiers and compact value enums shared across Ferrum.

use bevy_reflect::{
    Reflect, ReflectDeserialize, ReflectSerialize, impl_reflect_opaque, prelude::ReflectDefault,
};
use bitflags::bitflags;
use serde::{Deserialize, Serialize};

/// Target data format / game generation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize)]
pub enum GameVersion {
    /// Classic release format (e.g. BSP `0x0209_0000`, 16-bit mesh indices).
    #[default]
    Gothic1,
    /// Expansion / sequel format (e.g. BSP `0x0409_0000`, 32-bit mesh indices).
    Gothic2,
}

/// Compact index identifying a BSP room/portal sector within the active world.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize)]
pub struct SectorId(pub u32);

/// Compact index identifying a node in the world's `WayNet` graph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize)]
pub struct WaypointId(pub u32);

/// Compact index identifying a `FreePoint` slot in the active world.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize)]
pub struct FreePointId(pub u32);

/// Compact index identifying a bone inside a `SkeletonAsset`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize)]
pub struct BoneIndex(pub u16);

/// Physical surface material category used for footsteps, combat sparks, and PBR defaults.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize)]
#[repr(u8)]
pub enum MaterialGroup {
    #[default]
    Undefined = 0,
    Metal = 1,
    Stone = 2,
    Wood = 3,
    Earth = 4,
    Water = 5,
    Snow = 6,
}

/// Equipment slot worn by an actor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Reflect, Serialize, Deserialize)]
pub enum EquipSlot {
    #[default]
    Armor,
    MeleeWeapon,
    RangedWeapon,
    Shield,
    RingLeft,
    RingRight,
    Amulet,
    Belt,
    Spell(u8),
}

bitflags! {
    /// Core spatial/behavioral flags for world objects.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub struct ObjectFlags: u32 {
        const SHOW_VISUAL        = 1 << 0;
        const COLLIDE_STATIC     = 1 << 1;
        const COLLIDE_DYNAMIC    = 1 << 2;
        const STATIC_OBJECT      = 1 << 3;
        const IGNORED_BY_TRACE   = 1 << 4;
        const TRANSIENT          = 1 << 5;
    }
}

impl_reflect_opaque!((in ferrum_core) crate::ids::ObjectFlags(
    Clone,
    Debug,
    Default,
    PartialEq,
    Hash,
    Serialize,
    Deserialize
));
