//! Thin Bevy ECS systems wiring [`step_motor`], actor ellipsoid separation, swept
//! projectiles, and `Update` visual transform interpolation to `SimSet::Kinematics`
//! and `VisualSet::Interpolate`.

use std::collections::HashSet;

use bevy_ecs::change_detection::DetectChanges;
use bevy_ecs::prelude::{
    Added, Changed, Commands, Entity, Local, Or, Query, RemovedComponents, Res, ResMut, With,
    Without,
};
use bevy_time::{Fixed, Time};
use bevy_transform::components::Transform;
use ferrum_core::{
    Actor, ActorIntent, CollisionImpact, LandingImpact, LogicalTransform, PrevTransform,
    RootMotionDelta,
};
use glam::{EulerRot, Quat, Vec3};

use crate::collision::CollisionWorld;
use crate::ellipsoid::{ActorEllipsoid, resolve_actor_overlaps_unified};
use crate::layers::CollisionMask;
use crate::motor::{KinematicBody, MotorEvent, MotorState, MotorTuning, step_motor_excluding};
use crate::projectile::{Projectile, step_projectile};

/// Advances all kinematic character controllers in `FixedUpdate` (`SimSet::Kinematics`),
/// updates `CollisionWorld`'s actor broadphase, resolves actor-vs-actor ellipsoid overlaps,
/// and triggers [`LandingImpact`] observers.
#[allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::implicit_hasher
)]
pub fn step_kinematic_motors(
    mut commands: Commands,
    time: Res<Time<Fixed>>,
    mut collision_world: ResMut<CollisionWorld>,
    mut query: Query<(
        Entity,
        &mut LogicalTransform,
        &mut PrevTransform,
        &mut KinematicBody,
        &ActorIntent,
        &mut RootMotionDelta,
        Option<&MotorTuning>,
    )>,
    mut actor_ellipsoids: Local<Vec<(Entity, ActorEllipsoid)>>,
    mut static_ellipsoids: Local<Vec<(Entity, ActorEllipsoid)>>,
    mut kinematic_entities: Local<HashSet<Entity>>,
    mut seen_static: Local<HashSet<Entity>>,
    mut pushouts: Local<Vec<(Entity, Vec3)>>,
    mut dirty_colliders: Local<HashSet<Entity>>,
) {
    let dt = time.delta_secs();
    if dt <= 0.0 {
        return;
    }

    actor_ellipsoids.clear();
    kinematic_entities.clear();
    dirty_colliders.clear();

    for (entity, mut logical, mut prev, mut body, intent, mut root_delta, tuning) in &mut query {
        prev.0 = logical.0;
        let newly_changed = logical.is_changed() || body.is_changed();

        let stationary_grounded = body.state == MotorState::Grounded
            && intent.move_dir.length_squared() < 1e-6
            && !intent.jump
            && intent.dive_delta.abs() < 0.01
            && body.velocity.length_squared() < 1e-6
            && root_delta.0.length_squared() < 1e-6;
        if stationary_grounded {
            // Sleeper stationary grounded actors skip expensive water/ground raycasts and
            // capsule sweeps, while still allowing scripted facing changes.
            if intent.turn_rate.abs() > 1e-6 || intent.desired_yaw.is_some() {
                body.facing_yaw += intent.turn_rate * dt;
                if let Some(target_yaw) = intent.desired_yaw {
                    let diff = (target_yaw - body.facing_yaw + std::f32::consts::PI)
                        .rem_euclid(std::f32::consts::TAU)
                        - std::f32::consts::PI;
                    let max_step = 6.0 * dt;
                    body.facing_yaw += diff.clamp(-max_step, max_step);
                }
                logical.0.rotation = Quat::from_rotation_y(body.facing_yaw);
                dirty_colliders.insert(entity);
            }
            if newly_changed {
                dirty_colliders.insert(entity);
            }
            let ellipsoid = ActorEllipsoid {
                center: logical.0.translation + Vec3::Y * (body.height * 0.5),
                half_extents: Vec3::new(
                    body.capsule_radius,
                    body.height * 0.5,
                    body.capsule_radius,
                ),
                yaw: body.facing_yaw,
            };
            kinematic_entities.insert(entity);
            actor_ellipsoids.push((entity, ellipsoid));
            continue;
        }
        dirty_colliders.insert(entity);

        let tuning = tuning.copied().unwrap_or_default();
        let outcome = step_motor_excluding(
            logical.0.translation,
            &mut body,
            *intent,
            root_delta.0,
            tuning,
            &collision_world,
            dt,
            Some(entity),
        );
        root_delta.0 = Vec3::ZERO;

        logical.0.translation = outcome.new_position;
        logical.0.rotation = Quat::from_rotation_y(body.facing_yaw);

        for ev in outcome.events {
            if let MotorEvent::Landed {
                fall_height,
                material,
            } = ev
            {
                commands.trigger(LandingImpact {
                    entity,
                    fall_height,
                    material,
                });
            }
        }

        let ellipsoid = ActorEllipsoid {
            center: outcome.new_position + Vec3::Y * (body.height * 0.5),
            half_extents: Vec3::new(body.capsule_radius, body.height * 0.5, body.capsule_radius),
            yaw: body.facing_yaw,
        };
        kinematic_entities.insert(entity);
        actor_ellipsoids.push((entity, ellipsoid));
    }

    // Resolve overlaps using only static actors near moving kinematic actors from the BVH.
    static_ellipsoids.clear();
    seen_static.clear();
    for (_, ellipsoid) in &*actor_ellipsoids {
        let neighbors_start = static_ellipsoids.len();
        collision_world.overlap_actor_ellipsoids(
            ellipsoid.center,
            ellipsoid.half_extents.x.max(ellipsoid.half_extents.z) + 2.5,
            &mut static_ellipsoids,
        );
        let mut kept = Vec::new();
        for entry in static_ellipsoids.drain(neighbors_start..) {
            if !kinematic_entities.contains(&entry.0) && seen_static.insert(entry.0) {
                kept.push(entry);
            }
        }
        static_ellipsoids.extend(kept);
    }
    pushouts.clear();
    resolve_actor_overlaps_unified(&actor_ellipsoids, &static_ellipsoids, &mut pushouts);
    for &(entity, delta) in &*pushouts {
        if let Ok((_, mut logical, _, body, _, _, _)) = query.get_mut(entity) {
            // Climbing actors hold fixed rung positions; passing NPC pushout must not shove them.
            if matches!(body.state, MotorState::Ladder | MotorState::ClimbUp) {
                continue;
            }
            // Never let actor separation shove an actor through walls or world props.
            let center = body.capsule_center(logical.0.translation);
            let blocked = collision_world
                .cast_capsule_excluding(
                    center,
                    body.capsule_radius,
                    body.capsule_half_segment,
                    delta,
                    CollisionMask::SOLID,
                    Some(entity),
                )
                .is_some();
            if !blocked {
                logical.0.translation += delta;
                dirty_colliders.insert(entity);
            }
        }
    }

    // Sync updated actor colliders into CollisionWorld for subsequent queries & projectiles.
    for &entity in &*dirty_colliders {
        let Ok((_, logical, _, body, _, _, _)) = query.get(entity) else {
            continue;
        };
        let ellipsoid = ActorEllipsoid {
            center: logical.0.translation + Vec3::Y * (body.height * 0.5),
            half_extents: Vec3::new(body.capsule_radius, body.height * 0.5, body.capsule_radius),
            yaw: body.facing_yaw,
        };
        collision_world.upsert_actor(
            entity,
            body.capsule_center(logical.0.translation),
            body.capsule_radius,
            body.capsule_half_segment,
            ellipsoid,
        );
    }
}

