//! Declarative UI subsystem: bitmap fonts, `MENU.DAT` driver, view-model, and developer console.

pub mod console;
pub mod font;
pub mod menu;
pub mod model;
pub mod primitives;
pub mod render;
pub mod theme;

use bevy_app::{App, Plugin, Startup, Update};
use bevy_ecs::schedule::IntoScheduleConfigs;
use ferrum_core::VisualSet;

pub use console::ConsoleState;
pub use font::{
    BitmapFontRegistry, GlyphQuad, TextAlign, TextLayout, char_to_glyph_code, layout_text,
    measure_line,
};
pub use menu::{MenuItemDef, MenuScreenDef, MenuState};
pub use model::{
    PanelContent, PanelRow, PanelRowStyle, UiAction, UiActionQueue, UiDialogChoice, UiFocusPrompt,
    UiInventorySlot, UiMenuItem, UiPanel, UiPatch, UiQuestEntry, UiStatBar, UiViewModel,
};
pub use primitives::resolve_font_atlas;
pub use render::{
    HudRoot, HudRuntime, HudTextColor, HudTextFont, HudWidgets, handle_console_input,
    handle_dialog_input, handle_inventory_input, handle_menu_input, handle_panel_hotkeys,
    setup_hud, sync_bitmap_hud_text, sync_hud,
};
pub use theme::{FontAtlasAsset, UiThemeAssets, UiThemeConfig};

/// Registers UI view-model resources, menu driver, bitmap font registry, HUD renderer, and preview rotation.
#[derive(Debug, Default, Clone, Copy)]
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<UiViewModel>()
            .init_resource::<UiActionQueue>()
            .init_resource::<BitmapFontRegistry>()
            .init_resource::<MenuState>()
            .init_resource::<ConsoleState>()
            .init_resource::<HudWidgets>()
            .init_resource::<HudRuntime>()
            .init_resource::<UiThemeConfig>()
            .init_resource::<UiThemeAssets>()
            .add_systems(Startup, setup_hud)
            .add_systems(
                Update,
                (
                    handle_dialog_input,
                    handle_panel_hotkeys,
                    handle_menu_input,
                    handle_inventory_input,
                    handle_console_input,
                    sync_hud,
                    sync_bitmap_hud_text,
                )
                    .chain()
                    .in_set(VisualSet::Ui),
            );
    }
}
