#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_testkit::DatBuilder;
use ferrum_vm::{
    DaedalusVm, DataType, ExecutionMode, Instruction, NullDispatcher, ScopeOverrides, VmError,
    VmValue, parse_dat,
};

#[test]
fn vm_arithmetic_pop_order_comparisons_and_compound_assignments() {
    let mut b = DatBuilder::new();
    let g_res = b.add_int("RES", vec![0], false);
    let g_acc = b.add_int("ACC", vec![10], false);
    let (fn_id, _, _) = b.declare_function("TEST_OPS", &[], &[], DataType::Int);

    // Daedalus binary pop order: 1st pop (top) = left `a`, 2nd pop = right `b`.
    // Compute `(20 - 7) = 13`: push right (7), push left (20), SUB -> 13.
    // Then `(13 / 3) = 4`: push right (3), left is on stack (13)... wait: push right first then left!
    // Let's store `20 - 7` into RES, then `RES += 5` (18), `RES /= 3` (6), return `6 < 10` (1) + `ACC` (10) -> 11.
    // Assignment pop order: 1st pop (top) = target Ref, 2nd pop = RHS value.
    b.set_function_body(
        fn_id,
        &[
            // RES = 20 - 7 = 13
            Instruction::PushI(7),
            Instruction::PushI(20),
            Instruction::Sub,
            Instruction::PushV(g_res),
            Instruction::MovI,
            // RES += 5 -> 18
            Instruction::PushI(5),
            Instruction::PushV(g_res),
            Instruction::AddMovI,
            // RES /= 3 -> 6
            Instruction::PushI(3),
            Instruction::PushV(g_res),
            Instruction::DivMovI,
            // ACC = (RES < 10)  [push right=10, push left=RES, LT -> 1]
            Instruction::PushI(10),
            Instruction::PushV(g_res),
            Instruction::Lt,
            Instruction::PushV(g_acc),
            Instruction::MovI,
            // return RES + ACC = 6 + 1 = 7
            Instruction::PushV(g_acc),
            Instruction::PushV(g_res),
            Instruction::Add,
            Instruction::Rsr,
        ],
    );

    let script = parse_dat(&b.build()).unwrap();
    let mut vm = DaedalusVm::new(script, ExecutionMode::Strict);
    let mut disp = NullDispatcher;
    let ret = vm.call_func("TEST_OPS", &[], &mut disp).unwrap();
    assert_eq!(ret, VmValue::Int(7));
    assert_eq!(vm.get_global_int("RES", 0), Some(6));
    assert_eq!(vm.get_global_int("ACC", 0), Some(1));
}

#[test]
fn vm_recursive_function_preserves_params_and_locals() {
    let mut b = DatBuilder::new();
    let (fact_id, params, locals) = b.declare_function(
        "FACT",
        &[("n", DataType::Int)],
        &[("saved_n", DataType::Int)],
        DataType::Int,
    );
    let p_n = params[0];
    let l_saved = locals[0];

    // Layout:
    // entry:
    //   pop param n: PushV(p_n), MovI          [5 + 1 = 6]
    //   saved_n = n: PushV(p_n), PushV(l_saved), MovI  [5 + 5 + 1 = 11]
    //   if (n <= 1) goto base_case:
    //     PushI(1), PushV(p_n), Lte            [5 + 5 + 1 = 11]
    //     Bz(recurse_addr)                     [5]
    //     PushI(1), Rsr                        [5 + 1 = 6]
    //   recurse_addr (offset = 6+11+11+5+6 = 39):
    //     push (n - 1): PushI(1), PushV(p_n), Sub
    //     Bl(entry)
    //     PushV(l_saved)
    //     Mul
    //     Rsr
    let entry = b.code_len();
    let recurse_addr = entry + 39;
    b.set_function_body(
        fact_id,
        &[
            Instruction::PushV(p_n),
            Instruction::MovI,
            Instruction::PushV(p_n),
            Instruction::PushV(l_saved),
            Instruction::MovI,
            Instruction::PushI(1),
            Instruction::PushV(p_n),
            Instruction::Lte,
            Instruction::Bz(recurse_addr),
            Instruction::PushI(1),
            Instruction::Rsr,
            // recurse_addr:
            Instruction::PushI(1),
            Instruction::PushV(p_n),
            Instruction::Sub,
            Instruction::Bl(entry),
            Instruction::PushV(l_saved),
            Instruction::Mul,
            Instruction::Rsr,
        ],
    );

    let script = parse_dat(&b.build()).unwrap();
    let mut vm = DaedalusVm::new(script, ExecutionMode::Strict);
    let mut disp = NullDispatcher;
    let ret = vm.call_func("FACT", &[VmValue::Int(5)], &mut disp).unwrap();
    assert_eq!(ret, VmValue::Int(120));
    assert_eq!(vm.call_depth(), 0);
    assert_eq!(vm.stack_depth(), 0);
}

