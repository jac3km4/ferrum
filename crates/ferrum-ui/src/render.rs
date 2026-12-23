//! Bevy UI HUD renderer projecting [`UiViewModel`] into focus prompts, subtitles,
//! dialogue choices, stat bars, and toast notifications.

use std::default::Default;

use bevy_asset::Handle;
use bevy_color::Color;
use bevy_ecs::hierarchy::ChildOf;
use bevy_ecs::prelude::*;
use compact_str::CompactString;
use std::collections::HashMap;

use bevy_image::{Image, TextureAtlas};
use bevy_input::ButtonInput;
use bevy_input::keyboard::KeyCode;
use bevy_input::mouse::MouseButton;
use bevy_text::{Justify, TextColor, TextFont, TextLayout as BevyTextLayout};
use bevy_time::Time;
use bevy_ui::widget::{ImageNode, NodeImageMode, Text};
use bevy_ui::{
    AlignItems, BackgroundColor, ComputedNode, Display, FlexDirection, JustifyContent, Node,
    PositionType, UiRect, Val, ZIndex,
};

use crate::console::ConsoleState;
use crate::font::{BitmapFontRegistry, TextAlign, layout_text};
use crate::model::{PanelContent, PanelRowStyle, UiAction, UiActionQueue, UiPanel, UiViewModel};
use crate::primitives::resolve_font_atlas;
use crate::theme::{UiThemeAssets, UiThemeConfig};

const COLOR_PANEL: Color = Color::srgba(0.04, 0.04, 0.05, 0.78);
const COLOR_TRACK: Color = Color::srgba(0.16, 0.16, 0.18, 0.95);
const COLOR_HP: Color = Color::srgba(0.78, 0.16, 0.14, 1.0);
const COLOR_MANA: Color = Color::srgba(0.16, 0.38, 0.82, 1.0);
const COLOR_TEXT: Color = Color::srgba(0.93, 0.91, 0.84, 1.0);
const COLOR_DIM: Color = Color::srgba(0.68, 0.66, 0.60, 1.0);
const COLOR_SELECTED: Color = Color::srgba(1.0, 0.82, 0.32, 1.0);
const COLOR_IMPORTANT: Color = Color::srgba(1.0, 0.93, 0.65, 1.0);

const MAX_DIALOG_ROWS: usize = 9;
const MAX_PANEL_ROWS: usize = 14;
const MAX_TOAST_ROWS: usize = 8;
const TOAST_LIFETIME_SECS: f32 = 4.5;

/// Marker for the root full-screen HUD node.
#[derive(Component, Debug)]
pub struct HudRoot;

/// Intended text color for a HUD label, preserved even while the fallback `Text` is hidden
/// behind authentic bitmap glyph sprites (whose own color lives on the glyph `ImageNode`s).
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct HudTextColor(pub Color);

/// Requests authentic `.FNT` bitmap glyph rendering for a HUD text label.
#[derive(Component, Clone, Debug)]
pub struct HudTextFont {
    pub font_name: CompactString,
    pub pixel_height: f32,
    pub align: TextAlign,
}

impl HudTextFont {
    fn for_pixel_size(size: f32, align: TextAlign, config: &UiThemeConfig) -> Self {
        let font_name = if size >= 24.0 {
            config.large_font.clone()
        } else {
            config.body_font.clone()
        };
        Self {
            font_name,
            pixel_height: size,
            align,
        }
    }
}

#[derive(Clone, Debug)]
struct StatRowWidgets {
    panel: Option<Entity>,
    value: Option<Entity>,
    track: Entity,
    fill: Option<Entity>,
    id: &'static str,
}

/// Handles to spawned HUD widget entities, filled during `setup_hud`.
#[derive(Resource, Debug, Default)]
pub struct HudWidgets {
    pub root: Option<Entity>,
    focus_panel: Option<Entity>,
    focus_label: Option<Entity>,
    focus_hint: Option<Entity>,
    focus_hp_track: Option<Entity>,
    focus_hp_fill: Option<Entity>,
    subtitle_panel: Option<Entity>,
    subtitle_speaker: Option<Entity>,
    subtitle_text: Option<Entity>,
    dialog_panel: Option<Entity>,
    dialog_rows: Vec<Entity>,
    stat_rows: Vec<StatRowWidgets>,
    toast_rows: Vec<Entity>,
    panel_overlay: Option<Entity>,
    panel_title: Option<Entity>,
    panel_rows: Vec<Entity>,
    console_panel: Option<Entity>,
    console_text: Option<Entity>,
}

impl HudWidgets {
    /// Returns the stat-bar row entity for `id` (used by headless UI tests).
    #[must_use]
    pub fn stat_panel(&self, id: &str) -> Option<Entity> {
        self.stat_rows
            .iter()
            .find(|row| row.id == id)
            .and_then(|row| row.panel)
    }
}

/// Mutable selection and toast-fade state owned by the HUD systems.
#[derive(Resource, Debug, Default)]
pub struct HudRuntime {
    pub selected_choice: usize,
    pub selected_menu: usize,
    last_toasts: Vec<String>,
    toast_expiry: Vec<(String, f32)>,
}

fn spawn_text(
    commands: &mut Commands,
    parent: Entity,
    size: f32,
    color: Color,
    align: TextAlign,
    config: &UiThemeConfig,
) -> Entity {
    let justify = match align {
        TextAlign::Left => Justify::Left,
        TextAlign::Center => Justify::Center,
        TextAlign::Right => Justify::Right,
    };
    commands
        .spawn((
            Text::new(""),
            TextFont::from_font_size(size),
            TextColor(color),
            HudTextColor(color),
            BevyTextLayout::justify(justify),
            HudTextFont::for_pixel_size(size, align, config),
            Node {
                max_width: Val::Percent(100.0),
                ..Default::default()
            },
            ChildOf(parent),
        ))
        .id()
}

