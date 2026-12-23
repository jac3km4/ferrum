//! Multi-layer per-bone skeletal crossfade state machine and [`AnimController`] component.

use std::collections::HashMap;

use bevy_asset::{Assets, Handle};
use bevy_ecs::prelude::{Component, Resource};
use compact_str::CompactString;
use ferrum_assets::{AnimationClipAsset, MdsEventType, ModelScriptAsset, SkeletonAsset};
use glam::{Quat, Vec3};
use smallvec::SmallVec;

use crate::events::{FiredAnimEvent, scan_crossed_events, scan_crossed_events_reverse};
use crate::overlay::OverlayStack;
use crate::root_motion::{clip_has_root_motion, extract_root_motion_delta, strip_root_translation};

/// Maximum supported bones per skeleton (matches Gothic humanoid/monster rigs cleanly on stack).
pub const MAX_BONES: usize = 96;

/// Per-bone blend validity slot during crossfading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoneBlendKind {
    #[default]
    None,
    Old,
    Valid,
}

/// Local-space bone translation and rotation sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BonePose {
    pub translation: Vec3,
    pub rotation: Quat,
}

impl Default for BonePose {
    fn default() -> Self {
        Self {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        }
    }
}

/// Shared registry mapping animation clip keys (uppercase) to immutable [`AnimationClipAsset`] handles.
#[derive(Resource, Clone, Debug, Default)]
pub struct ClipLibrary {
    clips: HashMap<CompactString, Handle<AnimationClipAsset>>,
}

impl ClipLibrary {
    /// Registers a clip handle under an ASCII-uppercase lookup key (e.g. `"S_RUNL"` or `"HUMANS-S_RUNL"`).
    pub fn insert(&mut self, key: impl AsRef<str>, handle: Handle<AnimationClipAsset>) {
        self.clips.insert(
            CompactString::from(key.as_ref().to_ascii_uppercase()),
            handle,
        );
    }

    /// Looks up a clip handle by name (trying exact name first, then `<skeleton_prefix>-<name>`).
    pub fn get(
        &self,
        clip_name: &str,
        skeleton_prefix: Option<&str>,
    ) -> Option<Handle<AnimationClipAsset>> {
        let upper = clip_name.to_ascii_uppercase();
        if let Some(h) = self.clips.get(upper.as_str()) {
            return Some(h.clone());
        }
        if let Some(prefix) = skeleton_prefix
            && !prefix.is_empty()
        {
            let prefixed = format!("{}-{upper}", prefix.to_ascii_uppercase());
            if let Some(h) = self.clips.get(prefixed.as_str()) {
                return Some(h.clone());
            }
        }
        None
    }

    /// Number of registered clip handles.
    pub fn len(&self) -> usize {
        self.clips.len()
    }

    /// Returns `true` if no clips are registered.
    pub fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }
}

/// Queued playback request submitted to [`AnimController::request_play`].
#[derive(Clone, Debug)]
pub struct AnimPlayRequest {
    pub name: CompactString,
    pub layer_override: Option<u32>,
    pub force: bool,
}

/// Single active clip playing on an integer layer.
#[derive(Clone, Debug)]
pub struct AnimLayer {
    pub layer_id: u32,
    pub name: CompactString,
    pub clip_name: CompactString,
    pub next: CompactString,
    pub clip: Handle<AnimationClipAsset>,
    pub elapsed_secs: f32,
    pub prev_elapsed_secs: f32,
    pub blend_elapsed_secs: f32,
    pub blend_in_secs: f32,
    pub blend_out_secs: f32,
    pub blend_duration_secs: f32,
    pub looping: bool,
    pub reverse: bool,
    pub has_combo_window: bool,
    events_cache: Option<LayerEventsCache>,
}

#[derive(Clone, Debug)]
struct LayerEventsCache {
    prefix: Option<CompactString>,
    revision: u64,
    script: Handle<ModelScriptAsset>,
    index: usize,
}

