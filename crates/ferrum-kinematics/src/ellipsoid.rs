//! Oriented actor-vs-actor ellipsoid narrowphase and X-sorted broadphase separation.

use bevy_ecs::prelude::Entity;
use glam::Vec3;

/// Horizontal-yaw-oriented ellipsoid representing an actor's body volume for actor-vs-actor pushout.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ActorEllipsoid {
    pub center: Vec3,
    pub half_extents: Vec3,
    pub yaw: f32,
}

impl ActorEllipsoid {
    /// Maximum horizontal extent on X/Z for conservative broadphase bounds.
    #[inline]
    pub fn max_xz_radius(self) -> f32 {
        self.half_extents.x.max(self.half_extents.z).max(0.0)
    }

    /// Computes the directional horizontal support radius along unit XZ direction `dir_xz`
    /// in the ellipsoid's yaw-rotated frame: `||R(-yaw) * dir_xz ⊙ half_extents||`.
    #[inline]
    fn directional_radius_xz(self, dir_x: f32, dir_z: f32) -> f32 {
        let (sin_y, cos_y) = self.yaw.sin_cos();
        // Rotate by -yaw around +Y (right-handed):
        // x' =  cos(yaw) * x - sin(yaw) * z
        // z' =  sin(yaw) * x + cos(yaw) * z
        let local_x = cos_y * dir_x - sin_y * dir_z;
        let local_z = sin_y * dir_x + cos_y * dir_z;
        let sx = local_x * self.half_extents.x;
        let sz = local_z * self.half_extents.z;
        sx.hypot(sz)
    }
}

/// Computes minimal horizontal separation displacement pushing `a` out of `b`, if overlapping.
///
/// Uses vertical interval overlap rejection followed by oriented directional radii:
/// `r_A = ||R(-yaw_A) * d_hat ⊙ e_A||`, `r_B = ||R(-yaw_B) * (-d_hat) ⊙ e_B||`.
pub fn resolve_actor_overlap(a: ActorEllipsoid, b: ActorEllipsoid) -> Option<Vec3> {
    if a.half_extents.x <= 0.0
        || a.half_extents.y <= 0.0
        || a.half_extents.z <= 0.0
        || b.half_extents.x <= 0.0
        || b.half_extents.y <= 0.0
        || b.half_extents.z <= 0.0
    {
        return None;
    }

    // Vertical interval rejection.
    let dy = (a.center.y - b.center.y).abs();
    if dy >= a.half_extents.y + b.half_extents.y {
        return None;
    }

    let dx = a.center.x - b.center.x;
    let dz = a.center.z - b.center.z;
    let dist_sq = dx * dx + dz * dz;

    let max_sum = a.max_xz_radius() + b.max_xz_radius();
    if dist_sq >= max_sum * max_sum {
        return None;
    }

    let (dir_x, dir_z, dist) = if dist_sq > 1e-10 {
        let d = dist_sq.sqrt();
        (dx / d, dz / d, d)
    } else {
        // Coincident centers: push deterministically along +X.
        (1.0, 0.0, 0.0)
    };

    let r_a = a.directional_radius_xz(dir_x, dir_z);
    let r_b = b.directional_radius_xz(-dir_x, -dir_z);
    let min_dist = r_a + r_b;

    if dist < min_dist {
        let penetration = min_dist - dist;
        Some(Vec3::new(dir_x * penetration, 0.0, dir_z * penetration))
    } else {
        None
    }
}

/// Unified sweep-and-prune broadphase across kinematic and static actors.
///
/// Kinematic-vs-kinematic pairs split separation `0.5 / -0.5`; kinematic-vs-static pairs
/// apply the full pushout to the kinematic actor; static-vs-static pairs are ignored.
pub fn resolve_actor_overlaps_unified(
    kinematic: &[(Entity, ActorEllipsoid)],
    static_actors: &[(Entity, ActorEllipsoid)],
    out: &mut Vec<(Entity, Vec3)>,
) {
    out.clear();
    if kinematic.is_empty() || kinematic.len() + static_actors.len() < 2 {
        return;
    }
    let total = kinematic.len() + static_actors.len();
    // (entity, ellipsoid, is_kinematic)
    let mut entries: Vec<(Entity, ActorEllipsoid, bool)> = Vec::with_capacity(total);
    entries.extend(kinematic.iter().map(|&(e, ell)| (e, ell, true)));
    entries.extend(static_actors.iter().map(|&(e, ell)| (e, ell, false)));

    let mut sorted: Vec<(usize, f32, f32)> = entries
        .iter()
        .enumerate()
        .map(|(i, (_, e, _))| {
            let r = e.max_xz_radius();
            (i, e.center.x - r, e.center.x + r)
        })
        .collect();
    sorted.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));

    let mut deltas = vec![Vec3::ZERO; entries.len()];
    for i in 0..sorted.len() {
        let (idx_a, _min_x_a, max_x_a) = sorted[i];
        let (_, ell_a, kin_a) = entries[idx_a];
        for &(idx_b, min_x_b, _max_x_b) in &sorted[i + 1..] {
            if min_x_b > max_x_a {
                break;
            }
            let (_, ell_b, kin_b) = entries[idx_b];
            if !kin_a && !kin_b {
                continue;
            }
            if let Some(push_a) = resolve_actor_overlap(ell_a, ell_b) {
                if kin_a && kin_b {
                    deltas[idx_a] += push_a * 0.5;
                    deltas[idx_b] -= push_a * 0.5;
                } else if kin_a {
                    deltas[idx_a] += push_a;
                } else {
                    deltas[idx_b] -= push_a;
                }
            }
        }
    }

    for (idx, delta) in deltas.into_iter().enumerate() {
        if entries[idx].2 && delta.length_squared() > 1e-10 {
            out.push((entries[idx].0, delta));
        }
    }
}

/// Runs an X-sorted sweep-and-prune broadphase over all kinematic actors.
pub fn resolve_actor_overlaps_broadphase(
    actors: &[(Entity, ActorEllipsoid)],
    out: &mut Vec<(Entity, Vec3)>,
) {
    resolve_actor_overlaps_unified(actors, &[], out);
}
