#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_vm::{
    DaedalusVm, ExecutionMode, ExternalDispatcher, SymbolId, VmError, VmValue, decode_instruction,
    parse_dat,
};

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_parse_all_8_dat_files() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();

    let dat_files = [
        "GOTHIC.DAT",
        "MENU.DAT",
        "SFX.DAT",
        "MUSIC.DAT",
        "PARTICLEFX.DAT",
        "VISUALFX.DAT",
        "CAMERA.DAT",
        "FIGHT.DAT",
    ];

    for name in dat_files {
        let bytes = vfs
            .read_by_basename(name)
            .expect("DAT file should exist in VFS");
        let script = parse_dat(&bytes).expect("DAT parse should succeed");
        assert!(!script.symbols.is_empty(), "{name} had 0 symbols");
        assert!(!script.code.is_empty(), "{name} had 0 bytecode bytes");

        // Verify every bytecode instruction in the script decodes cleanly.
        let mut pc = 0usize;
        let mut inst_count = 0usize;
        while pc < script.code.len() {
            let (_inst, len) =
                decode_instruction(&script.code, pc).expect("bytecode opcode should decode");
            pc += len;
            inst_count += 1;
        }
        eprintln!(
            "Parsed {name}: {} symbols, {} classes, {} bytes ({} instructions)",
            script.symbols.len(),
            script.class_layouts.len(),
            script.code.len(),
            inst_count
        );
    }
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_run_gothic_dat_startup_world() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();
    let bytes = vfs.read_by_basename("GOTHIC.DAT").unwrap();
    let script = parse_dat(&bytes).unwrap();

    let mut vm = DaedalusVm::new(script, ExecutionMode::Lenient);
    let mut rec = StartupRecorder {
        npcs: Vec::new(),
        items: Vec::new(),
    };

    vm.call_func("STARTUP_WORLD", &[], &mut rec).unwrap();

    eprintln!(
        "STARTUP_WORLD spawned {} NPCs and {} items (lenient diagnostics: {})",
        rec.npcs.len(),
        rec.items.len(),
        vm.diagnostics().messages().len()
    );
    assert!(
        rec.npcs.len() > 200,
        "expected hundreds of Colony NPCs from STARTUP_WORLD, got {}",
        rec.npcs.len()
    );
    assert!(
        rec.npcs
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("Diego")),
        "expected Diego among spawned NPCs!"
    );
}

struct StartupRecorder {
    npcs: Vec<(String, String)>,
    items: Vec<(String, String)>,
}

impl ExternalDispatcher for StartupRecorder {
    fn invoke(
        &mut self,
        vm: &mut DaedalusVm,
        _symbol: SymbolId,
        name: &str,
        args: &[VmValue],
    ) -> Result<VmValue, VmError> {
        let upper = name.to_ascii_uppercase();
        match upper.as_str() {
            "WLD_INSERTNPC" => {
                if let (Some(VmValue::Int(sym_raw)), Some(VmValue::String(wp))) =
                    (args.first(), args.get(1))
                {
                    let sym_id = SymbolId(sym_raw.cast_unsigned());
                    if let Ok(inst) = vm.instantiate_by_id(sym_id, self) {
                        let npc_name = vm
                            .get_member_string(inst, "name", 0)
                            .unwrap_or("")
                            .to_string();
                        self.npcs.push((npc_name, wp.clone()));
                    }
                }
                Ok(VmValue::Void)
            }
            "WLD_INSERTITEM" => {
                if let (Some(VmValue::Int(sym_raw)), Some(VmValue::String(wp))) =
                    (args.first(), args.get(1))
                {
                    let sym_id = SymbolId(sym_raw.cast_unsigned());
                    if let Ok(inst) = vm.instantiate_by_id(sym_id, self) {
                        let item_name = vm
                            .get_member_string(inst, "name", 0)
                            .unwrap_or("")
                            .to_string();
                        self.items.push((item_name, wp.clone()));
                    }
                }
                Ok(VmValue::Void)
            }
            _ => Ok(VmValue::Int(0)),
        }
    }
}
