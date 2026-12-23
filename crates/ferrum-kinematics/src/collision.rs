//! `parry3d` 0.31 collision world resource and pure spatial query API.

use std::collections::HashMap;

use bevy_ecs::prelude::{Entity, Resource};
use ferrum_assets::CollisionMeshData;
use ferrum_core::{MaterialGroup, SectorId};
use glam::{Quat, Vec3};
use parry3d::bounding_volume::{Aabb, BoundingVolume};
use parry3d::math::Pose;
use parry3d::partitioning::Bvh;
use parry3d::query::{
    Contact, Ray, RayCast, ShapeCastOptions, ShapeCastStatus, Unsupported, cast_shapes, contact,
};
use parry3d::shape::{Capsule, SharedShape, TriMesh};

use crate::ellipsoid::ActorEllipsoid;
use crate::layers::{CollisionMask, TriangleMeta};

/// Result of a ray intersection query against [`CollisionWorld`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub toi: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub material: MaterialGroup,
    pub sector: Option<SectorId>,
    pub entity: Option<Entity>,
    pub layer: CollisionMask,
}

/// Result of a swept capsule cast against [`CollisionWorld`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweepHit {
    pub toi: f32,
    pub witness: Vec3,
    pub normal: Vec3,
    pub material: MaterialGroup,
    pub sector: Option<SectorId>,
    pub entity: Option<Entity>,
    pub layer: CollisionMask,
    pub initially_penetrating: bool,
}

#[derive(Clone, Debug)]
struct DynamicCollider {
    entity: Entity,
    pose: Pose,
    shape: SharedShape,
    world_aabb: Aabb,
    material: MaterialGroup,
}

#[derive(Clone, Copy, Debug)]
struct TriggerCollider {
    entity: Entity,
    aabb: Aabb,
}

#[derive(Clone, Copy, Debug)]
struct ActorCollider {
    entity: Entity,
    center: Vec3,
    radius: f32,
    half_segment: f32,
    ellipsoid: ActorEllipsoid,
    world_aabb: Aabb,
}

/// World-wide collision and spatial query resource backed by `parry3d` 0.31 (`glam`-native).
#[derive(Resource, Debug, Default)]
pub struct CollisionWorld {
    landscape: Option<TriMesh>,
    landscape_meta: Vec<TriangleMeta>,
    water: Option<TriMesh>,

    dynamics: Vec<Option<DynamicCollider>>,
    dynamic_by_entity: HashMap<Entity, u32>,
    dynamic_free: Vec<u32>,
    dynamic_bvh: Bvh,

    triggers: Vec<Option<TriggerCollider>>,
    trigger_by_entity: HashMap<Entity, u32>,
    trigger_free: Vec<u32>,
    trigger_bvh: Bvh,

    actors: Vec<Option<ActorCollider>>,
    actor_by_entity: HashMap<Entity, u32>,
    actor_free: Vec<u32>,
    actor_bvh: Bvh,
}

impl CollisionWorld {
    /// Creates an empty collision world.
    pub fn new() -> Self {
        Self::default()
    }

    /// Populates landscape and water BVHs from decoded world collision mesh data.
    pub fn load_mesh_data(&mut self, mesh: &CollisionMeshData) {
        let meta: Vec<TriangleMeta> = mesh
            .landscape_meta
            .iter()
            .map(|m| TriangleMeta {
                material: m.material,
                sector: m.sector,
            })
            .collect();
        self.set_landscape(
            mesh.landscape_vertices.clone(),
            mesh.landscape_indices.clone(),
            meta,
        );
        self.set_water(mesh.water_vertices.clone(), mesh.water_indices.clone());
    }

    /// Replaces the static landscape `TriMesh` and per-triangle metadata.
    pub fn set_landscape(
        &mut self,
        vertices: Vec<Vec3>,
        indices: Vec<[u32; 3]>,
        meta: Vec<TriangleMeta>,
    ) {
        if indices.is_empty() || vertices.is_empty() {
            self.landscape = None;
            self.landscape_meta.clear();
            return;
        }
        if let Ok(trimesh) = TriMesh::new(vertices, indices) {
            self.landscape_meta = meta;
            self.landscape = Some(trimesh);
        } else {
            self.landscape = None;
            self.landscape_meta.clear();
        }
    }

