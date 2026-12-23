//! Pure 10-state kinematic character controller (`KinematicMotor`).
//!
//! Completely decoupled from Bevy ECS: [`step_motor`] operates on plain structs and
//! [`CollisionWorld`], making every locomotion state deterministically unit-testable.

use bevy_ecs::prelude::{Component, Entity};
use ferrum_core::{ActorIntent, MaterialGroup, SectorId};
use glam::Vec3;
use smallvec::SmallVec;

use crate::collision::{CollisionWorld, RayHit};
use crate::layers::CollisionMask;

/// Standard gravity acceleration in m/s².
pub const GRAVITY: f32 = 9.81;

/// Default horizontal walk speed in m/s when no root-motion delta is supplied.
const WALK_SPEED: f32 = 4.2;
/// Default sprint speed in m/s when `intent.sprint` is held.
const SPRINT_SPEED: f32 = 6.5;
/// Default sneak speed in m/s when `intent.sneak` is held.
const SNEAK_SPEED: f32 = 2.0;
/// Wading speed multiplier.
const WADE_SPEED_FACTOR: f32 = 0.72;
/// Swimming horizontal speed in m/s.
const SWIM_SPEED: f32 = 3.2;
/// Diving 3D speed in m/s.
const DIVE_SPEED: f32 = 2.8;
/// Vertical climb speed during `ClimbUp` in m/s.
const CLIMB_VERTICAL_SPEED: f32 = 3.5;
/// Horizontal pull-over speed during `ClimbUp` in m/s.
const CLIMB_HORIZONTAL_SPEED: f32 = 3.0;
/// Forward horizontal probe distance for 4-tier ledge detection (meters).
const LEDGE_PROBE_DIST: f32 = 0.55;
/// Standard jump apex height in meters when no climbable ledge is ahead.
const STANDARD_JUMP_HEIGHT: f32 = 1.15;
/// Water surface probe height above the actor's feet (meters).
const WATER_PROBE_MAX_HEIGHT: f32 = 32.0;
/// Hysteresis below `water_depth_chest` before swimming hands off to wading/grounded.
const WATER_EXIT_HYSTERESIS: f32 = 0.15;
/// Spatial skin margin subtracted from sweep TOI to prevent grazing penetration.
const SKIN_METERS: f32 = 0.02;

/// All 11 locomotion states modeled by the kinematic character controller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MotorState {
    #[default]
    Grounded,
    InAir,
    Falling,
    Sliding,
    Jumping,
    JumpUp,
    ClimbUp,
    Ladder,
    Wading,
    Swimming,
    Diving,
}

/// Active ladder geometry attachment for a climbing actor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LadderAttach {
    pub entity: Entity,
    /// Optional collision collider entity to ignore while climbing this ladder.
    pub collider: Option<Entity>,
    pub anchor_xz: Vec3,
    pub bottom_y: f32,
    pub top_y: f32,
    pub facing_yaw: f32,
}

impl LadderAttach {
    /// Unit horizontal direction the actor faces while climbing.
    #[inline]
    pub fn forward_xz(self) -> Vec3 {
        Vec3::new(-self.facing_yaw.sin(), 0.0, -self.facing_yaw.cos())
    }

    /// World-space foot position held on the ladder rungs for a given vertical height.
    #[inline]
    pub fn rung_position(self, y: f32) -> Vec3 {
        let anchor = Vec3::new(self.anchor_xz.x, 0.0, self.anchor_xz.z);
        anchor - self.forward_xz() * 0.42 + Vec3::Y * y.clamp(self.bottom_y, self.top_y)
    }
}

/// Positions `body` onto `ladder`, facing it, and returns the new foot position.
pub fn enter_ladder(body: &mut KinematicBody, ladder: LadderAttach, current_pos: Vec3) -> Vec3 {
    body.state = MotorState::Ladder;
    body.ladder = Some(ladder);
    body.velocity = Vec3::ZERO;
    body.facing_yaw = ladder.facing_yaw;
    body.climb_target = None;
    body.climb_tier = None;
    ladder.rung_position(current_pos.y)
}

/// Detaches `body` from its ladder, snapping onto a nearby floor when possible.
pub fn dismount_ladder(pos: Vec3, body: &mut KinematicBody, world: &CollisionWorld) -> Vec3 {
    dismount_ladder_status(pos, body, world).0
}

/// Like [`dismount_ladder`] but also reports whether the actor actually left the ladder.
pub fn dismount_ladder_status(
    pos: Vec3,
    body: &mut KinematicBody,
    world: &CollisionWorld,
) -> (Vec3, bool) {
    let Some(ladder) = body.ladder.take() else {
        return (pos, false);
    };
    let forward = ladder.forward_xz();
    let mut excludes = SmallVec::<[Entity; 2]>::new();
    if let Some(collider) = ladder.collider {
        excludes.push(collider);
    }
    excludes.push(ladder.entity);
    let detach = Vec3::new(pos.x, pos.y, pos.z) - forward * 0.35;
    if let Some(hit) = world.raycast_excluding_all(
        Vec3::new(detach.x, pos.y + 0.35, detach.z),
        Vec3::NEG_Y,
        2.0,
        CollisionMask::SOLID,
        &excludes,
    ) && pos.y - hit.point.y <= 0.45
    {
        let landing = Vec3::new(detach.x, hit.point.y, detach.z);
        if world
            .compute_capsule_depenetration_all(
                body.capsule_center(landing),
                body.capsule_radius,
                body.capsule_half_segment,
                CollisionMask::SOLID,
                &excludes,
            )
            .is_some()
        {
            // Blocked step-off: stay attached instead of clipping into geometry.
            body.ladder = Some(ladder);
            body.state = MotorState::Ladder;
            return (pos, false);
        }
        body.state = MotorState::Grounded;
        body.velocity = Vec3::ZERO;
        body.ground_material = hit.material;
        body.ground_sector = hit.sector;
        return (landing, true);
    }
    body.state = MotorState::InAir;
    body.velocity = Vec3::ZERO;
    body.fall_start_y = pos.y;
    (detach, true)
}

/// Species/guild locomotion parameters in meters and radians.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct MotorTuning {
    pub step_height: f32,
    pub slide_begin_cos: f32,
    pub slide_end_sin: f32,
    pub falldown_height: Option<f32>,
    pub water_depth_knee: f32,
    pub water_depth_chest: f32,
    pub fly_over_water: bool,
    pub jump_low_height: f32,
    pub jump_mid_height: f32,
    pub jump_up_height: f32,
}

impl Default for MotorTuning {
    fn default() -> Self {
        Self {
            step_height: 0.50,
            slide_begin_cos: 0.68, // ~47.2°: 30° grounded, 50°/70° sliding
            slide_end_sin: 0.087,  // ~5° lower bound for sliding surfaces
            falldown_height: Some(5.0),
            water_depth_knee: 0.75,
            water_depth_chest: 1.25,
            fly_over_water: false,
            jump_low_height: 1.0,
            jump_mid_height: 2.0,
            jump_up_height: 3.5,
        }
    }
}

/// Classification of the 4-tier ledge climb probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LedgeTier {
    /// Path ahead is clear or below step height -> standard jump.
    StandardJump,
    /// Low ledge (`step_height < dy <= jump_low_height`).
    Low,
    /// Chest/head-height ledge (`jump_low_height < dy <= jump_mid_height`).
    Mid,
    /// High ledge requiring an upward leap before grabbing (`jump_mid_height < dy <= jump_up_height`).
    High,
}

/// Per-actor kinematic runtime body state.
#[derive(Component, Clone, Copy, Debug)]
pub struct KinematicBody {
    pub state: MotorState,
    pub velocity: Vec3,
    pub capsule_radius: f32,
    pub capsule_half_segment: f32,
    pub ground_offset: f32,
    pub height: f32,
    pub facing_yaw: f32,
    pub fall_start_y: f32,
    pub ground_material: MaterialGroup,
    pub ground_sector: Option<SectorId>,
    pub climb_target: Option<Vec3>,
    /// Active ledge tier while climbing / leaping up, cleared once back on ground.
    pub climb_tier: Option<LedgeTier>,
    /// Most recent water surface Y, used to keep swimming under low ceilings/piers.
    pub last_water_y: Option<f32>,
    /// Active ladder when `state == MotorState::Ladder`.
    pub ladder: Option<LadderAttach>,
}

