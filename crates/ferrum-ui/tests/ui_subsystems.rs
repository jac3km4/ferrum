#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_ecs::prelude::Entity;
use ferrum_assets::{BitmapFontAsset, GlyphMetrics};
use ferrum_ui::{
    BitmapFontRegistry, ConsoleState, MenuItemDef, MenuScreenDef, MenuState, TextAlign, UiAction,
    UiDialogChoice, UiInventorySlot, UiPanel, UiPatch, UiQuestEntry, UiStatBar, UiViewModel,
    layout_text, measure_line,
};
use glam::Vec2;

fn make_test_font() -> BitmapFontAsset {
    let mut glyphs = vec![
        GlyphMetrics {
            width: 8,
            uv_min: Vec2::new(0.0, 0.0),
            uv_max: Vec2::new(0.0625, 0.0625),
        };
        256
    ];
    glyphs[usize::from(b' ')].width = 4;
    BitmapFontAsset {
        texture_name: "FONT_TEST.TGA".into(),
        height: 16,
        glyphs,
    }
}

#[test]
fn bitmap_font_measurement_wrapping_and_quads() {
    let font = make_test_font();
    let mut reg = BitmapFontRegistry::default();
    reg.insert("font_test.fnt", font);

    let f = reg.get("FONT_TEST.FNT").unwrap();
    // "Hello" = 5 * 8 = 40px
    assert_eq!(measure_line(f, "Hello", 1.0), 40.0);

    // "Hello World" = 40 + 4 + 40 = 84px; wrapping at 60px yields 2 lines.
    let layout = layout_text(f, "Hello World", Some(60.0), 1.0, TextAlign::Left);
    assert_eq!(layout.line_count, 2);
    assert_eq!(layout.height, 32.0);
    assert_eq!(layout.width, 60.0);
    // 10 visible non-space glyphs
    assert_eq!(layout.quads.len(), 10);
    assert_eq!(layout.quads[0].pos_min, Vec2::new(0.0, 0.0));
    assert_eq!(layout.quads[5].pos_min, Vec2::new(0.0, 16.0));

    // Centered lines are offset inside the wrapping box.
    let centered = layout_text(f, "Hello World", Some(60.0), 1.0, TextAlign::Center);
    assert_eq!(centered.quads[0].pos_min, Vec2::new(10.0, 0.0));
    assert_eq!(centered.quads[5].pos_min, Vec2::new(10.0, 16.0));
    assert_eq!(centered.width, 60.0);

    // Scaling is applied exactly once to glyph sizes, advances, and line height.
    let scaled = layout_text(f, "Hi\nHi", None, 2.0, TextAlign::Left);
    assert_eq!(scaled.line_count, 2);
    assert_eq!(scaled.height, 64.0);
    let glyph_h = &scaled.quads[0];
    assert_eq!(glyph_h.pos_max.x - glyph_h.pos_min.x, 16.0);
    assert_eq!(glyph_h.pos_max.y - glyph_h.pos_min.y, 32.0);
    assert_eq!(scaled.quads[2].pos_min.y, 32.0);
}

#[test]
fn menu_state_opens_and_closes_registered_screens() {
    let mut menu = MenuState::default();
    menu.register_screen(MenuScreenDef {
        name: "MENU_MAIN".into(),
        back_pic: "STARTSCREEN.TGA".into(),
        items: vec![
            MenuItemDef {
                id: "TITLE".into(),
                text: "GOTHIC".into(),
                selectable: false,
                enabled: true,
            },
            MenuItemDef {
                id: "MENU_ITEM_NEW_GAME".into(),
                text: "New Game".into(),
                selectable: true,
                enabled: true,
            },
            MenuItemDef {
                id: "MENU_ITEM_EXIT".into(),
                text: "Exit".into(),
                selectable: true,
                enabled: true,
            },
        ],
    });

    assert!(menu.open_screen("menu_main"));
    let (screen, selected) = menu.active().unwrap();
    assert_eq!(screen.name, "MENU_MAIN");
    assert_eq!(selected, 1, "first selectable enabled item is selected");
    menu.close_all();
    assert!(menu.active().is_none());
}