    /// Replaces the dedicated water-surface `TriMesh`.
    pub fn set_water(&mut self, vertices: Vec<Vec3>, indices: Vec<[u32; 3]>) {
        if indices.is_empty() || vertices.is_empty() {
            self.water = None;
            return;
        }
        self.water = TriMesh::new(vertices, indices).ok();
    }

    /// Inserts or updates a dynamic VOB/prop/mover collider on `LAYER_DYNAMIC`.
    pub fn upsert_dynamic(
        &mut self,
        entity: Entity,
        pose: Pose,
        shape: SharedShape,
        material: MaterialGroup,
    ) {
        let world_aabb = shape.compute_aabb(&pose);
        let collider = DynamicCollider {
            entity,
            pose,
            shape,
            world_aabb,
            material,
        };
        if let Some(&leaf_id) = self.dynamic_by_entity.get(&entity) {
            self.dynamics[leaf_id as usize] = Some(collider);
            self.dynamic_bvh.insert(world_aabb, leaf_id);
        } else {
            let leaf_id = if let Some(free_id) = self.dynamic_free.pop() {
                self.dynamics[free_id as usize] = Some(collider);
                free_id
            } else {
                let id = self.dynamics.len() as u32;
                self.dynamics.push(Some(collider));
                id
            };
            self.dynamic_by_entity.insert(entity, leaf_id);
            self.dynamic_bvh.insert(world_aabb, leaf_id);
        }
    }

    /// Builds a `TriMesh` collider from raw vertices/indices and registers it on `LAYER_DYNAMIC`.
    pub fn upsert_dynamic_trimesh(
        &mut self,
        entity: Entity,
        translation: Vec3,
        rotation: Quat,
        vertices: Vec<Vec3>,
        indices: Vec<[u32; 3]>,
        material: MaterialGroup,
    ) {
        if vertices.is_empty() || indices.is_empty() {
            return;
        }
        if let Ok(trimesh) = TriMesh::new(vertices, indices) {
            let pose = Pose::from_parts(translation, rotation);
            self.upsert_dynamic(entity, pose, SharedShape::new(trimesh), material);
        }
    }

    /// Removes a dynamic collider by entity, if present.
    pub fn remove_dynamic(&mut self, entity: Entity) {
        if let Some(leaf_id) = self.dynamic_by_entity.remove(&entity) {
            self.dynamics[leaf_id as usize] = None;
            self.dynamic_bvh.remove(leaf_id);
            self.dynamic_free.push(leaf_id);
        }
    }

    /// Inserts or updates a sensor AABB on `LAYER_TRIGGER`.
    pub fn upsert_trigger(&mut self, entity: Entity, min: Vec3, max: Vec3) {
        let aabb = Aabb::new(min.min(max), min.max(max));
        let collider = TriggerCollider { entity, aabb };
        if let Some(&leaf_id) = self.trigger_by_entity.get(&entity) {
            self.triggers[leaf_id as usize] = Some(collider);
            self.trigger_bvh.insert(aabb, leaf_id);
        } else {
            let leaf_id = if let Some(free_id) = self.trigger_free.pop() {
                self.triggers[free_id as usize] = Some(collider);
                free_id
            } else {
                let id = self.triggers.len() as u32;
                self.triggers.push(Some(collider));
                id
            };
            self.trigger_by_entity.insert(entity, leaf_id);
            self.trigger_bvh.insert(aabb, leaf_id);
        }
    }

    /// Removes a trigger sensor AABB by entity, if present.
    pub fn remove_trigger(&mut self, entity: Entity) {
        if let Some(leaf_id) = self.trigger_by_entity.remove(&entity) {
            self.triggers[leaf_id as usize] = None;
            self.trigger_bvh.remove(leaf_id);
            self.trigger_free.push(leaf_id);
        }
    }

