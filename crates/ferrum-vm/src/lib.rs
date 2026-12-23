//! Standalone, Bevy-independent, zero-`unsafe` pure-Rust Daedalus bytecode VM.

pub mod error;
pub mod format;
pub mod instance;
pub mod intrinsics;
pub mod opcode;
pub mod snapshot;
pub mod stack;
pub mod vm;

pub use error::{DiagnosticLog, ExecutionMode, VmError};
pub use format::{DaedalusScript, DataType, Symbol, SymbolFlags, SymbolId, SymbolValue, parse_dat};
pub use instance::{
    ClassFieldLayout, ClassLayout, FieldStorageKind, InstanceArena, InstanceData, InstanceId,
    MemberId,
};
pub use intrinsics::{VmRng, try_invoke_intrinsic};
pub use opcode::{Instruction, decode_instruction};
pub use snapshot::VmSnapshot;
pub use stack::{
    CallFrame, DATA_STACK_CAPACITY, DataStack, SavedGlobalValue, SavedLocal, StackSlot,
};
pub use vm::{
    DaedalusRegistry, DaedalusVm, ExternalDispatcher, NullDispatcher, ScopeOverrides, ScriptSlot,
    VmValue,
};
