//! Loads `Music.dat` `C_MUSICTHEME` instances into an [`MusicTable`].

use ferrum_audio::{MusicTable, MusicThemeSpec, MusicTransitionEffect, TransitionTiming};
use ferrum_vm::{
    DaedalusScript, DaedalusVm, DataType, ExecutionMode, InstanceId, NullDispatcher, parse_dat,
};

use crate::error::ScriptError;

/// Parses all `C_MUSICTHEME` instances from compiled `MUSIC.DAT` bytes.
pub fn load_music_table(bytes: &[u8]) -> Result<MusicTable, ScriptError> {
    let script = parse_dat(bytes)?;
    Ok(music_table_from_script(&script))
}

/// Builds a [`MusicTable`] from an already-parsed Daedalus script.
pub fn music_table_from_script(script: &DaedalusScript) -> MusicTable {
    let mut table = MusicTable::default();
    let Some(class_id) = script
        .symbols
        .iter()
        .find(|sym| {
            sym.data_type == DataType::Class && sym.name.eq_ignore_ascii_case("C_MUSICTHEME")
        })
        .map(|sym| sym.id)
    else {
        return table;
    };
    let instance_symbols: Vec<(String, ferrum_vm::SymbolId)> = script
        .symbols
        .iter()
        .filter(|sym| {
            sym.data_type == DataType::Instance
                && script.resolve_class_symbol(sym.id) == Some(class_id)
                && sym.id != class_id
        })
        .map(|sym| (sym.name.to_string(), sym.id))
        .collect();

    let mut vm = DaedalusVm::new(script.clone(), ExecutionMode::Lenient);
    let mut dispatcher = NullDispatcher;
    for (name, id) in instance_symbols {
        let Ok(inst) = vm.instantiate_by_id(id, &mut dispatcher) else {
            continue;
        };
        table.insert(read_music_theme(&vm, inst, name));
    }
    table
}

fn read_music_theme(vm: &DaedalusVm, inst: InstanceId, name: String) -> MusicThemeSpec {
    let file = vm.get_member_string(inst, "FILE", 0).unwrap_or_default();
    let volume = vm.get_member_float(inst, "VOL", 0).unwrap_or(0.8);
    let effect_raw = vm.get_member_int(inst, "TRANSTYPE", 0).unwrap_or(0);
    let timing_raw = vm.get_member_int(inst, "TRANSSUBTYPE", 0).unwrap_or(3);
    let transition_effect = MusicTransitionEffect::from_raw(effect_raw);
    let transition_timing = match timing_raw {
        1 => TransitionTiming::Immediate,
        2 => TransitionTiming::Beat,
        _ => TransitionTiming::Measure,
    };
    MusicThemeSpec {
        name: name.into(),
        file: file.to_ascii_lowercase().into(),
        volume: if volume > 0.0 { volume } else { 0.8 },
        transition_effect,
        transition_timing,
    }
}