/// Pure output of advancing an [`AnimController`] by one fixed simulation step.
#[derive(Clone, Debug, Default)]
pub struct AnimStepOutput {
    /// Actor-local root-motion displacement extracted for this tick (rotate by actor yaw before applying).
    pub root_motion_local: Vec3,
    /// All animation frame-tags / SFX / PFX / Morph events crossed during this tick.
    pub fired_events: Vec<FiredAnimEvent>,
}

/// Per-actor skeletal animation runtime controller.
#[derive(Component, Clone, Debug)]
pub struct AnimController {
    pub skeleton: Option<Handle<SkeletonAsset>>,
    /// Optional skeleton prefix (e.g. `"HUMANS"`) used to resolve `.MAN` clips in [`ClipLibrary`].
    pub skeleton_prefix: CompactString,
    pub overlays: OverlayStack,
    /// Active weapon fight-mode prefix (e.g. `"1H"`, `"2H"`, `"BOW"`, `"MAG"`).
    pub weapon_prefix: Option<CompactString>,
    /// When `true` (e.g. climbing, swimming, diving, jumping), FK strips root Y as well as XZ.
    pub strip_root_y: bool,
    pub layers: SmallVec<[AnimLayer; 4]>,
    pub pending_requests: SmallVec<[AnimPlayRequest; 4]>,
    pub bone_blend: SmallVec<[BoneBlendKind; MAX_BONES]>,
    pub current_pose: SmallVec<[BonePose; MAX_BONES]>,
    pub prev_pose: SmallVec<[BonePose; MAX_BONES]>,
    /// Set when animation state advanced so pose upload can skip idle controllers.
    pub pose_dirty: bool,
}

impl Default for AnimController {
    fn default() -> Self {
        Self {
            skeleton: None,
            skeleton_prefix: CompactString::default(),
            overlays: OverlayStack::default(),
            weapon_prefix: None,
            strip_root_y: false,
            layers: SmallVec::new(),
            pending_requests: SmallVec::new(),
            bone_blend: SmallVec::new(),
            current_pose: SmallVec::new(),
            prev_pose: SmallVec::new(),
            pose_dirty: true,
        }
    }
}

impl AnimController {
    /// Requests playback of an animation sequence (with automatic `T_<A>_2_<B>` transition lookup
    /// when processed during `SimSet::Animation` or [`Self::step`]).
    pub fn request_play(&mut self, name: &str, layer: Option<u32>, force: bool) {
        self.pending_requests.push(AnimPlayRequest {
            name: CompactString::from(name),
            layer_override: layer,
            force,
        });
        self.pose_dirty = true;
    }

    /// Stops any active layer playing `name`, snapshotting the current pose so lower layers
    /// smoothly crossfade back in.
    pub fn stop(&mut self, name: &str) {
        let before = self.layers.len();
        self.layers
            .retain(|layer| !layer.name.eq_ignore_ascii_case(name));
        if self.layers.len() != before {
            self.snapshot_for_crossfade();
            for layer in &mut self.layers {
                layer.blend_elapsed_secs = 0.0;
            }
            self.pose_dirty = true;
        }
    }

    /// Stops the layer with `layer_id`, snapshotting the current pose for a clean crossfade.
    pub fn stop_layer(&mut self, layer_id: u32) {
        let before = self.layers.len();
        self.layers.retain(|layer| layer.layer_id != layer_id);
        if self.layers.len() != before {
            self.snapshot_for_crossfade();
            for layer in &mut self.layers {
                layer.blend_elapsed_secs = 0.0;
            }
            self.pose_dirty = true;
        }
    }

    /// Stops every layer above `max_layer_id` (for example clearing combat/interaction overlays).
    pub fn clear_above(&mut self, max_layer_id: u32) {
        let before = self.layers.len();
        self.layers.retain(|layer| layer.layer_id <= max_layer_id);
        if self.layers.len() != before {
            self.snapshot_for_crossfade();
            for layer in &mut self.layers {
                layer.blend_elapsed_secs = 0.0;
            }
            self.pose_dirty = true;
        }
    }

