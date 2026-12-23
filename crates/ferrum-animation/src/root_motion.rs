//! Pure root-motion cycle displacement extraction feeding `ferrum-kinematics`.

use ferrum_assets::AnimationClipAsset;
use glam::Vec3;

/// Minimum displacement threshold (4 mm) to treat an animation clip as root-motion driven.
pub const ROOT_MOTION_EPSILON: f32 = 0.004;

/// Finds the sample-slot index of the root bone (`BoneIndex(0)`) inside `clip`.
pub fn root_node_slot(clip: &AnimationClipAsset) -> Option<usize> {
    if clip.node_count == 0 || clip.frame_count == 0 {
        return None;
    }
    clip.node_indices.iter().position(|b| b.0 == 0)
}

/// Returns `true` if `clip` has root-bone displacement `>= ROOT_MOTION_EPSILON`.
pub fn clip_has_root_motion(clip: &AnimationClipAsset) -> bool {
    let Some(slot) = root_node_slot(clip) else {
        return false;
    };
    if clip.frame_count < 2 {
        return false;
    }
    let Some(first) = clip.sample(0, slot) else {
        return false;
    };
    let Some(last) = clip.sample(clip.frame_count - 1, slot) else {
        return false;
    };
    let delta = last.translation - first.translation;
    Vec3::new(delta.x, 0.0, delta.z).length() >= ROOT_MOTION_EPSILON
        || delta.y.abs() >= ROOT_MOTION_EPSILON
}

/// Samples interpolated root-bone translation (local clip space, RH meters) at `time_secs`.
pub fn sample_root_translation(clip: &AnimationClipAsset, time_secs: f32, looping: bool) -> Vec3 {
    let Some(slot) = root_node_slot(clip) else {
        return Vec3::ZERO;
    };
    let duration = clip.duration_secs();
    if clip.frame_count == 1 || duration <= 0.0 {
        return clip.sample(0, slot).map_or(Vec3::ZERO, |s| s.translation);
    }

    let clamped_t = if looping {
        time_secs.rem_euclid(duration)
    } else {
        time_secs.clamp(0.0, duration)
    };
    let last_frame = clip.frame_count - 1;
    let frame_f = (clamped_t * clip.fps).clamp(0.0, last_frame as f32);
    let f0 = (frame_f.floor() as u32).min(last_frame);
    let f1 = (f0 + 1).min(last_frame);
    let alpha = (frame_f - f0 as f32).clamp(0.0, 1.0);

    let p0 = clip.sample(f0, slot).map_or(Vec3::ZERO, |s| s.translation);
    let p1 = clip.sample(f1, slot).map_or(p0, |s| s.translation);
    p0.lerp(p1, alpha)
}

/// Computes world-space (actor-local facing) root-bone displacement across `[t_prev, t_curr]`
/// accounting for clip wrap when `looping` is true.
pub fn extract_root_motion_delta(
    clip: &AnimationClipAsset,
    t_prev: f32,
    t_curr: f32,
    looping: bool,
) -> Vec3 {
    let Some(slot) = root_node_slot(clip) else {
        return Vec3::ZERO;
    };
    let duration = clip.duration_secs();
    if clip.frame_count < 2 || duration <= 0.0 {
        return Vec3::ZERO;
    }

    let start_pos = clip.sample(0, slot).map_or(Vec3::ZERO, |s| s.translation);
    let end_pos = clip
        .sample(clip.frame_count - 1, slot)
        .map_or(start_pos, |s| s.translation);
    let cycle_delta = end_pos - start_pos;

    if !looping {
        let p_prev = sample_root_translation(clip, t_prev, false);
        let p_curr = sample_root_translation(clip, t_curr, false);
        return p_curr - p_prev;
    }

    let prev_cycles = (t_prev / duration).floor();
    let curr_cycles = (t_curr / duration).floor();
    let wrapped_cycles = curr_cycles - prev_cycles;

    let p_prev = sample_root_translation(clip, t_prev, true);
    let p_curr = sample_root_translation(clip, t_curr, true);

    if wrapped_cycles > 0.0 {
        (end_pos - p_prev) + cycle_delta * (wrapped_cycles - 1.0) + (p_curr - start_pos)
    } else if wrapped_cycles < 0.0 {
        (start_pos - p_prev) + cycle_delta * (wrapped_cycles + 1.0) + (p_curr - end_pos)
    } else {
        p_curr - p_prev
    }
}

/// Strips in-place root XZ translation (and optionally Y during climbs/swims/dives/jumps)
/// back to the bind-pose root position so the visual mesh stays centered on the kinematic `Transform`.
#[inline]
pub fn strip_root_translation(root_pos: Vec3, bind_root_pos: Vec3, strip_y: bool) -> Vec3 {
    Vec3::new(
        bind_root_pos.x,
        if strip_y { bind_root_pos.y } else { root_pos.y },
        bind_root_pos.z,
    )
}
