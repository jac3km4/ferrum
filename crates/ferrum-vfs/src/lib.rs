//! Virtual filesystem crate supporting VDF v2 archives, compressed VDF streams,
//! host `_work/` overlays, case-insensitive basename resolution, and Bevy `vfs://` loading.

pub mod error;
pub mod path;
pub mod reader;
pub mod store;
pub mod vdf;

use bevy_app::{App, Plugin};
use bevy_asset::AssetApp;
use bevy_asset::io::AssetSourceBuilder;

pub use error::VfsError;
pub use path::NormalizedPath;
pub use reader::VfsAssetReader;
pub use store::{OverwritePolicy, VfsEntry, VfsRegistry, VolumeBacking};
pub use vdf::{
    DosTimestamp, VDF_CATALOG_ENTRY_SIZE, VDF_FLAG_NORMAL, VDF_FLAG_ZIPPED, VDF_HEADER_SIZE,
    VdfCatalogEntry, VdfHeader, VdfIndex, VdfSignature, decompress_zipped_stream, parse_vdf_header,
    parse_vdf_index,
};

/// Registers the `vfs://` Bevy `AssetSource` and inserts [`VfsRegistry`] as a resource.
///
/// Must be added to the Bevy [`App`] **before** `AssetPlugin` / `DefaultPlugins`.
#[derive(Clone, Debug, Default)]
pub struct VfsPlugin {
    pub registry: VfsRegistry,
}

impl VfsPlugin {
    /// Creates a plugin backed by an already-mounted [`VfsRegistry`].
    pub fn new(registry: VfsRegistry) -> Self {
        Self { registry }
    }
}

impl Plugin for VfsPlugin {
    fn build(&self, app: &mut App) {
        let reader_registry = self.registry.clone();
        app.insert_resource(self.registry.clone())
            .register_asset_source(
                "vfs",
                AssetSourceBuilder::new(move || {
                    Box::new(VfsAssetReader::new(reader_registry.clone()))
                }),
            );
    }
}
