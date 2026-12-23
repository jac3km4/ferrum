#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

use bevy_ecs::prelude::Entity;
use ferrum_core::MaterialGroup;
use ferrum_kinematics::{ActorEllipsoid, CollisionWorld, KinematicBody, TriangleMeta};
use glam::Vec3;

pub(crate) const DT: f32 = 1.0 / 60.0;

pub(crate) struct ArenaBuilder {
    verts: Vec<Vec3>,
    idxs: Vec<[u32; 3]>,
    meta: Vec<TriangleMeta>,
    water_verts: Vec<Vec3>,
    water_idxs: Vec<[u32; 3]>,
}

impl ArenaBuilder {
    pub(crate) fn new() -> Self {
        Self {
            verts: Vec::new(),
            idxs: Vec::new(),
            meta: Vec::new(),
            water_verts: Vec::new(),
            water_idxs: Vec::new(),
        }
    }

    pub(crate) fn add_quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, material: MaterialGroup) {
        let base = self.verts.len() as u32;
        self.verts.extend_from_slice(&[a, b, c, d]);
        self.idxs.push([base, base + 1, base + 2]);
        self.idxs.push([base, base + 2, base + 3]);
        let meta = TriangleMeta {
            material,
            sector: None,
        };
        self.meta.push(meta);
        self.meta.push(meta);
    }

    /// Adds a solid axis-aligned box with outward-facing CCW quads.
    pub(crate) fn add_box(&mut self, min: Vec3, max: Vec3, material: MaterialGroup) {
        // Top (+Y)
        self.add_quad(
            Vec3::new(min.x, max.y, min.z),
            Vec3::new(min.x, max.y, max.z),
            Vec3::new(max.x, max.y, max.z),
            Vec3::new(max.x, max.y, min.z),
            material,
        );
        // Front (+Z)
        self.add_quad(
            Vec3::new(min.x, min.y, max.z),
            Vec3::new(max.x, min.y, max.z),
            Vec3::new(max.x, max.y, max.z),
            Vec3::new(min.x, max.y, max.z),
            material,
        );
        // Back (-Z)
        self.add_quad(
            Vec3::new(max.x, min.y, min.z),
            Vec3::new(min.x, min.y, min.z),
            Vec3::new(min.x, max.y, min.z),
            Vec3::new(max.x, max.y, min.z),
            material,
        );
        // Left (-X)
        self.add_quad(
            Vec3::new(min.x, min.y, min.z),
            Vec3::new(min.x, min.y, max.z),
            Vec3::new(min.x, max.y, max.z),
            Vec3::new(min.x, max.y, min.z),
            material,
        );
        // Right (+X)
        self.add_quad(
            Vec3::new(max.x, min.y, max.z),
            Vec3::new(max.x, min.y, min.z),
            Vec3::new(max.x, max.y, min.z),
            Vec3::new(max.x, max.y, max.z),
            material,
        );
    }

    pub(crate) fn add_water_quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3) {
        let base = self.water_verts.len() as u32;
        self.water_verts.extend_from_slice(&[a, b, c, d]);
        self.water_idxs.push([base, base + 1, base + 2]);
        self.water_idxs.push([base, base + 2, base + 3]);
    }

    pub(crate) fn build(self) -> CollisionWorld {
        let mut world = CollisionWorld::new();
        world.set_landscape(self.verts, self.idxs, self.meta);
        world.set_water(self.water_verts, self.water_idxs);
        world
    }
}

pub(crate) fn build_ramp_world(angle_deg: f32) -> CollisionWorld {
    let mut arena = ArenaBuilder::new();
    let rad = angle_deg.to_radians();
    let run = 20.0;
    let rise = run * rad.tan();
    // Ramp descending along +X: x=0 at y=rise, x=run at y=0
    arena.add_quad(
        Vec3::new(0.0, rise, -10.0),
        Vec3::new(0.0, rise, 10.0),
        Vec3::new(run, 0.0, 10.0),
        Vec3::new(run, 0.0, -10.0),
        MaterialGroup::Stone,
    );
    // Flat runout at y=0 from x=run to x=run+20
    arena.add_quad(
        Vec3::new(run, 0.0, -10.0),
        Vec3::new(run, 0.0, 10.0),
        Vec3::new(run + 20.0, 0.0, 10.0),
        Vec3::new(run + 20.0, 0.0, -10.0),
        MaterialGroup::Earth,
    );
    arena.build()
}

pub(crate) fn register_static_actor(world: &mut CollisionWorld, foot_pos: Vec3) -> Entity {
    let entity = Entity::from_bits(0xA11C_E001);
    let body = KinematicBody::humanoid();
    let ellipsoid = ActorEllipsoid {
        center: foot_pos + Vec3::Y * (body.height * 0.5),
        half_extents: Vec3::new(body.capsule_radius, body.height * 0.5, body.capsule_radius),
        yaw: 0.0,
    };
    world.upsert_actor(
        entity,
        body.capsule_center(foot_pos),
        body.capsule_radius,
        body.capsule_half_segment,
        ellipsoid,
    );
    entity
}

pub(crate) fn build_gentle_uphill() -> CollisionWorld {
    let mut arena = ArenaBuilder::new();
    let slope = 10.0f32.to_radians().tan();
    let (x0, x1) = (-5.0f32, 5.0f32);
    arena.add_quad(
        Vec3::new(x0, x0 * slope, -10.0),
        Vec3::new(x0, x0 * slope, 10.0),
        Vec3::new(x1, x1 * slope, 10.0),
        Vec3::new(x1, x1 * slope, -10.0),
        MaterialGroup::Stone,
    );
    arena.build()
}
