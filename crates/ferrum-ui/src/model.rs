//! Declarative UI view-model, incremental patches, and user interaction actions.

use std::collections::VecDeque;

use bevy_ecs::prelude::{Entity, Resource};
use compact_str::CompactString;
use serde::{Deserialize, Serialize};

/// Currently focused modal UI overlay panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiPanel {
    #[default]
    None,
    Menu,
    Dialog,
    Inventory,
    Container,
    Trade,
    CharacterSheet,
    QuestLog,
}

impl UiPanel {
    /// Parses a script/console panel identifier; unknown names resolve to [`Self::None`].
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "menu" => Self::Menu,
            "dialog" | "dialogue" => Self::Dialog,
            "inventory" => Self::Inventory,
            "container" | "chest" => Self::Container,
            "trade" => Self::Trade,
            "character" | "character_sheet" | "charactersheet" => Self::CharacterSheet,
            "quest" | "quest_log" | "questlog" => Self::QuestLog,
            _ => Self::None,
        }
    }
}

/// Single selectable menu entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiMenuItem {
    pub id: CompactString,
    pub label: String,
    pub enabled: bool,
}

/// Single dialogue response choice presented to the player.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiDialogChoice {
    pub index: u32,
    pub label: String,
    pub important: bool,
}

/// Declarative descriptor for an inventory or trade grid cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiInventorySlot {
    pub item: Entity,
    pub name: String,
    pub visual: CompactString,
    pub stack_count: u32,
    pub equipped: bool,
}

/// Normalized HUD stat bar (health, mana, air/oxygen, focus target HP).
#[derive(Clone, Debug, PartialEq)]
pub struct UiStatBar {
    pub id: CompactString,
    pub current: f32,
    pub max: f32,
}

/// Focus/interaction prompt shown for the currently targeted NPC, object, or item.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiFocusPrompt {
    pub label: String,
    pub action_hint: Option<String>,
    pub hp_fraction: Option<f32>,
}

impl UiFocusPrompt {
    /// Creates a focus prompt with a display label and optional `[F] ...` action hint.
    pub fn new(label: impl Into<String>, action_hint: Option<&str>) -> Self {
        Self {
            label: label.into(),
            action_hint: action_hint.map(str::to_string),
            hp_fraction: None,
        }
    }

    /// Attaches a normalized health fraction for combat target bars.
    #[must_use]
    pub fn with_hp_fraction(mut self, fraction: f32) -> Self {
        self.hp_fraction = Some(fraction.clamp(0.0, 1.0));
        self
    }
}

/// Single quest log topic with chronological notes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiQuestEntry {
    pub topic: String,
    pub status: CompactString,
    pub notes: Vec<String>,
}

/// Visual emphasis for one generic modal panel row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanelRowStyle {
    #[default]
    Normal,
    Selected,
    Important,
    Dim,
}

/// One pre-formatted row rendered by the generic modal panel.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelRow {
    pub label: String,
    #[serde(default)]
    pub style: PanelRowStyle,
}

impl PanelRow {
    /// Creates a normally styled panel row.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            style: PanelRowStyle::Normal,
        }
    }

    /// Creates a selected panel row.
    #[must_use]
    pub fn selected(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            style: PanelRowStyle::Selected,
        }
    }

    /// Creates an emphasized panel row.
    #[must_use]
    pub fn important(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            style: PanelRowStyle::Important,
        }
    }

    /// Creates a dimmed/disabled panel row.
    #[must_use]
    pub fn dim(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            style: PanelRowStyle::Dim,
        }
    }
}

/// Generic modal panel presentation supplied by Luau gameplay policy.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelContent {
    pub title: String,
    pub background_key: CompactString,
    pub rows: Vec<PanelRow>,
}