    /// Inserts or updates a kinematic actor collider on `LAYER_ACTOR`.
    pub fn upsert_actor(
        &mut self,
        entity: Entity,
        center: Vec3,
        radius: f32,
        half_segment: f32,
        ellipsoid: ActorEllipsoid,
    ) {
        let half_ext = Vec3::new(radius, half_segment + radius, radius);
        let cap_aabb = Aabb::new(center - half_ext, center + half_ext);
        let ell_r = ellipsoid.max_xz_radius();
        let ell_ext = Vec3::new(ell_r, ellipsoid.half_extents.y.max(0.0), ell_r);
        let ell_aabb = Aabb::new(ellipsoid.center - ell_ext, ellipsoid.center + ell_ext);
        let world_aabb = cap_aabb.merged(&ell_aabb);

        let collider = ActorCollider {
            entity,
            center,
            radius,
            half_segment,
            ellipsoid,
            world_aabb,
        };
        if let Some(&leaf_id) = self.actor_by_entity.get(&entity) {
            self.actors[leaf_id as usize] = Some(collider);
            self.actor_bvh.insert(world_aabb, leaf_id);
        } else {
            let leaf_id = if let Some(free_id) = self.actor_free.pop() {
                self.actors[free_id as usize] = Some(collider);
                free_id
            } else {
                let id = self.actors.len() as u32;
                self.actors.push(Some(collider));
                id
            };
            self.actor_by_entity.insert(entity, leaf_id);
            self.actor_bvh.insert(world_aabb, leaf_id);
        }
    }

    /// Removes an actor collider by entity, if present.
    pub fn remove_actor(&mut self, entity: Entity) {
        if let Some(leaf_id) = self.actor_by_entity.remove(&entity) {
            self.actors[leaf_id as usize] = None;
            self.actor_bvh.remove(leaf_id);
            self.actor_free.push(leaf_id);
        }
    }

    /// Casts a ray against layers matching `mask` up to `max_toi` meters.
    pub fn raycast(
        &self,
        origin: Vec3,
        dir: Vec3,
        max_toi: f32,
        mask: CollisionMask,
    ) -> Option<RayHit> {
        self.raycast_excluding(origin, dir, max_toi, mask, None)
    }

    /// Casts a ray against layers matching `mask`, optionally skipping one entity (e.g. self/owner).
    pub fn raycast_excluding(
        &self,
        origin: Vec3,
        dir: Vec3,
        max_toi: f32,
        mask: CollisionMask,
        exclude: Option<Entity>,
    ) -> Option<RayHit> {
        self.raycast_excluding_all(origin, dir, max_toi, mask, exclude.as_slice())
    }

