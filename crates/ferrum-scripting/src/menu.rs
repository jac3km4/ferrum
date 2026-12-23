//! `MENU.DAT` (`C_MENU` / `C_MENU_ITEM`) parser producing declarative UI menu screens.
//!
//! Kept in the scripting layer so `ferrum-ui` remains free of VM/VFS dependencies.

use std::collections::HashMap;

use compact_str::CompactString;
use ferrum_ui::{MenuItemDef, MenuScreenDef};
use ferrum_vm::{
    DaedalusVm, DataType, ExecutionMode, InstanceId, NullDispatcher, SymbolId, parse_dat,
};

fn member_or_default_i32(vm: &DaedalusVm, inst: InstanceId, name: &str) -> i32 {
    vm.get_member_int(inst, name, 0).unwrap_or(0)
}

fn read_menu_item_text(vm: &DaedalusVm, inst: InstanceId) -> String {
    let mut parts = Vec::new();
    for idx in 0..10 {
        if let Some(text) = vm.get_member_string(inst, "text", idx)
            && !text.trim().is_empty()
        {
            parts.push(text.trim().to_string());
        }
    }
    if parts.is_empty() {
        vm.get_member_string(inst, "text", 0)
            .unwrap_or_default()
            .to_string()
    } else {
        parts.join(" ")
    }
}

/// Parses `MENU.DAT` (`C_MENU` / `C_MENU_ITEM` Daedalus instances) into declarative screens.
pub fn load_menu_dat(bytes: &[u8]) -> Result<Vec<MenuScreenDef>, String> {
    let script = parse_dat(bytes).map_err(|err| format!("MENU.DAT parse failed: {err}"))?;
    let Some(menu_class) = script.find_symbol("C_MENU") else {
        return Ok(Vec::new());
    };
    let Some(item_class) = script.find_symbol("C_MENU_ITEM") else {
        return Ok(Vec::new());
    };
    let menu_symbols: Vec<(String, SymbolId)> = script
        .symbols
        .iter()
        .filter(|sym| {
            sym.data_type == DataType::Instance
                && sym.id != menu_class
                && sym.id != item_class
                && script.resolve_class_symbol(sym.id) == Some(menu_class)
        })
        .map(|sym| (sym.name.to_string(), sym.id))
        .collect();
    let item_symbols: Vec<(String, SymbolId)> = script
        .symbols
        .iter()
        .filter(|sym| {
            sym.data_type == DataType::Instance
                && sym.id != item_class
                && script.resolve_class_symbol(sym.id) == Some(item_class)
        })
        .map(|sym| (sym.name.to_string(), sym.id))
        .collect();

    let mut vm = DaedalusVm::new(script, ExecutionMode::Lenient);
    let mut null = NullDispatcher;
    let item_names: HashMap<String, SymbolId> = item_symbols
        .iter()
        .map(|(name, id)| (name.to_ascii_uppercase(), *id))
        .collect();

    let mut screens = Vec::with_capacity(menu_symbols.len());
    for (menu_name, menu_sym) in menu_symbols {
        let Ok(menu_inst) = vm.instantiate_by_id(menu_sym, &mut null) else {
            continue;
        };
        let back_pic = vm
            .get_member_string(menu_inst, "backpic", 0)
            .unwrap_or("")
            .to_string();
        let mut items = Vec::new();
        let mut seen_names = Vec::new();
        for idx in 0..150 {
            let Some(raw_name) = vm
                .get_member_string(menu_inst, "items", idx)
                .map(str::to_string)
            else {
                break;
            };
            let item_name = raw_name.trim();
            if item_name.is_empty() {
                continue;
            }
            let Some(&item_sym) = item_names.get(&item_name.to_ascii_uppercase()) else {
                continue;
            };
            let Ok(item_inst) = vm.instantiate_by_id(item_sym, &mut null) else {
                continue;
            };
            let text = read_menu_item_text(&vm, item_inst);
            if text.is_empty() {
                continue;
            }
            let flags = member_or_default_i32(&vm, item_inst, "flags");
            let mut has_action = false;
            for action_idx in 0..5 {
                if vm
                    .get_member_int(item_inst, "onselaction", action_idx)
                    .unwrap_or(0)
                    != 0
                {
                    has_action = true;
                    break;
                }
            }
            let selectable = (flags & 1) != 0 || has_action;
            let enabled = (flags & 0x8000_0000u32.cast_signed()) == 0;
            let id = CompactString::from(item_name);
            if seen_names.contains(&id) {
                continue;
            }
            seen_names.push(id.clone());
            items.push(MenuItemDef {
                id,
                text,
                selectable,
                enabled,
            });
        }
        screens.push(MenuScreenDef {
            name: CompactString::from(menu_name),
            back_pic: CompactString::from(back_pic),
            items,
        });
    }
    Ok(screens)
}
