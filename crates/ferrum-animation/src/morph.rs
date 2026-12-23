//! 4-layer `.MMB` vertex-delta morph animation controller (blinking, expressions, lip-sync, bows).

use bevy_asset::Handle;
use bevy_ecs::prelude::Component;
use compact_str::CompactString;
use ferrum_assets::{MorphAnimation, MorphMeshAsset};
use glam::Vec3;
use smallvec::SmallVec;

/// Single active morph track running inside [`MorphController`].
#[derive(Clone, Debug)]
pub struct ActiveMorph {
    pub name: CompactString,
    pub layer: i32,
    pub elapsed_secs: f32,
    pub duration_secs: Option<f32>,
    pub weight: f32,
    pub anim_idx: Option<usize>,
}

/// Per-entity vertex-delta morph controller (up to 4 simultaneous layers on stack).
#[derive(Component, Clone, Debug, Default)]
pub struct MorphController {
    pub asset: Option<Handle<MorphMeshAsset>>,
    pub tracks: SmallVec<[ActiveMorph; 4]>,
    pub dirty: bool,
}

impl MorphController {
    /// Starts or refreshes a named morph track on `layer`.
    pub fn start(&mut self, name: CompactString, layer: i32, duration_secs: Option<f32>) {
        self.tracks.retain(|t| t.layer != layer);
        self.tracks.push(ActiveMorph {
            name,
            layer,
            elapsed_secs: 0.0,
            duration_secs,
            weight: 0.0,
            anim_idx: None,
        });
        self.dirty = true;
    }

    /// Stops all morph tracks matching `name`.
    pub fn stop(&mut self, name: &str) {
        let before = self.tracks.len();
        self.tracks.retain(|t| !t.name.eq_ignore_ascii_case(name));
        if self.tracks.len() != before {
            self.dirty = true;
        }
    }

    /// Advances all active morph tracks by `dt` seconds, computing blend envelopes and evicting
    /// completed tracks.
    pub fn advance(&mut self, asset: &MorphMeshAsset, dt: f32) {
        if self.tracks.is_empty() || dt <= 0.0 {
            return;
        }
        self.dirty = true;

        self.tracks.retain_mut(|track| {
            let idx = match track.anim_idx {
                Some(idx)
                    if asset
                        .animations
                        .get(idx)
                        .is_some_and(|a| a.name.eq_ignore_ascii_case(&track.name)) =>
                {
                    idx
                }
                _ => {
                    let Some(idx) = asset
                        .animations
                        .iter()
                        .position(|a| a.name.eq_ignore_ascii_case(&track.name))
                    else {
                        return false;
                    };
                    track.anim_idx = Some(idx);
                    idx
                }
            };
            let anim = &asset.animations[idx];

            track.elapsed_secs += dt;

            let blend_in = anim.blend_in.max(0.0);
            let hold = track.duration_secs.unwrap_or(anim.hold);
            let blend_out = anim.blend_out.max(0.0);
            let infinite = hold < 0.0;

            if infinite {
                track.weight = if blend_in > 0.0 {
                    (track.elapsed_secs / blend_in).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                return true;
            }

            let total = blend_in + hold.max(0.0) + blend_out;
            if total <= 0.0 || track.elapsed_secs >= total {
                return false;
            }

            if blend_in > 0.0 && track.elapsed_secs < blend_in {
                track.weight = (track.elapsed_secs / blend_in).clamp(0.0, 1.0);
            } else if blend_out > 0.0 && track.elapsed_secs > blend_in + hold.max(0.0) {
                let out_t = (track.elapsed_secs - (blend_in + hold.max(0.0))) / blend_out;
                track.weight = (1.0 - out_t).clamp(0.0, 1.0);
            } else {
                track.weight = 1.0;
            }
            true
        });
    }

    /// Evaluates the blended shared vertex positions into `out_positions`.
    pub fn evaluate_positions(&self, asset: &MorphMeshAsset, out_positions: &mut Vec<Vec3>) {
        out_positions.clear();
        out_positions.extend_from_slice(&asset.morph_positions);

        for track in &self.tracks {
            if track.weight <= 0.0 {
                continue;
            }
            let anim = track
                .anim_idx
                .and_then(|idx| asset.animations.get(idx))
                .filter(|a| a.name.eq_ignore_ascii_case(&track.name))
                .or_else(|| {
                    asset
                        .animations
                        .iter()
                        .find(|a| a.name.eq_ignore_ascii_case(&track.name))
                });
            let Some(anim) = anim else {
                continue;
            };
            accumulate_morph_track(anim, track.elapsed_secs, track.weight, out_positions);
        }
    }
}

fn accumulate_morph_track(
    anim: &MorphAnimation,
    elapsed_secs: f32,
    weight: f32,
    out_positions: &mut [Vec3],
) {
    let v_count = anim.affected_vertices.len();
    if v_count == 0 || anim.frame_count == 0 {
        return;
    }

    let speed = if anim.speed > 0.0 { anim.speed } else { 25.0 };
    let frame_f = (elapsed_secs * speed).max(0.0);
    let last_frame = anim.frame_count - 1;
    let looping = anim.hold < 0.0;
    let f0 = if anim.frame_count == 1 {
        0
    } else if looping {
        (frame_f.floor() as u32) % anim.frame_count
    } else {
        (frame_f.floor() as u32).min(last_frame)
    };
    let f1 = if f0 >= last_frame {
        if looping { 0 } else { last_frame }
    } else {
        f0 + 1
    };
    let alpha = if f0 >= last_frame && !looping {
        0.0
    } else {
        frame_f.fract()
    };

    let base0 = (f0 as usize) * v_count;
    let base1 = (f1 as usize) * v_count;

    for (i, &vi) in anim.affected_vertices.iter().enumerate() {
        let Some(dst) = out_positions.get_mut(vi as usize) else {
            continue;
        };
        let d0 = anim.deltas.get(base0 + i).copied().unwrap_or(Vec3::ZERO);
        let d1 = anim.deltas.get(base1 + i).copied().unwrap_or(d0);
        *dst += d0.lerp(d1, alpha) * weight;
    }
}
