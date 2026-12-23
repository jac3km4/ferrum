//! Deterministic serde snapshot of mutable VM globals and live [`InstanceArena`].

use serde::{Deserialize, Serialize};

use crate::format::{SymbolId, SymbolValue};
use crate::instance::InstanceArena;

/// Serializable snapshot of one [`crate::DaedalusVm`] for `ferrum-save`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct VmSnapshot {
    pub mutable_globals: Vec<(SymbolId, SymbolValue)>,
    pub instances: InstanceArena,
}
