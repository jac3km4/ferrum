//! Virtual filesystem registry, volume precedence, and dual path/basename lookup.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use bevy_ecs::prelude::Resource;
use compact_str::CompactString;

use crate::error::VfsError;
use crate::path::NormalizedPath;
use crate::vdf::{
    DosTimestamp, VdfIndex, parse_vdf_index, parse_vdf_index_from_file, read_exact_at,
    read_zipped_or_raw_file, read_zipped_or_raw_slice,
};

/// Collision resolution policy when mounting a new volume or host directory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverwritePolicy {
    /// Overwrite existing entries only if the incoming source is newer.
    #[default]
    Older,
    /// Overwrite existing entries only if the incoming source is older.
    Newer,
    /// Unconditionally overwrite existing entries (used for `_work/` host overlay).
    All,
    /// Never overwrite existing entries.
    None,
}

/// Metadata descriptor for a resolved file inside the virtual filesystem.
#[derive(Clone, Debug)]
pub struct VfsEntry {
    pub path: NormalizedPath,
    pub size: u64,
    pub timestamp: DosTimestamp,
}

/// Storage backend backing a mounted virtual file.
#[derive(Clone, Debug)]
pub enum VolumeBacking {
    /// On-disk VDF archive read via random-access file slices (never loaded whole into RAM).
    VdfFile {
        path: PathBuf,
        file: Arc<File>,
        file_len: u64,
    },
    /// In-memory VDF byte buffer (used by synthetic tests and embedded archives).
    VdfMemory { bytes: Arc<[u8]> },
    /// Loose host filesystem directory (e.g., `_work/`).
    HostDir { root: PathBuf },
}

#[derive(Clone, Debug)]
enum EntrySource {
    Vdf {
        volume_idx: usize,
        offset: u64,
        size: u32,
        zipped: bool,
    },
    HostFile {
        path: PathBuf,
    },
}

#[derive(Clone, Debug)]
struct IndexedEntry {
    meta: VfsEntry,
    source: EntrySource,
}

#[derive(Clone, Debug, Default)]
struct VfsInner {
    volumes: Vec<VolumeBacking>,
    by_path: HashMap<NormalizedPath, IndexedEntry>,
    by_basename: HashMap<CompactString, NormalizedPath>,
}

/// Shared virtual filesystem registry exposing both synchronous reads and Bevy `vfs://` I/O.
#[derive(Resource, Clone, Debug, Default)]
pub struct VfsRegistry {
    inner: Arc<VfsInner>,
}

impl VfsRegistry {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Discovers and mounts `Data/*.VDF` (by timestamp) plus `_work/` host overrides.
    /// Mod archives in `Data/ModVDF` are not auto-mounted; use
    /// [`Self::mount_game_dir_with_mods`] with an explicit active-mod list.
    pub fn mount_game_dir(game_dir: &Path) -> Result<Self, VfsError> {
        Self::mount_game_dir_with_mods(game_dir, &[])
    }

    /// Mounts vanilla `Data/*.VDF` plus only the named active `.MOD` archives from
    /// `Data/ModVDF` (case-insensitive; extension optional).
    pub fn mount_game_dir_with_mods(
        game_dir: &Path,
        active_mods: &[&str],
    ) -> Result<Self, VfsError> {
        if !game_dir.is_dir() {
            return Err(VfsError::Io {
                path: game_dir.to_path_buf(),
                source: std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "game directory does not exist",
                ),
            });
        }

        let mut registry = Self::new();

        if let Some(data_dir) = find_child_dir_ci(game_dir, "data")? {
            let mut vdf_paths = Vec::new();
            for entry in fs::read_dir(&data_dir).map_err(|source| VfsError::Io {
                path: data_dir.clone(),
                source,
            })? {
                let entry = entry.map_err(|source| VfsError::Io {
                    path: data_dir.clone(),
                    source,
                })?;
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let is_vdf = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("vdf"));
                if is_vdf {
                    vdf_paths.push(path);
                }
            }
            vdf_paths.sort_by(|a, b| {
                a.file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
                    .cmp(
                        &b.file_name()
                            .map(|n| n.to_string_lossy().to_ascii_lowercase()),
                    )
            });

