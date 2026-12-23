//! Typed errors for the Luau scripting host and Dual-VM bridge.

use thiserror::Error;

/// Errors emitted while initializing Luau, executing ticks, or bridging to `ferrum-vm`.
#[derive(Debug, Error)]
pub enum ScriptError {
    #[error("Luau runtime error: {0}")]
    Lua(#[from] mlua::Error),

    #[error("Daedalus VM error: {0}")]
    Vm(#[from] ferrum_vm::VmError),

    #[error("I/O error loading script '{path}': {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("Dual-VM recursion depth exceeded maximum ({max_depth})")]
    RecursionLimitExceeded { max_depth: u32 },
}
