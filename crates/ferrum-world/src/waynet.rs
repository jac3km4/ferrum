//! Immutable `WayNet` navigation graph, pure A* pathfinder, and `FreePoint` reservation registry.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

use bevy_ecs::prelude::{Entity, Resource};
use compact_str::CompactString;
use ferrum_assets::{VobData, WayEdgeData, WayNodeData};
use ferrum_core::{FreePointId, WaypointId};
use glam::Vec3;

/// Single waypoint node in the immutable [`WayNet`] graph.
#[derive(Clone, Debug)]
pub struct WayNode {
    pub id: WaypointId,
    pub name: CompactString,
    pub position: Vec3,
    pub direction: Vec3,
    pub under_water: bool,
}

/// Reusable scratch buffers for zero-allocation A* queries on `&WayNet`.
#[derive(Clone, Debug, Default)]
pub struct PathScratch {
    pub g_score: Vec<f32>,
    pub came_from: Vec<u32>,
    pub visited_gen: Vec<u32>,
    pub generation: u32,
    open: BinaryHeap<OpenEntry>,
}

#[derive(Clone, Copy, Debug)]
struct OpenEntry {
    f_score: f32,
    g_score: f32,
    node: u32,
}

impl PartialEq for OpenEntry {
    fn eq(&self, other: &Self) -> bool {
        self.node == other.node && self.f_score.to_bits() == other.f_score.to_bits()
    }
}

impl Eq for OpenEntry {}

impl Ord for OpenEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap ordering: smallest f_score popped first.
        other
            .f_score
            .total_cmp(&self.f_score)
            .then_with(|| other.node.cmp(&self.node))
    }
}

impl PartialOrd for OpenEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Immutable navigation graph loaded from a `.ZEN` world.
#[derive(Resource, Clone, Debug, Default)]
pub struct WayNet {
    nodes: Vec<WayNode>,
    adjacency_offsets: Vec<u32>,
    adjacency_targets: Vec<WaypointId>,
    by_name: HashMap<CompactString, WaypointId>,
}

impl WayNet {
    /// Builds a CSR-encoded immutable `WayNet` from decoded `.ZEN` nodes and undirected edges.
    pub fn from_world_data(nodes_in: &[WayNodeData], edges_in: &[WayEdgeData]) -> Self {
        let count = nodes_in.len();
        let mut nodes = Vec::with_capacity(count);
        let mut by_name = HashMap::with_capacity(count);

        for (i, n) in nodes_in.iter().enumerate() {
            let id = WaypointId(i as u32);
            by_name.insert(n.name.to_ascii_uppercase(), id);
            nodes.push(WayNode {
                id,
                name: n.name.clone(),
                position: n.position,
                direction: n.direction,
                under_water: n.under_water,
            });
        }

        let mut degrees = vec![0u32; count];
        for edge in edges_in {
            let a = edge.from as usize;
            let b = edge.to as usize;
            if a < count && b < count && a != b {
                degrees[a] += 1;
                degrees[b] += 1;
            }
        }

        let mut adjacency_offsets = Vec::with_capacity(count + 1);
        let mut total_directed = 0u32;
        for deg in &degrees {
            adjacency_offsets.push(total_directed);
            total_directed = total_directed.saturating_add(*deg);
        }
        adjacency_offsets.push(total_directed);

        let mut adjacency_targets = vec![WaypointId(0); total_directed as usize];
        let mut write_cursor = adjacency_offsets[..count].to_vec();

        for edge in edges_in {
            let a = edge.from as usize;
            let b = edge.to as usize;
            if a < count && b < count && a != b {
                let pos_a = write_cursor[a] as usize;
                adjacency_targets[pos_a] = WaypointId(edge.to);
                write_cursor[a] += 1;

                let pos_b = write_cursor[b] as usize;
                adjacency_targets[pos_b] = WaypointId(edge.from);
                write_cursor[b] += 1;
            }
        }

        Self {
            nodes,
            adjacency_offsets,
            adjacency_targets,
            by_name,
        }
    }

    /// Looks up a waypoint by case-insensitive name.
    pub fn find_by_name(&self, name: &str) -> Option<WaypointId> {
        self.by_name
            .get(name.to_ascii_uppercase().as_str())
            .copied()
    }

    /// Returns the node data for `id`.
    pub fn node(&self, id: WaypointId) -> Option<&WayNode> {
        self.nodes.get(id.0 as usize)
    }

    /// All waypoint nodes in the graph.
    pub fn nodes(&self) -> &[WayNode] {
        &self.nodes
    }