            for vdf_path in vdf_paths {
                registry.mount_vdf(&vdf_path, OverwritePolicy::Older)?;
            }

            if !active_mods.is_empty()
                && let Some(mod_dir) = find_child_dir_ci(&data_dir, "modvdf")?
            {
                let mut mod_paths = Vec::new();
                for entry in fs::read_dir(&mod_dir).map_err(|source| VfsError::Io {
                    path: mod_dir.clone(),
                    source,
                })? {
                    let entry = entry.map_err(|source| VfsError::Io {
                        path: mod_dir.clone(),
                        source,
                    })?;
                    let path = entry.path();
                    if path.is_file()
                        && path
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("mod"))
                    {
                        let stem = path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or_default();
                        let file_name = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or_default();
                        if active_mods.iter().any(|wanted| {
                            wanted.eq_ignore_ascii_case(stem)
                                || wanted.eq_ignore_ascii_case(file_name)
                        }) {
                            mod_paths.push(path);
                        }
                    }
                }
                mod_paths.sort_by(|a, b| {
                    a.file_name()
                        .map(|n| n.to_string_lossy().to_ascii_lowercase())
                        .cmp(
                            &b.file_name()
                                .map(|n| n.to_string_lossy().to_ascii_lowercase()),
                        )
                });
                for mod_path in mod_paths {
                    registry.mount_vdf(&mod_path, OverwritePolicy::Older)?;
                }
            }
        }

        if let Some(work_dir) = find_child_dir_ci(game_dir, "_work")? {
            registry.mount_host_dir_at(&work_dir, "_work", OverwritePolicy::All)?;
        }

        Ok(registry)
    }

    /// Mounts a `.VDF` or `.MOD` archive from disk without reading payloads into memory.
    pub fn mount_vdf(&mut self, path: &Path, policy: OverwritePolicy) -> Result<(), VfsError> {
        let index = parse_vdf_index_from_file(path)?;
        let file = File::open(path).map_err(|source| VfsError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let file_len = file
            .metadata()
            .map_err(|source| VfsError::Io {
                path: path.to_path_buf(),
                source,
            })?
            .len();
        let inner = Arc::make_mut(&mut self.inner);
        let volume_idx = inner.volumes.len();
        inner.volumes.push(VolumeBacking::VdfFile {
            path: path.to_path_buf(),
            file: Arc::new(file),
            file_len,
        });
        register_vdf_entries(inner, volume_idx, &index, policy);
        Ok(())
    }

    /// Mounts an in-memory `.VDF` archive buffer (useful for unit/integration tests).
    pub fn mount_vdf_bytes(
        &mut self,
        bytes: Arc<[u8]>,
        policy: OverwritePolicy,
    ) -> Result<(), VfsError> {
        let index = parse_vdf_index(&bytes)?;
        let inner = Arc::make_mut(&mut self.inner);
        let volume_idx = inner.volumes.len();
        inner.volumes.push(VolumeBacking::VdfMemory { bytes });
        register_vdf_entries(inner, volume_idx, &index, policy);
        Ok(())
    }

    /// Mounts a loose host directory at the VFS root with the given overwrite policy.
    pub fn mount_host_dir(&mut self, dir: &Path, policy: OverwritePolicy) -> Result<(), VfsError> {
        self.mount_host_dir_at(dir, "", policy)
    }

    /// Mounts a loose host directory under a virtual directory prefix (e.g. `"_work"`).
    pub fn mount_host_dir_at(
        &mut self,
        dir: &Path,
        mount_prefix: &str,
        policy: OverwritePolicy,
    ) -> Result<(), VfsError> {
        if !dir.is_dir() {
            return Err(VfsError::Io {
                path: dir.to_path_buf(),
                source: std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "host mount directory does not exist",
                ),
            });
        }

        let mut collected = Vec::new();
        let mut visited_dirs = std::collections::HashSet::new();
        collect_host_files(dir, dir, 0, &mut visited_dirs, &mut collected)?;
        collected.sort_by(|a, b| a.0.cmp(&b.0));

        let prefix = NormalizedPath::new(mount_prefix);
        let inner = Arc::make_mut(&mut self.inner);
        inner.volumes.push(VolumeBacking::HostDir {
            root: dir.to_path_buf(),
        });

        for (rel_path, full_path, size, timestamp) in collected {
            let virtual_path = if prefix.as_str().is_empty() {
                NormalizedPath::from_os_path(&rel_path)
            } else {
                let rel_norm = NormalizedPath::from_os_path(&rel_path);
                NormalizedPath::new(&format!("{}/{}", prefix.as_str(), rel_norm.as_str()))
            };

            insert_entry(
                inner,
                IndexedEntry {
                    meta: VfsEntry {
                        path: virtual_path,
                        size,
                        timestamp,
                    },
                    source: EntrySource::HostFile { path: full_path },
                },
                policy,
            );
        }

        Ok(())
    }

    /// Reads the complete uncompressed bytes for a full virtual path or basename fallback.
    pub fn read_bytes(&self, path: &str) -> Result<Vec<u8>, VfsError> {
        let norm = NormalizedPath::new(path);
        if let Some(entry) = self.inner.by_path.get(&norm) {
            return read_entry_bytes(&self.inner, entry);
        }
        // Basename fallback is only for single-segment paths; explicit multi-segment paths
        // must resolve exactly instead of silently hitting an unrelated directory.
        if !path.contains('/') && !path.contains('\\') {
            let base = norm.basename();
            if let Some(resolved) = self.inner.by_basename.get(base)
                && let Some(entry) = self.inner.by_path.get(resolved)
            {
                return read_entry_bytes(&self.inner, entry);
            }
        }
        Err(VfsError::NotFound(path.to_string()))
    }

    /// Reads a file strictly by its case-insensitive basename (e.g. `"STONE_01-C.TEX"`).
    pub fn read_by_basename(&self, basename: &str) -> Result<Vec<u8>, VfsError> {
        let norm = NormalizedPath::new(basename);
        let base = norm.basename();
        let resolved = self
            .inner
            .by_basename
            .get(base)
            .ok_or_else(|| VfsError::NotFound(basename.to_string()))?;
        let entry = self
            .inner
            .by_path
            .get(resolved)
            .ok_or_else(|| VfsError::NotFound(basename.to_string()))?;
        read_entry_bytes(&self.inner, entry)
    }

    /// Returns `true` if a file exists at `path` (full normalized path or basename).
    pub fn exists(&self, path: &str) -> bool {
        let norm = NormalizedPath::new(path);
        self.inner.by_path.contains_key(&norm)
            || (!path.contains('/')
                && !path.contains('\\')
                && self.inner.by_basename.contains_key(norm.basename()))
    }

    /// Returns an iterator over all entries matching file extension `ext` (case-insensitive, no dot).
    pub fn iter_by_ext<'a>(&'a self, ext: &'a str) -> impl Iterator<Item = &'a VfsEntry> + 'a {
        let lower = ext.to_ascii_lowercase();
        self.inner
            .by_path
            .values()
            .map(|entry| &entry.meta)
            .filter(move |meta| meta.path.extension() == Some(lower.as_str()))
    }

    /// Lists direct child paths under a virtual directory prefix.
    pub fn list_dir(&self, dir: &str) -> Vec<PathBuf> {
        let norm = NormalizedPath::new(dir);
        let mut children = BTreeSet::new();

        if norm.as_str().is_empty() {
            for path in self.inner.by_path.keys() {
                if let Some(first) = path.as_str().split('/').next()
                    && !first.is_empty()
                {
                    children.insert(PathBuf::from(first));
                }
            }
        } else {
            let prefix = format!("{}/", norm.as_str());
            for path in self.inner.by_path.keys() {
                if let Some(rest) = path.as_str().strip_prefix(&prefix)
                    && let Some(child) = rest.split('/').next()
                    && !child.is_empty()
                {
                    children.insert(PathBuf::from(format!("{}/{child}", norm.as_str())));
                }
            }
        }

        children.into_iter().collect()
    }

    /// Returns `true` if `dir` corresponds to a virtual directory containing entries.
    pub fn is_dir(&self, dir: &str) -> bool {
        let norm = NormalizedPath::new(dir);
        if norm.as_str().is_empty() {
            return !self.inner.by_path.is_empty();
        }
        let prefix = format!("{}/", norm.as_str());
        self.inner
            .by_path
            .keys()
            .any(|path| path.as_str().starts_with(&prefix))
    }

    /// Number of indexed virtual files.
    pub fn len(&self) -> usize {
        self.inner.by_path.len()
    }

    /// Returns `true` when no virtual files are mounted.
    pub fn is_empty(&self) -> bool {
        self.inner.by_path.is_empty()
    }

    /// Returns the number of mounted backing volumes.
    pub fn volume_count(&self) -> usize {
        self.inner.volumes.len()
    }
}

