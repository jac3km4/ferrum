//! Loads `Sfx.dat` (`C_SFX`) instances into the `ferrum-audio` [`SfxTable`].

use ferrum_audio::{SfxTable, SfxVariant};
use ferrum_vm::{
    DaedalusScript, DaedalusVm, DataType, ExecutionMode, InstanceId, NullDispatcher, parse_dat,
};

use crate::error::ScriptError;

/// Parses all `C_SFX` sound-effect instances from compiled `SFX.DAT` bytes.
pub fn load_sfx_table(bytes: &[u8]) -> Result<SfxTable, ScriptError> {
    let script = parse_dat(bytes)?;
    Ok(sfx_table_from_script(&script))
}

/// Builds a [`SfxTable`] from an already-parsed Daedalus script.
pub fn sfx_table_from_script(script: &DaedalusScript) -> SfxTable {
    let mut table = SfxTable::default();
    let Some(class_id) = script
        .symbols
        .iter()
        .find(|sym| sym.data_type == DataType::Class && sym.name.eq_ignore_ascii_case("C_SFX"))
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
        let variant = read_sfx_variant(&vm, inst);
        if !variant.file.is_empty() {
            table.insert(name, variant);
        }
    }
    table
}

fn read_sfx_variant(vm: &DaedalusVm, inst: InstanceId) -> SfxVariant {
    let file = vm
        .get_member_string(inst, "FILE", 0)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let pitch_offset = vm.get_member_int(inst, "PITCHOFF", 0).unwrap_or(0) as f32;
    let pitch_variance = vm.get_member_int(inst, "PITCHVAR", 0).unwrap_or(0) as f32;
    let raw_volume = vm.get_member_int(inst, "VOL", 0).unwrap_or(100);
    let looping = vm.get_member_int(inst, "LOOP", 0).unwrap_or(0) != 0;
    SfxVariant {
        file: file.into(),
        pitch_offset,
        pitch_variance,
        volume: (raw_volume as f32 / 100.0).clamp(0.0, 1.0),
        looping,
        range: 20.0,
    }
}