    /// Total number of waypoints.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Returns `true` when the `WayNet` contains no waypoints.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Returns the nearest waypoint to `position`.
    pub fn nearest(&self, position: Vec3) -> Option<WaypointId> {
        let mut best: Option<(f32, WaypointId)> = None;
        for node in &self.nodes {
            let dist_sq = node.position.distance_squared(position);
            if best.is_none_or(|(best_d, _)| dist_sq < best_d) {
                best = Some((dist_sq, node.id));
            }
        }
        best.map(|(_, id)| id)
    }

    /// Runs pure A* between `start` and `goal`, writing the waypoint chain (including start & goal)
    /// into `out`. Returns `true` if a path exists.
    pub fn find_path(
        &self,
        start: WaypointId,
        goal: WaypointId,
        scratch: &mut PathScratch,
        out: &mut Vec<WaypointId>,
    ) -> bool {
        out.clear();
        let n = self.nodes.len();
        let s = start.0 as usize;
        let g = goal.0 as usize;
        if s >= n || g >= n {
            return false;
        }
        if start == goal {
            out.push(start);
            return true;
        }

        if scratch.g_score.len() < n {
            scratch.g_score.resize(n, f32::INFINITY);
            scratch.came_from.resize(n, u32::MAX);
            scratch.visited_gen.resize(n, 0);
        }

        scratch.generation = scratch.generation.wrapping_add(1);
        if scratch.generation == 0 {
            scratch.visited_gen.fill(0);
            scratch.generation = 1;
        }
        let visit_gen = scratch.generation;

        let goal_pos = self.nodes[g].position;
        scratch.visited_gen[s] = visit_gen;
        scratch.g_score[s] = 0.0;
        scratch.came_from[s] = u32::MAX;

        scratch.open.clear();
        scratch.open.push(OpenEntry {
            f_score: self.nodes[s].position.distance(goal_pos),
            g_score: 0.0,
            node: start.0,
        });

        while let Some(OpenEntry {
            node: curr_u32,
            g_score: popped_g,
            ..
        }) = scratch.open.pop()
        {
            let curr = curr_u32 as usize;
            if curr >= n || popped_g > scratch.g_score[curr] + 1e-4 {
                continue;
            }
            if curr_u32 == goal.0 {
                let mut trace = goal.0;
                while trace != u32::MAX {
                    out.push(WaypointId(trace));
                    if trace == start.0 {
                        break;
                    }
                    trace = scratch.came_from[trace as usize];
                }
                out.reverse();
                return true;
            }

            let curr_g = scratch.g_score[curr];
            let curr_pos = self.nodes[curr].position;
            if !curr_pos.is_finite() || !curr_g.is_finite() {
                continue;
            }

            for &neighbor_id in self.neighbors(WaypointId(curr_u32)) {
                let nb = neighbor_id.0 as usize;
                if nb >= n {
                    continue;
                }
                let tentative_g = curr_g + curr_pos.distance(self.nodes[nb].position);
                if !tentative_g.is_finite() {
                    continue;
                }
                let prev_g = if scratch.visited_gen[nb] == visit_gen {
                    scratch.g_score[nb]
                } else {
                    f32::INFINITY
                };

                if tentative_g < prev_g {
                    scratch.visited_gen[nb] = visit_gen;
                    scratch.g_score[nb] = tentative_g;
                    scratch.came_from[nb] = curr_u32;
                    let f_score = tentative_g + self.nodes[nb].position.distance(goal_pos);
                    scratch.open.push(OpenEntry {
                        f_score,
                        g_score: tentative_g,
                        node: neighbor_id.0,
                    });
                }
            }
        }

        false
    }

    /// Returns the adjacency neighbors of `id`.
    pub fn neighbors(&self, id: WaypointId) -> &[WaypointId] {
        let idx = id.0 as usize;
        if idx + 1 >= self.adjacency_offsets.len() {
            return &[];
        }
        let start = self.adjacency_offsets[idx] as usize;
        let end = self.adjacency_offsets[idx + 1] as usize;
        &self.adjacency_targets[start..end]
    }
}

/// Positioned `FreePoint` slot where actors can sit, guard, roam, or idle.
#[derive(Clone, Debug)]
pub struct FreePoint {
    pub id: FreePointId,
    pub name: CompactString,
    /// Pre-uppercased name for allocation-free prefix lookups.
    pub name_upper: CompactString,
    pub position: Vec3,
    pub direction: Vec3,
}

/// Tracks all world `FreePoint`s and their current entity reservations.
#[derive(Resource, Debug, Default)]
pub struct FreePointRegistry {
    points: Vec<FreePoint>,
    /// Lock table owned directly by the registry; Luau receives mutable access through the tick context.
    locks: Vec<Option<Entity>>,
}

