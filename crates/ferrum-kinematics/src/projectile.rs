//! Continuous swept projectile integration (arrows, bolts, spell projectiles).

use bevy_ecs::prelude::{Component, Entity};
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::collision::{CollisionWorld, RayHit};
use crate::layers::CollisionMask;

/// High-level projectile trajectory category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProjectileKind {
    Arrow,
    Bolt,
    Spell,
}

/// Active swept projectile entity.
#[derive(Component, Clone, Copy, Debug)]
pub struct Projectile {
    pub owner: Entity,
    pub kind: ProjectileKind,
    pub velocity: Vec3,
    pub gravity: f32,
    pub lifetime_secs: f32,
}

/// Advances a projectile along its ballistic step and tests continuous swept collision.
///
/// Uses a continuous ray cast over the exact frame displacement so high-speed projectiles
/// never tunnel through thin walls, doors, or actors.
pub fn step_projectile(
    position: &mut Vec3,
    projectile: &mut Projectile,
    world: &CollisionWorld,
    dt: f32,
) -> Option<RayHit> {
    if dt <= 0.0 || !dt.is_finite() {
        return None;
    }

    projectile.lifetime_secs = (projectile.lifetime_secs - dt).max(0.0);

    // Semi-implicit ballistic step (midpoint displacement for exact parabolic arc).
    let prev_vel = projectile.velocity;
    projectile.velocity.y -= projectile.gravity * dt;
    let avg_vel = (prev_vel + projectile.velocity) * 0.5;
    let delta = avg_vel * dt;
    let dist = delta.length();
    if dist <= 1e-6 {
        return None;
    }

    let dir = delta / dist;
    let mask = CollisionMask::SOLID | CollisionMask::ACTOR;
    if let Some(hit) = world.raycast_excluding(*position, dir, dist, mask, Some(projectile.owner)) {
        *position = hit.point;
        projectile.velocity = Vec3::ZERO;
        return Some(hit);
    }

    *position += delta;
    None
}
