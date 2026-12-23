#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_core::{
    SourceAabb, SourceDir, SourceMat3, SourceMat4, SourcePlane, SourcePoint, SourceQuat,
};
use glam::{Mat3, Mat4, Quat, Vec3};

struct XorShift64(u64);

impl XorShift64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn next_f32(&mut self, min: f32, max: f32) -> f32 {
        let unit = ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32);
        min + (max - min) * unit
    }

    fn next_vec3(&mut self, min: f32, max: f32) -> Vec3 {
        Vec3::new(
            self.next_f32(min, max),
            self.next_f32(min, max),
            self.next_f32(min, max),
        )
    }

    fn next_unit_quat(&mut self) -> Quat {
        let axis = self.next_vec3(-1.0, 1.0).try_normalize().unwrap_or(Vec3::Y);
        let angle = self.next_f32(-std::f32::consts::PI, std::f32::consts::PI);
        Quat::from_axis_angle(axis, angle).normalize()
    }
}

#[test]
fn space_math_rotation_naturality_holds() {
    let mut rng = XorShift64(0xDEAD_BEEF_CAFE_0001);
    for _ in 0..256 {
        let q = rng.next_unit_quat();
        let m_src = SourceMat3(Mat3::from_quat(q));
        let p_src = rng.next_vec3(-5000.0, 5000.0);

        let lhs = m_src.to_world() * SourcePoint(p_src.to_array()).to_world();
        let rhs = SourcePoint((m_src.0 * p_src).to_array()).to_world();
        assert!((lhs - rhs).length() < 1e-4, "lhs={lhs} rhs={rhs}");
    }
}

#[test]
fn space_math_quaternion_and_matrix_conversions_agree() {
    let mut rng = XorShift64(0xDEAD_BEEF_CAFE_0002);
    for _ in 0..256 {
        let q = rng.next_unit_quat();
        let from_q = Mat3::from_quat(SourceQuat(q.to_array()).to_world());
        let from_m = SourceMat3(Mat3::from_quat(q)).to_world();
        let err = (from_q.x_axis - from_m.x_axis).length()
            + (from_q.y_axis - from_m.y_axis).length()
            + (from_q.z_axis - from_m.z_axis).length();
        assert!(err < 1e-5, "from_q={from_q:?} from_m={from_m:?}");
    }
}

#[test]
fn space_math_hierarchy_composition_is_associative() {
    let mut rng = XorShift64(0xDEAD_BEEF_CAFE_0003);
    for _ in 0..256 {
        let p_rot = Mat3::from_quat(rng.next_unit_quat());
        let p_t = rng.next_vec3(-1000.0, 1000.0);
        let c_rot = Mat3::from_quat(rng.next_unit_quat());
        let c_t = rng.next_vec3(-1000.0, 1000.0);

        let parent = SourceMat4(Mat4::from_mat3_translation(p_rot, p_t));
        let child = SourceMat4(Mat4::from_mat3_translation(c_rot, c_t));

        let lhs = SourceMat4(parent.0 * child.0).to_world_mat4();
        let rhs = parent.to_world_mat4() * child.to_world_mat4();

        for (a, b) in lhs.to_cols_array().iter().zip(rhs.to_cols_array().iter()) {
            assert!((a - b).abs() < 1e-4, "lhs={lhs:?} rhs={rhs:?}");
        }
    }
}

#[test]
fn space_math_z_reflection_preserves_winding_and_matches_lh_normal() {
    let mut rng = XorShift64(0xDEAD_BEEF_CAFE_0004);
    for _ in 0..256 {
        let v = [
            rng.next_vec3(-1000.0, 1000.0),
            rng.next_vec3(-1000.0, 1000.0),
            rng.next_vec3(-1000.0, 1000.0),
        ];
        // Left-handed front-face normal (ZenGin CCW on screen) is the LH cross product
        // (v1 - v0) x_LH (v2 - v0) = (v2 - v0) x_RH (v1 - v0) = -((v1 - v0) x_RH (v2 - v0)).
        // Under Z-reflection R = diag(1, 1, -1), (R u) x_RH (R v) = -R(u x_RH v) = +R n_LH,
        // so keeping the original index order [0, 1, 2] yields RH CCW winding matching n_W.
        let src_lh_normal = (v[2] - v[0]).cross(v[1] - v[0]);
        if src_lh_normal.length_squared() < 1e-3 {
            continue;
        }
        let w = v.map(|p| SourcePoint(p.to_array()).to_world());
        let world_cross = (w[1] - w[0]).cross(w[2] - w[0]);
        let expected = SourceDir(src_lh_normal.to_array()).to_world();
        assert!(
            world_cross.normalize().dot(expected.normalize()) > 0.9999,
            "world_cross={world_cross} expected={expected}"
        );
    }
}

#[test]
fn space_math_plane_half_space_is_preserved() {
    let mut rng = XorShift64(0xDEAD_BEEF_CAFE_0005);
    for _ in 0..256 {
        let n_s = rng.next_vec3(-1.0, 1.0).try_normalize().unwrap_or(Vec3::Y);
        let d_s = rng.next_f32(-5000.0, 5000.0);
        let p_s = rng.next_vec3(-5000.0, 5000.0);

        let plane_s = SourcePlane {
            normal: SourceDir(n_s.to_array()),
            distance: d_s,
        };
        let dist_s = n_s.dot(p_s) - d_s;
        let dist_w = plane_s
            .to_world()
            .signed_distance(SourcePoint(p_s.to_array()).to_world());
        assert!((dist_w - dist_s * 0.01).abs() < 1e-4);
    }
}

#[test]
fn space_math_aabb_containment_is_preserved() {
    let mut rng = XorShift64(0xDEAD_BEEF_CAFE_0006);
    for _ in 0..256 {
        let a = rng.next_vec3(-2000.0, 2000.0);
        let b = rng.next_vec3(-2000.0, 2000.0);
        let min_s = a.min(b);
        let max_s = a.max(b);
        let aabb_s = SourceAabb {
            min: SourcePoint(min_s.to_array()),
            max: SourcePoint(max_s.to_array()),
        };
        let aabb_w = aabb_s.to_world();
        let p_s = rng.next_vec3(-2500.0, 2500.0);
        let inside_s = p_s.x >= min_s.x
            && p_s.x <= max_s.x
            && p_s.y >= min_s.y
            && p_s.y <= max_s.y
            && p_s.z >= min_s.z
            && p_s.z <= max_s.z;
        let inside_w = aabb_w.contains(SourcePoint(p_s.to_array()).to_world());
        assert_eq!(inside_s, inside_w);
    }
}
