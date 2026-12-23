//! Loads `Camera.dat` `CCAMSYS` instances into [`CameraPresetTable`].

use ferrum_core::SourcePoint;
use ferrum_render::{CameraMode, CameraPreset, CameraPresetTable};
use ferrum_vm::{
    DaedalusScript, DaedalusVm, DataType, ExecutionMode, InstanceId, NullDispatcher, parse_dat,
};

use crate::error::ScriptError;

/// Parses all `CCAMSYS` camera mode instances from compiled `CAMERA.DAT` bytes.
pub fn load_camera_presets(bytes: &[u8]) -> Result<CameraPresetTable, ScriptError> {
    let script = parse_dat(bytes)?;
    let table = camera_presets_from_script(&script);
    Ok(table)
}

/// Builds a [`CameraPresetTable`] from an already-parsed Daedalus script.
pub fn camera_presets_from_script(script: &DaedalusScript) -> CameraPresetTable {
    let mut table = CameraPresetTable::default();
    let Some(class_id) = script
        .symbols
        .iter()
        .find(|sym| sym.data_type == DataType::Class && sym.name.eq_ignore_ascii_case("CCAMSYS"))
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
        let preset = read_camera_preset(&vm, inst);
        table.insert(name, preset);
    }
    table
}

fn member_float(vm: &DaedalusVm, inst: InstanceId, name: &str) -> f32 {
    vm.get_member_float(inst, name, 0).unwrap_or(0.0)
}

fn member_int(vm: &DaedalusVm, inst: InstanceId, name: &str) -> i32 {
    vm.get_member_int(inst, name, 0).unwrap_or(0)
}

fn read_camera_preset(vm: &DaedalusVm, inst: InstanceId) -> CameraPreset {
    let mut preset = CameraPreset {
        best_range: member_float(vm, inst, "BESTRANGE"),
        min_range: member_float(vm, inst, "MINRANGE"),
        max_range: member_float(vm, inst, "MAXRANGE"),
        best_elevation: member_float(vm, inst, "BESTELEVATION"),
        best_azimuth: member_float(vm, inst, "BESTAZIMUTH"),
        // CAMERA.DAT stores target offsets in ZenGin cm left-handed coordinates.
        target_offset: SourcePoint([
            member_float(vm, inst, "TARGETOFFSETX"),
            member_float(vm, inst, "TARGETOFFSETY"),
            member_float(vm, inst, "TARGETOFFSETZ"),
        ])
        .to_world(),
        velo_trans: member_float(vm, inst, "VELOTRANS"),
        collision: member_int(vm, inst, "COLLISION") != 0,
    };
    // Guard against empty/uninitialized instances by falling back to canonical defaults.
    if !preset.best_range.is_finite() || preset.best_range <= 0.0 {
        preset.best_range = 4.5;
    }
    if !preset.max_range.is_finite() || preset.max_range < preset.min_range {
        preset.max_range = preset.best_range.max(preset.min_range + 0.25);
    }
    preset.min_range = preset.min_range.max(0.0).min(preset.max_range);
    preset.best_range = preset.best_range.clamp(preset.min_range, preset.max_range);
    preset
}

/// Returns `true` if a preset name corresponds to one of the canonical 13 camera modes.
#[must_use]
pub fn is_canonical_camera_preset(name: &str) -> bool {
    CameraMode::from_preset_name(name).is_some()
}