    pub fn raycast_excluding_all(
        &self,
        origin: Vec3,
        dir: Vec3,
        max_toi: f32,
        mask: CollisionMask,
        exclude: &[Entity],
    ) -> Option<RayHit> {
        if max_toi <= 0.0 || !max_toi.is_finite() {
            return None;
        }
        let dir_len = dir.length();
        if dir_len <= 1e-6 {
            return None;
        }
        let unit_dir = dir / dir_len;
        let ray = Ray::new(origin, unit_dir);
        let mut best_toi = max_toi;
        let mut best: Option<RayHit> = None;

        // 1. Landscape TriMesh (via BVH cast_ray so we get the exact triangle index in O(1))
        if mask.contains(CollisionMask::LANDSCAPE)
            && let Some(ref trimesh) = self.landscape
            && let Some((tri_idx, toi)) = trimesh.bvh().cast_ray(&ray, best_toi, |tri_idx, cur| {
                trimesh.triangle(tri_idx).cast_local_ray(&ray, cur, true)
            })
        {
            best_toi = toi;
            let tri = trimesh.triangle(tri_idx);
            let normal = tri
                .cast_local_ray_and_get_normal(&ray, toi + 1e-3, true)
                .map_or_else(
                    || tri.normal().unwrap_or(Vec3::Y),
                    |hit| normalize_or_up(hit.normal),
                );
            let meta = self.triangle_meta(tri_idx);
            best = Some(RayHit {
                toi,
                point: ray.point_at(toi),
                normal,
                material: meta.material,
                sector: meta.sector,
                entity: None,
                layer: CollisionMask::LANDSCAPE,
            });
        }

        // 2. Water TriMesh
        if mask.contains(CollisionMask::WATER)
            && let Some(ref water) = self.water
            && let Some(hit) = water.cast_ray_and_get_normal(&Pose::IDENTITY, &ray, best_toi, false)
        {
            best_toi = hit.time_of_impact;
            best = Some(RayHit {
                toi: hit.time_of_impact,
                point: ray.point_at(hit.time_of_impact),
                normal: normalize_or_up(hit.normal),
                material: MaterialGroup::Water,
                sector: None,
                entity: None,
                layer: CollisionMask::WATER,
            });
        }

        let ray_aabb = ray_segment_aabb(origin, unit_dir, best_toi);

        // 3. Dynamic VOB colliders
        if mask.contains(CollisionMask::DYNAMIC) && !self.dynamic_by_entity.is_empty() {
            for leaf_id in self.dynamic_bvh.intersect_aabb(&ray_aabb) {
                let Some(ref dyn_col) = self.dynamics[leaf_id as usize] else {
                    continue;
                };
                if exclude.contains(&dyn_col.entity) {
                    continue;
                }
                if let Some(hit) =
                    dyn_col
                        .shape
                        .cast_ray_and_get_normal(&dyn_col.pose, &ray, best_toi, true)
                {
                    best_toi = hit.time_of_impact;
                    best = Some(RayHit {
                        toi: hit.time_of_impact,
                        point: ray.point_at(hit.time_of_impact),
                        normal: normalize_or_up(hit.normal),
                        material: dyn_col.material,
                        sector: None,
                        entity: Some(dyn_col.entity),
                        layer: CollisionMask::DYNAMIC,
                    });
                }
            }
        }

        // 4. Actor capsules
        if mask.contains(CollisionMask::ACTOR) && !self.actor_by_entity.is_empty() {
            for leaf_id in self.actor_bvh.intersect_aabb(&ray_aabb) {
                let Some(actor) = self.actors[leaf_id as usize] else {
                    continue;
                };
                if exclude.contains(&actor.entity) {
                    continue;
                }
                let capsule = Capsule::new_y(actor.half_segment.max(0.0), actor.radius.max(1e-3));
                let pose = Pose::from_translation(actor.center);
                if let Some(hit) = capsule.cast_ray_and_get_normal(&pose, &ray, best_toi, true) {
                    best_toi = hit.time_of_impact;
                    best = Some(RayHit {
                        toi: hit.time_of_impact,
                        point: ray.point_at(hit.time_of_impact),
                        normal: normalize_or_up(hit.normal),
                        material: MaterialGroup::Undefined,
                        sector: None,
                        entity: Some(actor.entity),
                        layer: CollisionMask::ACTOR,
                    });
                }
            }
        }

        // 5. Trigger AABBs
        if mask.contains(CollisionMask::TRIGGER) && !self.trigger_by_entity.is_empty() {
            for leaf_id in self.trigger_bvh.intersect_aabb(&ray_aabb) {
                let Some(trigger) = self.triggers[leaf_id as usize] else {
                    continue;
                };
                if exclude.contains(&trigger.entity) {
                    continue;
                }
                if let Some(hit) =
                    trigger
                        .aabb
                        .cast_ray_and_get_normal(&Pose::IDENTITY, &ray, best_toi, true)
                {
                    best_toi = hit.time_of_impact;
                    best = Some(RayHit {
                        toi: hit.time_of_impact,
                        point: ray.point_at(hit.time_of_impact),
                        normal: normalize_or_up(hit.normal),
                        material: MaterialGroup::Undefined,
                        sector: None,
                        entity: Some(trigger.entity),
                        layer: CollisionMask::TRIGGER,
                    });
                }
            }
        }

        best
    }

