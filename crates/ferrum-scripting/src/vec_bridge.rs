//! Zero-allocation value conversion helpers between Rust/Bevy types and Luau values.

use bevy_ecs::prelude::Entity;
use ferrum_vm::InstanceId;
use glam::Vec3;

/// Largest integer exactly representable by a Luau `number` (`2^53 - 1`).
const MAX_SAFE_HANDLE: u64 = (1_u64 << 53) - 1;

/// Encodes packed handle bits into a lossless Luau number.
///
/// `InstanceId` uses a 53-bit-safe `index:28 | generation:24` layout, so no global interning
/// table or `HandleOverflow` state is required.
#[must_use]
pub fn handle_bits_to_luau(bits: u64) -> f64 {
    (bits & MAX_SAFE_HANDLE) as f64
}

/// Decodes a Luau number produced by [`handle_bits_to_luau`] back into packed handle bits.
#[must_use]
pub fn luau_to_handle_bits(number: f64) -> u64 {
    if !number.is_finite() || number <= 0.0 {
        0
    } else {
        number as u64
    }
}

/// Converts a world-space [`Vec3`] to a stack-allocated Luau `vector`.
#[inline]
pub fn vec3_to_luau(v: Vec3) -> mlua::Vector {
    mlua::Vector::new(v.x, v.y, v.z)
}

/// Converts a Luau `vector` into a world-space [`Vec3`].
#[inline]
pub fn luau_to_vec3(v: mlua::Vector) -> Vec3 {
    Vec3::new(v.x(), v.y(), v.z())
}

/// Packs an ECS [`Entity`] into a lossless `u64` handle for script transport.
#[inline]
pub fn pack_entity(entity: Entity) -> u64 {
    entity.to_bits()
}

/// Unpacks an ECS [`Entity`] handle created by [`pack_entity`].
#[inline]
pub fn unpack_entity(bits: u64) -> Option<Entity> {
    Entity::try_from_bits(bits)
}

/// Converts packed [`InstanceId`] bits into opaque ECS [`Entity`] transport bits.
///
/// Bevy reserves raw entity index 0 as invalid, while the VM arena starts at index 0.
/// Shifting the index by one keeps the conversion lossless and panic-free.
#[inline]
pub const fn entity_bits_from_instance(bits: u64) -> u64 {
    let index = (bits as u32).wrapping_add(1) as u64;
    index | (bits & 0xFFFF_FFFF_0000_0000)
}

/// Converts opaque ECS [`Entity`] transport bits back into packed [`InstanceId`] bits.
#[inline]
pub const fn instance_bits_from_entity_bits(bits: u64) -> u64 {
    let index = (bits as u32).wrapping_sub(1) as u64;
    index | (bits & 0xFFFF_FFFF_0000_0000)
}

/// Converts packed [`InstanceId`] bits into an ECS [`Entity`] transport handle.
#[inline]
pub fn entity_from_instance_bits(bits: u64) -> Entity {
    Entity::from_bits(entity_bits_from_instance(bits))
}

/// Packs a generational Daedalus [`InstanceId`] into `u64`.
#[inline]
pub const fn pack_instance(id: InstanceId) -> u64 {
    id.to_bits()
}

/// Unpacks a generational Daedalus [`InstanceId`].
#[inline]
pub const fn unpack_instance(bits: u64) -> InstanceId {
    InstanceId::from_bits(bits)
}

/// Packs [`InstanceId`] directly into a lossless 53-bit-safe Luau number handle.
#[inline]
pub fn pack_instance_luau(id: InstanceId) -> f64 {
    handle_bits_to_luau(pack_instance(id))
}

/// Unpacks a Lua numeric handle back into an [`InstanceId`].
#[inline]
pub fn unpack_instance_luau(number: f64) -> InstanceId {
    unpack_instance(luau_to_handle_bits(number))
}

/// Packs an ECS [`Entity`] directly into a lossless 53-bit-safe Luau number handle.
#[inline]
pub fn pack_entity_luau(entity: Entity) -> f64 {
    handle_bits_to_luau(pack_entity(entity))
}

/// Unpacks a Lua numeric handle back into an ECS [`Entity`].
#[inline]
pub fn unpack_entity_luau(number: f64) -> Option<Entity> {
    unpack_entity(luau_to_handle_bits(number))
}
