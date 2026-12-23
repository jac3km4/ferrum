//! Synthetic binary fixture builders split by format family.

mod archive;
mod dat;
mod fixtures;
mod vdf;

pub use archive::{ArchiveBuilder, ObjectBuilder};
pub use dat::DatBuilder;
pub use fixtures::{DialogDatFixture, MenuDatFixture, NpcDatFixture};
pub use vdf::VdfBuilder;

/// Appends a little-endian binary chunk header and payload.
pub fn push_chunk(out: &mut Vec<u8>, chunk_type: u16, payload: &[u8]) {
    out.extend_from_slice(&chunk_type.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
}
