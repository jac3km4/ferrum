//! Typed VM errors, strict vs. lenient execution modes, and rate-limited diagnostics.

use std::collections::HashSet;

use thiserror::Error;

/// Execution discipline controlling how runtime script bugs are handled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExecutionMode {
    /// Fail immediately on every illegal stack/instance/const/arithmetic operation (default in tests).
    #[default]
    Strict,
    /// Tolerate known retail script bugs with rate-limited diagnostics and safe fallbacks.
    Lenient,
}

/// Errors emitted while parsing `.DAT` bytecode or executing Daedalus instructions.
#[derive(Debug, Error)]
pub enum VmError {
    #[error("truncated .DAT file at offset {offset}: needed {needed} bytes, remaining {remaining}")]
    Truncated {
        offset: usize,
        needed: usize,
        remaining: usize,
    },

    #[error("invalid symbol or bytecode count {count} at offset {offset}")]
    InvalidCount { offset: usize, count: u32 },

    #[error("unknown symbol '{0}'")]
    UnknownSymbol(String),

    #[error("unknown bytecode opcode 0x{opcode:02x} at pc 0x{pc:08x}")]
    InvalidOpcode { pc: usize, opcode: u8 },

    #[error("unsupported opcode 0x{opcode:02x} at pc 0x{pc:08x}")]
    UnsupportedOpcode { pc: usize, opcode: u8 },

    #[error("data stack overflow (capacity {capacity})")]
    StackOverflow { capacity: usize },

    #[error("data stack underflow at pc 0x{pc:08x}")]
    StackUnderflow { pc: usize },

    #[error("division or modulo by zero at pc 0x{pc:08x}")]
    DivisionByZero { pc: usize },

    #[error("null or stale instance access for member symbol {symbol} at pc 0x{pc:08x}")]
    NullInstance { pc: usize, symbol: u32 },

    #[error("cannot mutate const symbol {symbol} in strict mode")]
    WriteToConst { symbol: u32 },

    #[error("external function '{name}' failed: {message}")]
    ExternalFailed { name: String, message: String },

    #[error("execution exceeded instruction budget of {limit}")]
    ExecutionLimitExceeded { limit: usize },

    #[error("call stack overflow (depth limit {limit})")]
    CallStackOverflow { limit: usize },
}

impl VmError {
    /// Returns `true` for execution-control errors that lenient mode must never swallow.
    #[must_use]
    pub const fn is_execution_limit(&self) -> bool {
        matches!(
            self,
            Self::ExecutionLimitExceeded { .. } | Self::CallStackOverflow { .. }
        )
    }
}

/// Deduplicated warning log preventing vanilla script bugs from flooding output.
#[derive(Clone, Debug, Default)]
pub struct DiagnosticLog {
    seen: HashSet<(usize, &'static str)>,
    messages: Vec<String>,
}

impl DiagnosticLog {
    /// Records a diagnostic at most once per `(pc, kind)` pair.
    pub fn record_once(&mut self, pc: usize, kind: &'static str, msg: impl Into<String>) -> bool {
        if self.seen.insert((pc, kind)) {
            self.messages.push(msg.into());
            true
        } else {
            false
        }
    }

    /// Recorded diagnostic messages.
    pub fn messages(&self) -> &[String] {
        &self.messages
    }
}
