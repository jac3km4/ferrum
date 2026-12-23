use super::{
    BitmapFontRegistry, CompactString, HudRuntime, ScriptEvent, ScriptEventQueue, UiAction,
    UiPanel, UiThemeAssets, UiThemeConfig, UiViewModel, VfsRegistry,
};
use bevy::prelude::*;

/// True while Luau lockpicking owns A/D/W/Esc input.
#[derive(Resource, Default, Debug)]
pub(super) struct LockpickActive(pub(crate) bool);

/// Tracks the last UI projection published to gameplay scripts to avoid duplicate events.
#[derive(Resource, Default, Debug)]
pub(super) struct UiProjectionTracker {
    initialized: bool,
    panel: UiPanel,
    inventory_selection: Option<usize>,
    container_selection: Option<usize>,
    menu_selection: Option<usize>,
}

/// Publishes panel-open and selection-cursor changes as UI events for Luau policy.
pub(super) fn sync_ui_projection_events(
    mut ui_vm: ResMut<UiViewModel>,
    hud: Option<Res<HudRuntime>>,
    mut tracker: ResMut<UiProjectionTracker>,
    mut events: ResMut<ScriptEventQueue>,
) {
    if ui_vm.selected_inventory_index.is_none()
        && !ui_vm.inventory_slots.is_empty()
        && matches!(
            ui_vm.active_panel,
            UiPanel::Inventory | UiPanel::Container | UiPanel::Trade
        )
    {
        ui_vm.selected_inventory_index = Some(0);
    }
    if ui_vm.active_panel == UiPanel::Container
        && ui_vm.selected_container_index.is_none()
        && !ui_vm.trade_offer_slots.is_empty()
    {
        ui_vm.selected_container_index = Some(0);
    }

    let menu_selection = hud.as_deref().map(|runtime| runtime.selected_menu);
    if !tracker.initialized || tracker.panel != ui_vm.active_panel {
        tracker.panel = ui_vm.active_panel;
        events.push(ScriptEvent::Ui(UiAction::PanelChanged(ui_vm.active_panel)));
    }
    if tracker.inventory_selection != ui_vm.selected_inventory_index {
        tracker.inventory_selection = ui_vm.selected_inventory_index;
        events.push(ScriptEvent::Ui(UiAction::SelectionChanged {
            panel: UiPanel::Inventory,
            index: ui_vm.selected_inventory_index,
        }));
    }
    if tracker.container_selection != ui_vm.selected_container_index {
        tracker.container_selection = ui_vm.selected_container_index;
        events.push(ScriptEvent::Ui(UiAction::SelectionChanged {
            panel: UiPanel::Container,
            index: ui_vm.selected_container_index,
        }));
    }
    if tracker.menu_selection != menu_selection {
        tracker.menu_selection = menu_selection;
        events.push(ScriptEvent::Ui(UiAction::SelectionChanged {
            panel: UiPanel::Menu,
            index: menu_selection,
        }));
    }
    tracker.initialized = true;
}

/// Gothic 1/2 theme configuration: textures, fonts, semantic slots, and menu fallback.
pub(super) fn game_ui_theme_config() -> UiThemeConfig {
    let mut config = UiThemeConfig {
        textures: [
            "BAR_BACK",
            "BAR_HEALTH",
            "BAR_MANA",
            "BAR_MISC",
            "DLG_AMBIENT",
            "DLG_CHOICE",
            "INV_BACK",
            "STATUS_BACK",
            "LOG_PAPER",
            "MENU_INGAME",
        ]
        .into_iter()
        .map(CompactString::from)
        .collect(),
        large_font: CompactString::new("FONT_OLD_20_WHITE.FNT"),
        body_font: CompactString::new("FONT_OLD_10_WHITE.FNT"),
        fallback_font: CompactString::new("FONT_OLD_10_WHITE.FNT"),
        bar_back: CompactString::new("BAR_BACK"),
        bar_health: CompactString::new("BAR_HEALTH"),
        bar_mana: CompactString::new("BAR_MANA"),
        bar_misc: CompactString::new("BAR_MISC"),
        focus_bar_back: CompactString::new("BAR_BACK"),
        focus_bar_fill: CompactString::new("BAR_HEALTH"),
        subtitle_background: CompactString::new("DLG_AMBIENT"),
        dialog_background: CompactString::new("DLG_CHOICE"),
        panel_fallback_background: CompactString::new("INV_BACK"),
        pause_menu_screen: CompactString::new("MENU_INGAME"),
        fallback_pause_menu: Vec::new(),
    };
    config.fallback_pause_menu = vec![
        (CompactString::new("MENU_ITEM_RESUME"), "Resume".to_string()),
        (
            CompactString::new("MENU_ITEM_OPTIONS"),
            "Options".to_string(),
        ),
        (CompactString::new("MENU_ITEM_EXIT"), "Exit".to_string()),
    ];
    config
}

/// Loads configured theme textures and `.FNT` glyph atlases from the VFS.
pub(super) fn sync_ui_theme_assets_system(
    vfs: Option<Res<VfsRegistry>>,
    fonts: Option<Res<BitmapFontRegistry>>,
    config: Option<Res<UiThemeConfig>>,
    mut theme: Option<ResMut<UiThemeAssets>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut layouts: Option<ResMut<Assets<TextureAtlasLayout>>>,
) {
    let (Some(vfs), Some(theme), Some(images)) =
        (vfs.as_deref(), theme.as_deref_mut(), images.as_deref_mut())
    else {
        return;
    };
    let Some(layouts) = layouts.as_deref_mut() else {
        return;
    };
    let default_config = UiThemeConfig::default();
    let config = config.as_deref().unwrap_or(&default_config);
    let mut read_bytes = |name: &str| vfs.read_by_basename(name).ok();
    theme.load_textures(config, &mut read_bytes, images);
    if let Some(fonts) = fonts {
        theme.sync_font_atlases(&fonts, &mut read_bytes, images, layouts);
    }
}

/// Parses real `MENU.DAT` from the VFS into [`ferrum_ui::MenuState`] on startup.
pub(super) fn load_menu_state(
    vfs: Res<VfsRegistry>,
    menu_state: Option<ResMut<ferrum_ui::MenuState>>,
) {
    let Some(mut menu_state) = menu_state else {
        return;
    };
    if let Ok(bytes) = vfs.read_by_basename("MENU.DAT") {
        match ferrum_scripting::load_menu_dat(&bytes) {
            Ok(screens) => {
                let count = menu_state.load_screens(screens);
                info!("Loaded {count} MENU.DAT screens");
            }
            Err(err) => warn!("MENU.DAT load failed: {err}"),
        }
    }
}
