//! Fixed-capacity Daedalus data stack and recursive call-frame representation.

use crate::error::VmError;
use crate::format::SymbolId;
use crate::instance::InstanceId;

/// Standard `ZenGin` Daedalus stack slot capacity.
pub const DATA_STACK_CAPACITY: usize = 2048;

/// Single tagged slot on the Daedalus operand stack.
#[derive(Clone, Debug, PartialEq)]
pub enum StackSlot {
    Int(i32),
    Float(f32),
    String(String),
    Instance(Option<InstanceId>),
    Ref {
        symbol: SymbolId,
        index: u16,
        context: Option<InstanceId>,
    },
}

/// Saved parameter/local value preserved across a recursive function call.
#[derive(Clone, Debug)]
pub struct SavedLocal {
    pub symbol: SymbolId,
    pub value: SavedGlobalValue,
}

/// Snapshot of a single global/local variable's backing storage.
#[derive(Clone, Debug)]
pub enum SavedGlobalValue {
    Ints(Vec<i32>),
    Floats(Vec<f32>),
    Strings(Vec<String>),
    Instance(Option<InstanceId>),
}

/// Active function call frame pushed by `BL`.
#[derive(Clone, Debug)]
pub struct CallFrame {
    pub function: SymbolId,
    pub return_pc: usize,
    pub base_sp: usize,
    pub saved_instance: Option<InstanceId>,
    pub saved_locals: Vec<SavedLocal>,
}

/// Bounded operand stack with explicit overflow/underflow checks.
#[derive(Clone, Debug)]
pub struct DataStack {
    slots: Vec<StackSlot>,
}

impl Default for DataStack {
    fn default() -> Self {
        Self {
            slots: Vec::with_capacity(64),
        }
    }
}

impl DataStack {
    pub fn push(&mut self, slot: StackSlot) -> Result<(), VmError> {
        if self.slots.len() >= DATA_STACK_CAPACITY {
            return Err(VmError::StackOverflow {
                capacity: DATA_STACK_CAPACITY,
            });
        }
        self.slots.push(slot);
        Ok(())
    }

    pub fn pop(&mut self, pc: usize) -> Result<StackSlot, VmError> {
        self.slots.pop().ok_or(VmError::StackUnderflow { pc })
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn truncate(&mut self, new_len: usize) {
        self.slots.truncate(new_len);
    }
}