    /// Casts an upward ray against `LAYER_WATER` from `origin` (starting slightly below
    /// `origin.y` to catch surface skimming), returning the world-space water surface Y
    /// if water is found below any solid ceiling above `origin.y`.
    pub fn water_ray(&self, origin: Vec3, max_height: f32) -> Option<f32> {
        let below_margin = 0.5;
        let probe_start = origin - Vec3::Y * below_margin;
        let water_hit = self.raycast(
            probe_start,
            Vec3::Y,
            max_height + below_margin,
            CollisionMask::WATER,
        )?;
        let water_y = water_hit.point.y;
        let above_origin = water_y - (origin.y + 0.05);
        if above_origin > 1e-3
            && let Some(ceiling) = self.raycast(
                origin + Vec3::Y * 0.05,
                Vec3::Y,
                above_origin,
                CollisionMask::SOLID,
            )
            && ceiling.toi < above_origin - 1e-3
        {
            return None;
        }
        Some(water_y)
    }

    /// Sweeps a vertical capsule of `(radius, half_segment)` along `delta`.
    pub fn cast_capsule(
        &self,
        center: Vec3,
        radius: f32,
        half_segment: f32,
        delta: Vec3,
        mask: CollisionMask,
    ) -> Option<SweepHit> {
        self.cast_capsule_excluding(center, radius, half_segment, delta, mask, None)
    }

    /// Sweeps a vertical capsule along `delta`, optionally excluding one entity.
    pub fn cast_capsule_excluding(
        &self,
        center: Vec3,
        radius: f32,
        half_segment: f32,
        delta: Vec3,
        mask: CollisionMask,
        exclude: Option<Entity>,
    ) -> Option<SweepHit> {
        self.cast_capsule_excluding_all(
            center,
            radius,
            half_segment,
            delta,
            mask,
            exclude.as_slice(),
        )
    }

