//! Declarative `MENU.DAT` screen registry and keyboard/gamepad navigation state.

use std::collections::HashMap;

use bevy_ecs::prelude::Resource;
use compact_str::CompactString;

/// Single item inside a `MENU.DAT` screen (`C_MENU_ITEM`).
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItemDef {
    pub id: CompactString,
    pub text: String,
    pub selectable: bool,
    pub enabled: bool,
}

/// Complete `MENU.DAT` screen definition (`C_MENU`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuScreenDef {
    pub name: CompactString,
    pub back_pic: CompactString,
    pub items: Vec<MenuItemDef>,
}

/// Active menu screen stack & selection cursor.
#[derive(Resource, Clone, Debug, Default)]
pub struct MenuState {
    screens: HashMap<CompactString, MenuScreenDef>,
    stack: Vec<(CompactString, usize)>,
}

impl MenuState {
    /// Registers a parsed `MENU.DAT` screen definition.
    pub fn register_screen(&mut self, screen: MenuScreenDef) {
        let key = screen.name.to_ascii_uppercase();
        self.screens.insert(key, screen);
    }

    /// Opens a registered menu screen by case-insensitive name, selecting its first enabled item.
    pub fn open_screen(&mut self, name: &str) -> bool {
        let key: CompactString = name.to_ascii_uppercase().into();
        let Some(screen) = self.screens.get(&key) else {
            return false;
        };
        let first_sel = screen
            .items
            .iter()
            .position(|it| it.selectable && it.enabled)
            .unwrap_or(0);
        self.stack.push((key, first_sel));
        true
    }

    /// Closes all open menu screens.
    pub fn close_all(&mut self) {
        self.stack.clear();
    }

    /// Active screen definition and currently highlighted item index.
    pub fn active(&self) -> Option<(&MenuScreenDef, usize)> {
        let (key, idx) = self.stack.last()?;
        let screen = self.screens.get(key)?;
        Some((screen, *idx))
    }

    /// Registers parsed `MENU.DAT` screens loaded by the scripting layer.
    pub fn load_screens(&mut self, screens: Vec<MenuScreenDef>) -> usize {
        let count = screens.len();
        for screen in screens {
            self.register_screen(screen);
        }
        count
    }
}