fn register_vdf_entries(
    inner: &mut VfsInner,
    volume_idx: usize,
    index: &VdfIndex,
    policy: OverwritePolicy,
) {
    let timestamp = index.header.timestamp;
    let zipped = index.header.is_zipped();

    for file in &index.files {
        insert_entry(
            inner,
            IndexedEntry {
                meta: VfsEntry {
                    path: file.path.clone(),
                    size: u64::from(file.size),
                    timestamp,
                },
                source: EntrySource::Vdf {
                    volume_idx,
                    offset: u64::from(file.offset),
                    size: file.size,
                    zipped,
                },
            },
            policy,
        );
    }
}

fn insert_entry(inner: &mut VfsInner, incoming: IndexedEntry, policy: OverwritePolicy) {
    let path = incoming.meta.path.clone();
    let incoming_ts = incoming.meta.timestamp;

    if let Some(existing) = inner.by_path.get(&path)
        && !should_overwrite(existing.meta.timestamp, incoming_ts, policy)
    {
        return;
    }

    let basename = CompactString::from(path.basename());
    let update_basename = match inner.by_basename.get(&basename) {
        None => true,
        Some(existing_path) if existing_path == &path => true,
        Some(existing_path) => inner
            .by_path
            .get(existing_path)
            .is_none_or(|existing| should_overwrite(existing.meta.timestamp, incoming_ts, policy)),
    };

    inner.by_path.insert(path.clone(), incoming);
    if update_basename {
        inner.by_basename.insert(basename, path);
    }
}

