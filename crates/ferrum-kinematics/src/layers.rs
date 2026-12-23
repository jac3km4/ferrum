//! Collision layer masks and per-triangle surface metadata.

use bitflags::bitflags;
use ferrum_core::{MaterialGroup, SectorId};
use serde::{Deserialize, Serialize};

bitflags! {
    /// Collision filter mask separating landscape, water, dynamic VOBs, actors, and triggers.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub struct CollisionMask: u8 {
        const LANDSCAPE = 1 << 0;
        const WATER     = 1 << 1;
        const DYNAMIC   = 1 << 2;
        const ACTOR     = 1 << 3;
        const TRIGGER   = 1 << 4;
        const SOLID     = Self::LANDSCAPE.bits() | Self::DYNAMIC.bits();
    }
}

/// Per-triangle metadata indexed in O(1) from `parry3d::shape::FeatureId::Face(tri_idx)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TriangleMeta {
    pub material: MaterialGroup,
    pub sector: Option<SectorId>,
}