/// Startup system spawning the full-screen HUD hierarchy once.
pub fn setup_hud(
    mut commands: Commands,
    mut widgets: ResMut<HudWidgets>,
    config: Option<Res<UiThemeConfig>>,
) {
    if widgets.root.is_some() {
        return;
    }
    let default_config = UiThemeConfig::default();
    let config = config.as_deref().unwrap_or(&default_config);
    let root = commands
        .spawn((
            HudRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..Default::default()
            },
        ))
        .id();
    widgets.root = Some(root);

    // Top-center focus prompt with optional target health bar.
    let focus_panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(18.0),
                left: Val::Percent(31.0),
                width: Val::Percent(38.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                padding: UiRect::all(Val::Px(10.0)),
                row_gap: Val::Px(4.0),
                ..Default::default()
            },
            ZIndex(5),
            ChildOf(root),
        ))
        .id();
    let focus_label = spawn_text(
        &mut commands,
        focus_panel,
        24.0,
        COLOR_TEXT,
        TextAlign::Center,
        config,
    );
    let focus_hint = spawn_text(
        &mut commands,
        focus_panel,
        17.0,
        COLOR_SELECTED,
        TextAlign::Center,
        config,
    );
    let focus_hp_track = commands
        .spawn((
            Node {
                width: Val::Percent(86.0),
                height: Val::Px(9.0),
                ..Default::default()
            },
            ImageNode::default(),
            BackgroundColor(COLOR_TRACK),
            ChildOf(focus_panel),
        ))
        .id();
    let focus_hp_fill = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..Default::default()
            },
            ImageNode::default(),
            BackgroundColor(COLOR_HP),
            ChildOf(focus_hp_track),
        ))
        .id();

    // Top-center dialogue subtitle banner (Gothic 1 places spoken lines above the scene).
    let subtitle_panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(4.0),
                left: Val::Percent(20.0),
                width: Val::Percent(60.0),
                padding: UiRect::all(Val::Px(12.0)),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..Default::default()
            },
            ImageNode::default().with_mode(NodeImageMode::Stretch),
            BackgroundColor(COLOR_PANEL),
            ZIndex(15),
            ChildOf(root),
        ))
        .id();
    let subtitle_speaker = spawn_text(
        &mut commands,
        subtitle_panel,
        20.0,
        COLOR_TEXT,
        TextAlign::Center,
        config,
    );
    let subtitle_text = spawn_text(
        &mut commands,
        subtitle_panel,
        21.0,
        COLOR_IMPORTANT,
        TextAlign::Center,
        config,
    );

    // Bottom-center dialogue choice list, stacked beneath the subtitle.
    let dialog_panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Percent(5.0),
                left: Val::Percent(26.0),
                width: Val::Percent(48.0),
                max_height: Val::Percent(55.0),
                overflow: bevy_ui::Overflow::clip(),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::FlexStart,
                padding: UiRect::all(Val::Px(12.0)),
                row_gap: Val::Px(4.0),
                ..Default::default()
            },
            ImageNode::default().with_mode(NodeImageMode::Stretch),
            BackgroundColor(COLOR_PANEL),
            ZIndex(20),
            ChildOf(root),
        ))
        .id();
    let mut dialog_rows = Vec::with_capacity(MAX_DIALOG_ROWS);
    for _ in 0..MAX_DIALOG_ROWS {
        dialog_rows.push(spawn_text(
            &mut commands,
            dialog_panel,
            20.0,
            COLOR_TEXT,
            TextAlign::Left,
            config,
        ));
    }

    // Bottom-left hero stat bars (HP + Mana).
    let stats_panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(2.0),
                bottom: Val::Percent(3.0),
                width: Val::Percent(20.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                padding: UiRect::all(Val::Px(8.0)),
                ..Default::default()
            },
            BackgroundColor(COLOR_PANEL),
            ChildOf(root),
        ))
        .id();
    let mut stat_rows = Vec::new();
    for (id, label_text) in [("hp", "HP"), ("mana", "MANA"), ("breath", "BREATH")] {
        let row = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(2.0),
                    ..Default::default()
                },
                ChildOf(stats_panel),
            ))
            .id();
        let header = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::SpaceBetween,
                    ..Default::default()
                },
                ChildOf(row),
            ))
            .id();
        commands.spawn((
            Text::new(label_text),
            TextFont::from_font_size(15.0),
            TextColor(COLOR_DIM),
            HudTextColor(COLOR_DIM),
            HudTextFont::for_pixel_size(15.0, TextAlign::Left, config),
            ChildOf(header),
        ));
        let value = spawn_text(
            &mut commands,
            header,
            15.0,
            COLOR_TEXT,
            TextAlign::Left,
            config,
        );
        let track = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(8.0),
                    ..Default::default()
                },
                ImageNode::default(),
                BackgroundColor(COLOR_TRACK),
                ChildOf(row),
            ))
            .id();
        let fill = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..Default::default()
                },
                ImageNode::default(),
                BackgroundColor(if id == "hp" {
                    COLOR_HP
                } else if id == "mana" {
                    COLOR_MANA
                } else {
                    COLOR_DIM
                }),
                ChildOf(track),
            ))
            .id();
        stat_rows.push(StatRowWidgets {
            panel: Some(row),
            value: Some(value),
            track,
            fill: Some(fill),
            id,
        });
    }

    // Top-left toast feed.
    let toast_panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(25.0),
                top: Val::Percent(11.0),
                width: Val::Percent(50.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(3.0),
                ..Default::default()
            },
            ZIndex(12),
            ChildOf(root),
        ))
        .id();
    let mut toast_rows = Vec::with_capacity(MAX_TOAST_ROWS);
    for _ in 0..MAX_TOAST_ROWS {
        toast_rows.push(spawn_text(
            &mut commands,
            toast_panel,
            16.0,
            COLOR_TEXT,
            TextAlign::Center,
            config,
        ));
    }

    // Modal inventory/container/character/quest/menu overlay panel.
    let panel_overlay = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(14.0),
                top: Val::Percent(12.0),
                width: Val::Percent(72.0),
                height: Val::Percent(74.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::all(Val::Px(18.0)),
                row_gap: Val::Px(5.0),
                display: Display::None,
                ..Default::default()
            },
            ImageNode::default().with_mode(NodeImageMode::Stretch),
            BackgroundColor(COLOR_PANEL),
            ZIndex(30),
            ChildOf(root),
        ))
        .id();
    let panel_title = spawn_text(
        &mut commands,
        panel_overlay,
        26.0,
        COLOR_SELECTED,
        TextAlign::Center,
        config,
    );
    let mut panel_rows = Vec::with_capacity(MAX_PANEL_ROWS);
    for _ in 0..MAX_PANEL_ROWS {
        panel_rows.push(spawn_text(
            &mut commands,
            panel_overlay,
            19.0,
            COLOR_TEXT,
            TextAlign::Left,
            config,
        ));
    }

    // Developer console overlay.
    let console_panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(4.0),
                bottom: Val::Percent(4.0),
                width: Val::Percent(92.0),
                min_height: Val::Percent(22.0),
                padding: UiRect::all(Val::Px(10.0)),
                flex_direction: FlexDirection::Column,
                display: Display::None,
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.82)),
            ZIndex(40),
            ChildOf(root),
        ))
        .id();
    let console_text = spawn_text(
        &mut commands,
        console_panel,
        16.0,
        COLOR_TEXT,
        TextAlign::Left,
        config,
    );

    *widgets = HudWidgets {
        root: Some(root),
        focus_panel: Some(focus_panel),
        focus_label: Some(focus_label),
        focus_hint: Some(focus_hint),
        focus_hp_track: Some(focus_hp_track),
        focus_hp_fill: Some(focus_hp_fill),
        subtitle_panel: Some(subtitle_panel),
        subtitle_speaker: Some(subtitle_speaker),
        subtitle_text: Some(subtitle_text),
        dialog_panel: Some(dialog_panel),
        dialog_rows,
        stat_rows,
        toast_rows,
        panel_overlay: Some(panel_overlay),
        panel_title: Some(panel_title),
        panel_rows,
        console_panel: Some(console_panel),
        console_text: Some(console_text),
    };
}

