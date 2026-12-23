//! First-class Bevy 0.20 ECS relationships modeling entity ownership and containment.

use bevy_ecs::prelude::{Component, Entity, ReflectComponent};
use bevy_reflect::Reflect;

use crate::ids::EquipSlot;

/// Item -> Owner (Actor or Container entity).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
#[relationship(relationship_target = Inventory)]
pub struct InventoryOf(#[entities] pub Entity);

/// Reverse index of all items currently stored inside an Actor or Container.
#[derive(Component, Reflect, Default, Debug)]
#[reflect(Component)]
#[relationship_target(relationship = InventoryOf)]
pub struct Inventory(Vec<Entity>);

/// Item -> Wearer (Actor currently equipping this item in a slot).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
#[relationship(relationship_target = Equipment)]
pub struct EquippedBy {
    #[relationship]
    #[entities]
    pub wearer: Entity,
    pub slot: EquipSlot,
}

/// Reverse index of all items currently equipped by an Actor.
#[derive(Component, Reflect, Default, Debug)]
#[reflect(Component)]
#[relationship_target(relationship = EquippedBy)]
pub struct Equipment(Vec<Entity>);

/// Actor -> Target currently focused (combat, dialogue, or interaction).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[relationship(relationship_target = FocusedBy)]
pub struct FocusedOn(pub Entity);

/// Reverse index of actors currently focusing this entity.
#[derive(Component, Default, Debug)]
#[relationship_target(relationship = FocusedOn)]
pub struct FocusedBy(Vec<Entity>);

/// Actor -> Interactive object currently in use (chest, bed, bench, ladder, anvil).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
#[relationship(relationship_target = OccupiedBy)]
pub struct Occupying(#[entities] pub Entity);

/// Reverse index of actors currently occupying this interactive object.
#[derive(Component, Reflect, Default, Debug)]
#[reflect(Component)]
#[relationship_target(relationship = Occupying)]
pub struct OccupiedBy(Vec<Entity>);

/// Entity -> BSP sector entity currently containing it.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[relationship(relationship_target = SectorOccupants)]
pub struct InSector(pub Entity);

/// Reverse index of entities currently located within a BSP sector.
#[derive(Component, Default, Debug)]
#[relationship_target(relationship = InSector)]
pub struct SectorOccupants(Vec<Entity>);