/// Keeps lightweight actor colliders registered for non-kinematic actors (NPCs and monsters)
/// so they block motor movement, camera/world queries, and weapon arcs.
pub fn sync_static_actor_colliders(
    mut collision_world: ResMut<CollisionWorld>,
    query: Query<
        (Entity, &Transform),
        (
            With<Actor>,
            Without<KinematicBody>,
            Or<(Added<Actor>, Changed<Transform>)>,
        ),
    >,
    mut removed: RemovedComponents<Actor>,
) {
    for entity in removed.read() {
        collision_world.remove_actor(entity);
    }
    for (entity, transform) in &query {
        let body = KinematicBody::humanoid();
        let (yaw, _, _) = transform.rotation.to_euler(EulerRot::YXZ);
        let ellipsoid = ActorEllipsoid {
            center: transform.translation + Vec3::Y * (body.height * 0.5),
            half_extents: Vec3::new(body.capsule_radius, body.height * 0.5, body.capsule_radius),
            yaw,
        };
        collision_world.upsert_actor(
            entity,
            body.capsule_center(transform.translation),
            body.capsule_radius,
            body.capsule_half_segment,
            ellipsoid,
        );
    }
}

/// Advances swept projectiles in `FixedUpdate` (`SimSet::Kinematics`) and triggers
/// [`CollisionImpact`] on hit.
pub fn step_projectiles(
    mut commands: Commands,
    time: Res<Time<Fixed>>,
    collision_world: Res<CollisionWorld>,
    mut query: Query<(
        Entity,
        &mut LogicalTransform,
        &mut PrevTransform,
        &mut Projectile,
    )>,
) {
    let dt = time.delta_secs();
    if dt <= 0.0 {
        return;
    }

    for (entity, mut logical, mut prev, mut proj) in &mut query {
        prev.0 = logical.0;
        let mut pos = logical.0.translation;
        if let Some(hit) = step_projectile(&mut pos, &mut proj, &collision_world, dt) {
            logical.0.translation = pos;
            commands.trigger(CollisionImpact {
                entity,
                hit_entity: hit.entity,
                point: hit.point,
                normal: hit.normal,
                material: hit.material,
            });
            commands.entity(entity).despawn();
        } else {
            logical.0.translation = pos;
            if proj.lifetime_secs <= 0.0 {
                commands.entity(entity).despawn();
            }
        }
    }
}

/// Smoothly interpolates visual [`Transform`] between [`PrevTransform`] and [`LogicalTransform`]
/// using `Time<Fixed>::overstep_fraction()` during `Update` (`VisualSet::Interpolate`).
pub fn interpolate_kinematic_transforms(
    fixed_time: Res<Time<Fixed>>,
    mut query: Query<(&PrevTransform, &LogicalTransform, &mut Transform)>,
) {
    let alpha = fixed_time.overstep_fraction().clamp(0.0, 1.0);
    for (prev, logical, mut visual) in &mut query {
        let translation = prev.0.translation.lerp(logical.0.translation, alpha);
        let rotation = prev.0.rotation.slerp(logical.0.rotation, alpha);
        let scale = prev.0.scale.lerp(logical.0.scale, alpha);
        // Avoid dirtying `Transform` (and all derived change detection) when settled.
        if visual.translation != translation {
            visual.translation = translation;
        }
        if visual.rotation != rotation {
            visual.rotation = rotation;
        }
        if visual.scale != scale {
            visual.scale = scale;
        }
    }
}