fn set_display(nodes: &mut Query<&mut Node>, entity: Option<Entity>, show: bool) {
    if let Some(entity) = entity
        && let Ok(mut node) = nodes.get_mut(entity)
    {
        let display = if show { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
}

fn set_text(texts: &mut Query<&mut Text>, entity: Option<Entity>, value: &str) {
    if let Some(entity) = entity
        && let Ok(mut text) = texts.get_mut(entity)
        && text.0.as_str() != value
    {
        text.0.clear();
        text.0.push_str(value);
    }
}

fn set_text_color(
    colors: &mut Query<&mut TextColor>,
    hud_colors: &mut Query<&mut HudTextColor>,
    entity: Option<Entity>,
    color: Color,
) {
    if let Some(entity) = entity {
        if let Ok(mut hud_color) = hud_colors.get_mut(entity)
            && hud_color.0 != color
        {
            hud_color.0 = color;
        }
        if let Ok(mut text_color) = colors.get_mut(entity)
            && text_color.0 != color
        {
            text_color.0 = color;
        }
    }
}

fn set_fill_width(nodes: &mut Query<&mut Node>, entity: Option<Entity>, fraction: f32) {
    if let Some(entity) = entity
        && let Ok(mut node) = nodes.get_mut(entity)
    {
        let width = Val::Percent(fraction.clamp(0.0, 1.0) * 100.0);
        if node.width != width {
            node.width = width;
        }
    }
}

/// Synchronizes the declarative [`UiViewModel`] into HUD widget text, layout, and colors.
#[allow(clippy::too_many_arguments)]
pub fn sync_hud(
    vm: Res<UiViewModel>,
    widgets: Res<HudWidgets>,
    mut runtime: ResMut<HudRuntime>,
    time: Option<Res<Time>>,
    theme: Option<Res<UiThemeAssets>>,
    config: Option<Res<UiThemeConfig>>,
    console: Option<Res<ConsoleState>>,
    mut nodes: Query<&mut Node>,
    mut texts: Query<&mut Text>,
    mut colors: Query<&mut TextColor>,
    mut hud_colors: Query<&mut HudTextColor>,
    mut images: Query<&mut ImageNode>,
) {
    let now = time.as_ref().map_or(0.0, |time| time.elapsed_secs());
    let default_config = UiThemeConfig::default();
    let config = config.as_deref().unwrap_or(&default_config);
    let dirty = vm.is_changed()
        || runtime.is_changed()
        || console
            .as_ref()
            .is_some_and(bevy_ecs::change_detection::DetectChanges::is_changed)
        || theme
            .as_ref()
            .is_some_and(bevy_ecs::change_detection::DetectChanges::is_changed)
        || !runtime.toast_expiry.is_empty();
    if !dirty {
        return;
    }

    // Focus nameplate + optional target HP bar. Hidden during modal UI so it never
    // overlaps parchment panels or dialogue.
    if let Some(prompt) = &vm.focus_prompt
        && vm.active_panel == UiPanel::None
    {
        set_display(&mut nodes, widgets.focus_panel, true);
        set_text(&mut texts, widgets.focus_label, prompt.label.as_str());
        let show_hint = vm.show_action_hints && prompt.action_hint.is_some();
        set_display(&mut nodes, widgets.focus_hint, show_hint);
        if show_hint && let Some(hint) = &prompt.action_hint {
            set_text(&mut texts, widgets.focus_hint, hint.as_str());
        }
        set_display(
            &mut nodes,
            widgets.focus_hp_track,
            prompt.hp_fraction.is_some(),
        );
        set_fill_width(
            &mut nodes,
            widgets.focus_hp_fill,
            prompt.hp_fraction.unwrap_or(0.0),
        );
        if let Some(theme) = theme.as_deref() {
            if let Some(back) = theme.get(config.focus_bar_back.as_str())
                && let Some(track) = widgets.focus_hp_track
            {
                set_image(&mut images, track, back);
            }
            if let Some(fill) = theme.get(config.focus_bar_fill.as_str())
                && let Some(fill_entity) = widgets.focus_hp_fill
            {
                set_image(&mut images, fill_entity, fill);
            }
        }
    } else {
        set_display(&mut nodes, widgets.focus_panel, false);
    }

    // Dialogue subtitles: speaker line white, NPC speech gold, Hero speech white.
    if let Some(text) = &vm.subtitle_text {
        set_display(&mut nodes, widgets.subtitle_panel, true);
        if let Some(theme) = theme.as_deref()
            && let Some(back) = theme.get(config.subtitle_background.as_str())
            && let Some(panel) = widgets.subtitle_panel
        {
            set_image(&mut images, panel, back);
        }
        let speaker = vm.subtitle_speaker.as_deref().unwrap_or_default();
        set_display(&mut nodes, widgets.subtitle_speaker, !speaker.is_empty());
        set_text(&mut texts, widgets.subtitle_speaker, speaker);
        set_text(&mut texts, widgets.subtitle_text, text.as_str());
        set_text_color(
            &mut colors,
            &mut hud_colors,
            widgets.subtitle_text,
            if vm.subtitle_is_hero {
                COLOR_TEXT
            } else {
                COLOR_IMPORTANT
            },
        );
    } else {
        set_display(&mut nodes, widgets.subtitle_panel, false);
        set_display(&mut nodes, widgets.subtitle_speaker, false);
    }

    // Dialogue choices + keyboard selection highlight (no > / 1. prefixes).
    let show_dialog = vm.active_panel == UiPanel::Dialog && !vm.dialog_choices.is_empty();
    set_display(&mut nodes, widgets.dialog_panel, show_dialog);
    if show_dialog {
        if let Some(theme) = theme.as_deref()
            && let Some(back) = theme.get(config.dialog_background.as_str())
            && let Some(panel) = widgets.dialog_panel
        {
            set_image(&mut images, panel, back);
        }
        if runtime.selected_choice >= vm.dialog_choices.len() && runtime.selected_choice != 0 {
            runtime.selected_choice = 0;
        }
        let selected = runtime.selected_choice;
        let len = vm.dialog_choices.len();
        let window_start = selected
            .saturating_sub(MAX_DIALOG_ROWS / 2)
            .min(len.saturating_sub(MAX_DIALOG_ROWS));
        for (slot, &row) in widgets.dialog_rows.iter().enumerate() {
            if let Some(choice) = vm.dialog_choices.get(window_start + slot) {
                let idx = window_start + slot;
                set_display(&mut nodes, Some(row), true);
                set_text(&mut texts, Some(row), choice.label.as_str());
                let color = if idx == selected {
                    COLOR_SELECTED
                } else if choice.important {
                    COLOR_IMPORTANT
                } else {
                    COLOR_TEXT
                };
                set_text_color(&mut colors, &mut hud_colors, Some(row), color);
            } else {
                set_display(&mut nodes, Some(row), false);
            }
        }
    } else {
        if runtime.selected_choice != 0 {
            runtime.selected_choice = 0;
        }
        for &row in &widgets.dialog_rows {
            set_display(&mut nodes, Some(row), false);
        }
    }
    // Hero stat bars: HP always visible, mana contextual, breath only while diving.
    for row in &widgets.stat_rows {
        let bar = vm.stat_bars.iter().find(|bar| bar.id == row.id);
        let contextual = match row.id {
            "mana" => {
                vm.mana_visible
                    || matches!(
                        vm.active_panel,
                        UiPanel::Inventory
                            | UiPanel::CharacterSheet
                            | UiPanel::Container
                            | UiPanel::Trade
                    )
            }
            "breath" => vm.breath_visible,
            _ => true,
        };
        let show = bar.is_some() && contextual;
        set_display(&mut nodes, row.panel, show);
        if let Some(bar) = bar
            && show
        {
            let fraction = if bar.max > 0.0 {
                (bar.current / bar.max).clamp(0.0, 1.0)
            } else {
                0.0
            };
            // Authentic Gothic bars are pure texture fills without numeric overlays.
            set_display(&mut nodes, row.value, false);
            set_fill_width(&mut nodes, row.fill, fraction);
            if let Some(theme) = theme.as_deref() {
                if let Some(back) = theme.get(config.bar_back.as_str()) {
                    set_image(&mut images, row.track, back);
                }
                let fill_name = match row.id {
                    "hp" => config.bar_health.as_str(),
                    "mana" => config.bar_mana.as_str(),
                    _ => config.bar_misc.as_str(),
                };
                if let Some(fill_img) = theme.get(fill_name)
                    && let Some(fill) = row.fill
                {
                    set_image(&mut images, fill, fill_img);
                }
            }
        }
    }

    // Modal panels: Inventory, Container, Character Sheet, Quest Log, Pause Menu.
    let panel_open = matches!(
        vm.active_panel,
        UiPanel::Inventory
            | UiPanel::Container
            | UiPanel::Trade
            | UiPanel::CharacterSheet
            | UiPanel::QuestLog
            | UiPanel::Menu
    );
    set_display(&mut nodes, widgets.panel_overlay, panel_open);
    if panel_open {
        let default_content = PanelContent {
            background_key: config.panel_fallback_background.clone(),
            ..PanelContent::default()
        };
        let content = vm.panel_content.as_ref().unwrap_or(&default_content);
        set_text(&mut texts, widgets.panel_title, content.title.as_str());
        set_display(&mut nodes, widgets.panel_title, true);
        if let Some(theme) = theme.as_deref()
            && let Some(back) = theme.get(content.background_key.as_str())
            && let Some(panel) = widgets.panel_overlay
        {
            set_image(&mut images, panel, back);
        }
        for (slot, &row) in widgets.panel_rows.iter().enumerate() {
            if let Some(entry) = content.rows.get(slot) {
                let color = match entry.style {
                    PanelRowStyle::Normal => COLOR_TEXT,
                    PanelRowStyle::Selected => COLOR_SELECTED,
                    PanelRowStyle::Important => COLOR_IMPORTANT,
                    PanelRowStyle::Dim => COLOR_DIM,
                };
                set_display(&mut nodes, Some(row), true);
                set_text(&mut texts, Some(row), entry.label.as_str());
                set_text_color(&mut colors, &mut hud_colors, Some(row), color);
            } else {
                set_display(&mut nodes, Some(row), false);
            }
        }
    } else {
        set_display(&mut nodes, widgets.panel_title, false);
        for &row in &widgets.panel_rows {
            set_display(&mut nodes, Some(row), false);
        }
    }

    // Developer console overlay.
    let console_open = console.as_deref().is_some_and(|state| state.open);
    set_display(&mut nodes, widgets.console_panel, console_open);
    set_display(&mut nodes, widgets.console_text, console_open);
    if console_open && let Some(state) = console.as_deref() {
        let tail_start = state.output_lines.len().saturating_sub(7);
        let mut content = state.output_lines[tail_start..].join("\n");
        if !content.is_empty() {
            content.push('\n');
        }
        content.push_str("> ");
        content.push_str(&state.input);
        set_text(&mut texts, widgets.console_text, content.as_str());
    }

    // Centered Gothic print feed with per-message expiry. Match old entries one-to-one so a
    // freshly pushed duplicate refreshes its timestamp instead of inheriting a stale expiry.
    if vm.toast_messages != runtime.last_toasts {
        let mut remaining = runtime.toast_expiry.clone();
        let mut next = Vec::with_capacity(vm.toast_messages.len());
        for message in &vm.toast_messages {
            if let Some(pos) = remaining
                .iter()
                .position(|(existing, _)| existing == message)
            {
                let (_, expiry) = remaining.remove(pos);
                next.push((message.clone(), expiry));
            } else {
                next.push((message.clone(), now + TOAST_LIFETIME_SECS));
            }
        }
        runtime.toast_expiry = next;
        runtime.last_toasts.clone_from(&vm.toast_messages);
    }
    if runtime
        .toast_expiry
        .iter()
        .any(|(_, expiry)| *expiry <= now)
    {
        runtime.toast_expiry.retain(|(_, expiry)| *expiry > now);
    }
    let mut shown = 0usize;
    for (message, _) in runtime
        .toast_expiry
        .iter()
        .rev()
        .take(widgets.toast_rows.len())
    {
        if let Some(&row) = widgets.toast_rows.get(shown) {
            set_display(&mut nodes, Some(row), true);
            set_text(&mut texts, Some(row), message.as_str());
            shown += 1;
        }
    }
    for &row in widgets.toast_rows.iter().skip(shown) {
        set_display(&mut nodes, Some(row), false);
    }
}

/// Per-label cache of spawned glyph entities and their source text/style.
#[derive(Debug)]
pub struct CachedBitmapText {
    key: (String, Color, String, u32, u32),
    desired_color: Color,
    glyphs: Vec<Entity>,
    width: f32,
    height: f32,
}

/// Replaces Bevy default-font HUD labels with authentic `.FNT` glyph atlas sprites whenever
/// the VFS supplies the font and its clamped texture; headless tests keep the text fallback.
#[allow(clippy::too_many_arguments, clippy::implicit_hasher)]
pub fn sync_bitmap_hud_text(
    mut commands: Commands,
    fonts: Option<Res<BitmapFontRegistry>>,
    theme: Option<Res<UiThemeAssets>>,
    config: Option<Res<UiThemeConfig>>,
    ui_scale: Option<Res<bevy_ui::UiScale>>,
    computed_nodes: Query<&ComputedNode>,
    mut cache: Local<HashMap<Entity, CachedBitmapText>>,
    mut labels: Query<(
        Entity,
        &Text,
        &mut TextColor,
        &HudTextColor,
        &HudTextFont,
        &mut Node,
        &ChildOf,
    )>,
) {
    let clear = Color::srgba(0.0, 0.0, 0.0, 0.0);
    let fallback_width = 600.0 * ui_scale.as_deref().map_or(1.0, |scale| scale.0);
    let fallback_font = config
        .as_deref()
        .map_or("", |config| config.fallback_font.as_str());
    let available = fonts.as_deref().zip(theme.as_deref());
    for (entity, text, mut color, hud_color, font_req, mut node, parent) in &mut labels {
        let clear_glyphs =
            |commands: &mut Commands, cache: &mut HashMap<Entity, CachedBitmapText>| {
                let entry = cache.remove(&entity)?;
                for &glyph in &entry.glyphs {
                    commands.entity(glyph).try_despawn();
                }
                Some(entry)
            };
        if node.display == Display::None {
            // Hidden labels keep their cached glyph entities dormant instead of churning them.
            continue;
        }
        if text.0.is_empty() {
            if let Some(entry) = clear_glyphs(&mut commands, &mut cache) {
                color.0 = entry.desired_color;
                node.width = Val::Auto;
                node.height = Val::Auto;
            }
            continue;
        }
        let Some((fonts, theme)) = available else {
            if let Some(entry) = clear_glyphs(&mut commands, &mut cache) {
                color.0 = entry.desired_color;
                node.width = Val::Auto;
                node.height = Val::Auto;
            }
            continue;
        };
        let max_width = computed_nodes
            .get(parent.parent())
            .map_or(fallback_width, |computed| {
                let inv = computed.inverse_scale_factor;
                let inner =
                    computed.size.x - computed.padding.min_inset.x - computed.padding.max_inset.x;
                let logical = inner * inv;
                if logical.is_finite() && logical > 1.0 {
                    logical
                } else {
                    fallback_width
                }
            });
        let desired = hud_color.0;
        let pixel_bits = font_req.pixel_height.to_bits();
        let max_width_bits = max_width.to_bits();
        let cached = cache.get(&entity).and_then(|entry| {
            (entry.key.0 == text.0
                && entry.key.1 == desired
                && entry.key.2 == font_req.font_name.as_str()
                && entry.key.3 == pixel_bits
                && entry.key.4 == max_width_bits)
                .then_some((entry.width, entry.height))
        });
        let (layout_width, layout_height) = if let Some(dims) = cached {
            dims
        } else {
            let Some((font, atlas)) =
                resolve_font_atlas(fonts, theme, font_req.font_name.as_str(), fallback_font)
            else {
                if let Some(entry) = clear_glyphs(&mut commands, &mut cache) {
                    color.0 = entry.desired_color;
                    node.width = Val::Auto;
                    node.height = Val::Auto;
                }
                continue;
            };
            let scale = (font_req.pixel_height / font.height.max(1) as f32).max(0.25);
            let layout = layout_text(
                font,
                text.0.as_str(),
                Some(max_width),
                scale,
                font_req.align,
            );
            let previous_glyphs = cache
                .remove(&entity)
                .map(|entry| entry.glyphs)
                .unwrap_or_default();
            let mut glyphs = Vec::with_capacity(layout.quads.len());
            for (idx, quad) in layout.quads.iter().enumerate() {
                let width = quad.pos_max.x - quad.pos_min.x;
                let height = quad.pos_max.y - quad.pos_min.y;
                let image = ImageNode::from_atlas_image(
                    atlas.image.clone(),
                    TextureAtlas {
                        layout: atlas.layout.clone(),
                        index: usize::from(quad.glyph_code),
                    },
                )
                .with_color(desired);
                let glyph_node = Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(quad.pos_min.x),
                    top: Val::Px(quad.pos_min.y),
                    width: Val::Px(width),
                    height: Val::Px(height),
                    ..Default::default()
                };
                let glyph = if let Some(&existing) = previous_glyphs.get(idx) {
                    commands.entity(existing).insert((image, glyph_node));
                    existing
                } else {
                    commands.spawn((image, glyph_node, ChildOf(entity))).id()
                };
                glyphs.push(glyph);
            }
            for &stale in previous_glyphs.iter().skip(layout.quads.len()) {
                commands.entity(stale).try_despawn();
            }
            let key = (
                text.0.clone(),
                desired,
                font_req.font_name.to_string(),
                pixel_bits,
                max_width_bits,
            );
            cache.insert(
                entity,
                CachedBitmapText {
                    key,
                    desired_color: desired,
                    glyphs,
                    width: layout.width,
                    height: layout.height,
                },
            );
            (layout.width, layout.height)
        };
        let width = Val::Px(layout_width.max(1.0));
        let height = Val::Px(layout_height.max(1.0));
        if node.width != width {
            node.width = width;
        }
        if node.height != height {
            node.height = height;
        }
        if color.0 != clear {
            // Keep the fallback `Text` content intact for accessibility/tests but hide it
            // visually while the authentic bitmap font sprites are active.
            color.0 = clear;
        }
    }
    // Drop cached glyph sets for labels that despawned so the local cache never leaks.
    cache.retain(|entity, _| labels.contains(*entity));
}

fn set_image(images: &mut Query<&mut ImageNode>, entity: Entity, handle: &Handle<Image>) {
    if let Ok(mut image) = images.get_mut(entity)
        && image.image != *handle
    {
        image.image = handle.clone();
        image.image_mode = NodeImageMode::Stretch;
    }
}

fn digit_choice(keys: &ButtonInput<KeyCode>) -> Option<usize> {
    const DIGITS: [KeyCode; 9] = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    DIGITS.iter().position(|&key| keys.just_pressed(key))
}

/// Translates dialog navigation/confirm keys into [`UiAction::DialogChoose`] queue events.
pub fn handle_dialog_input(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    vm: Res<UiViewModel>,
    mut runtime: ResMut<HudRuntime>,
    mut queue: ResMut<UiActionQueue>,
) {
    if vm.active_panel == UiPanel::Dialog
        && mouse
            .as_ref()
            .is_some_and(|mouse| mouse.just_pressed(MouseButton::Right))
    {
        queue.push(UiAction::DialogSkip);
        return;
    }
    let Some(keys) = keys else {
        return;
    };
    if vm.active_panel != UiPanel::Dialog || vm.dialog_choices.is_empty() {
        return;
    }
    let len = vm.dialog_choices.len();
    if keys.just_pressed(KeyCode::ArrowDown) || keys.just_pressed(KeyCode::KeyS) {
        runtime.selected_choice = (runtime.selected_choice + 1) % len;
    }
    if keys.just_pressed(KeyCode::ArrowUp) || keys.just_pressed(KeyCode::KeyW) {
        runtime.selected_choice = (runtime.selected_choice + len - 1) % len;
    }
    let window_start = runtime
        .selected_choice
        .saturating_sub(MAX_DIALOG_ROWS / 2)
        .min(len.saturating_sub(MAX_DIALOG_ROWS));
    if let Some(slot) = digit_choice(&keys)
        && let Some(choice) = vm.dialog_choices.get(window_start + slot)
    {
        runtime.selected_choice = window_start + slot;
        queue.push(UiAction::DialogChoose(choice.index));
        return;
    }
    let confirm = keys.just_pressed(KeyCode::Enter)
        || keys.just_pressed(KeyCode::NumpadEnter)
        || keys.just_pressed(KeyCode::Space)
        || keys.just_pressed(KeyCode::KeyF);
    if confirm && let Some(choice) = vm.dialog_choices.get(runtime.selected_choice) {
        queue.push(UiAction::DialogChoose(choice.index));
        return;
    }
    if keys.just_pressed(KeyCode::Escape) {
        let exit = vm
            .dialog_choices
            .iter()
            .rposition(|choice| {
                choice.label.eq_ignore_ascii_case("END")
                    || choice.label.eq_ignore_ascii_case("ENDE")
                    || choice.label.eq_ignore_ascii_case("DIALOG_ENDE")
            })
            .unwrap_or(len - 1);
        runtime.selected_choice = exit;
        if let Some(choice) = vm.dialog_choices.get(exit) {
            queue.push(UiAction::DialogChoose(choice.index));
        }
    }
}

/// Toggles Gothic panels, pause menu, and developer console from classic hotkeys.
/// Panel state transitions are emitted as `UiAction`s and owned by Luau policy.
pub fn handle_panel_hotkeys(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    vm: Res<UiViewModel>,
    mut console: Option<ResMut<ConsoleState>>,
    mut queue: ResMut<UiActionQueue>,
) {
    let Some(keys) = keys else {
        return;
    };
    if keys.just_pressed(KeyCode::F2) || keys.just_pressed(KeyCode::Backquote) {
        if let Some(console) = console.as_deref_mut() {
            let was_open = console.open;
            console.toggle();
            if !was_open && console.open {
                console.skip_next_text_input = true;
            }
        }
        return;
    }
    if console.as_deref().is_some_and(|state| state.open) {
        return;
    }
    if vm.active_panel == UiPanel::Dialog {
        return;
    }
    if keys.just_pressed(KeyCode::Escape) {
        if vm.active_panel == UiPanel::None {
            queue.push(UiAction::TogglePanel(UiPanel::Menu));
        } else {
            queue.push(UiAction::MenuBack);
        }
        return;
    }
    if keys.just_pressed(KeyCode::Tab) || keys.just_pressed(KeyCode::KeyI) {
        queue.push(UiAction::TogglePanel(UiPanel::Inventory));
    } else if keys.just_pressed(KeyCode::KeyB) {
        queue.push(UiAction::TogglePanel(UiPanel::CharacterSheet));
    } else if keys.just_pressed(KeyCode::KeyL) || keys.just_pressed(KeyCode::KeyN) {
        queue.push(UiAction::TogglePanel(UiPanel::QuestLog));
    }
}

/// Keyboard navigation and activation for the pause/main menu panel.
pub fn handle_menu_input(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    vm: Res<UiViewModel>,
    mut runtime: ResMut<HudRuntime>,
    mut queue: ResMut<UiActionQueue>,
) {
    let Some(keys) = keys else {
        return;
    };
    if vm.active_panel != UiPanel::Menu || vm.menu_items.is_empty() {
        return;
    }
    let len = vm.menu_items.len();
    if runtime.selected_menu >= len {
        runtime.selected_menu = 0;
    }
    let mut step = 0i32;
    if keys.just_pressed(KeyCode::ArrowDown) || keys.just_pressed(KeyCode::KeyS) {
        step = 1;
    } else if keys.just_pressed(KeyCode::ArrowUp) || keys.just_pressed(KeyCode::KeyW) {
        step = -1;
    }
    if step != 0 {
        let advance = if step > 0 { 1 } else { len - 1 };
        let mut idx = runtime.selected_menu;
        for _ in 0..len {
            idx = (idx + advance) % len;
            if vm.menu_items[idx].enabled {
                break;
            }
        }
        runtime.selected_menu = idx;
    }
    let confirm = keys.just_pressed(KeyCode::Enter)
        || keys.just_pressed(KeyCode::NumpadEnter)
        || keys.just_pressed(KeyCode::Space)
        || keys.just_pressed(KeyCode::KeyF);
    if confirm
        && let Some(item) = vm.menu_items.get(runtime.selected_menu)
        && item.enabled
    {
        queue.push(UiAction::MenuSelect(item.id.clone()));
    }
}

/// Keyboard navigation and item transfer actions for Inventory and Container panels.
pub fn handle_inventory_input(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut vm: ResMut<UiViewModel>,
    mut queue: ResMut<UiActionQueue>,
) {
    let Some(keys) = keys else {
        return;
    };
    if !matches!(vm.active_panel, UiPanel::Inventory | UiPanel::Container) {
        return;
    }
    if keys.just_pressed(KeyCode::ArrowDown) || keys.just_pressed(KeyCode::KeyS) {
        vm.move_slot_selection(1);
    }
    if keys.just_pressed(KeyCode::ArrowUp) || keys.just_pressed(KeyCode::KeyW) {
        vm.move_slot_selection(-1);
    }
    if vm.active_panel == UiPanel::Inventory {
        if (keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::KeyF))
            && let Some(idx) = vm.selected_inventory_index
        {
            queue.push(UiAction::InventoryClick(idx as u32));
        }
        if keys.just_pressed(KeyCode::KeyQ)
            && let Some(idx) = vm.selected_inventory_index
        {
            queue.push(UiAction::DropItem(idx as u32));
        }
    } else if vm.active_panel == UiPanel::Container {
        if keys.just_pressed(KeyCode::ArrowLeft) || keys.just_pressed(KeyCode::KeyA) {
            vm.move_inventory_selection(-1);
        }
        if keys.just_pressed(KeyCode::ArrowRight) || keys.just_pressed(KeyCode::KeyD) {
            vm.move_inventory_selection(1);
        }
        if (keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::KeyF))
            && let Some(idx) = vm.selected_container_index
        {
            queue.push(UiAction::InventoryTransfer {
                to_container: false,
                index: idx,
            });
        }
        if keys.just_pressed(KeyCode::KeyQ)
            && let Some(idx) = vm.selected_inventory_index
        {
            queue.push(UiAction::InventoryTransfer {
                to_container: true,
                index: idx,
            });
        }
    }
}

