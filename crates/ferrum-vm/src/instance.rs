//! Safe generational [`InstanceArena`] replacing C++ `offsetof` raw-pointer layouts.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::format::{DataType, SymbolId};

/// Generational handle identifying a live script instance inside [`InstanceArena`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InstanceId {
    pub index: u32,
    pub generation: u32,
}

impl InstanceId {
    /// Number of bits reserved for the instance arena index (2^28 live instances max).
    pub const INDEX_BITS: u32 = 28;
    /// Number of bits reserved for the generational counter (2^24 generations).
    pub const GENERATION_BITS: u32 = 24;

    /// Packs `(index, generation)` into a 53-bit-safe `u64` for lossless Luau number transport.
    #[inline]
    pub const fn to_bits(self) -> u64 {
        let index = (self.index as u64) & ((1_u64 << Self::INDEX_BITS) - 1);
        let generation = (self.generation as u64) & ((1_u64 << Self::GENERATION_BITS) - 1);
        index | (generation << Self::INDEX_BITS)
    }

    /// Unpacks a `u64` created by [`Self::to_bits`].
    #[inline]
    pub const fn from_bits(bits: u64) -> Self {
        Self {
            index: (bits & ((1_u64 << Self::INDEX_BITS) - 1)) as u32,
            generation: ((bits >> Self::INDEX_BITS) & ((1_u64 << Self::GENERATION_BITS) - 1))
                as u32,
        }
    }
}

/// Compact handle identifying a class member field slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MemberId {
    pub class_sym: SymbolId,
    pub field_slot: u16,
}

impl MemberId {
    /// Packs the member handle into a 53-bit-safe integer for Luau transport.
    #[inline]
    pub const fn to_bits(self) -> u64 {
        ((self.class_sym.0 as u64) << 16) | (self.field_slot as u64)
    }

    /// Unpacks a member handle created by [`Self::to_bits`].
    #[inline]
    pub const fn from_bits(bits: u64) -> Self {
        Self {
            class_sym: SymbolId((bits >> 16) as u32),
            field_slot: bits as u16,
        }
    }
}

/// Storage array kind for a packed class member field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldStorageKind {
    Int,
    Float,
    String,
}

/// Packed slot descriptor computed once per class member at `.DAT` load time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassFieldLayout {
    pub symbol: SymbolId,
    pub storage: FieldStorageKind,
    pub data_type: DataType,
    pub base_offset: u32,
    pub count: u16,
}

/// Computed flat-array storage layout for one Daedalus `CLASS`.
#[derive(Clone, Debug, Default)]
pub struct ClassLayout {
    pub class_sym: SymbolId,
    pub int_len: usize,
    pub float_len: usize,
    pub string_len: usize,
    pub fields: Vec<ClassFieldLayout>,
    pub by_symbol: HashMap<SymbolId, usize>,
    /// Member field lookup indexed by lowercased member name suffix.
    pub by_name: HashMap<String, usize>,
}

impl ClassLayout {
    /// Looks up the packed field descriptor for member symbol `sym`.
    #[inline]
    pub fn field_by_symbol(&self, sym: SymbolId) -> Option<&ClassFieldLayout> {
        self.by_symbol.get(&sym).and_then(|&i| self.fields.get(i))
    }

    /// Looks up the packed field descriptor by ASCII-case-insensitive member name.
    #[inline]
    pub fn field_by_name(&self, member_name: &str) -> Option<&ClassFieldLayout> {
        if let Some(&i) = self.by_name.get(member_name) {
            return self.fields.get(i);
        }
        if member_name.bytes().any(|byte| byte.is_ascii_uppercase()) {
            return self
                .by_name
                .get(&member_name.to_ascii_lowercase())
                .and_then(|&i| self.fields.get(i));
        }
        None
    }

    /// Allocates a zero-initialized [`InstanceData`] matching this class layout.
    pub fn allocate_data(&self, symbol: SymbolId) -> InstanceData {
        InstanceData {
            symbol,
            class_sym: self.class_sym,
            ints: vec![0; self.int_len],
            floats: vec![0.0; self.float_len],
            strings: vec![String::new(); self.string_len],
        }
    }
}

/// Flat packed field storage for one live script instance (`C_NPC`, `C_ITEM`, `C_INFO`, etc.).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstanceData {
    pub symbol: SymbolId,
    pub class_sym: SymbolId,
    pub ints: Vec<i32>,
    pub floats: Vec<f32>,
    pub strings: Vec<String>,
}