impl Default for KinematicBody {
    fn default() -> Self {
        Self::humanoid()
    }
}

impl KinematicBody {
    /// Derives the actor-vs-world collision capsule from a skeleton bounding box in meters.
    ///
    /// The capsule spans from just above the feet (small ground clearance) to the top of the
    /// head so low fences, crates, and walls block movement while stairs are handled via
    /// explicit step-up probing.
    pub fn from_bbox(min: Vec3, max: Vec3) -> Self {
        let size = (max - min).max(Vec3::splat(0.2));
        let radius = ((size.y * 0.5).min(size.x.min(size.z)) * 0.5).clamp(0.15, 0.5);
        let bottom_clearance = (size.y * 0.08).clamp(0.06, 0.18);
        let top_clearance = (size.y * 0.02).clamp(0.0, 0.04);
        let span = (size.y - bottom_clearance - top_clearance).max(2.0 * radius + 0.05);
        let half_segment = ((span * 0.5) - radius).max(0.0);
        let ground_offset = bottom_clearance + span * 0.5;

        Self {
            state: MotorState::Grounded,
            velocity: Vec3::ZERO,
            capsule_radius: radius,
            capsule_half_segment: half_segment,
            ground_offset,
            height: size.y,
            facing_yaw: 0.0,
            fall_start_y: 0.0,
            ground_material: MaterialGroup::Undefined,
            ground_sector: None,
            climb_target: None,
            climb_tier: None,
            last_water_y: None,
            ladder: None,
        }
    }

    /// Standard humanoid collision body (~1.80 m tall, 0.80 m wide).
    pub fn humanoid() -> Self {
        Self::from_bbox(Vec3::new(-0.40, 0.0, -0.40), Vec3::new(0.40, 1.80, 0.40))
    }

    /// Vertical clearance between the actor's feet and the bottom of the collision capsule.
    #[inline]
    pub fn bottom_clearance(self) -> f32 {
        (self.ground_offset - (self.capsule_half_segment + self.capsule_radius)).max(0.0)
    }

    /// World-space center of the raised actor-vs-world collision capsule for foot position `pos`.
    #[inline]
    pub fn capsule_center(self, foot_pos: Vec3) -> Vec3 {
        foot_pos + Vec3::Y * self.ground_offset
    }

    /// Horizontal forward unit vector derived from `facing_yaw`.
    #[inline]
    pub fn forward_xz(self) -> Vec3 {
        let (sin_y, cos_y) = self.facing_yaw.sin_cos();
        Vec3::new(-sin_y, 0.0, -cos_y)
    }
}

/// Discrete domain events emitted by a single [`step_motor`] tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MotorEvent {
    Landed {
        fall_height: f32,
        material: MaterialGroup,
    },
    Splash {
        depth: f32,
    },
    LedgeGrab {
        height: f32,
        tier: LedgeTier,
    },
}

/// Output of one deterministic [`step_motor`] step.
#[derive(Clone, Debug, Default)]
pub struct MotorOutcome {
    pub new_position: Vec3,
    pub events: Vec<MotorEvent>,
}

/// Advances a kinematic character body by `dt` seconds against [`CollisionWorld`].
pub fn step_motor(
    position: Vec3,
    body: &mut KinematicBody,
    intent: ActorIntent,
    root_delta: Vec3,
    tuning: MotorTuning,
    world: &CollisionWorld,
    dt: f32,
) -> MotorOutcome {
    step_motor_excluding(position, body, intent, root_delta, tuning, world, dt, None)
}

/// Advances a kinematic character body while ignoring actor collider `exclude` (normally self).
#[allow(clippy::too_many_arguments)]
pub fn step_motor_excluding(
    position: Vec3,
    body: &mut KinematicBody,
    intent: ActorIntent,
    root_delta: Vec3,
    tuning: MotorTuning,
    world: &CollisionWorld,
    dt: f32,
    exclude: Option<Entity>,
) -> MotorOutcome {
    let mut outcome = MotorOutcome {
        new_position: position,
        events: Vec::new(),
    };
    if dt <= 0.0 || !dt.is_finite() {
        return outcome;
    }
    if !position.is_finite() || !root_delta.is_finite() || !intent.move_dir.is_finite() {
        return outcome;
    }
    if !body.velocity.is_finite() {
        body.velocity = Vec3::ZERO;
    }

    // Update facing yaw from turn rate or horizontal movement intent.
    if body.state != MotorState::Ladder {
        body.facing_yaw += intent.turn_rate * dt;
    }
    let move_xz = Vec3::new(intent.move_dir.x, 0.0, intent.move_dir.z);
    let move_len = move_xz.length();
    let clamped_move = if move_len > 1.0 {
        move_xz / move_len
    } else {
        move_xz
    };
    if body.state != MotorState::Ladder {
        if move_len > 1e-3 {
            body.facing_yaw = (-clamped_move.x).atan2(-clamped_move.z);
        } else if let Some(target_yaw) = intent.desired_yaw {
            let diff = (target_yaw - body.facing_yaw + std::f32::consts::PI)
                .rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            let max_step = 6.0 * dt;
            body.facing_yaw += diff.clamp(-max_step, max_step);
        }
    }

    let mut pos = position;

    // 0. Active ladder climbing overrides gravity, water, and jumping until dismounted.
    if body.state == MotorState::Ladder {
        pos = step_ladder(pos, body, clamped_move, intent, tuning, world, dt, exclude);
        outcome.new_position = pos;
        return outcome;
    }

    // 1. Active ledge climb progression overrides normal gravity/water until complete.
    if body.state == MotorState::ClimbUp {
        pos = step_climb_up(pos, body, dt, tuning, world, exclude);
        outcome.new_position = pos;
        return outcome;
    }

    // 2. Active high-ledge JumpUp progression.
    if body.state == MotorState::JumpUp {
        pos = step_jump_up(pos, body, tuning, world, dt, &mut outcome.events, exclude);
        outcome.new_position = pos;
        return outcome;
    }

    // 3. Water surface probe (unless immune via `fly_over_water`).
    let was_swimming = matches!(body.state, MotorState::Swimming | MotorState::Diving);
    let raw_water_y = if tuning.fly_over_water {
        None
    } else {
        world.water_ray(pos, WATER_PROBE_MAX_HEIGHT)
    };
    let water_y = match raw_water_y {
        Some(wy) => Some(wy),
        None if was_swimming => body.last_water_y.filter(|&wy| {
            // Passing under a submerged pier/timber must not drop the swimmer into InAir.
            pos.y < wy - 0.2
                && world
                    .raycast(
                        pos + Vec3::Y * 0.05,
                        Vec3::Y,
                        (wy - pos.y - 0.05).max(0.0),
                        CollisionMask::SOLID,
                    )
                    .is_some()
        }),
        None => None,
    };
    if let Some(wy) = water_y {
        body.last_water_y = Some(wy);
    } else if !was_swimming {
        body.last_water_y = None;
    }

    if let Some(wy) = water_y {
        let depth = wy - pos.y;
        let stay_swimming =
            was_swimming && depth >= tuning.water_depth_chest - WATER_EXIT_HYSTERESIS;
        if depth >= tuning.water_depth_chest || stay_swimming {
            if !was_swimming {
                outcome.events.push(MotorEvent::Splash { depth });
            }
            pos = step_deep_water(
                pos,
                body,
                clamped_move,
                intent,
                root_delta,
                tuning,
                world,
                wy,
                dt,
                &mut outcome.events,
                exclude,
            );
            outcome.new_position = pos;
            return outcome;
        }
        if was_swimming {
            // Hand off out of swimming cleanly before dispatching; nested `else if`
            // handling previously left `Swimming` in the no-op match arm forever.
            body.velocity = Vec3::ZERO;
            body.state = MotorState::Grounded;
            if let Some(floor) = probe_water_floor(pos, wy, tuning, world) {
                let floor_depth = wy - floor.point.y;
                if floor_depth <= tuning.water_depth_chest - WATER_EXIT_HYSTERESIS {
                    pos.y = floor.point.y;
                    body.ground_material = floor.material;
                    body.ground_sector = floor.sector;
                    if floor_depth >= tuning.water_depth_knee {
                        body.state = MotorState::Wading;
                    }
                }
            }
        }
    } else if was_swimming {
        // Left water volume completely.
        body.state = MotorState::InAir;
        body.fall_start_y = pos.y;
        body.last_water_y = None;
    }

    // 4. Dispatch by current locomotion state.
    match body.state {
        MotorState::Grounded | MotorState::Wading => {
            pos = step_grounded(
                pos,
                body,
                clamped_move,
                intent,
                root_delta,
                tuning,
                world,
                water_y,
                dt,
                &mut outcome.events,
                exclude,
            );
        }
        MotorState::Sliding => {
            pos = step_sliding(pos, body, clamped_move, intent, tuning, world, dt, exclude);
        }
        MotorState::InAir | MotorState::Falling | MotorState::Jumping => {
            pos = step_airborne(
                pos,
                body,
                clamped_move,
                root_delta,
                tuning,
                world,
                water_y,
                dt,
                &mut outcome.events,
                exclude,
            );
        }
        MotorState::ClimbUp
        | MotorState::JumpUp
        | MotorState::Ladder
        | MotorState::Swimming
        | MotorState::Diving => {
            // Handled above.
        }
    }

    outcome.new_position = pos;
    outcome
}