/// Text entry for the F2/backtick developer console.
pub fn handle_console_input(
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut keyboard: Option<MessageReader<bevy_input::keyboard::KeyboardInput>>,
    mut console: Option<ResMut<ConsoleState>>,
    mut queue: Option<ResMut<UiActionQueue>>,
) {
    let Some(console) = console.as_deref_mut() else {
        return;
    };
    if !console.open {
        return;
    }
    if console.skip_next_text_input {
        console.skip_next_text_input = false;
        return;
    }
    if let Some(mut keyboard) = keyboard.take() {
        for event in keyboard.read() {
            if event.state != bevy_input::ButtonState::Pressed || event.repeat {
                continue;
            }
            if let Some(text) = &event.text {
                for ch in text.chars() {
                    if !ch.is_control() {
                        console.input.push(ch);
                    }
                }
            }
        }
    }
    if let Some(keys) = keys {
        if keys.just_pressed(KeyCode::Escape) {
            console.open = false;
            return;
        }
        if keys.just_pressed(KeyCode::Backspace) {
            console.input.pop();
        }
        if keys.just_pressed(KeyCode::ArrowUp) {
            console.history_prev();
        }
        if keys.just_pressed(KeyCode::ArrowDown) {
            console.history_next();
        }
        if (keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter))
            && let Some(action) = console.submit()
            && let Some(queue) = queue.as_deref_mut()
        {
            queue.push(action);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use bevy_app::App;
    use bevy_color::Alpha;

    use super::*;
    use crate::{UiDialogChoice, UiFocusPrompt, UiPatch, UiPlugin};

    fn visible_texts(app: &mut App) -> Vec<String> {
        app.world_mut()
            .query_filtered::<(&Text, &Node), Without<HudRoot>>()
            .iter(app.world())
            .filter(|(_, node)| node.display != Display::None)
            .map(|(text, _)| text.0.clone())
            .collect()
    }

    #[test]
    fn ui_plugin_spawns_hud_and_projects_view_model() {
        let mut app = App::new();
        app.add_plugins(UiPlugin);
        app.init_resource::<Time>();
        app.update();
        assert!(
            app.world().resource::<HudWidgets>().root.is_some(),
            "UiPlugin must spawn the HUD root on startup"
        );

        {
            let mut vm = app.world_mut().resource_mut::<UiViewModel>();
            vm.show_action_hints = true;
            vm.apply_patch(UiPatch::SetFocusPrompt(Some(
                UiFocusPrompt::new("Diego", Some("[F] Talk")).with_hp_fraction(0.75),
            )));
            vm.apply_patch(UiPatch::SetSubtitle {
                speaker: Some("Diego".into()),
                text: Some("Welcome to the Colony.".into()),
                is_hero: false,
            });
            vm.apply_patch(UiPatch::SetDialogChoices(vec![
                UiDialogChoice {
                    index: 0,
                    label: "Who are you?".into(),
                    important: false,
                },
                UiDialogChoice {
                    index: 1,
                    label: "END".into(),
                    important: true,
                },
            ]));
            vm.apply_patch(UiPatch::SetStatBar(crate::UiStatBar {
                id: "hp".into(),
                current: 80.0,
                max: 100.0,
            }));
            vm.apply_patch(UiPatch::PushToast("Picked up a key.".into()));
        }
        app.update();

        let texts = visible_texts(&mut app);
        assert!(
            texts.iter().any(|t| t == "Diego"),
            "missing focus label: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "[F] Talk"),
            "missing focus hint: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t.contains("Welcome to the Colony.")),
            "missing subtitle: {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t.contains("Who are you?")),
            "choices should stay hidden until dialog panel is active: {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t == "80/100"),
            "authentic Gothic bars must not display numeric HP: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t.contains("Picked up a key.")),
            "missing toast: {texts:?}"
        );

        // Static labels and colors must survive repeated HUD updates (regression for
        // frame-2 color reset / change-detection sleep).
        for _ in 0..3 {
            app.update();
        }
        let texts = visible_texts(&mut app);
        assert!(
            texts.iter().any(|t| t == "Diego"),
            "focus label vanished after repeated updates: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "[F] Talk"),
            "focus hint vanished after repeated updates: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t.contains("Welcome to the Colony.")),
            "subtitle vanished after repeated updates: {texts:?}"
        );
        let subtitle_text = app
            .world()
            .resource::<HudWidgets>()
            .subtitle_text
            .and_then(|entity| app.world().entity(entity).get::<TextColor>())
            .map(|color| color.0);
        assert!(
            subtitle_text.is_some_and(|color| color.alpha() > 0.0),
            "subtitle text color must remain visible: {subtitle_text:?}"
        );

        app.world_mut()
            .resource_mut::<UiViewModel>()
            .apply_patch(UiPatch::SetActivePanel(UiPanel::Dialog));
        app.update();
        let texts = visible_texts(&mut app);
        assert!(
            texts.iter().any(|t| t.contains("Who are you?")),
            "missing dialog choice: {texts:?}"
        );
        let focus_display = app
            .world()
            .resource::<HudWidgets>()
            .focus_panel
            .and_then(|panel| app.world().entity(panel).get::<Node>())
            .map(|node| node.display);
        assert_eq!(
            focus_display,
            Some(Display::None),
            "focus prompt must hide during dialogue"
        );
        assert!(
            texts.iter().any(|t| t.contains("Welcome to the Colony.")),
            "subtitle must remain visible during dialogue: {texts:?}"
        );
    }

    #[test]
    fn bitmap_hud_text_reuses_glyph_entities_without_despawn_panic() {
        use bevy_asset::Handle;
        use bevy_ecs::hierarchy::Children;
        use ferrum_assets::{BitmapFontAsset, GlyphMetrics};
        use glam::Vec2;

        use crate::theme::FontAtlasAsset;

        let mut app = App::new();
        app.add_plugins(UiPlugin);
        app.init_resource::<Time>();

        let mut fonts = BitmapFontRegistry::default();
        fonts.insert(
            "FONT_OLD_10_WHITE.FNT",
            BitmapFontAsset {
                texture_name: "FONT_OLD_10_WHITE.TGA".into(),
                height: 16,
                glyphs: vec![
                    GlyphMetrics {
                        width: 8,
                        uv_min: Vec2::ZERO,
                        uv_max: Vec2::ONE,
                    };
                    256
                ],
            },
        );
        app.insert_resource(fonts);

        let mut theme = UiThemeAssets::default();
        theme.font_atlases.insert(
            "FONT_OLD_10_WHITE.FNT".into(),
            FontAtlasAsset {
                image: Handle::default(),
                layout: Handle::default(),
            },
        );
        app.insert_resource(theme);

        app.update();

        let focus_label = app
            .world()
            .resource::<HudWidgets>()
            .focus_label
            .expect("focus_label must exist");

        // Initial non-empty text spawns 5 glyph children ("Diego").
        app.world_mut()
            .resource_mut::<UiViewModel>()
            .apply_patch(UiPatch::SetFocusPrompt(Some(UiFocusPrompt::new(
                "Diego", None,
            ))));
        app.update();
        let first_glyphs: Vec<Entity> = app
            .world()
            .entity(focus_label)
            .get::<Children>()
            .map(|c| c.iter().collect())
            .unwrap_or_default();
        assert_eq!(first_glyphs.len(), 5);

        // Updating to a shorter string ("Lee") must reuse the first 3 glyphs and despawn the extra 2.
        app.world_mut()
            .resource_mut::<UiViewModel>()
            .apply_patch(UiPatch::SetFocusPrompt(Some(UiFocusPrompt::new(
                "Lee", None,
            ))));
        app.update();
        let second_glyphs: Vec<Entity> = app
            .world()
            .entity(focus_label)
            .get::<Children>()
            .map(|c| c.iter().collect())
            .unwrap_or_default();
        assert_eq!(second_glyphs.len(), 3);
        assert_eq!(&second_glyphs[..], &first_glyphs[..3]);

        // Updating to a longer string ("Thorus") must reuse the 3 existing glyphs and spawn 3 more.
        app.world_mut()
            .resource_mut::<UiViewModel>()
            .apply_patch(UiPatch::SetFocusPrompt(Some(UiFocusPrompt::new(
                "Thorus", None,
            ))));
        app.update();
        let third_glyphs: Vec<Entity> = app
            .world()
            .entity(focus_label)
            .get::<Children>()
            .map(|c| c.iter().collect())
            .unwrap_or_default();
        assert_eq!(third_glyphs.len(), 6);
        assert_eq!(&third_glyphs[..3], &second_glyphs[..]);
    }
}
