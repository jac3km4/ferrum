//! Coordinate-space types and exact linear-algebra conversions between
//! `ZenGin` source space (left-handed, Y-up, centimeters) and Ferrum world space
//! (right-handed, Y-up, meters).
//!
//! Canonical change-of-basis map:
//! - Reflection matrix `R = diag(1, 1, -1)` (`R^2 = I`, `det(R) = -1`)
//! - Uniform scale `s = 0.01 m/cm`
//! - `Phi(p) = s * R * p = (0.01 x, 0.01 y, -0.01 z)`

use glam::{Mat3, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

/// Uniform scale factor converting centimeters to meters.
pub const CM_TO_M: f32 = 0.01;
/// Uniform scale factor converting meters to centimeters.
pub const M_TO_CM: f32 = 100.0;

/// Position or translation vector in `ZenGin` source space (LH, cm).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SourcePoint(pub [f32; 3]);

impl SourcePoint {
    /// Converts from source space (LH cm) into Ferrum world space (RH meters).
    #[inline]
    pub fn to_world(self) -> Vec3 {
        Vec3::new(
            self.0[0] * CM_TO_M,
            self.0[1] * CM_TO_M,
            -self.0[2] * CM_TO_M,
        )
    }

    /// Converts a Ferrum world-space point (RH meters) back into source space (LH cm).
    #[inline]
    pub fn from_world(p: Vec3) -> Self {
        Self([p.x * M_TO_CM, p.y * M_TO_CM, -p.z * M_TO_CM])
    }
}

/// Direction or unit normal vector in `ZenGin` source space (LH).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceDir(pub [f32; 3]);

impl SourceDir {
    /// Reflects into Ferrum world space without scaling.
    #[inline]
    pub fn to_world(self) -> Vec3 {
        Vec3::new(self.0[0], self.0[1], -self.0[2])
    }

    /// Reflects into Ferrum world space and normalizes (falling back to `+Y` if degenerate).
    #[inline]
    pub fn to_world_normalized(self) -> Vec3 {
        self.to_world().try_normalize().unwrap_or(Vec3::Y)
    }

    /// Converts a Ferrum world-space direction back into source space.
    #[inline]
    pub fn from_world(v: Vec3) -> Self {
        Self([v.x, v.y, -v.z])
    }
}

/// Canonical unit quaternion `[x, y, z, w]` in `ZenGin` source space.
///
/// Format-specific conjugations (e.g. `.MAN` compressed samples) must be applied
/// inside their respective asset decoder before constructing `SourceQuat`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceQuat(pub [f32; 4]);

impl Default for SourceQuat {
    #[inline]
    fn default() -> Self {
        Self([0.0, 0.0, 0.0, 1.0])
    }
}

impl SourceQuat {
    /// Converts to a right-handed world-space quaternion via Z-reflection:
    /// `(x, y, z, w) -> (-x, -y, z, w)`.
    #[inline]
    pub fn to_world(self) -> Quat {
        let q = Quat::from_xyzw(-self.0[0], -self.0[1], self.0[2], self.0[3]);
        let n = q.length_squared();
        if n.is_finite() && n > 1e-12 {
            q / n.sqrt()
        } else {
            Quat::IDENTITY
        }
    }
}

/// 3x3 linear / rotation matrix in `ZenGin` source space, stored in column-major layout.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceMat3(pub Mat3);

impl Default for SourceMat3 {
    #[inline]
    fn default() -> Self {
        Self(Mat3::IDENTITY)
    }
}

impl SourceMat3 {
    /// Constructs from a 9-float row-major array as stored in `ZenGin` `.ZEN` / `.MDH` files.
    #[inline]
    pub fn from_row_major(m: [f32; 9]) -> Self {
        Self(Mat3::from_cols_array(&m).transpose())
    }

    /// Applies similarity conjugation `R * M * R` into right-handed world space.
    #[inline]
    pub fn to_world(self) -> Mat3 {
        let c0 = self.0.x_axis;
        let c1 = self.0.y_axis;
        let c2 = self.0.z_axis;
        Mat3::from_cols(
            Vec3::new(c0.x, c0.y, -c0.z),
            Vec3::new(c1.x, c1.y, -c1.z),
            Vec3::new(-c2.x, -c2.y, c2.z),
        )
    }
}

/// 4x4 affine transform in `ZenGin` source space (LH, cm translation).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceMat4(pub Mat4);

impl Default for SourceMat4 {
    #[inline]
    fn default() -> Self {
        Self(Mat4::IDENTITY)
    }
}

impl SourceMat4 {
    /// Constructs from a 16-float row-major array as stored in `ZenGin` binary files.
    #[inline]
    pub fn from_row_major(m: [f32; 16]) -> Self {
        Self(Mat4::from_cols_array(&m).transpose())
    }

    /// Converts to a world-space column-major `Mat4` (RH, meters).
    #[inline]
    pub fn to_world_mat4(self) -> Mat4 {
        let linear = SourceMat3(Mat3::from_mat4(self.0)).to_world();
        let translation = SourcePoint(self.0.w_axis.truncate().to_array()).to_world();
        Mat4::from_mat3_translation(linear, translation)
    }
}

/// Axis-aligned bounding box in `ZenGin` source space (LH, cm).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceAabb {
    pub min: SourcePoint,
    pub max: SourcePoint,
}

impl SourceAabb {
    /// Converts to a world-space AABB, preserving `min.z <= max.z` under Z reflection.
    #[inline]
    pub fn to_world(self) -> WorldAabb {
        let min = Vec3::new(
            self.min.0[0] * CM_TO_M,
            self.min.0[1] * CM_TO_M,
            -self.max.0[2] * CM_TO_M,
        );
        let max = Vec3::new(
            self.max.0[0] * CM_TO_M,
            self.max.0[1] * CM_TO_M,
            -self.min.0[2] * CM_TO_M,
        );
        WorldAabb { min, max }
    }
}

/// Axis-aligned bounding box in Ferrum world space (RH, meters).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorldAabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl WorldAabb {
    /// Returns true if point `p` lies inside or on the boundary of this AABB.
    #[inline]
    pub fn contains(self, p: Vec3) -> bool {
        p.x >= self.min.x
            && p.x <= self.max.x
            && p.y >= self.min.y
            && p.y <= self.max.y
            && p.z >= self.min.z
            && p.z <= self.max.z
    }

    /// Center point of the AABB in meters.
    #[inline]
    pub fn center(self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    /// Full extent `(max - min)` in meters.
    #[inline]
    pub fn size(self) -> Vec3 {
        self.max - self.min
    }
}

/// Plane `n . p = d` in `ZenGin` source space (LH, cm).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SourcePlane {
    pub normal: SourceDir,
    pub distance: f32,
}

impl SourcePlane {
    /// Converts to a world-space plane preserving front/back half-space classification.
    #[inline]
    pub fn to_world(self) -> WorldPlane {
        WorldPlane {
            normal: self.normal.to_world(),
            distance: self.distance * CM_TO_M,
        }
    }
}

/// Plane `n . p = d` in Ferrum world space (RH, meters).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorldPlane {
    pub normal: Vec3,
    pub distance: f32,
}

impl WorldPlane {
    /// Signed distance from `p` to this plane (assuming unit `normal`).
    #[inline]
    pub fn signed_distance(self, p: Vec3) -> f32 {
        self.normal.dot(p) - self.distance
    }
}