    /// Returns the name of the currently active animation on `layer_id`, if any.
    pub fn active_on_layer(&self, layer_id: u32) -> Option<&str> {
        self.layers
            .iter()
            .find(|l| l.layer_id == layer_id)
            .map(|l| l.name.as_str())
    }

    /// Advances overlay timers, applies queued play requests (with `T_<A>_2_<B>` auto-transitions),
    /// advances active layer timelines, scans crossed frame-tags, and extracts root motion.
    pub fn step(
        &mut self,
        dt: f32,
        scripts: &Assets<ModelScriptAsset>,
        clips: &Assets<AnimationClipAsset>,
        library: &ClipLibrary,
    ) -> AnimStepOutput {
        let mut output = AnimStepOutput::default();
        if dt <= 0.0 {
            return output;
        }
        if !self.layers.is_empty()
            || !self.pending_requests.is_empty()
            || self
                .overlays
                .overlays
                .iter()
                .any(|o| o.remaining_ms.is_some())
        {
            self.pose_dirty = true;
        }

        let dt_ms = (dt * 1000.0).round().max(0.0) as u32;
        self.overlays.tick_timers(dt_ms);
        let overlay_revision = self.overlays.revision();
        let weapon_prefix = self.weapon_prefix.clone();

        // Drain queued playback requests.
        let requests: SmallVec<[AnimPlayRequest; 4]> = self.pending_requests.drain(..).collect();
        for req in requests {
            let _ = self.apply_play_request(&req, scripts, library);
        }

        // Advance active layers, scan frame-tags, extract root motion (highest layer down to lowest).
        let mut extracted_root = false;
        let mut root_layer_id = 0u32;
        let mut completed_chains: SmallVec<[(u32, CompactString); 4]> = SmallVec::new();
        let mut finished_layers: SmallVec<[u32; 4]> = SmallVec::new();

        let overlays = &self.overlays;
        for layer in self.layers.iter_mut().rev() {
            layer.blend_elapsed_secs += dt;
            let Some(clip) = clips.get(&layer.clip) else {
                continue;
            };
            let duration = clip.duration_secs();
            let fps = if clip.fps > 0.0 { clip.fps } else { 25.0 };

            let prev_t = layer.elapsed_secs;
            let first_tick = layer.prev_elapsed_secs < 0.0;
            let next_t = prev_t + dt;
            let mut wrapped = false;

            if duration > 0.0 && next_t >= duration {
                if layer.looping {
                    wrapped = true;
                    layer.prev_elapsed_secs = prev_t;
                    layer.elapsed_secs = next_t.rem_euclid(duration);
                } else {
                    layer.prev_elapsed_secs = prev_t;
                    layer.elapsed_secs = duration;
                    if !layer.next.is_empty() && !layer.has_combo_window {
                        completed_chains.push((layer.layer_id, layer.next.clone()));
                    } else {
                        finished_layers.push(layer.layer_id);
                    }
                }
            } else {
                layer.prev_elapsed_secs = prev_t;
                layer.elapsed_secs = next_t;
            }

            // Scan crossed frame-tag events from a cached descriptor index. Resolving the
            // model-script stack scans overlays and allocates weapon-prefixed names, so only
            // redo it when the layer's weapon prefix or overlay stack changes.
            let cache_valid = layer.events_cache.as_ref().is_some_and(|cache| {
                cache.revision == overlay_revision && cache.prefix == weapon_prefix
            });
            if !cache_valid {
                layer.events_cache = None;
                if let Some(resolved) =
                    overlays.resolve(scripts, &layer.name, weapon_prefix.as_deref())
                    && let Some(script) = scripts.get(&resolved.events_script)
                    && let Some(index) = script
                        .animations
                        .iter()
                        .position(|anim| std::ptr::eq(anim, resolved.events_descriptor))
                {
                    layer.events_cache = Some(LayerEventsCache {
                        prefix: weapon_prefix.clone(),
                        revision: overlay_revision,
                        script: resolved.events_script,
                        index,
                    });
                }
            }
            if let Some(cache) = &layer.events_cache
                && let Some(script) = scripts.get(&cache.script)
                && let Some(events_descriptor) = script.animations.get(cache.index)
            {
                let prev_frame = if first_tick { -1.0 } else { prev_t * fps };
                let curr_frame = layer.elapsed_secs * fps;
                let events = if layer.reverse {
                    scan_crossed_events_reverse(
                        events_descriptor,
                        prev_frame,
                        curr_frame,
                        clip.frame_count,
                        wrapped,
                    )
                } else {
                    scan_crossed_events(
                        events_descriptor,
                        prev_frame,
                        curr_frame,
                        clip.frame_count,
                        wrapped,
                    )
                };
                output.fired_events.extend(events);
            }

            // Extract root-motion delta from the highest-priority active root-motion layer.
            if (!extracted_root || layer.layer_id > root_layer_id) && clip_has_root_motion(clip) {
                let delta = extract_root_motion_delta(clip, prev_t, next_t, layer.looping);
                output.root_motion_local = if layer.reverse { -delta } else { delta };
                extracted_root = true;
                root_layer_id = layer.layer_id;
            }
        }

        // Remove completed non-chaining layers.
        if !finished_layers.is_empty() {
            self.layers
                .retain(|l| !finished_layers.contains(&l.layer_id));
            self.snapshot_for_crossfade();
            for l in &mut self.layers {
                l.blend_elapsed_secs = 0.0;
            }
        }

        // Enqueue automatic `next` chains for completed transition clips. A missing chain
        // target must release the finished layer instead of freezing it at its last frame.
        for (layer_id, next_name) in completed_chains {
            let req = AnimPlayRequest {
                name: next_name,
                layer_override: Some(layer_id),
                force: true,
            };
            if !self.apply_play_request(&req, scripts, library) {
                self.stop_layer(layer_id);
            }
        }

        output
    }