impl InstanceData {
    /// Reads an integer/function field element at `index`.
    #[inline]
    pub fn get_int(&self, field: &ClassFieldLayout, index: usize) -> Option<i32> {
        if field.storage != FieldStorageKind::Int || index >= usize::from(field.count) {
            return None;
        }
        self.ints.get(field.base_offset as usize + index).copied()
    }

    /// Writes an integer/function field element at `index`.
    #[inline]
    pub fn set_int(&mut self, field: &ClassFieldLayout, index: usize, val: i32) -> bool {
        if field.storage != FieldStorageKind::Int || index >= usize::from(field.count) {
            return false;
        }
        if let Some(slot) = self.ints.get_mut(field.base_offset as usize + index) {
            *slot = val;
            true
        } else {
            false
        }
    }

    /// Reads a float field element at `index`.
    #[inline]
    pub fn get_float(&self, field: &ClassFieldLayout, index: usize) -> Option<f32> {
        if field.storage != FieldStorageKind::Float || index >= usize::from(field.count) {
            return None;
        }
        self.floats.get(field.base_offset as usize + index).copied()
    }

    /// Writes a float field element at `index`.
    #[inline]
    pub fn set_float(&mut self, field: &ClassFieldLayout, index: usize, val: f32) -> bool {
        if field.storage != FieldStorageKind::Float || index >= usize::from(field.count) {
            return false;
        }
        if let Some(slot) = self.floats.get_mut(field.base_offset as usize + index) {
            *slot = val;
            true
        } else {
            false
        }
    }

    /// Reads a string field element at `index`.
    #[inline]
    pub fn get_string(&self, field: &ClassFieldLayout, index: usize) -> Option<&str> {
        if field.storage != FieldStorageKind::String || index >= usize::from(field.count) {
            return None;
        }
        self.strings
            .get(field.base_offset as usize + index)
            .map(String::as_str)
    }

    /// Writes a string field element at `index`.
    #[inline]
    pub fn set_string(&mut self, field: &ClassFieldLayout, index: usize, val: String) -> bool {
        if field.storage != FieldStorageKind::String || index >= usize::from(field.count) {
            return false;
        }
        if let Some(slot) = self.strings.get_mut(field.base_offset as usize + index) {
            *slot = val;
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ArenaSlot {
    generation: u32,
    data: Option<InstanceData>,
}

/// Safe generational arena owning every live Daedalus script instance.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct InstanceArena {
    slots: Vec<ArenaSlot>,
    free_list: Vec<u32>,
}

impl InstanceArena {
    /// Allocates a new instance and returns its generational [`InstanceId`].
    pub fn allocate(&mut self, data: InstanceData) -> InstanceId {
        if let Some(index) = self.free_list.pop() {
            let slot = &mut self.slots[index as usize];
            slot.data = Some(data);
            InstanceId {
                index,
                generation: slot.generation,
            }
        } else {
            let index = self.slots.len() as u32;
            self.slots.push(ArenaSlot {
                generation: 1,
                data: Some(data),
            });
            InstanceId {
                index,
                generation: 1,
            }
        }
    }

    /// Removes `id` from the arena and bumps its generation to invalidate stale handles.
    pub fn free(&mut self, id: InstanceId) -> bool {
        let Some(slot) = self.slots.get_mut(id.index as usize) else {
            return false;
        };
        if slot.generation != id.generation || slot.data.is_none() {
            return false;
        }
        slot.data = None;
        slot.generation = slot.generation.wrapping_add(1).max(1);
        self.free_list.push(id.index);
        true
    }

    /// Borrows an instance immutably if `id` is live and generation matches.
    pub fn get(&self, id: InstanceId) -> Option<&InstanceData> {
        let slot = self.slots.get(id.index as usize)?;
        if slot.generation == id.generation {
            slot.data.as_ref()
        } else {
            None
        }
    }

    /// Iterates over handles of all currently live instances.
    pub fn live_ids(&self) -> impl Iterator<Item = InstanceId> + '_ {
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.data.is_some())
            .map(|(index, slot)| InstanceId {
                index: index as u32,
                generation: slot.generation,
            })
    }

    /// Number of currently live instances.
    pub fn len(&self) -> usize {
        self.slots.iter().filter(|slot| slot.data.is_some()).count()
    }

    /// Returns `true` when no live instances remain in the arena.
    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(|slot| slot.data.is_none())
    }

    /// Borrows an instance mutably if `id` is live and generation matches.
    pub fn get_mut(&mut self, id: InstanceId) -> Option<&mut InstanceData> {
        let slot = self.slots.get_mut(id.index as usize)?;
        if slot.generation == id.generation {
            slot.data.as_mut()
        } else {
            None
        }
    }
}
