//! `.FNT` bitmap font registry, text measurement, word wrapping, and glyph quad layout.

use std::collections::HashMap;

use bevy_ecs::prelude::Resource;
use compact_str::CompactString;
use ferrum_assets::BitmapFontAsset;
use glam::Vec2;

/// Single positioned glyph quad in UI pixel coordinates with normalized atlas UVs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphQuad {
    pub pos_min: Vec2,
    pub pos_max: Vec2,
    pub uv_min: Vec2,
    pub uv_max: Vec2,
    /// CP1252/CP1250 glyph atlas index for this quad.
    pub glyph_code: u8,
}

/// Horizontal alignment for wrapped bitmap text lines inside `max_width`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Complete laid-out text block ready for batched 2D UI rendering.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLayout {
    pub quads: Vec<GlyphQuad>,
    pub width: f32,
    pub height: f32,
    pub line_count: usize,
}

/// Registry of decoded `.FNT` bitmap fonts indexed by uppercase name.
#[derive(Resource, Clone, Debug, Default)]
pub struct BitmapFontRegistry {
    fonts: HashMap<CompactString, BitmapFontAsset>,
}

impl BitmapFontRegistry {
    /// Registers a decoded `.FNT` font under `name` (normalized to uppercase).
    pub fn insert(&mut self, name: impl AsRef<str>, font: BitmapFontAsset) {
        let key: CompactString = name.as_ref().to_ascii_uppercase().into();
        self.fonts.insert(key, font);
    }

    /// Looks up a font by case-insensitive name.
    pub fn get(&self, name: &str) -> Option<&BitmapFontAsset> {
        let key: CompactString = name.to_ascii_uppercase().into();
        self.fonts.get(&key)
    }

    /// Number of registered bitmap fonts.
    pub fn len(&self) -> usize {
        self.fonts.len()
    }

    /// Returns `true` if no fonts are loaded.
    pub fn is_empty(&self) -> bool {
        self.fonts.is_empty()
    }

    /// Iterates over all registered fonts as `(UPPERCASE_NAME, font)` pairs.
    pub fn iter(&self) -> impl Iterator<Item = (CompactString, &BitmapFontAsset)> {
        self.fonts.iter().map(|(name, font)| (name.clone(), font))
    }
}

/// Maps a Unicode scalar to its CP1252/CP1250 glyph atlas byte index.
///
/// CP1250-specific Latin letters use their true CP1250 byte positions instead of colliding
/// with CP1252 typography punctuation (`0x84..0x9F`).
#[inline]
#[allow(clippy::match_same_arms)]
pub fn char_to_glyph_code(ch: char) -> u8 {
    let cp = ch as u32;
    if cp <= 0x7F || (0xA0..=0xFF).contains(&cp) {
        return cp as u8;
    }
    match ch {
        // Windows-1252 C1-range typography punctuation.
        '\u{20AC}' => 0x80, // €
        '\u{201A}' => 0x82, // ‚
        '\u{0192}' => 0x83, // ƒ
        '\u{201E}' => 0x84, // „
        '\u{2026}' => 0x85, // …
        '\u{2020}' => 0x86, // †
        '\u{2021}' => 0x87, // ‡
        '\u{02C6}' => 0x88, // ˆ
        '\u{2030}' => 0x89, // ‰
        '\u{0160}' => 0x8A, // Š
        '\u{2039}' => 0x8B, // ‹
        '\u{0152}' => 0x8C, // Œ
        '\u{017D}' => 0x8E, // Ž
        '\u{2018}' => 0x91, // ‘
        '\u{2019}' => 0x92, // ’
        '\u{201C}' => 0x93, // “
        '\u{201D}' => 0x94, // ”
        '\u{2022}' => 0x95, // •
        '\u{2013}' => 0x96, // –
        '\u{2014}' => 0x97, // —
        '\u{02DC}' => 0x98, // ˜
        '\u{2122}' => 0x99, // ™
        '\u{0161}' => 0x9A, // š
        '\u{203A}' => 0x9B, // ›
        '\u{0153}' => 0x9C, // œ
        '\u{017E}' => 0x9E, // ž
        '\u{0178}' => 0x9F, // Ÿ
        // Windows-1250 Slavic/Central-European Latin letters.
        '\u{0104}' => 0xA5, // Ą
        '\u{0105}' => 0xB9, // ą
        '\u{0106}' => 0xC6, // Ć
        '\u{0107}' => 0xE6, // ć
        '\u{010C}' => 0xC8, // Č
        '\u{010D}' => 0xE8, // č
        '\u{010E}' => 0xCF, // Ď
        '\u{010F}' => 0xEF, // ď
        '\u{0110}' => 0xD0, // Đ
        '\u{0111}' => 0xF0, // đ
        '\u{0118}' => 0xCA, // Ę
        '\u{0119}' => 0xEA, // ę
        '\u{011A}' => 0xCC, // Ě
        '\u{011B}' => 0xEC, // ě
        '\u{0139}' => 0xC5, // Ĺ
        '\u{013A}' => 0xE5, // ĺ
        '\u{013D}' => 0xBC, // Ľ
        '\u{013E}' => 0xBE, // ľ
        '\u{0141}' => 0xA3, // Ł
        '\u{0142}' => 0xB3, // ł
        '\u{0143}' => 0xD1, // Ń
        '\u{0144}' => 0xF1, // ń
        '\u{0147}' => 0xD2, // Ň
        '\u{0148}' => 0xF2, // ň
        '\u{0150}' => 0xD5, // Ő
        '\u{0151}' => 0xF5, // ő
        '\u{0154}' => 0xC0, // Ŕ
        '\u{0155}' => 0xE0, // ŕ
        '\u{0158}' => 0xD8, // Ř
        '\u{0159}' => 0xF8, // ř
        '\u{015A}' => 0x8C, // Ś
        '\u{015B}' => 0x9C, // ś
        '\u{015E}' => 0xAA, // Ş
        '\u{015F}' => 0xBA, // ş
        '\u{0162}' => 0xDE, // Ţ
        '\u{0163}' => 0xFE, // ţ
        '\u{0164}' => 0x8D, // Ť
        '\u{0165}' => 0x9D, // ť
        '\u{016E}' => 0xD9, // Ů
        '\u{016F}' => 0xF9, // ů
        '\u{0170}' => 0xDB, // Ű
        '\u{0171}' => 0xFB, // ű
        '\u{0179}' => 0x8F, // Ź
        '\u{017A}' => 0x9F, // ź
        '\u{017B}' => 0xAF, // Ż
        '\u{017C}' => 0xBF, // ż
        _ => b'?',
    }
}

