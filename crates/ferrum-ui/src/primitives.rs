//! Reusable authentic Gothic UI text helpers.

use ferrum_assets::BitmapFontAsset;

use crate::font::BitmapFontRegistry;
use crate::theme::{FontAtlasAsset, UiThemeAssets};

/// Resolves the preferred `.FNT` font (falling back to the configured fallback font or any
/// loaded atlas) together with its GPU glyph atlas.
#[must_use]
pub fn resolve_font_atlas<'a>(
    fonts: &'a BitmapFontRegistry,
    theme: &'a UiThemeAssets,
    preferred: &str,
    fallback: &str,
) -> Option<(&'a BitmapFontAsset, &'a FontAtlasAsset)> {
    for name in [preferred, fallback] {
        if name.is_empty() {
            continue;
        }
        if let (Some(font), Some(atlas)) = (fonts.get(name), theme.font_atlas(name)) {
            return Some((font, atlas));
        }
    }
    fonts
        .iter()
        .find_map(|(name, font)| theme.font_atlas(name.as_str()).map(|atlas| (font, atlas)))
}