/// Vertical ladder speed in m/s.
const LADDER_CLIMB_SPEED: f32 = 1.8;
const LADDER_TOP_EXIT_MARGIN: f32 = 0.30;

#[allow(clippy::too_many_arguments)]
fn step_ladder(
    mut pos: Vec3,
    body: &mut KinematicBody,
    clamped_move: Vec3,
    intent: ActorIntent,
    tuning: MotorTuning,
    world: &CollisionWorld,
    dt: f32,
    exclude: Option<Entity>,
) -> Vec3 {
    let Some(ladder) = body.ladder else {
        body.state = MotorState::InAir;
        body.fall_start_y = pos.y;
        return pos;
    };
    body.facing_yaw = ladder.facing_yaw;
    let forward = ladder.forward_xz();
    let mut excludes = SmallVec::<[Entity; 3]>::new();
    if let Some(actor) = exclude {
        excludes.push(actor);
    }
    if let Some(collider) = ladder.collider
        && !excludes.contains(&collider)
    {
        excludes.push(collider);
    }
    if !excludes.contains(&ladder.entity) {
        excludes.push(ladder.entity);
    }

    // Jumping/Space dismounts away from the ladder with a small hop backward.
    if intent.jump {
        let (detached, left_ladder) = dismount_ladder_status(pos, body, world);
        if !left_ladder {
            return pos;
        }
        body.state = MotorState::InAir;
        body.velocity = -forward * 1.5 + Vec3::Y * 2.2;
        body.fall_start_y = detached.y;
        return detached;
    }

    let input = intent
        .climb_input
        .unwrap_or_else(|| clamped_move.dot(forward));
    let up = if input > 0.15 {
        1.0
    } else if input < -0.15 {
        -1.0
    } else {
        0.0
    };

    // Keep the actor centered on the ladder rungs while climbing.
    let rung = ladder.rung_position(pos.y);
    pos.x = rung.x;
    pos.z = rung.z;

    if up != 0.0 {
        let dy = up * LADDER_CLIMB_SPEED * dt;
        let delta = Vec3::Y * dy;
        let blocked = world
            .cast_capsule_excluding_all(
                body.capsule_center(pos),
                body.capsule_radius,
                body.capsule_half_segment,
                delta,
                CollisionMask::SOLID,
                &excludes,
            )
            .is_some();
        if !blocked {
            pos.y = (pos.y + dy).clamp(ladder.bottom_y, ladder.top_y);
        }
    }

    // Reaching the top while climbing up steps off onto the upper platform.
    if up > 0.0 && pos.y >= ladder.top_y - LADDER_TOP_EXIT_MARGIN {
        if let Some((landing, hit)) = probe_ladder_top_exit(ladder, body, world, &excludes, pos) {
            body.state = MotorState::Grounded;
            body.ladder = None;
            body.velocity = Vec3::ZERO;
            body.climb_target = None;
            body.climb_tier = None;
            body.ground_material = hit.material;
            body.ground_sector = hit.sector;
            return landing;
        }
        // Safe fallback when irregular geometry defeats the probe: step forward onto the
        // platform plane once the actor has essentially reached the ladder top.
        if pos.y >= ladder.top_y - 0.05 {
            let landing = Vec3::new(
                ladder.anchor_xz.x + forward.x * 0.6,
                ladder.top_y,
                ladder.anchor_xz.z + forward.z * 0.6,
            );
            body.state = MotorState::Grounded;
            body.ladder = None;
            body.velocity = Vec3::ZERO;
            body.climb_target = None;
            body.climb_tier = None;
            return landing;
        }
    }

    // Stepping below the bottom rung dismounts onto the ground.
    if pos.y <= ladder.bottom_y + 0.01 && up < 0.0 {
        pos.y = ladder.bottom_y;
        body.ladder = None;
        body.state = MotorState::Grounded;
        body.velocity = Vec3::ZERO;
        if let Some(hit) =
            world.raycast(pos + Vec3::Y * 0.2, Vec3::NEG_Y, 0.6, CollisionMask::SOLID)
        {
            pos.y = hit.point.y;
            body.ground_material = hit.material;
            body.ground_sector = hit.sector;
        }
        let _ = tuning;
        return pos;
    }

    pos
}

/// Probes a multi-distance forward arc above the ladder lip for a walkable upper floor.
/// The actor is lifted clear of the lip before sweeping forward, and any small capsule
/// overlap is resolved by depenetration instead of failing on a zero-tolerance contact.
fn probe_ladder_top_exit(
    ladder: LadderAttach,
    body: &KinematicBody,
    world: &CollisionWorld,
    excludes: &[Entity],
    current: Vec3,
) -> Option<(Vec3, RayHit)> {
    let forward = ladder.forward_xz();
    let anchor = Vec3::new(ladder.anchor_xz.x, 0.0, ladder.anchor_xz.z);
    let ray_top = ladder.top_y + 1.2;
    for dist in [0.45f32, 0.70, 0.95] {
        let probe = anchor + forward * dist;
        let Some(hit) = world.raycast_excluding_all(
            Vec3::new(probe.x, ray_top, probe.z),
            Vec3::NEG_Y,
            2.0,
            CollisionMask::SOLID,
            excludes,
        ) else {
            continue;
        };
        if (hit.point.y - ladder.top_y).abs() > 0.75 || hit.normal.y < 0.3 {
            continue;
        }
        if world
            .raycast_excluding_all(
                Vec3::new(probe.x, hit.point.y + 0.1, probe.z),
                Vec3::Y,
                (body.height - 0.2).max(0.5),
                CollisionMask::SOLID,
                excludes,
            )
            .is_some()
        {
            continue;
        }
        let mut landing = Vec3::new(probe.x, hit.point.y, probe.z);
        let center = body.capsule_center(landing);
        if let Some(push) = world.compute_capsule_depenetration_all(
            center,
            body.capsule_radius,
            body.capsule_half_segment,
            CollisionMask::SOLID,
            excludes,
        ) {
            if push.length() > 0.6 || !push.is_finite() {
                continue;
            }
            landing += push;
        }
        let clearance = landing.y.max(ladder.top_y) + 0.35;
        let lifted_start = body.capsule_center(Vec3::new(current.x, clearance, current.z));
        let lifted_target = body.capsule_center(Vec3::new(landing.x, clearance, landing.z));
        let delta = lifted_target - lifted_start;
        if world
            .cast_capsule_excluding_all(
                lifted_start,
                body.capsule_radius,
                body.capsule_half_segment,
                delta,
                CollisionMask::SOLID,
                excludes,
            )
            .is_some_and(|s| !s.initially_penetrating)
        {
            continue;
        }
        return Some((landing, hit));
    }
    None
}