/// Complete declarative UI view-model consumed by `ferrum-ui` rendering systems.
#[derive(Resource, Clone, Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct UiViewModel {
    pub active_panel: UiPanel,
    pub subtitle_speaker: Option<String>,
    pub subtitle_text: Option<String>,
    pub focus_prompt: Option<UiFocusPrompt>,
    pub menu_items: Vec<UiMenuItem>,
    pub dialog_choices: Vec<UiDialogChoice>,
    pub inventory_slots: Vec<UiInventorySlot>,
    pub trade_offer_slots: Vec<UiInventorySlot>,
    pub selected_inventory_index: Option<usize>,
    pub stat_bars: Vec<UiStatBar>,
    pub quest_entries: Vec<UiQuestEntry>,
    pub character_stats: Vec<(CompactString, String)>,
    pub toast_messages: Vec<String>,
    pub subtitle_is_hero: bool,
    pub show_action_hints: bool,
    pub mana_visible: bool,
    pub breath_visible: bool,
    pub selected_container_index: Option<usize>,
    pub panel_content: Option<PanelContent>,
}

impl Default for UiViewModel {
    fn default() -> Self {
        Self {
            active_panel: UiPanel::default(),
            subtitle_speaker: None,
            subtitle_text: None,
            focus_prompt: None,
            menu_items: Vec::new(),
            dialog_choices: Vec::new(),
            inventory_slots: Vec::new(),
            trade_offer_slots: Vec::new(),
            selected_inventory_index: None,
            stat_bars: Vec::new(),
            quest_entries: Vec::new(),
            character_stats: Vec::new(),
            toast_messages: Vec::new(),
            subtitle_is_hero: false,
            show_action_hints: true,
            mana_visible: false,
            breath_visible: false,
            selected_container_index: None,
            panel_content: None,
        }
    }
}

impl UiViewModel {
    /// Applies an incremental [`UiPatch`] emitted by gameplay scripts.
    pub fn apply_patch(&mut self, patch: UiPatch) {
        match patch {
            UiPatch::SetActivePanel(panel) => {
                self.active_panel = panel;
            }
            UiPatch::SetSubtitle {
                speaker,
                text,
                is_hero,
            } => {
                self.subtitle_speaker = speaker;
                self.subtitle_text = text;
                self.subtitle_is_hero = is_hero;
            }
            UiPatch::SetFocusPrompt(prompt) => {
                self.focus_prompt = prompt;
            }
            UiPatch::SetDialogChoices(choices) => {
                // Choice visibility is independent from the modal dialog panel owner:
                // scripts hide choices while lines play without ending the dialog session.
                self.dialog_choices = choices;
            }
            UiPatch::SetMenuItems(items) => {
                self.menu_items = items;
            }
            UiPatch::SetInventory(slots) => {
                self.inventory_slots = slots;
                if let Some(sel) = self.selected_inventory_index
                    && sel >= self.inventory_slots.len()
                {
                    self.selected_inventory_index = self.inventory_slots.len().checked_sub(1);
                }
            }
            UiPatch::SetTradeOffer(slots) => {
                self.trade_offer_slots = slots;
                if let Some(sel) = self.selected_container_index
                    && sel >= self.trade_offer_slots.len()
                {
                    self.selected_container_index = self.trade_offer_slots.len().checked_sub(1);
                }
            }
            UiPatch::SelectInventorySlot(idx) => {
                self.selected_inventory_index = idx.filter(|&i| i < self.inventory_slots.len());
            }
            UiPatch::SelectContainerSlot(idx) => {
                self.selected_container_index = idx.filter(|&i| i < self.trade_offer_slots.len());
            }
            UiPatch::SetStatBar(bar) => {
                if let Some(existing) = self.stat_bars.iter_mut().find(|b| b.id == bar.id) {
                    *existing = bar;
                } else {
                    self.stat_bars.push(bar);
                }
            }
            UiPatch::SetStatBarVisible { id, visible } => match id.as_str() {
                "mana" => self.mana_visible = visible,
                "breath" => self.breath_visible = visible,
                _ => {}
            },
            UiPatch::SetQuestLog(entries) => {
                self.quest_entries = entries;
            }
            UiPatch::SetCharacterStats(stats) => {
                self.character_stats = stats;
            }
            UiPatch::SetPanelContent(content) => {
                self.panel_content = content;
            }
            UiPatch::PushToast(msg) => {
                self.toast_messages.push(msg);
                if self.toast_messages.len() > 8 {
                    let excess = self.toast_messages.len() - 8;
                    self.toast_messages.drain(0..excess);
                }
            }
            UiPatch::ClearAll => {
                *self = Self::default();
            }
        }
    }

