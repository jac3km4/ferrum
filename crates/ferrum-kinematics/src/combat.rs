//! Bone weapon-arc hit queries.

use bevy_ecs::prelude::Entity;
use glam::Vec3;

use crate::collision::CollisionWorld;
use crate::layers::CollisionMask;

/// Volumetric forward weapon swing arc used for melee hit collection.
#[derive(Clone, Debug, PartialEq)]
pub struct WeaponArc {
    /// Attack origin in world meters (typically the attacker's chest).
    pub origin: Vec3,
    /// Horizontal facing direction of the swing.
    pub forward: Vec3,
    /// Maximum reach from origin in meters.
    pub range: f32,
    /// Full horizontal cone angle in degrees (e.g. `90.0` = 45° either side).
    pub arc_degrees: f32,
    /// Maximum vertical delta between origin and victim collider center.
    pub vertical_tolerance: f32,
    /// Attacker entity excluded from hit collection.
    pub exclude: Option<Entity>,
}

impl WeaponArc {
    /// Builds a standard horizontal chest-height weapon arc.
    pub fn new(origin: Vec3, forward: Vec3, range: f32, arc_degrees: f32) -> Self {
        Self {
            origin,
            forward,
            range,
            arc_degrees,
            vertical_tolerance: 2.0,
            exclude: None,
        }
    }
}

/// Single actor intersected by a [`WeaponArc`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeaponArcHit {
    pub entity: Entity,
    pub distance: f32,
    pub angle_degrees: f32,
    pub center: Vec3,
}

/// Collects all actors inside `arc`, sorted nearest-first with deterministic entity tie-breaks.
pub fn query_weapon_arc(world: &CollisionWorld, arc: &WeaponArc, out: &mut Vec<WeaponArcHit>) {
    out.clear();
    if arc.range <= 0.0 || !arc.range.is_finite() || arc.arc_degrees <= 0.0 {
        return;
    }

    let mut forward = Vec3::new(arc.forward.x, 0.0, arc.forward.z);
    let fwd_len = forward.length();
    if fwd_len <= 1e-6 {
        return;
    }
    forward /= fwd_len;

    let half_angle_cos = (arc.arc_degrees.clamp(0.0, 360.0) * 0.5).to_radians().cos();
    let mut candidates = Vec::new();
    world.overlap_sphere(arc.origin, arc.range, CollisionMask::ACTOR, &mut candidates);

    for entity in candidates {
        if arc.exclude == Some(entity) {
            continue;
        }
        let Some(center) = world.actor_center(entity) else {
            continue;
        };
        let to = center - arc.origin;
        if to.y.abs() > arc.vertical_tolerance {
            continue;
        }
        let horizontal = Vec3::new(to.x, 0.0, to.z);
        let distance = horizontal.length();
        if distance > arc.range {
            continue;
        }
        let (angle_degrees, dot) = if distance <= 1e-4 {
            (0.0, 1.0)
        } else {
            let dot = horizontal.dot(forward) / distance;
            (dot.clamp(-1.0, 1.0).acos().to_degrees(), dot)
        };
        if dot + 1e-5 < half_angle_cos {
            continue;
        }
        out.push(WeaponArcHit {
            entity,
            distance,
            angle_degrees,
            center,
        });
    }

    out.sort_by(|a, b| {
        a.distance
            .total_cmp(&b.distance)
            .then_with(|| a.entity.to_bits().cmp(&b.entity.to_bits()))
    });
}
