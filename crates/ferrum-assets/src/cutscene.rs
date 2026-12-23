//! `OU.BIN` / `OU.CSL` dialogue subtitle & voice-file library asset.

use std::collections::HashMap;

use bevy_asset::Asset;
use bevy_reflect::TypePath;
use compact_str::CompactString;

use crate::archive::{ArchiveReader, open_archive};
use crate::error::AssetError;

/// Single localized dialogue subtitle and corresponding voice audio filename.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DialogueLine {
    pub text: String,
    pub wav_name: CompactString,
}

/// Decoded `OU.BIN` / `OU.CSL` cutscene & dialogue string library.
#[derive(Asset, TypePath, Clone, Debug, Default)]
pub struct CutsceneLibraryAsset {
    /// Dialogue lines keyed by uppercase cutscene block name (e.g. `DIA_DIEGO_HELLO_11_00`).
    pub lines: HashMap<CompactString, DialogueLine>,
}

impl CutsceneLibraryAsset {
    /// Case-insensitive lookup of a dialogue line by cutscene block name.
    pub fn get(&self, name: &str) -> Option<&DialogueLine> {
        let key: CompactString = name.to_ascii_uppercase().into();
        self.lines.get(&key)
    }

    /// Number of dialogue lines in the library.
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Returns `true` if no dialogue lines are loaded.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

const MAX_BLOCK_DEPTH: usize = 16;

fn read_block_message<R: ArchiveReader>(
    reader: &mut R,
    depth: usize,
) -> Result<Option<DialogueLine>, AssetError> {
    if depth > MAX_BLOCK_DEPTH {
        return Err(AssetError::Malformed {
            format: "OU.BIN",
            offset: 0,
            message: "exceeded maximum cutscene block nesting depth".into(),
        });
    }

    let Some(hdr) = reader.read_object_begin()? else {
        return Ok(None);
    };

    if hdr.is_null() {
        reader.read_object_end()?;
        return Ok(None);
    }

    let result = match hdr.class_name.as_str() {
        "zCCSAtomicBlock" => {
            let msg_opt = if let Some(msg_hdr) = reader.read_object_begin()? {
                let line = if msg_hdr.is_null() {
                    None
                } else {
                    let _sub_type = reader.read_enum()?;
                    if reader.header().save_game {
                        let _high_priority = reader.read_bool()?;
                        let _in_use = reader.read_bool()?;
                        let _deleted = reader.read_bool()?;
                    }
                    let text = reader.read_string()?;
                    let wav_name = CompactString::from(reader.read_string()?);
                    Some(DialogueLine { text, wav_name })
                };
                reader.read_object_end()?;
                line
            } else {
                None
            };
            Ok(msg_opt)
        }
        "zCCSBlock" => {
            let _name = reader.read_string()?;
            let block_count = reader.read_i32()?;
            if block_count < 0 {
                return Err(AssetError::Malformed {
                    format: "OU.BIN",
                    offset: 0,
                    message: format!("negative sub-block count {block_count}"),
                });
            }
            for _ in 0..block_count {
                let _sub_block_time = reader.read_f32()?;
            }
            let mut found = None;
            for _ in 0..block_count {
                if let Some(line) = read_block_message(reader, depth + 1)?
                    && found.is_none()
                {
                    found = Some(line);
                }
            }
            Ok(found)
        }
        _ => {
            reader.skip_object()?;
            return Ok(None);
        }
    };

    reader.read_object_end()?;
    result
}

/// Decodes an `OU.BIN` or `OU.CSL` archive into a lookup table keyed by uppercase cutscene name.
pub fn decode_cutscene_lib(bytes: &[u8]) -> Result<CutsceneLibraryAsset, AssetError> {
    let mut reader = open_archive(bytes)?;
    let Some(root) = reader.read_object_begin()? else {
        return Err(AssetError::Malformed {
            format: "OU.BIN",
            offset: 0,
            message: "missing root zCCSLib object".into(),
        });
    };

    if root.is_null() {
        reader.read_object_end()?;
        return Ok(CutsceneLibraryAsset::default());
    }

    let item_count_i32 = reader.read_i32()?;
    if item_count_i32 < 0 {
        return Err(AssetError::Malformed {
            format: "OU.BIN",
            offset: 0,
            message: format!("negative NumOfItems {item_count_i32}"),
        });
    }
    let item_count = item_count_i32 as usize;
    let mut lines = HashMap::with_capacity(item_count.min(65_536));

    for _ in 0..item_count {
        let Some(blk_hdr) = reader.read_object_begin()? else {
            break;
        };
        if blk_hdr.is_null() {
            reader.read_object_end()?;
            continue;
        }
        if blk_hdr.class_name != "zCCSBlock" {
            reader.skip_object()?;
            continue;
        }

        let block_name = reader.read_string()?;
        let sub_count = reader.read_i32()?;
        if sub_count < 0 {
            return Err(AssetError::Malformed {
                format: "OU.BIN",
                offset: 0,
                message: format!("negative numOfBlocks {sub_count} in '{block_name}'"),
            });
        }
        for _ in 0..sub_count {
            let _sub_time = reader.read_f32()?;
        }

        let mut message = None;
        for _ in 0..sub_count {
            if let Some(line) = read_block_message(&mut reader, 1)?
                && message.is_none()
            {
                message = Some(line);
            }
        }
        reader.read_object_end()?;

        if let Some(line) = message {
            let key: CompactString = block_name.to_ascii_uppercase().into();
            lines.insert(key, line);
        }
    }

    reader.read_object_end()?;
    Ok(CutsceneLibraryAsset { lines })
}