    /// Returns the currently selected inventory slot, if any.
    pub fn selected_inventory_slot(&self) -> Option<&UiInventorySlot> {
        self.selected_inventory_index
            .and_then(|idx| self.inventory_slots.get(idx))
    }

    /// Moves the selection cursor across inventory or container slots by `delta`.
    pub fn move_slot_selection(&mut self, delta: i32) {
        if self.active_panel == UiPanel::Container {
            self.move_container_selection(delta);
        } else {
            self.move_inventory_selection(delta);
        }
    }

    /// Moves the Hero inventory selection cursor by `delta`.
    pub fn move_inventory_selection(&mut self, delta: i32) {
        move_selection_cursor(
            &self.inventory_slots,
            &mut self.selected_inventory_index,
            delta,
        );
    }

    /// Moves the open container selection cursor by `delta`.
    pub fn move_container_selection(&mut self, delta: i32) {
        move_selection_cursor(
            &self.trade_offer_slots,
            &mut self.selected_container_index,
            delta,
        );
    }
}

/// Moves `cursor` through `slots` cyclically by `delta`.
fn move_selection_cursor<T>(slots: &[T], cursor: &mut Option<usize>, delta: i32) {
    if slots.is_empty() {
        *cursor = None;
        return;
    }
    let len = i32::try_from(slots.len()).unwrap_or(i32::MAX).max(1);
    let next = match *cursor {
        None => {
            if delta >= 0 {
                0
            } else {
                len - 1
            }
        }
        Some(idx) => {
            let current = i32::try_from(idx).unwrap_or(0);
            (current + delta).rem_euclid(len)
        }
    };
    *cursor = Some(usize::try_from(next).unwrap_or(0));
}

/// Incremental UI state mutation emitted by gameplay scripts via `EngineCommand::PushUiPatch`.
#[derive(Clone, Debug)]
pub enum UiPatch {
    SetActivePanel(UiPanel),
    SetSubtitle {
        speaker: Option<String>,
        text: Option<String>,
        is_hero: bool,
    },
    SetFocusPrompt(Option<UiFocusPrompt>),
    SetDialogChoices(Vec<UiDialogChoice>),
    SetMenuItems(Vec<UiMenuItem>),
    SetInventory(Vec<UiInventorySlot>),
    SetTradeOffer(Vec<UiInventorySlot>),
    SelectInventorySlot(Option<usize>),
    SelectContainerSlot(Option<usize>),
    SetStatBar(UiStatBar),
    SetStatBarVisible {
        id: CompactString,
        visible: bool,
    },
    SetQuestLog(Vec<UiQuestEntry>),
    SetCharacterStats(Vec<(CompactString, String)>),
    SetPanelContent(Option<PanelContent>),
    PushToast(String),
    ClearAll,
}

/// User interaction emitted by `ferrum-ui` back toward gameplay scripts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAction {
    MenuSelect(CompactString),
    DialogChoose(u32),
    InventoryClick(u32),
    InventoryTransfer {
        to_container: bool,
        index: usize,
    },
    DropItem(u32),
    DialogSkip,
    ConsoleCommand(String),
    PanelChanged(UiPanel),
    TogglePanel(UiPanel),
    MenuBack,
    SelectionChanged {
        panel: UiPanel,
        index: Option<usize>,
    },
}

/// FIFO queue of [`UiAction`]s produced by UI widgets and drained into gameplay scripts each tick.
#[derive(Resource, Clone, Debug, Default)]
pub struct UiActionQueue {
    actions: VecDeque<UiAction>,
}

impl UiActionQueue {
    /// Pushes a user interaction action onto the queue.
    pub fn push(&mut self, action: UiAction) {
        self.actions.push_back(action);
    }

    /// Drains all pending UI actions in FIFO order.
    pub fn drain_all(&mut self) -> Vec<UiAction> {
        self.actions.drain(..).collect()
    }

    /// Returns `true` if no actions are pending.
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty()
    }
}