/// Probes the 4-tier ledge ahead of `pos` along `forward_dir`.
pub fn probe_ledge(
    pos: Vec3,
    forward_dir: Vec3,
    body: &KinematicBody,
    tuning: MotorTuning,
    world: &CollisionWorld,
) -> (LedgeTier, Option<Vec3>) {
    probe_ledge_excluding(pos, forward_dir, body, tuning, world, None)
}

fn probe_ledge_excluding(
    pos: Vec3,
    forward_dir: Vec3,
    body: &KinematicBody,
    tuning: MotorTuning,
    world: &CollisionWorld,
    exclude: Option<Entity>,
) -> (LedgeTier, Option<Vec3>) {
    let fwd = Vec3::new(forward_dir.x, 0.0, forward_dir.z)
        .try_normalize()
        .unwrap_or_else(|| body.forward_xz());

    let probe_xz = pos + fwd * LEDGE_PROBE_DIST;
    let probe_top = pos.y + tuning.jump_up_height + tuning.jump_low_height;
    let probe_dist = tuning.jump_up_height + tuning.jump_low_height + 0.25;

    let Some(hit) = world.raycast(
        Vec3::new(probe_xz.x, probe_top, probe_xz.z),
        Vec3::NEG_Y,
        probe_dist,
        CollisionMask::SOLID,
    ) else {
        return (LedgeTier::StandardJump, None);
    };

    // Must be a walkable ledge top (not a steep wall).
    if hit.normal.y < tuning.slide_begin_cos {
        return (LedgeTier::StandardJump, None);
    }

    let dy = hit.point.y - pos.y;
    if dy <= tuning.step_height + 0.02 || dy > tuning.jump_up_height {
        return (LedgeTier::StandardJump, None);
    }

    // Verify headroom and capsule clearance along the rise and mantle path.
    let target_pos = Vec3::new(probe_xz.x, hit.point.y, probe_xz.z);
    if world
        .raycast(
            target_pos + Vec3::Y * 0.2,
            Vec3::Y,
            (body.height - 0.3).max(0.5),
            CollisionMask::SOLID,
        )
        .is_some()
        || !ledge_clearance_ok(pos, target_pos, body, world, exclude)
    {
        return (LedgeTier::StandardJump, None);
    }

    let tier = if dy <= tuning.jump_low_height {
        LedgeTier::Low
    } else if dy <= tuning.jump_mid_height {
        LedgeTier::Mid
    } else {
        LedgeTier::High
    };
    (tier, Some(target_pos))
}

/// Validates that a capsule can rise beside the wall and mantle onto `target` without
/// clipping overhangs or ending embedded in solid geometry.
fn ledge_clearance_ok(
    pos: Vec3,
    target: Vec3,
    body: &KinematicBody,
    world: &CollisionWorld,
    exclude: Option<Entity>,
) -> bool {
    let radius = body.capsule_radius;
    let half_segment = body.capsule_half_segment;
    let direction = Vec3::new(target.x - pos.x, 0.0, target.z - pos.z)
        .try_normalize()
        .unwrap_or_else(|| body.forward_xz());
    // Sweep slightly back from the wall face so grazing contact skin does not read as
    // an overhang/ceiling block.
    let back_off = direction * (SKIN_METERS * 4.0);
    let rise = (target.y - pos.y).max(0.0);
    let rise_pos = pos - back_off;
    if rise > 0.01
        && world
            .cast_capsule_excluding(
                body.capsule_center(rise_pos),
                radius,
                half_segment,
                Vec3::Y * (rise + 0.02),
                CollisionMask::SOLID,
                exclude,
            )
            .is_some()
    {
        return false;
    }
    let mantle_start_pos = Vec3::new(pos.x - back_off.x, target.y, pos.z - back_off.z);
    let mantle_start = body.capsule_center(mantle_start_pos);
    let mantle_delta = Vec3::new(
        target.x - mantle_start_pos.x,
        0.0,
        target.z - mantle_start_pos.z,
    );
    if mantle_delta.length_squared() > 1e-6
        && world
            .cast_capsule_excluding(
                mantle_start,
                radius,
                half_segment,
                mantle_delta,
                CollisionMask::SOLID,
                exclude,
            )
            .is_some()
    {
        return false;
    }
    let target_center = body.capsule_center(target);
    world
        .compute_capsule_depenetration(
            target_center,
            radius,
            half_segment,
            CollisionMask::SOLID,
            exclude,
        )
        .is_none()
}

fn probe_water_floor(
    pos: Vec3,
    water_y: f32,
    tuning: MotorTuning,
    world: &CollisionWorld,
) -> Option<RayHit> {
    let ray_top = water_y + 1.0;
    let ray_len = tuning.water_depth_chest + tuning.step_height + 1.0;
    world.raycast(
        Vec3::new(pos.x, ray_top, pos.z),
        Vec3::NEG_Y,
        ray_len,
        CollisionMask::SOLID,
    )
}