    pub fn cast_capsule_excluding_all(
        &self,
        center: Vec3,
        radius: f32,
        half_segment: f32,
        delta: Vec3,
        mask: CollisionMask,
        exclude: &[Entity],
    ) -> Option<SweepHit> {
        if !center.is_finite()
            || !delta.is_finite()
            || !radius.is_finite()
            || !half_segment.is_finite()
        {
            return None;
        }
        let capsule = Capsule::new_y(half_segment.max(0.0), radius.max(1e-3));
        let start_pose = Pose::from_translation(center);
        let mut best_toi = 1.0f32;
        let mut best: Option<SweepHit> = None;

        let make_options = |max_toi: f32| ShapeCastOptions {
            max_time_of_impact: max_toi,
            target_distance: 0.0,
            stop_at_penetration: true,
            compute_impact_geometry_on_penetration: true,
        };

        // 1. Landscape TriMesh
        if mask.contains(CollisionMask::LANDSCAPE)
            && let Some(ref trimesh) = self.landscape
            && let Ok(Some(hit)) = cast_shapes(
                &start_pose,
                delta,
                &capsule,
                &Pose::IDENTITY,
                Vec3::ZERO,
                trimesh,
                make_options(best_toi),
            )
        {
            best_toi = hit.time_of_impact;
            // Normal points from landscape (shape2) outward toward the capsule.
            let normal = normalize_or_up(hit.normal2);
            let witness = hit.witness2;
            let meta = self.probe_landscape_meta(witness, normal);
            best = Some(SweepHit {
                toi: hit.time_of_impact,
                witness,
                normal,
                material: meta.material,
                sector: meta.sector,
                entity: None,
                layer: CollisionMask::LANDSCAPE,
                initially_penetrating: hit.status == ShapeCastStatus::PenetratingOrWithinTargetDist,
            });
        }

        // Compute swept capsule world AABB for BVH broadphase queries.
        let half_ext = Vec3::new(radius, half_segment + radius, radius);
        let start_aabb = Aabb::new(center - half_ext, center + half_ext);
        let end_center = center + delta * best_toi;
        let end_aabb = Aabb::new(end_center - half_ext, end_center + half_ext);
        let swept_aabb = start_aabb.merged(&end_aabb);

        // 2. Dynamic VOB colliders
        if mask.contains(CollisionMask::DYNAMIC) && !self.dynamic_by_entity.is_empty() {
            for leaf_id in self.dynamic_bvh.intersect_aabb(&swept_aabb) {
                let Some(ref dyn_col) = self.dynamics[leaf_id as usize] else {
                    continue;
                };
                if exclude.contains(&dyn_col.entity) {
                    continue;
                }
                if let Ok(Some(hit)) = cast_shapes(
                    &start_pose,
                    delta,
                    &capsule,
                    &dyn_col.pose,
                    Vec3::ZERO,
                    dyn_col.shape.as_ref(),
                    make_options(best_toi),
                ) {
                    best_toi = hit.time_of_impact;
                    let normal = normalize_or_up(dyn_col.pose.rotation * hit.normal2);
                    let witness = dyn_col.pose.transform_point(hit.witness2);
                    best = Some(SweepHit {
                        toi: hit.time_of_impact,
                        witness,
                        normal,
                        material: dyn_col.material,
                        sector: None,
                        entity: Some(dyn_col.entity),
                        layer: CollisionMask::DYNAMIC,
                        initially_penetrating: hit.status
                            == ShapeCastStatus::PenetratingOrWithinTargetDist,
                    });
                }
            }
        }

        // 3. Actor capsules
        if mask.contains(CollisionMask::ACTOR) && !self.actor_by_entity.is_empty() {
            for leaf_id in self.actor_bvh.intersect_aabb(&swept_aabb) {
                let Some(actor) = self.actors[leaf_id as usize] else {
                    continue;
                };
                if exclude.contains(&actor.entity) {
                    continue;
                }
                let other_cap = Capsule::new_y(actor.half_segment.max(0.0), actor.radius.max(1e-3));
                let other_pose = Pose::from_translation(actor.center);
                if let Ok(Some(hit)) = cast_shapes(
                    &start_pose,
                    delta,
                    &capsule,
                    &other_pose,
                    Vec3::ZERO,
                    &other_cap,
                    make_options(best_toi),
                ) {
                    best_toi = hit.time_of_impact;
                    let normal = normalize_or_up(hit.normal2);
                    let witness = other_pose.transform_point(hit.witness2);
                    best = Some(SweepHit {
                        toi: hit.time_of_impact,
                        witness,
                        normal,
                        material: MaterialGroup::Undefined,
                        sector: None,
                        entity: Some(actor.entity),
                        layer: CollisionMask::ACTOR,
                        initially_penetrating: hit.status
                            == ShapeCastStatus::PenetratingOrWithinTargetDist,
                    });
                }
            }
        }

        best
    }

    /// Computes a minimal world-space depenetration pushout for a capsule overlapping solids.
    ///
    /// Returns `None` when no matching collider penetrates the capsule beyond numeric epsilon.
    pub fn compute_capsule_depenetration(
        &self,
        center: Vec3,
        radius: f32,
        half_segment: f32,
        mask: CollisionMask,
        exclude: Option<Entity>,
    ) -> Option<Vec3> {
        self.compute_capsule_depenetration_all(
            center,
            radius,
            half_segment,
            mask,
            exclude.as_slice(),
        )
    }

