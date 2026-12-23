//! Dev-only workspace test support crate: synthetic binary builders, headless Bevy `TestApp`,
//! and local corpus discovery. Never referenced in production `[dependencies]`.

pub mod builders;
pub mod harness;
pub mod script_harness;

pub use builders::{
    ArchiveBuilder, DatBuilder, DialogDatFixture, MenuDatFixture, NpcDatFixture, ObjectBuilder,
    VdfBuilder, push_chunk,
};
pub use harness::{
    EventLog, TempDirGuard, TestApp, gothic_dir, require_gothic_dir, shared_gothic_vfs,
    truncation_lengths, workspace_scripts_dir,
};
pub use script_harness::{CommandRecorder, ScriptHarness};