    /// Evaluates the blended local-space bone poses into `self.current_pose`, stripping root XZ
    /// translation (and Y when `self.strip_root_y` is set) so the visual mesh stays centered on
    /// the kinematic `Transform`.
    pub fn evaluate_local_pose(
        &mut self,
        skeleton: &SkeletonAsset,
        clips: &Assets<AnimationClipAsset>,
    ) {
        let bone_count = skeleton.bones.len().min(MAX_BONES);
        if self.current_pose.len() != bone_count {
            self.current_pose.resize(bone_count, BonePose::default());
            self.prev_pose.resize(bone_count, BonePose::default());
            self.bone_blend.resize(bone_count, BoneBlendKind::None);
        }

        // Start from bind-pose local transforms.
        for (i, bone) in skeleton.bones.iter().take(bone_count).enumerate() {
            let (_, rot, trans) = bone.local_bind.to_scale_rotation_translation();
            self.current_pose[i] = BonePose {
                translation: trans,
                rotation: rot.normalize(),
            };
        }

        // Apply active layers in ascending `layer_id` order.
        for layer in &self.layers {
            let Some(clip) = clips.get(&layer.clip) else {
                continue;
            };
            if clip.frame_count == 0 || clip.node_count == 0 {
                continue;
            }

            let blend_alpha = if layer.blend_duration_secs > 1e-4 {
                (layer.blend_elapsed_secs / layer.blend_duration_secs).clamp(0.0, 1.0)
            } else {
                1.0
            };

            let fps = if clip.fps > 0.0 { clip.fps } else { 25.0 };
            let last_frame = clip.frame_count - 1;
            let raw_frame = (layer.elapsed_secs * fps).clamp(0.0, last_frame as f32);
            let frame_f = if layer.reverse {
                (last_frame as f32 - raw_frame).max(0.0)
            } else {
                raw_frame
            };
            let f0 = (frame_f.floor() as u32).min(last_frame);
            let f1 = if f0 >= last_frame {
                if layer.looping { 0 } else { last_frame }
            } else {
                f0 + 1
            };
            let frac = (frame_f - f0 as f32).clamp(0.0, 1.0);

            for (slot, &bone_idx) in clip.node_indices.iter().enumerate() {
                let bi = bone_idx.0 as usize;
                if bi >= bone_count {
                    continue;
                }
                let Some(s0) = clip.sample(f0, slot) else {
                    continue;
                };
                let s1 = clip.sample(f1, slot).unwrap_or(s0);

                let pos = s0.translation.lerp(s1.translation, frac);
                let rot = shortest_arc_slerp(s0.rotation, s1.rotation, frac);
                let sampled = BonePose {
                    translation: pos,
                    rotation: rot,
                };

                if self.bone_blend[bi] == BoneBlendKind::Old && blend_alpha < 1.0 {
                    let prev = self.prev_pose[bi];
                    self.current_pose[bi] = BonePose {
                        translation: prev.translation.lerp(sampled.translation, blend_alpha),
                        rotation: shortest_arc_slerp(prev.rotation, sampled.rotation, blend_alpha),
                    };
                    // Keep Old until the crossfade completes so higher-priority overlays
                    // evaluate against the same in-progress pose instead of snapping.
                } else {
                    self.current_pose[bi] = sampled;
                    if blend_alpha >= 1.0 {
                        self.bone_blend[bi] = BoneBlendKind::Valid;
                    }
                }
            }
        }

        // Strip root XZ translation (and Y when climbing/swimming/diving/jumping) on root bone 0.
        if let Some(root_bone) = skeleton.bones.first()
            && let Some(root_pose) = self.current_pose.first_mut()
        {
            let (_, _, bind_root_pos) = root_bone.local_bind.to_scale_rotation_translation();
            root_pose.translation =
                strip_root_translation(root_pose.translation, bind_root_pos, self.strip_root_y);
        }
    }

