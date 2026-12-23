//! Data-driven Gothic startup configuration loaded from `scripts/config/gothic.luau`.

use std::collections::HashMap;

use bevy_ecs::prelude::Resource;
use mlua::{Lua, Table};

/// Hero spawn visual, weapon, and preloaded clip configuration.
#[derive(Clone, Debug, Default)]
pub struct HeroSpawnConfig {
    pub skeleton: String,
    pub body: String,
    pub scripts: Vec<String>,
    pub heads: Vec<String>,
    pub weapons: Vec<String>,
    pub sheath_bone: String,
    pub hand_bone: String,
    pub weapon_mode: String,
    pub core_clips: Vec<String>,
}

/// Gothic `C_ITEM` category flag bits used for equip-slot classification.
#[derive(Clone, Debug, Default)]
pub struct ItemCategories {
    pub melee: i32,
    pub ranged: i32,
    pub armor: i32,
    pub rune: i32,
    pub ring: i32,
    pub shield: i32,
    pub amulet: i32,
    pub belt: i32,
}

/// Startup gameplay constants sourced from Luau rules/config instead of Rust literals.
#[derive(Clone, Debug, Default, Resource)]
pub struct GameplayConfig {
    pub hero: HeroSpawnConfig,
    pub item_categories: ItemCategories,
    pub mobsi_schemes: HashMap<String, String>,
    pub mobsi_chest_big: String,
    pub mobsi_chest_small: String,
}

fn opt_string(tbl: &Table, key: &str) -> mlua::Result<Option<String>> {
    tbl.get::<Option<String>>(key)
}

fn string_list(tbl: &Table, key: &str) -> mlua::Result<Vec<String>> {
    let Some(list) = tbl.get::<Option<Table>>(key)? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for value in list.sequence_values::<String>() {
        out.push(value?);
    }
    Ok(out)
}

fn opt_i32(tbl: &Table, key: &str) -> mlua::Result<i32> {
    Ok(tbl
        .get::<Option<i64>>(key)?
        .and_then(|value| i32::try_from(value).ok())
        .unwrap_or(0))
}

/// Loads `@config/gothic` from the active Luau module loader into typed Rust config.
pub(crate) fn load_gameplay_config(lua: &Lua) -> mlua::Result<GameplayConfig> {
    let root: Table = lua.load("return require('@config/gothic')").eval()?;
    let mut config = GameplayConfig {
        mobsi_chest_big: opt_string(&root, "mobsi_chest_big")?.unwrap_or_default(),
        mobsi_chest_small: opt_string(&root, "mobsi_chest_small")?.unwrap_or_default(),
        ..GameplayConfig::default()
    };
    if let Some(hero) = root.get::<Option<Table>>("hero")? {
        config.hero = HeroSpawnConfig {
            skeleton: opt_string(&hero, "skeleton")?.unwrap_or_default(),
            body: opt_string(&hero, "body")?.unwrap_or_default(),
            scripts: string_list(&hero, "scripts")?,
            heads: string_list(&hero, "heads")?,
            weapons: string_list(&hero, "weapons")?,
            sheath_bone: opt_string(&hero, "sheath_bone")?.unwrap_or_default(),
            hand_bone: opt_string(&hero, "hand_bone")?.unwrap_or_default(),
            weapon_mode: opt_string(&hero, "weapon_mode")?.unwrap_or_default(),
            core_clips: string_list(&hero, "core_clips")?,
        };
    }
    if let Some(categories) = root.get::<Option<Table>>("item_categories")? {
        config.item_categories = ItemCategories {
            melee: opt_i32(&categories, "melee")?,
            ranged: opt_i32(&categories, "ranged")?,
            armor: opt_i32(&categories, "armor")?,
            rune: opt_i32(&categories, "rune")?,
            ring: opt_i32(&categories, "ring")?,
            shield: opt_i32(&categories, "shield")?,
            amulet: opt_i32(&categories, "amulet")?,
            belt: opt_i32(&categories, "belt")?,
        };
    }
    if let Some(schemes) = root.get::<Option<Table>>("mobsi_schemes")? {
        for pair in schemes.pairs::<String, String>() {
            let (key, value) = pair?;
            config.mobsi_schemes.insert(key, value);
        }
    }
    Ok(config)
}
