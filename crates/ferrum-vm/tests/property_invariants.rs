#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_testkit::DatBuilder;
use ferrum_vm::{
    DaedalusVm, DataType, ExecutionMode, Instruction, NullDispatcher, VmValue, parse_dat,
};

#[test]
fn property_vm_arithmetic_round_trips_clean_stack_and_deterministic_results() {
    let mut rng = 0xD1B5_4A32_D192_ED03u64;
    for _ in 0..96 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let a = (rng % 500) as i32 + 1;
        let b = ((rng >> 16) % 500) as i32 + 1;
        let c = ((rng >> 32) % 23) as i32 + 1;
        let mut bld = DatBuilder::new();
        let out = bld.add_int("OUT", vec![0], false);
        let (fid, _, _) = bld.declare_function("PROP", &[], &[], DataType::Int);
        // ((a + b) * c) - b; push order in Daedalus binary ops is right then left.
        bld.set_function_body(
            fid,
            &[
                Instruction::PushI(b),
                Instruction::PushI(b),
                Instruction::PushI(a),
                Instruction::Add,
                Instruction::PushI(c),
                Instruction::Mul,
                Instruction::Sub,
                Instruction::PushV(out),
                Instruction::MovI,
                Instruction::PushV(out),
                Instruction::Rsr,
            ],
        );
        let script = parse_dat(&bld.build()).unwrap();
        let mut vm = DaedalusVm::new(script, ExecutionMode::Strict);
        let mut dispatcher = NullDispatcher;
        let actual = vm.call_func("PROP", &[], &mut dispatcher).unwrap();
        let expected = (a + b) * c - b;
        assert_eq!(actual, VmValue::Int(expected));
        assert_eq!(vm.get_global_int("OUT", 0), Some(expected));
        assert_eq!(vm.stack_depth(), 0);
        assert_eq!(vm.call_depth(), 0);
    }
}
