//! Synthetic VDF v2 binary fixture builder.

use std::collections::BTreeMap;

use ferrum_core::GameVersion;
use ferrum_vfs::{
    DosTimestamp, VDF_CATALOG_ENTRY_SIZE, VDF_FLAG_NORMAL, VDF_FLAG_ZIPPED, VDF_HEADER_SIZE,
    VdfSignature,
};

const VDF_ENTRY_FLAG_DIR: u32 = 0x8000_0000;
const VDF_ENTRY_FLAG_LAST: u32 = 0x4000_0000;
const ZIPPED_BLOCK_SIZE: u32 = 8192;

/// Synthetic VDF v2 binary builder for deterministic VFS unit tests.
#[derive(Clone, Debug)]
pub struct VdfBuilder {
    version: GameVersion,
    signature: VdfSignature,
    comment: String,
    timestamp: DosTimestamp,
    zipped: bool,
    files: Vec<(String, Vec<u8>)>,
}

impl VdfBuilder {
    pub fn new(version: GameVersion) -> Self {
        let signature = match version {
            GameVersion::Gothic1 => VdfSignature::Gothic1,
            GameVersion::Gothic2 => VdfSignature::Gothic2,
        };
        Self {
            version,
            signature,
            comment: "Ferrum synthetic VDF".to_string(),
            timestamp: DosTimestamp::from_ymd_hms(2001, 3, 15, 12, 0, 0),
            zipped: false,
            files: Vec::new(),
        }
    }

    pub fn signature(mut self, signature: VdfSignature) -> Self {
        self.signature = signature;
        self
    }

    pub fn comment(mut self, comment: impl Into<String>) -> Self {
        self.comment = comment.into();
        self
    }

    pub fn zipped(mut self, zipped: bool) -> Self {
        self.zipped = zipped;
        self
    }

    pub fn timestamp(
        mut self,
        year: u32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
    ) -> Self {
        self.timestamp = DosTimestamp::from_ymd_hms(year, month, day, hour, minute, second);
        self
    }

    pub fn file(mut self, path: impl Into<String>, bytes: &[u8]) -> Self {
        self.files.push((path.into(), bytes.to_vec()));
        self
    }

    pub fn version(&self) -> GameVersion {
        self.version
    }

    pub fn entry_count(&self) -> usize {
        self.files.len()
    }