#[test]
fn vm_instantiate_scope_guard_intrinsics_lenient_and_snapshot() {
    let mut b = DatBuilder::new();
    let cls_npc = b.add_class("C_NPC");
    let m_id = b.add_member(cls_npc, "id", DataType::Int, 1);
    let m_name = b.add_member(cls_npc, "name", DataType::String, 1);
    let _g_self = b.add_instance_var("SELF", cls_npc);
    let _g_other = b.add_instance_var("OTHER", cls_npc);
    let s_diego = b.add_string("$DIEGO", vec!["Diego".to_string()], true);
    let s_prefix = b.add_string("$PREFIX", vec!["NPC_".to_string()], true);
    let ext_concat = b.add_external(
        "ConcatStrings",
        &[DataType::String, DataType::String],
        DataType::String,
    );
    let g_const = b.add_int("LOCKED", vec![99], true);

    let (_diego_sym, _) = b.add_instance_def(
        "VLK_500_DIEGO",
        cls_npc,
        &[
            // id = 500
            Instruction::PushI(500),
            Instruction::PushV(m_id),
            Instruction::MovI,
            // name = ConcatStrings("NPC_", "Diego")
            Instruction::PushV(s_prefix),
            Instruction::PushV(s_diego),
            Instruction::Be(ext_concat),
            Instruction::PushV(m_name),
            Instruction::MovS,
            Instruction::Rsr,
        ],
    );

    let (fn_bad_const, _, _) = b.declare_function("BAD_CONST", &[], &[], DataType::Void);
    b.set_function_body(
        fn_bad_const,
        &[
            Instruction::PushI(1),
            Instruction::PushV(g_const),
            Instruction::MovI,
            Instruction::Rsr,
        ],
    );

    let bytes = b.build();

    // Strict mode: instantiate succeeds, write-to-const errors cleanly.
    let mut vm = DaedalusVm::new(parse_dat(&bytes).unwrap(), ExecutionMode::Strict);
    let mut disp = NullDispatcher;
    let diego = vm.instantiate("VLK_500_DIEGO", &mut disp).unwrap();
    assert_eq!(vm.get_member_int(diego, "id", 0), Some(500));
    assert_eq!(vm.get_member_string(diego, "name", 0), Some("NPC_Diego"));

    // RAII scope guard restores globals even when closure returns Err.
    assert_eq!(vm.get_global_instance("SELF"), None);
    let err: Result<(), VmError> = vm.with_scope(
        ScopeOverrides {
            self_inst: Some(Some(diego)),
            ..Default::default()
        },
        |vm| {
            assert_eq!(vm.get_global_instance("SELF"), Some(diego));
            let _ = vm.call_func("BAD_CONST", &[], &mut disp)?;
            Ok(())
        },
    );
    assert!(matches!(err, Err(VmError::WriteToConst { .. })));
    assert_eq!(vm.get_global_instance("SELF"), None);

    // Snapshot & restore preserves live instances and mutated fields.
    let snap = vm.snapshot();
    assert!(vm.set_member_int(diego, "id", 0, 777));
    assert_eq!(vm.get_member_int(diego, "id", 0), Some(777));
    vm.restore(&snap).unwrap();
    assert_eq!(vm.get_member_int(diego, "id", 0), Some(500));

    // Lenient mode tolerates write-to-const and logs a diagnostic.
    let mut lenient_vm = DaedalusVm::new(parse_dat(&bytes).unwrap(), ExecutionMode::Lenient);
    lenient_vm.call_func("BAD_CONST", &[], &mut disp).unwrap();
    assert_ne!(lenient_vm.diagnostics().messages(), &[] as &[String]);
}

#[test]
fn vm_instruction_and_call_depth_limits_stop_runaway_scripts() {
    let mut loop_builder = DatBuilder::new();
    let (spin, _, _) = loop_builder.declare_function("SPIN", &[], &[], DataType::Void);
    let entry = loop_builder.code_len();
    loop_builder.set_function_body(spin, &[Instruction::B(entry)]);
    let loop_bytes = loop_builder.build();
    for mode in [ExecutionMode::Strict, ExecutionMode::Lenient] {
        let mut vm = DaedalusVm::new(parse_dat(&loop_bytes).unwrap(), mode);
        vm.set_max_instructions(128);
        let err = vm.call_func("SPIN", &[], &mut NullDispatcher).unwrap_err();
        assert!(matches!(
            err,
            VmError::ExecutionLimitExceeded { limit: 128 }
        ));
        assert_eq!(vm.call_depth(), 0);
    }

    let mut recurse_builder = DatBuilder::new();
    let (recurse, _, _) = recurse_builder.declare_function("RECURSE", &[], &[], DataType::Void);
    let entry = recurse_builder.code_len();
    recurse_builder.set_function_body(recurse, &[Instruction::Bl(entry)]);
    let recurse_bytes = recurse_builder.build();
    let mut vm = DaedalusVm::new(parse_dat(&recurse_bytes).unwrap(), ExecutionMode::Lenient);
    let err = vm
        .call_func("RECURSE", &[], &mut NullDispatcher)
        .unwrap_err();
    assert!(matches!(err, VmError::CallStackOverflow { .. }));
    assert_eq!(vm.call_depth(), 0);
}
