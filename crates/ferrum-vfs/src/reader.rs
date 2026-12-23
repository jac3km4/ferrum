//! Bevy 0.20 `AssetReader` adapter backing the `vfs://` asset source.

use std::path::Path;

use bevy_asset::io::{AssetReader, AssetReaderError, PathStream, Reader, VecReader};
use futures_lite::stream;

use crate::error::VfsError;
use crate::store::VfsRegistry;

/// Implements Bevy's [`AssetReader`] on top of [`VfsRegistry`].
#[derive(Clone, Debug)]
pub struct VfsAssetReader {
    registry: VfsRegistry,
}

impl VfsAssetReader {
    /// Wraps a shared [`VfsRegistry`] for Bevy's `AssetServer`.
    pub fn new(registry: VfsRegistry) -> Self {
        Self { registry }
    }
}

impl AssetReader for VfsAssetReader {
    fn read<'a>(
        &'a self,
        path: &'a Path,
    ) -> impl bevy_asset::io::AssetReaderFuture<Value: Reader + 'a> {
        let key = path.to_string_lossy();
        let result = self
            .registry
            .read_bytes(&key)
            .map(VecReader::new)
            .map_err(|err| map_vfs_error(err, path));
        std::future::ready(result)
    }

    fn read_meta<'a>(
        &'a self,
        path: &'a Path,
    ) -> impl bevy_asset::io::AssetReaderFuture<Value: Reader + 'a> {
        std::future::ready(Err::<VecReader, _>(AssetReaderError::NotFound(
            path.to_path_buf(),
        )))
    }

    fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> impl Future<Output = Result<Box<PathStream>, AssetReaderError>> + Send {
        let entries = self.registry.list_dir(&path.to_string_lossy());
        let stream: Box<PathStream> = Box::new(stream::iter(entries));
        std::future::ready(Ok(stream))
    }

    fn is_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> impl Future<Output = Result<bool, AssetReaderError>> + Send {
        std::future::ready(Ok(self.registry.is_dir(&path.to_string_lossy())))
    }
}

fn map_vfs_error(err: VfsError, path: &Path) -> AssetReaderError {
    match err {
        VfsError::NotFound(_) => AssetReaderError::NotFound(path.to_path_buf()),
        VfsError::Io { source, .. } => AssetReaderError::Io(source.into()),
        other => AssetReaderError::Io(std::io::Error::other(other.to_string()).into()),
    }
}