    pub fn compute_capsule_depenetration_all(
        &self,
        center: Vec3,
        radius: f32,
        half_segment: f32,
        mask: CollisionMask,
        exclude: &[Entity],
    ) -> Option<Vec3> {
        if !center.is_finite() || !radius.is_finite() || !half_segment.is_finite() {
            return None;
        }
        let capsule = Capsule::new_y(half_segment.max(0.0), radius.max(1e-3));
        let pose = Pose::from_translation(center);
        let prediction = 0.05f32;
        let mut deepest: Option<(f32, Vec3)> = None;

        let mut consider = |contact_result: Result<Option<Contact>, Unsupported>| {
            if let Ok(Some(contact)) = contact_result
                && contact.dist < -1e-5
            {
                let depth = -contact.dist;
                if deepest.is_none_or(|(best_depth, _)| depth > best_depth) {
                    // `normal1` points from the capsule toward the obstacle; moving opposite by
                    // the penetration depth separates the shapes.
                    deepest = Some((depth, contact.normal1 * contact.dist));
                }
            }
        };

        if mask.contains(CollisionMask::LANDSCAPE)
            && let Some(ref trimesh) = self.landscape
        {
            consider(contact(
                &pose,
                &capsule,
                &Pose::IDENTITY,
                trimesh,
                prediction,
            ));
        }

        if mask.contains(CollisionMask::DYNAMIC) && !self.dynamic_by_entity.is_empty() {
            let half_ext = Vec3::new(radius, half_segment + radius, radius);
            let query_aabb = Aabb::new(
                center - half_ext - Vec3::splat(prediction),
                center + half_ext + Vec3::splat(prediction),
            );
            for leaf_id in self.dynamic_bvh.intersect_aabb(&query_aabb) {
                let Some(ref dyn_col) = self.dynamics[leaf_id as usize] else {
                    continue;
                };
                if exclude.contains(&dyn_col.entity) {
                    continue;
                }
                consider(contact(
                    &pose,
                    &capsule,
                    &dyn_col.pose,
                    dyn_col.shape.as_ref(),
                    prediction,
                ));
            }
        }

        if mask.contains(CollisionMask::ACTOR) && !self.actor_by_entity.is_empty() {
            let half_ext = Vec3::new(radius, half_segment + radius, radius);
            let query_aabb = Aabb::new(
                center - half_ext - Vec3::splat(prediction),
                center + half_ext + Vec3::splat(prediction),
            );
            for leaf_id in self.actor_bvh.intersect_aabb(&query_aabb) {
                let Some(actor) = self.actors[leaf_id as usize] else {
                    continue;
                };
                if exclude.contains(&actor.entity) {
                    continue;
                }
                let other_cap = Capsule::new_y(actor.half_segment.max(0.0), actor.radius.max(1e-3));
                let other_pose = Pose::from_translation(actor.center);
                consider(contact(
                    &pose,
                    &capsule,
                    &other_pose,
                    &other_cap,
                    prediction,
                ));
            }
        }

        deepest.map(|(_, push)| push)
    }

    /// Returns entities within `radius` meters of `center` matching `mask`.
    pub fn overlap_sphere(
        &self,
        center: Vec3,
        radius: f32,
        mask: CollisionMask,
        out: &mut Vec<Entity>,
    ) {
        out.clear();
        if radius < 0.0 || !radius.is_finite() {
            return;
        }
        let ext = Vec3::splat(radius);
        let query_aabb = Aabb::new(center - ext, center + ext);
        let radius_sq = radius * radius;

        if mask.contains(CollisionMask::DYNAMIC) && !self.dynamic_by_entity.is_empty() {
            for leaf_id in self.dynamic_bvh.intersect_aabb(&query_aabb) {
                let Some(ref dyn_col) = self.dynamics[leaf_id as usize] else {
                    continue;
                };
                if aabb_distance_sq(&dyn_col.world_aabb, center) <= radius_sq {
                    out.push(dyn_col.entity);
                }
            }
        }

        if mask.contains(CollisionMask::ACTOR) && !self.actor_by_entity.is_empty() {
            for leaf_id in self.actor_bvh.intersect_aabb(&query_aabb) {
                let Some(actor) = self.actors[leaf_id as usize] else {
                    continue;
                };
                if aabb_distance_sq(&actor.world_aabb, center) <= radius_sq {
                    out.push(actor.entity);
                }
            }
        }

        if mask.contains(CollisionMask::TRIGGER) && !self.trigger_by_entity.is_empty() {
            for leaf_id in self.trigger_bvh.intersect_aabb(&query_aabb) {
                let Some(trigger) = self.triggers[leaf_id as usize] else {
                    continue;
                };
                if aabb_distance_sq(&trigger.aabb, center) <= radius_sq {
                    out.push(trigger.entity);
                }
            }
        }
    }

