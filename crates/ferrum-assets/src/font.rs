//! `.FNT` bitmap font metrics and glyph UV atlas descriptor.

use bevy_asset::Asset;
use bevy_reflect::TypePath;
use compact_str::CompactString;
use glam::Vec2;

use crate::cursor::ByteCursor;
use crate::error::AssetError;

/// UV rectangle and pixel width for a single bitmap glyph.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GlyphMetrics {
    pub width: u8,
    pub uv_min: Vec2,
    pub uv_max: Vec2,
}

/// Decoded `.FNT` bitmap font asset.
#[derive(Asset, TypePath, Clone, Debug, Default)]
pub struct BitmapFontAsset {
    pub texture_name: CompactString,
    pub height: u32,
    pub glyphs: Vec<GlyphMetrics>,
}

impl BitmapFontAsset {
    /// Looks up glyph metrics for a single-byte Windows-1252 / Windows-1250 character code.
    pub fn glyph(&self, code: u8) -> Option<&GlyphMetrics> {
        self.glyphs.get(usize::from(code))
    }
}

fn read_line(cursor: &mut ByteCursor<'_>) -> Result<String, AssetError> {
    let start = cursor.pos();
    let rest = cursor.rest();
    let nl = rest.iter().position(|&b| b == b'\n');
    let line_bytes = if let Some(idx) = nl {
        let raw = cursor.read_bytes(idx + 1)?;
        let mut slice = &raw[..idx];
        if slice.ends_with(b"\r") {
            slice = &slice[..slice.len() - 1];
        }
        slice
    } else {
        if rest.is_empty() {
            return Err(AssetError::Malformed {
                format: "FNT",
                offset: start,
                message: "unexpected EOF while reading header line".into(),
            });
        }
        cursor.read_bytes(rest.len())?
    };
    Ok(String::from_utf8_lossy(line_bytes).into_owned())
}

/// Decodes a `.FNT` bitmap font binary file.
pub fn decode_fnt(bytes: &[u8]) -> Result<BitmapFontAsset, AssetError> {
    let mut cursor = ByteCursor::new(bytes);

    let version_line = read_line(&mut cursor)?;
    let version = version_line.trim();
    if version != "1" {
        return Err(AssetError::Malformed {
            format: "FNT",
            offset: 0,
            message: format!("expected version '1', got '{version}'"),
        });
    }

    let texture_name = CompactString::from(read_line(&mut cursor)?.trim());
    let height = cursor.read_u32()?;
    let glyph_count = cursor.read_u32()? as usize;

    // Each glyph requires 1 byte width + 8 bytes uv_min + 8 bytes uv_max = 17 bytes.
    let cap = cursor.guarded_capacity(glyph_count, 17)?;
    let mut glyphs = vec![GlyphMetrics::default(); cap];

    for g in &mut glyphs {
        g.width = cursor.read_u8()?;
    }
    for g in &mut glyphs {
        let u = cursor.read_f32()?;
        let v = cursor.read_f32()?;
        g.uv_min = Vec2::new(u, v);
    }
    for g in &mut glyphs {
        let u = cursor.read_f32()?;
        let v = cursor.read_f32()?;
        g.uv_max = Vec2::new(u, v);
    }

    Ok(BitmapFontAsset {
        texture_name,
        height,
        glyphs,
    })
}