    fn apply_play_request(
        &mut self,
        req: &AnimPlayRequest,
        scripts: &Assets<ModelScriptAsset>,
        library: &ClipLibrary,
    ) -> bool {
        let Some(target_resolved) =
            self.overlays
                .resolve(scripts, &req.name, self.weapon_prefix.as_deref())
        else {
            return false;
        };

        let target_layer_id = req
            .layer_override
            .unwrap_or(target_resolved.descriptor.layer);
        let existing_name = self
            .layers
            .iter()
            .find(|l| l.layer_id == target_layer_id)
            .map(|l| l.name.clone());

        if !req.force
            && let Some(cur) = &existing_name
            && cur.eq_ignore_ascii_case(&target_resolved.descriptor.name)
        {
            return false;
        }

        // Check for automatic `T_<OLD>_2_<NEW>` transition when replacing an `S_*` state.
        let mut play_name = target_resolved.descriptor.name.clone();
        if !req.force
            && let Some(prev_name) = &existing_name
            && let Some(trans_name) = self.overlays.find_auto_transition(
                scripts,
                prev_name,
                target_resolved.descriptor.name.as_str(),
                self.weapon_prefix.as_deref(),
            )
        {
            play_name = trans_name;
        }

        let prefix = (!self.skeleton_prefix.is_empty()).then_some(self.skeleton_prefix.as_str());
        let mut selected = None;
        for candidate in locomotion_clip_candidates(&play_name) {
            let Some(resolved) =
                self.overlays
                    .resolve(scripts, candidate.as_str(), self.weapon_prefix.as_deref())
            else {
                continue;
            };
            if let Some(clip_handle) = library
                .get(&resolved.clip_name, prefix)
                .or_else(|| library.get(&resolved.descriptor.name, prefix))
            {
                selected = Some((resolved, clip_handle));
                break;
            }
        }
        let Some((resolved, clip_handle)) = selected else {
            return false;
        };

        let prev_blend_out = self
            .layers
            .iter()
            .find(|l| l.layer_id == target_layer_id)
            .map_or(0.0, |l| l.blend_out_secs);

        self.snapshot_for_crossfade();

        let desc = resolved.descriptor;
        let has_combo_window = resolved
            .events_descriptor
            .tags
            .iter()
            .any(|tag| matches!(tag.kind, MdsEventType::ComboWindow));
        let looping = desc.next.eq_ignore_ascii_case(&desc.name) && !has_combo_window;
        let (blend_in, blend_out) = resolved
            .blend
            .map_or((desc.blend_in, desc.blend_out), |blend| {
                (blend.blend_in, blend.blend_out)
            });
        let blend_duration = prev_blend_out.max(blend_in).max(0.0);

        let new_layer = AnimLayer {
            layer_id: target_layer_id,
            name: desc.name.clone(),
            clip_name: resolved.clip_name,
            next: desc.next.clone(),
            clip: clip_handle,
            elapsed_secs: 0.0,
            prev_elapsed_secs: -1.0,
            blend_elapsed_secs: 0.0,
            blend_in_secs: blend_in.max(0.0),
            blend_out_secs: blend_out.max(0.0),
            blend_duration_secs: blend_duration,
            looping,
            reverse: desc.reverse,
            has_combo_window,
            events_cache: None,
        };

        self.layers.retain(|l| l.layer_id != target_layer_id);
        self.layers.push(new_layer);
        self.layers.sort_by_key(|l| l.layer_id);
        true
    }