    pub fn build(self) -> Vec<u8> {
        enum VdfNode {
            Dir(BTreeMap<String, VdfNode>),
            File(Vec<u8>),
        }

        fn insert_path(dir: &mut BTreeMap<String, VdfNode>, parts: &[&str], data: Vec<u8>) {
            let Some((&first, rest)) = parts.split_first() else {
                return;
            };
            if rest.is_empty() {
                dir.insert(first.to_string(), VdfNode::File(data));
            } else {
                let entry = dir
                    .entry(first.to_string())
                    .or_insert_with(|| VdfNode::Dir(BTreeMap::new()));
                if let VdfNode::Dir(sub) = entry {
                    insert_path(sub, rest, data);
                }
            }
        }

        fn count_nodes(dir: &BTreeMap<String, VdfNode>) -> (u32, u32) {
            let mut entries = 0u32;
            let mut files = 0u32;
            for node in dir.values() {
                entries += 1;
                match node {
                    VdfNode::Dir(sub) => {
                        let (sub_e, sub_f) = count_nodes(sub);
                        entries += sub_e;
                        files += sub_f;
                    }
                    VdfNode::File(_) => files += 1,
                }
            }
            (entries, files)
        }

        fn is_raw_audio(name: &str) -> bool {
            std::path::Path::new(name).extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("wav") || ext.eq_ignore_ascii_case("ogg")
            })
        }

        fn write_zipped_payload(out: &mut Vec<u8>, data: &[u8]) {
            let block_size = ZIPPED_BLOCK_SIZE;
            let blocks_count = (data.len() as u32).div_ceil(block_size);
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&block_size.to_le_bytes());
            out.extend_from_slice(&blocks_count.to_le_bytes());

            for chunk in data.chunks(block_size as usize) {
                let compressed = miniz_oxide::deflate::compress_to_vec_zlib(chunk, 6);
                out.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
                out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
                out.extend_from_slice(&block_size.to_le_bytes());
                out.extend_from_slice(&compressed);
            }
        }

        fn emit_dir(
            dir: &BTreeMap<String, VdfNode>,
            catalog: &mut Vec<u8>,
            payloads: &mut Vec<u8>,
            payload_base: u32,
            zipped: bool,
        ) {
            let sibling_count = dir.len();
            let mut pending_dirs: Vec<(usize, &BTreeMap<String, VdfNode>)> = Vec::new();

            for (i, (name, node)) in dir.iter().enumerate() {
                let is_last = i + 1 == sibling_count;
                let mut name_buf = [0x20u8; 64];
                let name_bytes = name.as_bytes();
                let copy_len = name_bytes.len().min(64);
                name_buf[..copy_len].copy_from_slice(&name_bytes[..copy_len]);
                catalog.extend_from_slice(&name_buf);

                match node {
                    VdfNode::File(data) => {
                        let offset = payload_base + payloads.len() as u32;
                        let size = data.len() as u32;
                        let flags = if is_last { VDF_ENTRY_FLAG_LAST } else { 0 };
                        catalog.extend_from_slice(&offset.to_le_bytes());
                        catalog.extend_from_slice(&size.to_le_bytes());
                        catalog.extend_from_slice(&flags.to_le_bytes());
                        catalog.extend_from_slice(&0u32.to_le_bytes());

                        if zipped && !data.is_empty() && !is_raw_audio(name) {
                            write_zipped_payload(payloads, data);
                        } else {
                            payloads.extend_from_slice(data);
                        }
                    }
                    VdfNode::Dir(sub) => {
                        let offset_patch_pos = catalog.len();
                        let flags =
                            VDF_ENTRY_FLAG_DIR | if is_last { VDF_ENTRY_FLAG_LAST } else { 0 };
                        catalog.extend_from_slice(&0u32.to_le_bytes());
                        catalog.extend_from_slice(&0u32.to_le_bytes());
                        catalog.extend_from_slice(&flags.to_le_bytes());
                        catalog.extend_from_slice(&0u32.to_le_bytes());
                        pending_dirs.push((offset_patch_pos, sub));
                    }
                }
            }

            for (patch_pos, sub) in pending_dirs {
                let child_index = (catalog.len() / VDF_CATALOG_ENTRY_SIZE) as u32;
                catalog[patch_pos..patch_pos + 4].copy_from_slice(&child_index.to_le_bytes());
                emit_dir(sub, catalog, payloads, payload_base, zipped);
            }
        }

        let mut root: BTreeMap<String, VdfNode> = BTreeMap::new();
        for (raw_path, data) in self.files {
            let parts: Vec<&str> = raw_path
                .split(['/', '\\'])
                .filter(|seg| !seg.is_empty())
                .collect();
            insert_path(&mut root, &parts, data);
        }

        let (entry_count, file_count) = count_nodes(&root);
        let catalog_size = (entry_count as usize) * VDF_CATALOG_ENTRY_SIZE;
        let payload_base = (VDF_HEADER_SIZE + catalog_size) as u32;

        let mut catalog = Vec::with_capacity(catalog_size);
        let mut payloads = Vec::new();
        emit_dir(
            &root,
            &mut catalog,
            &mut payloads,
            payload_base,
            self.zipped,
        );

        let total_size = VDF_HEADER_SIZE + catalog.len() + payloads.len();
        let mut out = Vec::with_capacity(total_size);

        let mut comment_buf = [0x1Au8; 256];
        let comment_bytes = self.comment.as_bytes();
        let comment_len = comment_bytes.len().min(256);
        comment_buf[..comment_len].copy_from_slice(&comment_bytes[..comment_len]);
        out.extend_from_slice(&comment_buf);
        out.extend_from_slice(self.signature.as_bytes());
        out.extend_from_slice(&entry_count.to_le_bytes());
        out.extend_from_slice(&file_count.to_le_bytes());
        out.extend_from_slice(&self.timestamp.0.to_le_bytes());
        out.extend_from_slice(&(total_size as u32).to_le_bytes());
        out.extend_from_slice(&(VDF_HEADER_SIZE as u32).to_le_bytes());
        let volume_flags = if self.zipped {
            VDF_FLAG_ZIPPED
        } else {
            VDF_FLAG_NORMAL
        };
        out.extend_from_slice(&volume_flags.to_le_bytes());
        out.extend_from_slice(&catalog);
        out.extend_from_slice(&payloads);
        out
    }
}
