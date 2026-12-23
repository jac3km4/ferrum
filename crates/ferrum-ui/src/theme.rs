//! Authentic Gothic 1/2 UI textures and `.FNT` bitmap font atlases loaded from the VFS.

use std::collections::{HashMap, HashSet};

use bevy_asset::{Assets, Handle};
use bevy_ecs::prelude::Resource;
use bevy_image::{Image, TextureAtlasLayout};
use compact_str::CompactString;
use ferrum_assets::{decode_tex, to_bevy_image_clamped};

use crate::font::BitmapFontRegistry;

/// Game-supplied UI theme configuration (texture stems, fonts, and semantic slots).
///
/// `ferrum-ui` itself contains no game-specific texture, font, or panel identifiers.
#[derive(Resource, Clone, Debug, Default)]
pub struct UiThemeConfig {
    /// VDF texture stems eagerly decoded into [`UiThemeAssets`].
    pub textures: Vec<CompactString>,
    /// Font name used for large (`>= 24px`) headings.
    pub large_font: CompactString,
    /// Font name used for body labels.
    pub body_font: CompactString,
    /// Preferred fallback font when a requested font has no loaded atlas.
    pub fallback_font: CompactString,
    /// Texture stem for stat-bar tracks.
    pub bar_back: CompactString,
    /// Texture stem for the health bar fill.
    pub bar_health: CompactString,
    /// Texture stem for the mana bar fill.
    pub bar_mana: CompactString,
    /// Texture stem for the remaining stat bar fills.
    pub bar_misc: CompactString,
    /// Texture stem for focus health-bar tracks.
    pub focus_bar_back: CompactString,
    /// Texture stem for focus health-bar fills.
    pub focus_bar_fill: CompactString,
    /// Texture stem for the subtitle banner.
    pub subtitle_background: CompactString,
    /// Texture stem for the dialogue choice panel.
    pub dialog_background: CompactString,
    /// Fallback texture stem for modal panels without explicit `PanelContent`.
    pub panel_fallback_background: CompactString,
    /// `MENU.DAT` screen opened by the pause hotkey, if present.
    pub pause_menu_screen: CompactString,
    /// Localized fallback pause-menu entries `(id, label)` when `MENU.DAT` is unavailable.
    pub fallback_pause_menu: Vec<(CompactString, String)>,
}

/// Loaded font atlas pairing a `.FNT` bitmap font with its clamped GPU atlas texture.
#[derive(Clone, Debug)]
pub struct FontAtlasAsset {
    pub image: Handle<Image>,
    pub layout: Handle<TextureAtlasLayout>,
}

/// Bevy resource caching authentic Gothic UI texture and font-atlas handles.
#[derive(Resource, Default, Debug)]
pub struct UiThemeAssets {
    pub textures: HashMap<CompactString, Handle<Image>>,
    pub font_atlases: HashMap<CompactString, FontAtlasAsset>,
    /// Theme texture stems whose VFS lookup/decode failed once; never retried.
    missing_textures: HashSet<CompactString>,
    /// Font atlas names whose VFS lookup/decode failed once; never retried.
    missing_font_atlases: HashSet<CompactString>,
}

impl UiThemeAssets {
    /// Resolves a raw texture name (e.g. `BAR_BACK.TGA`) to its compiled `-C.TEX` VFS name.
    #[must_use]
    pub fn compiled_tex_name(raw_name: &str) -> String {
        let trimmed = raw_name.trim();
        let stem = trimmed.rsplit_once('.').map_or(trimmed, |(base, _)| base);
        let upper = stem.to_ascii_uppercase();
        if upper.ends_with("-C") {
            format!("{upper}.TEX")
        } else {
            format!("{upper}-C.TEX")
        }
    }

    /// Returns the loaded texture handle for a theme texture stem (case-insensitive).
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Handle<Image>> {
        let key: CompactString = name.to_ascii_uppercase().into();
        self.textures.get(&key)
    }

    /// Returns the loaded bitmap-font atlas for `font_name` if its texture is ready.
    #[must_use]
    pub fn font_atlas(&self, font_name: &str) -> Option<&FontAtlasAsset> {
        let key: CompactString = font_name.to_ascii_uppercase().into();
        self.font_atlases.get(&key)
    }

    /// Decodes all configured theme textures synchronously with clamped UI sampling.
    pub fn load_textures(
        &mut self,
        config: &UiThemeConfig,
        mut read_bytes: impl FnMut(&str) -> Option<Vec<u8>>,
        images: &mut Assets<Image>,
    ) -> usize {
        let mut loaded = 0usize;
        for stem in &config.textures {
            let key: CompactString = stem.clone();
            if self.textures.contains_key(&key) || self.missing_textures.contains(&key) {
                continue;
            }
            let compiled = Self::compiled_tex_name(stem);
            let Some(bytes) = read_bytes(&compiled) else {
                self.missing_textures.insert(key);
                continue;
            };
            let Ok(decoded) = decode_tex(&bytes) else {
                self.missing_textures.insert(key);
                continue;
            };
            let Ok(image) = to_bevy_image_clamped(decoded) else {
                self.missing_textures.insert(key);
                continue;
            };
            let handle = images.add(image);
            self.textures.insert(key, handle);
            loaded += 1;
        }
        loaded
    }

    /// Builds clamped `.FNT` glyph atlases for every registered bitmap font.
    pub fn sync_font_atlases(
        &mut self,
        fonts: &BitmapFontRegistry,
        mut read_bytes: impl FnMut(&str) -> Option<Vec<u8>>,
        images: &mut Assets<Image>,
        layouts: &mut Assets<TextureAtlasLayout>,
    ) -> usize {
        let mut built = 0usize;
        for (name, font) in fonts.iter() {
            let key: CompactString = name.clone();
            if self.font_atlases.contains_key(&key) || self.missing_font_atlases.contains(&key) {
                continue;
            }
            let compiled = Self::compiled_tex_name(font.texture_name.as_str());
            let Some(bytes) = read_bytes(&compiled) else {
                self.missing_font_atlases.insert(key);
                continue;
            };
            let Ok(decoded) = decode_tex(&bytes) else {
                self.missing_font_atlases.insert(key);
                continue;
            };
            let (width, height) = (decoded.width, decoded.height);
            if width == 0 || height == 0 {
                self.missing_font_atlases.insert(key);
                continue;
            }
            let Ok(image) = to_bevy_image_clamped(decoded) else {
                self.missing_font_atlases.insert(key);
                continue;
            };
            let handle = images.add(image);
            let w = width as f32;
            let h = height as f32;
            let mut layout = TextureAtlasLayout::new_empty(bevy_math::UVec2::new(width, height));
            layout.textures = font
                .glyphs
                .iter()
                .map(|glyph| {
                    let min = bevy_math::UVec2::new(
                        (glyph.uv_min.x * w).round().max(0.0) as u32,
                        (glyph.uv_min.y * h).round().max(0.0) as u32,
                    );
                    let max = bevy_math::UVec2::new(
                        (glyph.uv_max.x * w).round().clamp(min.x as f32, w) as u32,
                        (glyph.uv_max.y * h).round().clamp(min.y as f32, h) as u32,
                    );
                    bevy_math::URect { min, max }
                })
                .collect();
            let layout_handle = layouts.add(layout);
            self.font_atlases.insert(
                key,
                FontAtlasAsset {
                    image: handle,
                    layout: layout_handle,
                },
            );
            built += 1;
        }
        built
    }
}