impl FreePointRegistry {
    /// Builds a [`FreePointRegistry`] from `zCVobSpot` entries in a decoded `.ZEN` VOB tree.
    pub fn from_world_vobs(root_vobs: &[VobData]) -> Self {
        fn collect(vobs: &[VobData], out: &mut Vec<FreePoint>) {
            for vob in vobs {
                if vob.class_name.as_str() == "zCVobSpot:zCVob" {
                    let id = FreePointId(out.len() as u32);
                    out.push(FreePoint {
                        id,
                        name_upper: CompactString::new(vob.name.as_str().to_ascii_uppercase()),
                        name: vob.name.clone(),
                        position: vob.transform.translation,
                        direction: vob.transform.forward().as_vec3(),
                    });
                }
                collect(&vob.children, out);
            }
        }

        let mut points = Vec::new();
        collect(root_vobs, &mut points);
        let locks = vec![None; points.len()];
        Self { points, locks }
    }

    /// Creates a registry directly from a list of [`FreePoint`]s (useful for unit tests).
    pub fn from_points(mut points: Vec<FreePoint>) -> Self {
        for fp in &mut points {
            fp.name_upper = CompactString::new(fp.name.as_str().to_ascii_uppercase());
        }
        let locks = vec![None; points.len()];
        Self { points, locks }
    }

    /// Total number of registered `FreePoint`s.
    pub fn len(&self) -> usize {
        self.points.len()
    }

    /// Returns `true` when no `FreePoint`s are registered.
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Attempts to lock `id` exclusively for `holder`. Returns `false` if already locked by another entity.
    pub fn acquire(&mut self, id: FreePointId, holder: Entity) -> bool {
        self.try_acquire(id, holder)
    }

    /// Lock acquisition for scripting bridges.
    pub fn try_acquire(&mut self, id: FreePointId, holder: Entity) -> bool {
        let Some(slot) = self.locks.get_mut(id.0 as usize) else {
            return false;
        };
        if slot.is_none() || *slot == Some(holder) {
            *slot = Some(holder);
            true
        } else {
            false
        }
    }

    /// Releases `id` only if currently locked by `holder`.
    pub fn try_release(&mut self, id: FreePointId, holder: Entity) -> bool {
        let Some(slot) = self.locks.get_mut(id.0 as usize) else {
            return false;
        };
        if *slot == Some(holder) {
            *slot = None;
            true
        } else {
            false
        }
    }

    /// Releases any `FreePoint` lock held by `holder`.
    pub fn release_all_for(&mut self, holder: Entity) {
        for slot in &mut self.locks {
            if *slot == Some(holder) {
                *slot = None;
            }
        }
    }

    /// Returns the entity currently holding `id`, if any.
    pub fn holder_of(&self, id: FreePointId) -> Option<Entity> {
        self.locks.get(id.0 as usize).copied().flatten()
    }

    /// Finds the nearest unlocked `FreePoint` whose name matches `prefix` within `radius` meters.
    pub fn find_nearest_free(
        &self,
        prefix: &str,
        origin: Vec3,
        radius: f32,
        requester: Entity,
    ) -> Option<FreePointId> {
        self.find_nearest_free_excluding(prefix, origin, radius, requester, None)
    }

    /// Like [`Self::find_nearest_free`], optionally skipping the requester's current `exclude`
    /// point and any `FreePoint` within 1 m of `origin`.
    pub fn find_nearest_free_excluding(
        &self,
        prefix: &str,
        origin: Vec3,
        radius: f32,
        requester: Entity,
        exclude: Option<FreePointId>,
    ) -> Option<FreePointId> {
        let prefix_upper = CompactString::new(prefix.to_ascii_uppercase());
        let radius_sq = radius * radius;
        let mut best: Option<(f32, FreePointId)> = None;

        for (i, fp) in self.points.iter().enumerate() {
            let locked_by_other = self
                .locks
                .get(i)
                .copied()
                .flatten()
                .is_some_and(|holder| holder != requester);
            if locked_by_other {
                continue;
            }

            let dist_sq = fp.position.distance_squared(origin);
            if dist_sq > radius_sq {
                continue;
            }
            if let Some(exclude) = exclude
                && (fp.id == exclude || dist_sq <= 1.0)
            {
                continue;
            }

            let name_upper = fp.name_upper.as_str();
            let matches = name_upper.starts_with(prefix_upper.as_str())
                || name_upper
                    .strip_prefix("FP_")
                    .is_some_and(|rest| rest.starts_with(prefix_upper.as_str()));
            if !matches {
                continue;
            }

            if best.is_none_or(|(best_d, _)| dist_sq < best_d) {
                best = Some((dist_sq, fp.id));
            }
        }

        best.map(|(_, id)| id)
    }

    /// Returns metadata for `id`.
    pub fn get(&self, id: FreePointId) -> Option<&FreePoint> {
        self.points.get(id.0 as usize)
    }
}