#[inline]
fn should_overwrite(
    existing: DosTimestamp,
    incoming: DosTimestamp,
    policy: OverwritePolicy,
) -> bool {
    match policy {
        OverwritePolicy::Older => incoming > existing,
        OverwritePolicy::Newer => incoming < existing,
        OverwritePolicy::All => true,
        OverwritePolicy::None => false,
    }
}

fn read_entry_bytes(inner: &VfsInner, entry: &IndexedEntry) -> Result<Vec<u8>, VfsError> {
    match &entry.source {
        EntrySource::HostFile { path } => fs::read(path).map_err(|source| VfsError::Io {
            path: path.clone(),
            source,
        }),
        EntrySource::Vdf {
            volume_idx,
            offset,
            size,
            zipped,
        } => {
            let volume = inner
                .volumes
                .get(*volume_idx)
                .ok_or_else(|| VfsError::NotFound(entry.meta.path.to_string()))?;
            match volume {
                VolumeBacking::VdfMemory { bytes } => {
                    if *zipped {
                        read_zipped_or_raw_slice(bytes, *offset as usize, *size as usize)
                    } else {
                        let start = *offset as usize;
                        let end = start
                            .checked_add(*size as usize)
                            .ok_or(VfsError::Truncated {
                                offset: start,
                                needed: *size as usize,
                                remaining: bytes.len().saturating_sub(start),
                            })?;
                        let slice = bytes.get(start..end).ok_or(VfsError::Truncated {
                            offset: start,
                            needed: *size as usize,
                            remaining: bytes.len().saturating_sub(start),
                        })?;
                        Ok(slice.to_vec())
                    }
                }
                VolumeBacking::VdfFile {
                    path,
                    file,
                    file_len,
                    ..
                } => {
                    if *zipped {
                        read_zipped_or_raw_file(file, path, *file_len, *offset, *size)
                    } else {
                        read_raw_file_slice(file, path, *file_len, *offset, *size as usize)
                    }
                }
                VolumeBacking::HostDir { .. } => {
                    Err(VfsError::NotFound(entry.meta.path.to_string()))
                }
            }
        }
    }
}