/// More forgiving shoreline ledge probe used when swimming: allows steeper banks and a few
/// forward probe distances so the actor can mantle out of water onto uneven terrain.
fn probe_water_shore(
    pos: Vec3,
    forward_dir: Vec3,
    body: &KinematicBody,
    tuning: MotorTuning,
    world: &CollisionWorld,
    water_y: f32,
    exclude: Option<Entity>,
) -> Option<(LedgeTier, Vec3)> {
    let fwd = Vec3::new(forward_dir.x, 0.0, forward_dir.z)
        .try_normalize()
        .unwrap_or_else(|| body.forward_xz());
    let max_reach = tuning.jump_up_height + 0.6;
    for dist in [0.55f32, 0.9, 1.35, 1.8] {
        let probe_xz = pos + fwd * dist;
        let ray_top = (pos.y + max_reach + 0.5).max(water_y + 0.5);
        let ray_len = ray_top - (pos.y - 0.5);
        let Some(hit) = world.raycast(
            Vec3::new(probe_xz.x, ray_top, probe_xz.z),
            Vec3::NEG_Y,
            ray_len,
            CollisionMask::SOLID,
        ) else {
            continue;
        };
        let dy = hit.point.y - pos.y;
        if dy <= 0.02 || dy > max_reach {
            continue;
        }
        if hit.normal.y < 0.2 {
            continue;
        }
        let target = Vec3::new(probe_xz.x, hit.point.y, probe_xz.z);
        if world
            .raycast(
                target + Vec3::Y * 0.2,
                Vec3::Y,
                (body.height - 0.3).max(0.5),
                CollisionMask::SOLID,
            )
            .is_some()
            || !ledge_clearance_ok(pos, target, body, world, exclude)
        {
            continue;
        }
        let tier = if dy <= tuning.jump_low_height {
            LedgeTier::Low
        } else if dy <= tuning.jump_mid_height {
            LedgeTier::Mid
        } else {
            LedgeTier::High
        };
        return Some((tier, target));
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn step_grounded(
    mut pos: Vec3,
    body: &mut KinematicBody,
    clamped_move: Vec3,
    intent: ActorIntent,
    root_delta: Vec3,
    tuning: MotorTuning,
    world: &CollisionWorld,
    water_y: Option<f32>,
    dt: f32,
    events: &mut Vec<MotorEvent>,
    exclude: Option<Entity>,
) -> Vec3 {
    // Check jump / 4-tier ledge climb request first.
    if intent.jump {
        let probe_dir = if clamped_move.length_squared() > 1e-4 {
            clamped_move
        } else {
            body.forward_xz()
        };
        let (tier, ledge_target) =
            probe_ledge_excluding(pos, probe_dir, body, tuning, world, exclude);
        match (tier, ledge_target) {
            (LedgeTier::Low | LedgeTier::Mid, Some(target)) => {
                let height = target.y - pos.y;
                body.state = MotorState::ClimbUp;
                body.climb_tier = Some(tier);
                body.velocity = Vec3::ZERO;
                body.climb_target = Some(target);
                events.push(MotorEvent::LedgeGrab { height, tier });
                return pos;
            }
            (LedgeTier::High, Some(target)) => {
                let height = target.y - pos.y;
                let leap_h = (height - 0.3).max(0.6);
                body.state = MotorState::JumpUp;
                body.climb_tier = Some(LedgeTier::High);
                body.velocity = Vec3::new(0.0, (2.0 * GRAVITY * leap_h).sqrt(), 0.0);
                body.fall_start_y = pos.y;
                body.climb_target = Some(target);
                return pos;
            }
            _ => {
                let speed = base_move_speed(intent, body.state == MotorState::Wading);
                body.state = MotorState::Jumping;
                body.climb_tier = None;
                body.climb_target = None;
                body.velocity = Vec3::new(
                    clamped_move.x * speed,
                    (2.0 * GRAVITY * STANDARD_JUMP_HEIGHT).sqrt(),
                    clamped_move.z * speed,
                );
                body.fall_start_y = pos.y;
                return try_move(pos, body.velocity * dt, body, world, exclude).pos;
            }
        }
    }

    // Horizontal movement: prefer animation root motion when its horizontal component is
    // non-zero, otherwise intent speed. Vertical root bob must not cancel WASD input.
    let is_wading = body.state == MotorState::Wading;
    let speed = base_move_speed(intent, is_wading);
    let desired_delta = if root_delta.x * root_delta.x + root_delta.z * root_delta.z > 1e-8 {
        Vec3::new(root_delta.x, 0.0, root_delta.z)
    } else {
        clamped_move * (speed * dt)
    };
    body.velocity = Vec3::new(desired_delta.x / dt, 0.0, desired_delta.z / dt);

    let before_move = pos;
    pos = try_move(pos, desired_delta, body, world, exclude).pos;
    let desired_h = Vec3::new(desired_delta.x, 0.0, desired_delta.z);
    let desired_h_len = desired_h.length();
    if desired_h_len > 1e-4 {
        let move_dir = desired_h / desired_h_len;
        let progressed = Vec3::new(pos.x - before_move.x, 0.0, pos.z - before_move.z).dot(move_dir);
        if progressed < desired_h_len * 0.5
            && let Some(step_pos) = probe_step_up(
                before_move,
                move_dir,
                desired_h_len,
                body,
                tuning,
                world,
                exclude,
            )
        {
            pos = step_pos;
        }
    }

    // Ground / step-up probe.
    let probe_start = pos + Vec3::Y * (tuning.step_height + 0.15);
    let probe_dist = (tuning.step_height + 0.15) + tuning.step_height + 0.10;
    if let Some(hit) = world.raycast(probe_start, Vec3::NEG_Y, probe_dist, CollisionMask::SOLID) {
        let dy = hit.point.y - pos.y;
        if dy <= tuning.step_height + 0.02 && dy >= -(tuning.step_height + 0.05) {
            pos.y = hit.point.y;
            body.ground_material = hit.material;
            body.ground_sector = hit.sector;

            // Slope sliding check (only on LAYER_LANDSCAPE normals).
            if hit.layer == CollisionMask::LANDSCAPE
                && hit.normal.y < tuning.slide_begin_cos
                && hit.normal.y > tuning.slide_end_sin
            {
                let slide_dir = downhill_tangent(hit.normal);
                if slide_dir.length_squared() > 1e-6 {
                    body.state = MotorState::Sliding;
                    body.climb_tier = None;
                    body.velocity = slide_dir.normalize() * 1.0;
                    return pos;
                }
            }

            // Update wading state based on water depth.
            if let Some(wy) = water_y {
                let depth = wy - pos.y;
                if depth >= tuning.water_depth_knee {
                    body.state = MotorState::Wading;
                } else {
                    body.state = MotorState::Grounded;
                }
            } else {
                body.state = MotorState::Grounded;
            }
            body.climb_tier = None;
            return pos;
        }
    }

    // Stepped off a ledge -> InAir.
    body.state = MotorState::InAir;
    body.climb_tier = None;
    body.fall_start_y = pos.y;
    pos
}

/// Probes ahead for a low walkable step and returns the stand position on top of it.
fn probe_step_up(
    base: Vec3,
    move_dir: Vec3,
    desired_h_len: f32,
    body: &KinematicBody,
    tuning: MotorTuning,
    world: &CollisionWorld,
    exclude: Option<Entity>,
) -> Option<Vec3> {
    let probe_dist = body.capsule_radius.max(0.15) + 0.12;
    let top_y = base.y + tuning.step_height + 0.15;
    let down = tuning.step_height + 0.45;

    // Find the nearest supported point on the raised step so we do not snap forward the
    // full capsule-radius probe distance in a single tick.
    let search_steps = 12u8;
    let mut found: Option<(f32, RayHit)> = None;
    for i in 1..=search_steps {
        let dist = probe_dist * f32::from(i) / f32::from(search_steps);
        let p = base + move_dir * dist;
        if let Some(hit) = world.raycast(
            Vec3::new(p.x, top_y, p.z),
            Vec3::NEG_Y,
            down,
            CollisionMask::SOLID,
        ) {
            let dy = hit.point.y - base.y;
            if dy > 0.02
                && dy <= tuning.step_height + 0.02
                && hit.normal.y >= tuning.slide_begin_cos
            {
                found = Some((dist, hit));
                break;
            }
        }
    }
    let (step_dist, hit) = found?;
    let dy = hit.point.y - base.y;
    // Advance at least the current desired step and just past the first supported point.
    let advance = (step_dist + 0.02)
        .max(desired_h_len.max(0.08))
        .min(probe_dist);
    let target = Vec3::new(
        base.x + move_dir.x * advance,
        hit.point.y,
        base.z + move_dir.z * advance,
    );

    // Sweep the capsule vertically first so step-ups never pass through low ceilings.
    let base_center = body.capsule_center(base);
    if world
        .cast_capsule_excluding(
            base_center,
            body.capsule_radius,
            body.capsule_half_segment,
            Vec3::Y * (dy + 0.02),
            CollisionMask::SOLID,
            exclude,
        )
        .is_some()
    {
        return None;
    }
    if world
        .raycast(
            target + Vec3::Y * 0.2,
            Vec3::Y,
            (body.height - 0.35).max(0.5),
            CollisionMask::SOLID,
        )
        .is_some()
    {
        return None;
    }
    // Reject a step-up whose raised destination is blocked by solid geometry or occupied
    // by another actor capsule (prevents vaulting into NPCs when walking or lunging).
    let lifted_center = body.capsule_center(base + Vec3::Y * dy);
    let target_center = body.capsule_center(target);
    if world
        .cast_capsule_excluding(
            lifted_center,
            body.capsule_radius,
            body.capsule_half_segment,
            target_center - lifted_center,
            CollisionMask::SOLID | CollisionMask::ACTOR,
            exclude,
        )
        .is_some()
    {
        return None;
    }
    Some(target)
}

#[allow(clippy::too_many_arguments)]
fn step_sliding(
    mut pos: Vec3,
    body: &mut KinematicBody,
    clamped_move: Vec3,
    intent: ActorIntent,
    tuning: MotorTuning,
    world: &CollisionWorld,
    dt: f32,
    exclude: Option<Entity>,
) -> Vec3 {
    // Allow steering out of concave sliding traps and jumping free of steep creases.
    if intent.jump {
        body.state = MotorState::Jumping;
        body.climb_tier = None;
        body.velocity = Vec3::new(
            clamped_move.x * WALK_SPEED,
            (2.0 * GRAVITY * STANDARD_JUMP_HEIGHT * 0.6).sqrt(),
            clamped_move.z * WALK_SPEED,
        );
        body.fall_start_y = pos.y;
        return pos;
    }
    body.velocity.x += clamped_move.x * WALK_SPEED * 3.0 * dt;
    body.velocity.z += clamped_move.z * WALK_SPEED * 3.0 * dt;
    let probe_start = pos + Vec3::Y * (tuning.step_height + 0.15);
    let probe_dist = tuning.step_height * 2.0 + 0.35;
    let Some(hit) = world.raycast(probe_start, Vec3::NEG_Y, probe_dist, CollisionMask::SOLID)
    else {
        body.state = MotorState::InAir;
        body.fall_start_y = pos.y;
        return pos;
    };

    body.ground_material = hit.material;
    body.ground_sector = hit.sector;

    // Exit sliding with hysteresis when back on walkable ground or dynamic VOB.
    let exit_cos = (tuning.slide_begin_cos + 0.04).min(0.98);
    if hit.layer != CollisionMask::LANDSCAPE
        || hit.normal.y >= exit_cos
        || hit.normal.y <= tuning.slide_end_sin
    {
        pos.y = hit.point.y;
        body.velocity = Vec3::ZERO;
        body.state = MotorState::Grounded;
        body.climb_tier = None;
        return pos;
    }

    let tangent = downhill_tangent(hit.normal);
    let Some(dir) = tangent.try_normalize() else {
        body.state = MotorState::Grounded;
        body.climb_tier = None;
        return pos;
    };

    // Gravity acceleration along slope tangent; steeper than `slide_end_sin` slides faster.
    let sin_slope = (1.0 - hit.normal.y * hit.normal.y).max(0.0).sqrt();
    let boost = if hit.normal.y <= tuning.slide_end_sin {
        1.35
    } else {
        1.0
    };
    body.velocity += dir * (GRAVITY * sin_slope * boost * dt);
    let max_slide = 12.0;
    let speed = body.velocity.length();
    if speed > max_slide {
        body.velocity *= max_slide / speed;
    }

    pos = try_move(pos, body.velocity * dt, body, world, exclude).pos;

    // Snap back onto slope if still within step range; otherwise detach into air.
    let snap_start = pos + Vec3::Y * (tuning.step_height + 0.15);
    if let Some(after) = world.raycast(snap_start, Vec3::NEG_Y, probe_dist, CollisionMask::SOLID) {
        pos.y = after.point.y;
        body.ground_material = after.material;
        body.ground_sector = after.sector;
    } else {
        body.state = MotorState::InAir;
        body.climb_tier = None;
        body.fall_start_y = pos.y;
    }
    pos
}

#[allow(clippy::too_many_arguments)]
fn step_airborne(
    mut pos: Vec3,
    body: &mut KinematicBody,
    clamped_move: Vec3,
    root_delta: Vec3,
    tuning: MotorTuning,
    world: &CollisionWorld,
    water_y: Option<f32>,
    dt: f32,
    events: &mut Vec<MotorEvent>,
    exclude: Option<Entity>,
) -> Vec3 {
    body.climb_tier = None;
    body.velocity.y = (body.velocity.y - GRAVITY * dt).max(-28.0);

    // Gentle air-control steering with a horizontal speed cap.
    let entry_h = Vec3::new(body.velocity.x, 0.0, body.velocity.z).length();
    let air_accel = 2.0 * dt;
    body.velocity.x += clamped_move.x * air_accel;
    body.velocity.z += clamped_move.z * air_accel;
    let max_h = SPRINT_SPEED.max(entry_h);
    let horizontal = Vec3::new(body.velocity.x, 0.0, body.velocity.z);
    if horizontal.length() > max_h {
        let capped = horizontal.normalize() * max_h;
        body.velocity.x = capped.x;
        body.velocity.z = capped.z;
    }

    if body.state == MotorState::Jumping && body.velocity.y <= 0.0 {
        body.state = MotorState::InAir;
        body.fall_start_y = body.fall_start_y.max(pos.y);
    }

    let fallen = (body.fall_start_y - pos.y).max(0.0);
    if body.velocity.y < 0.0
        && let Some(threshold) = tuning.falldown_height
        && fallen >= threshold * 0.5
    {
        body.state = MotorState::Falling;
    }

    let desired_velocity = body.velocity;
    let horizontal_root = Vec3::new(root_delta.x, 0.0, root_delta.z);
    let root_active = horizontal_root.length_squared() > 1e-8;
    let delta = if root_active {
        Vec3::new(
            root_delta.x,
            desired_velocity.y * dt + root_delta.y,
            root_delta.z,
        )
    } else {
        desired_velocity * dt + Vec3::new(0.0, root_delta.y, 0.0)
    };
    if root_active {
        body.velocity.x = 0.0;
        body.velocity.z = 0.0;
    }
    let prev_y = pos.y;
    let result = try_move(pos, delta, body, world, exclude);
    pos = result.pos;

    // Clip velocity against every contacted plane so jumps bounce smoothly along walls
    // instead of accumulating inward velocity that wedges the capsule.
    for normal in &result.hit_normals {
        let into = body.velocity.dot(*normal);
        if into < 0.0 {
            body.velocity -= *normal * into;
        }
    }

    // Check water entry while falling.
    if let Some(wy) = water_y {
        let depth = wy - pos.y;
        if depth >= tuning.water_depth_chest {
            events.push(MotorEvent::Splash { depth });
            body.state = MotorState::Swimming;
            body.velocity = Vec3::ZERO;
            pos.y = wy - tuning.water_depth_chest;
            return pos;
        }
    }

    // Mid-air ledge grab while falling past a low/mid ledge.
    if matches!(body.state, MotorState::InAir | MotorState::Falling) && body.velocity.y < -1.0 {
        let probe_dir = if clamped_move.length_squared() > 1e-4 {
            clamped_move
        } else {
            body.forward_xz()
        };
        let (tier, target) = probe_ledge_excluding(pos, probe_dir, body, tuning, world, exclude);
        if let Some(target) = target
            && matches!(tier, LedgeTier::Low | LedgeTier::Mid)
        {
            let height = (target.y - pos.y).max(0.0);
            body.state = MotorState::ClimbUp;
            body.climb_tier = Some(tier);
            body.climb_target = Some(target);
            body.velocity = Vec3::ZERO;
            events.push(MotorEvent::LedgeGrab { height, tier });
            return pos;
        }
    }

    let mut landed = false;
    // Landing probe when moving downward.
    if body.velocity.y <= 0.0 {
        let drop = (prev_y - pos.y).max(0.0);
        let probe_start = Vec3::new(pos.x, prev_y + 0.25, pos.z);
        let probe_dist = drop + 0.35;
        if let Some(hit) = world.raycast(probe_start, Vec3::NEG_Y, probe_dist, CollisionMask::SOLID)
            && pos.y <= hit.point.y + body.bottom_clearance() + 0.05
        {
            pos.y = hit.point.y;
            let fall_height = (body.fall_start_y - pos.y).max(0.0);
            body.velocity = Vec3::ZERO;
            body.ground_material = hit.material;
            body.ground_sector = hit.sector;

            if fall_height > 0.25 {
                events.push(MotorEvent::Landed {
                    fall_height,
                    material: hit.material,
                });
            }

            if let Some(wy) = water_y
                && (wy - pos.y) >= tuning.water_depth_knee
            {
                events.push(MotorEvent::Splash { depth: wy - pos.y });
                body.state = MotorState::Wading;
            } else if hit.layer == CollisionMask::LANDSCAPE
                && hit.normal.y < tuning.slide_begin_cos
                && downhill_tangent(hit.normal).length_squared() > 1e-6
            {
                body.state = MotorState::Sliding;
            } else {
                body.state = MotorState::Grounded;
            }
            landed = true;
        }
    }

    // A capsule rim can catch a rock or lip while the center landing ray misses; resolve
    // that stalled descent to Grounded (walkable rim) or Sliding (steep rim).
    if !landed
        && matches!(
            body.state,
            MotorState::InAir | MotorState::Falling | MotorState::Jumping
        )
        && desired_velocity.y < -1.0
    {
        let expected_drop = (-desired_velocity.y * dt).max(0.0);
        let actual_drop = (prev_y - pos.y).max(0.0);
        if actual_drop < expected_drop * 0.5
            && let Some(rim_normal) = result
                .hit_normals
                .iter()
                .copied()
                .filter(|normal| normal.y > 0.1)
                .max_by(|a, b| a.y.total_cmp(&b.y))
        {
            let walkable_rim = rim_normal.y >= tuning.slide_begin_cos;
            if walkable_rim {
                // Pull slightly inward off the rim so the center ray finds the supporting top.
                let inward = Vec3::new(-rim_normal.x, 0.0, -rim_normal.z).normalize_or_zero();
                pos += inward * (body.capsule_radius * 0.6);
            }
            let mut ground_hit = None;
            if walkable_rim
                && let Some(hit) = world.raycast(
                    pos + Vec3::Y * (tuning.step_height + 0.25),
                    Vec3::NEG_Y,
                    tuning.step_height + 0.5,
                    CollisionMask::SOLID,
                )
            {
                pos.y = hit.point.y;
                ground_hit = Some(hit);
            }
            let fall_height = (body.fall_start_y - pos.y).max(0.0);
            body.velocity = Vec3::ZERO;
            if let Some(hit) = ground_hit {
                body.ground_material = hit.material;
                body.ground_sector = hit.sector;
            }
            if fall_height > 0.25 {
                events.push(MotorEvent::Landed {
                    fall_height,
                    material: body.ground_material,
                });
            }
            if let Some(wy) = water_y
                && (wy - pos.y) >= tuning.water_depth_knee
            {
                events.push(MotorEvent::Splash { depth: wy - pos.y });
                body.state = MotorState::Wading;
            } else if walkable_rim {
                body.state = MotorState::Grounded;
            } else {
                body.state = MotorState::Sliding;
            }
            body.climb_tier = None;
        }
    }

    pos
}

fn step_jump_up(
    mut pos: Vec3,
    body: &mut KinematicBody,
    tuning: MotorTuning,
    world: &CollisionWorld,
    dt: f32,
    events: &mut Vec<MotorEvent>,
    exclude: Option<Entity>,
) -> Vec3 {
    body.velocity.y -= GRAVITY * dt;
    let result = try_move(pos, body.velocity * dt, body, world, exclude);
    pos = result.pos;

    if let Some(target) = body.climb_target {
        let hit_ceiling = result.hit_normals.iter().any(|normal| normal.y < -0.3);
        if hit_ceiling && pos.y < target.y - 0.15 {
            body.state = MotorState::InAir;
            body.climb_tier = None;
            body.climb_target = None;
            body.velocity = Vec3::new(body.velocity.x, body.velocity.y.min(0.0), body.velocity.z);
            return pos;
        }
        // Grab ledge once high enough to reach or at apex.
        let remaining_y = target.y - pos.y;
        if remaining_y <= tuning.jump_mid_height * 0.75 || body.velocity.y <= 0.0 {
            let total_height = (target.y - body.fall_start_y).max(0.0);
            body.state = MotorState::ClimbUp;
            body.climb_tier = Some(LedgeTier::High);
            body.velocity = Vec3::ZERO;
            events.push(MotorEvent::LedgeGrab {
                height: total_height,
                tier: LedgeTier::High,
            });
            return pos;
        }
    } else if body.velocity.y <= 0.0 {
        body.state = MotorState::InAir;
        body.climb_tier = None;
    }

    pos
}

fn step_climb_up(
    mut pos: Vec3,
    body: &mut KinematicBody,
    dt: f32,
    tuning: MotorTuning,
    world: &CollisionWorld,
    exclude: Option<Entity>,
) -> Vec3 {
    let Some(target) = body.climb_target else {
        body.state = MotorState::Grounded;
        body.climb_tier = None;
        return pos;
    };

    // Phase A: pull vertically up to ledge elevation.
    if pos.y < target.y - 0.02 {
        pos.y = (pos.y + CLIMB_VERTICAL_SPEED * dt).min(target.y);
        return pos;
    }

    // Phase B: mantle horizontally onto ledge surface.
    pos.y = target.y;
    let horiz = Vec3::new(target.x - pos.x, 0.0, target.z - pos.z);
    let dist = horiz.length();
    let step = CLIMB_HORIZONTAL_SPEED * dt;
    if dist <= step + 0.02 {
        pos = target;
        body.climb_target = None;
        body.velocity = Vec3::ZERO;
        body.state = MotorState::Grounded;
        body.climb_tier = None;
        if let Some(hit) = world.raycast_excluding(
            pos + Vec3::Y * (tuning.step_height + 0.25),
            Vec3::NEG_Y,
            tuning.step_height + 0.5,
            CollisionMask::SOLID,
            exclude,
        ) {
            body.ground_material = hit.material;
            body.ground_sector = hit.sector;
        } else {
            body.ground_material = MaterialGroup::Undefined;
            body.ground_sector = None;
        }
    } else {
        pos += (horiz / dist) * step;
    }
    pos
}

#[allow(clippy::too_many_arguments)]
fn step_deep_water(
    mut pos: Vec3,
    body: &mut KinematicBody,
    clamped_move: Vec3,
    intent: ActorIntent,
    root_delta: Vec3,
    tuning: MotorTuning,
    world: &CollisionWorld,
    water_y: f32,
    dt: f32,
    events: &mut Vec<MotorEvent>,
    exclude: Option<Entity>,
) -> Vec3 {
    let swim_surface_y = water_y - tuning.water_depth_chest;

    // Allow climbing out onto a shore/ledge when swimming and pressing jump.
    if intent.jump && matches!(body.state, MotorState::Swimming | MotorState::Diving) {
        body.state = MotorState::Swimming;
        let probe_dir = if clamped_move.length_squared() > 1e-4 {
            clamped_move
        } else {
            body.forward_xz()
        };
        let strict = probe_ledge_excluding(pos, probe_dir, body, tuning, world, exclude);
        let (tier, ledge_target) = match strict {
            (LedgeTier::StandardJump, None) => {
                match probe_water_shore(pos, probe_dir, body, tuning, world, water_y, exclude) {
                    Some((tier, target)) => (tier, Some(target)),
                    None => strict,
                }
            }
            other => other,
        };
        if let Some(target) = ledge_target
            && target.y - pos.y <= tuning.step_height + 0.05
        {
            pos = target;
            let floor_depth = water_y - pos.y;
            body.velocity = Vec3::ZERO;
            body.climb_tier = None;
            body.climb_target = None;
            body.state = if floor_depth >= tuning.water_depth_knee {
                MotorState::Wading
            } else {
                MotorState::Grounded
            };
            return pos;
        }
        match (tier, ledge_target) {
            (LedgeTier::Low | LedgeTier::Mid, Some(target)) => {
                body.state = MotorState::ClimbUp;
                body.climb_tier = Some(tier);
                body.climb_target = Some(target);
                body.velocity = Vec3::ZERO;
                events.push(MotorEvent::LedgeGrab {
                    height: target.y - pos.y,
                    tier,
                });
                return pos;
            }
            (LedgeTier::High, Some(target)) => {
                let height = target.y - pos.y;
                let leap_h = (height - 0.3).max(0.6);
                body.state = MotorState::JumpUp;
                body.climb_tier = Some(LedgeTier::High);
                body.velocity = Vec3::new(0.0, (2.0 * GRAVITY * leap_h).sqrt(), 0.0);
                body.fall_start_y = pos.y;
                body.climb_target = Some(target);
                events.push(MotorEvent::LedgeGrab { height, tier });
                return pos;
            }
            _ => {}
        }
    }

    body.climb_tier = None;

    // Determine Swimming vs Diving.
    if intent.dive_delta < -0.1 {
        body.state = MotorState::Diving;
    } else if body.state == MotorState::Diving {
        if intent.dive_delta > 0.1 && pos.y >= swim_surface_y - 0.12 {
            body.state = MotorState::Swimming;
        }
    } else {
        body.state = MotorState::Swimming;
    }

    let delta = if body.state == MotorState::Diving {
        let move_3d = Vec3::new(
            clamped_move.x,
            intent.dive_delta.clamp(-1.0, 1.0),
            clamped_move.z,
        );
        let dir = if move_3d.length_squared() > 1.0 {
            move_3d.normalize()
        } else {
            move_3d
        };
        let mut d = dir * (DIVE_SPEED * dt);
        let horizontal_root = Vec3::new(root_delta.x, 0.0, root_delta.z);
        if horizontal_root.length_squared() > 1e-8 {
            d.x = root_delta.x;
            d.z = root_delta.z;
        }
        body.velocity = d / dt;
        d
    } else {
        // Swimming at surface: smoothly buoy toward `swim_surface_y`.
        let buoy_dy = (swim_surface_y - pos.y).clamp(-SWIM_SPEED * dt, SWIM_SPEED * dt);
        let horiz = if root_delta.x * root_delta.x + root_delta.z * root_delta.z > 1e-8 {
            Vec3::new(root_delta.x, 0.0, root_delta.z)
        } else {
            clamped_move * (SWIM_SPEED * dt)
        };
        let d = Vec3::new(horiz.x, buoy_dy, horiz.z);
        body.velocity = d / dt;
        d
    };

    let before_move = pos;
    let result = try_move(pos, delta, body, world, exclude);
    pos = result.pos;

    // While swimming into a shoreline, automatically mantle onto low/mid shore shelves
    // when forward horizontal progress is blocked by the bank. Measure horizontal progress
    // so buoyancy bobbing does not mask the obstruction.
    let desired_horiz = Vec3::new(delta.x, 0.0, delta.z);
    let desired_len = desired_horiz.length();
    let forward_progress = if desired_len > 1e-5 {
        let moved = Vec3::new(pos.x - before_move.x, 0.0, pos.z - before_move.z);
        moved.dot(desired_horiz / desired_len)
    } else {
        0.0
    };
    if body.state == MotorState::Swimming
        && desired_len > 1e-4
        && forward_progress < desired_len * 0.5
    {
        let probe_dir = if clamped_move.length_squared() > 1e-4 {
            clamped_move
        } else {
            body.forward_xz()
        };
        if let Some((tier @ (LedgeTier::Low | LedgeTier::Mid), target)) =
            probe_water_shore(pos, probe_dir, body, tuning, world, water_y, exclude)
        {
            if target.y - pos.y <= tuning.step_height + 0.05 {
                pos = target;
                let floor_depth = water_y - pos.y;
                body.velocity = Vec3::ZERO;
                body.state = if floor_depth >= tuning.water_depth_knee {
                    MotorState::Wading
                } else {
                    MotorState::Grounded
                };
                return pos;
            }
            body.state = MotorState::ClimbUp;
            body.climb_tier = Some(tier);
            body.climb_target = Some(target);
            body.velocity = Vec3::ZERO;
            events.push(MotorEvent::LedgeGrab {
                height: target.y - pos.y,
                tier,
            });
            return pos;
        }
    }

    // Clamp below water surface while diving, and prevent sinking through the riverbed.
    if body.state == MotorState::Diving && pos.y > swim_surface_y {
        pos.y = swim_surface_y;
        body.state = MotorState::Swimming;
    }
    if let Some(floor) = world.raycast(pos + Vec3::Y * 0.5, Vec3::NEG_Y, 0.6, CollisionMask::SOLID)
        && pos.y < floor.point.y
    {
        pos.y = floor.point.y;
        body.ground_material = floor.material;
        body.ground_sector = floor.sector;
    }

    // Probe the riverbed from above the water surface at the current position and slightly
    // ahead. If it rises into wading/standing depth (or dry shoreline), transition out of
    // Swimming instead of trapping the actor. Starting at `water_y - 0.05` began underground
    // on sloped banks and missed the real floor.
    let exit_depth = tuning.water_depth_chest - WATER_EXIT_HYSTERESIS;
    let probe_steps: &[(f32, bool)] = if clamped_move.length_squared() > 1e-4 {
        &[(0.0, true), (0.45, false)]
    } else {
        &[(0.0, true)]
    };
    for &(offset, keep_xz) in probe_steps {
        let probe_pos = if offset > 0.0 {
            pos + clamped_move * offset
        } else {
            pos
        };
        let Some(floor) = probe_water_floor(probe_pos, water_y, tuning, world) else {
            continue;
        };
        if floor.normal.y < tuning.slide_begin_cos {
            continue;
        }
        let floor_depth = water_y - floor.point.y;
        if floor_depth <= exit_depth && floor.point.y <= water_y + 1.0 {
            if !keep_xz {
                pos.x = probe_pos.x;
                pos.z = probe_pos.z;
            }
            pos.y = floor.point.y;
            body.ground_material = floor.material;
            body.ground_sector = floor.sector;
            body.velocity = Vec3::ZERO;
            body.state = if floor_depth >= tuning.water_depth_knee {
                MotorState::Wading
            } else {
                MotorState::Grounded
            };
            break;
        }
    }

    pos
}

#[derive(Debug)]
struct MoveResult {
    pos: Vec3,
    hit_normals: SmallVec<[Vec3; 4]>,
}

/// Sub-stepped capsule translation with a 3-plane iterative collide-and-slide solver.
fn try_move(
    mut pos: Vec3,
    delta: Vec3,
    body: &KinematicBody,
    world: &CollisionWorld,
    exclude: Option<Entity>,
) -> MoveResult {
    let mut hit_normals: SmallVec<[Vec3; 4]> = SmallVec::new();
    if delta.length_squared() <= 1e-12 {
        return MoveResult { pos, hit_normals };
    }

    let mask = CollisionMask::SOLID | CollisionMask::ACTOR;
    let r = body.capsule_radius.max(0.10);
    let h = (2.0 * (body.capsule_half_segment + body.capsule_radius)).max(0.20);
    let horiz_len = Vec3::new(delta.x, 0.0, delta.z).length();
    let n_horiz = (horiz_len / (r * 0.5)).ceil() as u32;
    let n_vert = (delta.y.abs() / (0.5 * h)).ceil() as u32;
    let steps = n_horiz.max(n_vert).clamp(1, 32);
    let sub_delta = delta / (steps as f32);

    for _ in 0..steps {
        let mut remaining = sub_delta;
        let mut planes: SmallVec<[Vec3; 3]> = SmallVec::new();

        for attempt in 0..3 {
            if remaining.length_squared() <= 1e-12 {
                break;
            }
            let center = body.capsule_center(pos);
            let Some(hit) = world.cast_capsule_excluding(
                center,
                body.capsule_radius,
                body.capsule_half_segment,
                remaining,
                mask,
                exclude,
            ) else {
                pos += remaining;
                break;
            };

            if hit.initially_penetrating {
                // Validated depenetration: only accept a bounded pushout that actually reduces
                // the overlap and does not introduce a new solid collision.
                if let Some(push) = world.compute_capsule_depenetration(
                    center,
                    body.capsule_radius,
                    body.capsule_half_segment,
                    mask,
                    exclude,
                ) {
                    let old_len = push.length();
                    let bounded = push.clamp_length_max(r.max(0.2));
                    let new_center = center + bounded;
                    let after = world.compute_capsule_depenetration(
                        new_center,
                        body.capsule_radius,
                        body.capsule_half_segment,
                        mask,
                        exclude,
                    );
                    if after.is_none_or(|push_after| push_after.length() < old_len - 1e-4) {
                        pos += bounded;
                    }
                }
                let into = remaining.dot(hit.normal);
                if into < 0.0 {
                    remaining -= hit.normal * into;
                }
                planes.push(hit.normal);
                continue;
            }

            let seg_len = remaining.length().max(1e-6);
            let safe_toi = (hit.toi - SKIN_METERS / seg_len).clamp(0.0, 1.0);
            pos += remaining * safe_toi;
            let leftover = remaining * (1.0 - safe_toi);
            hit_normals.push(hit.normal);

            if attempt == 2 || leftover.length_squared() <= 1e-12 {
                break;
            }

            let mut slide = leftover;
            if let Some(&previous) = planes.last()
                && let Some(crease) = previous.cross(hit.normal).try_normalize()
            {
                // Second contact: slide along the crease line so corners remain smooth.
                slide = crease * slide.dot(crease);
                planes.push(hit.normal);
            } else {
                let into = slide.dot(hit.normal);
                if into < 0.0 {
                    slide -= hit.normal * into;
                }
                planes.push(hit.normal);
            }
            remaining = slide;
        }
    }

    MoveResult { pos, hit_normals }
}

#[inline]
fn base_move_speed(intent: ActorIntent, wading: bool) -> f32 {
    if let Some(speed) = intent.speed.filter(|s| s.is_finite() && *s > 0.0) {
        return speed * if wading { WADE_SPEED_FACTOR } else { 1.0 };
    }
    let base = if intent.sprint {
        SPRINT_SPEED
    } else if intent.sneak {
        SNEAK_SPEED
    } else {
        WALK_SPEED
    };
    if wading {
        base * WADE_SPEED_FACTOR
    } else {
        base
    }
}

/// Downward slope tangent vector: `n × (n × +Y)`.
#[inline]
fn downhill_tangent(normal: Vec3) -> Vec3 {
    normal.cross(normal.cross(Vec3::Y))
}