    /// Returns `true` if the segment from `a` to `b` is unobstructed by `mask`.
    pub fn has_los(&self, a: Vec3, b: Vec3, mask: CollisionMask) -> bool {
        let delta = b - a;
        let len = delta.length();
        if len <= 1e-5 {
            return true;
        }
        self.raycast(a, delta / len, len, mask).is_none()
    }

    /// Returns the vertical capsule center of a registered actor collider.
    pub fn actor_center(&self, entity: Entity) -> Option<Vec3> {
        self.actor_by_entity
            .get(&entity)
            .and_then(|&leaf| self.actors[leaf as usize])
            .map(|actor| actor.center)
    }

    /// Returns `true` when static landscape collision geometry is loaded.
    pub fn has_landscape(&self) -> bool {
        self.landscape.is_some()
    }

    /// Number of tracked landscape triangles.
    pub fn landscape_triangle_count(&self) -> usize {
        self.landscape_meta.len()
    }

    /// Returns `true` when water collision geometry is loaded.
    pub fn has_water(&self) -> bool {
        self.water.is_some()
    }

    /// Number of registered dynamic colliders.
    pub fn dynamic_count(&self) -> usize {
        self.dynamic_by_entity.len()
    }

    /// Number of registered trigger sensor volumes.
    pub fn trigger_count(&self) -> usize {
        self.trigger_by_entity.len()
    }

    /// Collects actor ellipsoids whose collider AABB intersects the sphere around center.
    pub fn overlap_actor_ellipsoids(
        &self,
        center: Vec3,
        radius: f32,
        out: &mut Vec<(Entity, ActorEllipsoid)>,
    ) {
        if self.actor_by_entity.is_empty() || !center.is_finite() || radius <= 0.0 {
            return;
        }
        let extent = Vec3::splat(radius.max(0.1));
        let aabb = Aabb::new(center - extent, center + extent);
        for leaf_id in self.actor_bvh.intersect_aabb(&aabb) {
            let Some(actor) = self.actors.get(leaf_id as usize).and_then(Option::as_ref) else {
                continue;
            };
            out.push((actor.entity, actor.ellipsoid));
        }
    }

    /// Number of registered actor colliders.
    pub fn actor_count(&self) -> usize {
        self.actor_by_entity.len()
    }

    /// Iterates over all registered actor entities and their oriented ellipsoids.
    pub fn iter_actor_ellipsoids(&self) -> impl Iterator<Item = (Entity, ActorEllipsoid)> + '_ {
        self.actors
            .iter()
            .filter_map(|slot| slot.map(|a| (a.entity, a.ellipsoid)))
    }

    /// O(1) lookup of per-triangle metadata from a landscape triangle index.
    fn triangle_meta(&self, tri_idx: u32) -> TriangleMeta {
        self.landscape_meta
            .get(tri_idx as usize)
            .copied()
            .unwrap_or_default()
    }

    /// Probes the landscape triangle metadata at a capsule witness point via a tiny local ray.
    fn probe_landscape_meta(&self, witness: Vec3, normal: Vec3) -> TriangleMeta {
        let Some(ref trimesh) = self.landscape else {
            return TriangleMeta::default();
        };
        let ray = Ray::new(witness + normal * 0.05, -normal);
        trimesh
            .bvh()
            .cast_ray(&ray, 0.15, |tri_idx, cur| {
                trimesh.triangle(tri_idx).cast_local_ray(&ray, cur, true)
            })
            .map_or_else(TriangleMeta::default, |(tri_idx, _)| {
                self.triangle_meta(tri_idx)
            })
    }
}

#[inline]
fn normalize_or_up(v: Vec3) -> Vec3 {
    v.try_normalize().unwrap_or(Vec3::Y)
}

#[inline]
fn ray_segment_aabb(origin: Vec3, unit_dir: Vec3, max_toi: f32) -> Aabb {
    let end = origin + unit_dir * max_toi;
    Aabb::new(origin.min(end), origin.max(end))
}

#[inline]
fn aabb_distance_sq(aabb: &Aabb, point: Vec3) -> f32 {
    let clamped = point.clamp(aabb.mins, aabb.maxs);
    point.distance_squared(clamped)
}