    fn snapshot_for_crossfade(&mut self) {
        if self.prev_pose.len() != self.current_pose.len() {
            self.prev_pose
                .resize(self.current_pose.len(), BonePose::default());
        }
        self.prev_pose.copy_from_slice(&self.current_pose);
        for slot in &mut self.bone_blend {
            if *slot == BoneBlendKind::Valid {
                *slot = BoneBlendKind::Old;
            }
        }
    }
}

/// Returns ordered clip candidates for a locomotion state, allowing monsters and
/// custom rigs without weapon-specific clips to fall back to generic/fist/walk sets.
#[must_use]
pub fn locomotion_clip_candidates(name: &str) -> SmallVec<[CompactString; 5]> {
    let mut out = SmallVec::new();
    let mut push = |value: &str| {
        if !out
            .iter()
            .any(|existing: &CompactString| existing.eq_ignore_ascii_case(value))
        {
            out.push(CompactString::from(value));
        }
    };
    push(name);
    let upper = name.to_ascii_uppercase();
    if !upper.starts_with("S_") {
        return out;
    }
    let fallbacks: &[&str] = if upper.ends_with("RUNL") {
        &["S_RUNL", "S_FISTRUNL", "S_WALKL", "S_WALK"]
    } else if upper.ends_with("WALKL") {
        &["S_WALKL", "S_FISTWALKL", "S_WALK", "S_RUNL"]
    } else if upper.ends_with("RUN") {
        &["S_RUN", "S_FISTRUN", "S_WALK"]
    } else if upper.ends_with("WALK") {
        &["S_WALK", "S_FISTWALK", "S_RUN"]
    } else {
        &[]
    };
    for fallback in fallbacks {
        push(fallback);
    }
    out
}

/// Shortest-arc quaternion slerp (`if dot < 0.0 { -b }`).
#[inline]
pub fn shortest_arc_slerp(a: Quat, b: Quat, t: f32) -> Quat {
    let b_aligned = if a.dot(b) < 0.0 { -b } else { b };
    a.slerp(b_aligned, t.clamp(0.0, 1.0)).normalize()
}