/// Measures the pixel advance width of a single line of text at `scale`.
pub fn measure_line(font: &BitmapFontAsset, text: &str, scale: f32) -> f32 {
    let mut width = 0.0f32;
    for ch in text.chars() {
        let code = char_to_glyph_code(ch);
        let w = font.glyph(code).map_or(0, |g| g.width);
        width += f32::from(w) * scale;
    }
    width
}

/// Lays out `text` into positioned [`GlyphQuad`]s with optional word wrapping at `max_width`
/// and horizontal line alignment within the wrapping box.
pub fn layout_text(
    font: &BitmapFontAsset,
    text: &str,
    max_width: Option<f32>,
    scale: f32,
    align: TextAlign,
) -> TextLayout {
    let line_height = (font.height as f32) * scale;
    let space_w = font.glyph(b' ').map_or(4.0, |g| f32::from(g.width)) * scale;

    // Split into wrapped visual lines.
    let mut lines: Vec<String> = Vec::new();
    for raw_line in text.split('\n') {
        if let Some(limit) = max_width {
            let mut current = String::new();
            let mut current_w = 0.0f32;
            for word in raw_line.split_whitespace() {
                let word_w = measure_line(font, word, scale);
                if !current.is_empty() && current_w + space_w + word_w > limit {
                    lines.push(current);
                    current = String::new();
                    word.clone_into(&mut current);
                    current_w = word_w;
                } else {
                    if !current.is_empty() {
                        current.push(' ');
                        current_w += space_w;
                    }
                    current.push_str(word);
                    current_w += word_w;
                }
            }
            lines.push(current);
        } else {
            lines.push(raw_line.to_owned());
        }
    }

    let mut quads = Vec::with_capacity(text.len());
    let mut max_line_w = 0.0f32;
    let mut cursor_y = 0.0f32;
    let box_width = max_width.unwrap_or_else(|| {
        lines
            .iter()
            .map(|line| measure_line(font, line, scale))
            .fold(0.0f32, f32::max)
    });

    for line in &lines {
        let line_w = measure_line(font, line, scale);
        max_line_w = max_line_w.max(line_w);
        let mut cursor_x = match align {
            TextAlign::Left => 0.0,
            TextAlign::Center => ((box_width - line_w) * 0.5).max(0.0),
            TextAlign::Right => (box_width - line_w).max(0.0),
        };
        for ch in line.chars() {
            let code = char_to_glyph_code(ch);
            if let Some(glyph) = font.glyph(code) {
                let gw = f32::from(glyph.width) * scale;
                if gw > 0.0 && ch != ' ' {
                    quads.push(GlyphQuad {
                        pos_min: Vec2::new(cursor_x, cursor_y),
                        pos_max: Vec2::new(cursor_x + gw, cursor_y + line_height),
                        uv_min: glyph.uv_min,
                        uv_max: glyph.uv_max,
                        glyph_code: code,
                    });
                }
                cursor_x += gw;
            }
        }
        cursor_y += line_height;
    }

    TextLayout {
        quads,
        width: box_width.max(max_line_w),
        height: cursor_y,
        line_count: lines.len(),
    }
}