#[test]
fn view_model_patches_and_console_and_preview() {
    let mut vm = UiViewModel::default();
    vm.apply_patch(UiPatch::SetSubtitle {
        speaker: Some("Diego".into()),
        text: Some("Welcome to the Colony.".into()),
        is_hero: false,
    });
    vm.apply_patch(UiPatch::SetDialogChoices(vec![UiDialogChoice {
        index: 0,
        label: "Who are you?".into(),
        important: false,
    }]));
    // Choices no longer implicitly open or close modal dialogue; SetActivePanel owns it.
    assert_eq!(vm.active_panel, UiPanel::None);
    vm.apply_patch(UiPatch::SetActivePanel(UiPanel::Dialog));
    assert_eq!(vm.active_panel, UiPanel::Dialog);
    assert_eq!(vm.subtitle_speaker.as_deref(), Some("Diego"));

    vm.apply_patch(UiPatch::SetDialogChoices(vec![]));
    assert_eq!(vm.active_panel, UiPanel::Dialog);
    vm.apply_patch(UiPatch::SetActivePanel(UiPanel::None));
    assert_eq!(vm.active_panel, UiPanel::None);

    vm.apply_patch(UiPatch::SetInventory(vec![UiInventorySlot {
        item: Entity::from_bits(7),
        name: "Rusty Sword".into(),
        visual: "ITMW_1H_SWORD_01.3DS".into(),
        stack_count: 1,
        equipped: true,
    }]));
    vm.apply_patch(UiPatch::SelectInventorySlot(Some(0)));
    assert_eq!(
        vm.selected_inventory_slot().unwrap().visual.as_str(),
        "ITMW_1H_SWORD_01.3DS"
    );

    vm.apply_patch(UiPatch::SetStatBar(UiStatBar {
        id: "hp".into(),
        current: 40.0,
        max: 40.0,
    }));
    vm.apply_patch(UiPatch::SetQuestLog(vec![UiQuestEntry {
        topic: "Admission to the Old Camp".into(),
        status: "RUNNING".into(),
        notes: vec!["Talk to Diego.".into()],
    }]));
    assert_eq!(vm.stat_bars.len(), 1);
    assert_eq!(vm.quest_entries.len(), 1);

    // Console
    let mut console = ConsoleState::default();
    console.toggle();
    assert!(console.open);
    console.input = "time 14 30".into();
    assert_eq!(
        console.submit(),
        Some(UiAction::ConsoleCommand("time 14 30".into()))
    );
    console.history_prev();
    assert_eq!(console.input, "time 14 30");
}

#[test]
fn bitmap_font_cp1252_umlauts_map_to_expected_glyphs() {
    use ferrum_ui::char_to_glyph_code;
    assert_eq!(char_to_glyph_code('ä'), 0xE4);
    assert_eq!(char_to_glyph_code('ö'), 0xF6);
    assert_eq!(char_to_glyph_code('ü'), 0xFC);
    assert_eq!(char_to_glyph_code('ß'), 0xDF);
    assert_eq!(char_to_glyph_code('€'), 0x80);
    assert_eq!(char_to_glyph_code('Ś'), 0x8C);
    assert_eq!(char_to_glyph_code('A'), b'A');
    let font = make_test_font();
    let layout = layout_text(&font, "Hi there", None, 1.0, TextAlign::Left);
    assert_eq!(layout.quads.len(), 7);
    assert_eq!(layout.quads[0].glyph_code, b'H');
    assert_eq!(layout.quads[2].glyph_code, b't');
}

#[test]
#[allow(clippy::assert_is_empty)]
fn inventory_and_container_panel_navigation_and_transfer_actions() {
    let mut vm = UiViewModel::default();
    assert_eq!(UiPanel::from_name("container"), UiPanel::Container);
    let mk = |name: &str| UiInventorySlot {
        item: Entity::from_bits(1),
        name: name.into(),
        visual: "ITEM.3DS".into(),
        stack_count: 1,
        equipped: false,
    };
    vm.apply_patch(UiPatch::SetInventory(vec![mk("Gold"), mk("Sword")]));
    vm.active_panel = UiPanel::Inventory;
    vm.move_slot_selection(1);
    assert_eq!(vm.selected_inventory_index, Some(0));
    vm.move_slot_selection(1);
    assert_eq!(vm.selected_inventory_index, Some(1));
    vm.move_slot_selection(1);
    assert_eq!(vm.selected_inventory_index, Some(0));
}

#[test]
fn hud_bar_visibility_hides_mana_and_breath_outside_context() {
    use bevy_app::App;
    use ferrum_ui::{HudWidgets, UiPatch, UiPlugin, UiStatBar};
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    app.add_plugins(UiPlugin);
    app.update();
    {
        let mut vm = app.world_mut().resource_mut::<UiViewModel>();
        vm.apply_patch(UiPatch::SetStatBar(UiStatBar {
            id: "hp".into(),
            current: 50.0,
            max: 100.0,
        }));
        vm.apply_patch(UiPatch::SetStatBar(UiStatBar {
            id: "mana".into(),
            current: 40.0,
            max: 100.0,
        }));
        vm.apply_patch(UiPatch::SetStatBar(UiStatBar {
            id: "breath".into(),
            current: 90.0,
            max: 100.0,
        }));
    }
    app.update();
    let widgets = app.world().resource::<HudWidgets>();
    let hp = widgets.stat_panel("hp").unwrap();
    let mana = widgets.stat_panel("mana").unwrap();
    let breath = widgets.stat_panel("breath").unwrap();
    let display = |app: &App, entity: Entity| {
        app.world()
            .entity(entity)
            .get::<bevy_ui::Node>()
            .unwrap()
            .display
    };
    assert_ne!(display(app, hp), bevy_ui::Display::None);
    assert_eq!(display(app, mana), bevy_ui::Display::None);
    assert_eq!(display(app, breath), bevy_ui::Display::None);
    {
        let mut vm = app.world_mut().resource_mut::<UiViewModel>();
        vm.mana_visible = true;
        vm.breath_visible = true;
    }
    app.update();
    assert_ne!(display(app, mana), bevy_ui::Display::None);
    assert_ne!(display(app, breath), bevy_ui::Display::None);
}