fn read_raw_file_slice(
    file: &File,
    path: &Path,
    file_len: u64,
    offset: u64,
    size: usize,
) -> Result<Vec<u8>, VfsError> {
    if size == 0 {
        return Ok(Vec::new());
    }
    let end = offset.checked_add(size as u64).ok_or(VfsError::Truncated {
        offset: offset as usize,
        needed: size,
        remaining: 0,
    })?;
    if end > file_len {
        return Err(VfsError::Truncated {
            offset: offset as usize,
            needed: size,
            remaining: file_len.saturating_sub(offset) as usize,
        });
    }

    let mut buf = vec![0u8; size];
    read_exact_at(file, path, offset, &mut buf)?;
    Ok(buf)
}

fn find_child_dir_ci(parent: &Path, target_lower: &str) -> Result<Option<PathBuf>, VfsError> {
    for entry in fs::read_dir(parent).map_err(|source| VfsError::Io {
        path: parent.to_path_buf(),
        source,
    })? {
        let entry = entry.map_err(|source| VfsError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        if path.is_dir()
            && entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(target_lower))
        {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

fn collect_host_files(
    root: &Path,
    current: &Path,
    depth: usize,
    visited_dirs: &mut std::collections::HashSet<PathBuf>,
    out: &mut Vec<(PathBuf, PathBuf, u64, DosTimestamp)>,
) -> Result<(), VfsError> {
    const MAX_HOST_DIR_DEPTH: usize = 64;
    if depth > MAX_HOST_DIR_DEPTH {
        return Err(VfsError::InvalidCount {
            offset: 0,
            count: depth as u32,
        });
    }
    let canonical = fs::canonicalize(current).unwrap_or_else(|_| current.to_path_buf());
    if !visited_dirs.insert(canonical) {
        return Ok(());
    }
    for entry in fs::read_dir(current).map_err(|source| VfsError::Io {
        path: current.to_path_buf(),
        source,
    })? {
        let entry = entry.map_err(|source| VfsError::Io {
            path: current.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        let meta = fs::metadata(&path).map_err(|source| VfsError::Io {
            path: path.clone(),
            source,
        })?;
        if meta.is_dir() {
            collect_host_files(root, &path, depth + 1, visited_dirs, out)?;
        } else if meta.is_file() {
            let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            let ts = meta
                .modified()
                .ok()
                .map_or(DosTimestamp::default(), system_time_to_dos);
            out.push((rel, path, meta.len(), ts));
        }
    }
    Ok(())
}

fn system_time_to_dos(time: SystemTime) -> DosTimestamp {
    let secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = (secs / 86_400).cast_signed();
    let rem = (secs % 86_400) as u32;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil-from-days algorithm (UTC).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe.cast_signed() + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (y + i64::from(month <= 2)).clamp(1980, 2107) as u32;

    DosTimestamp::from_ymd_hms(year, month, day, hour, minute, second)
}
