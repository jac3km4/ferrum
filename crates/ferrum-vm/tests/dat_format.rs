#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_testkit::DatBuilder;
use ferrum_vm::{DataType, InstanceArena, Instruction, SymbolId, decode_instruction, parse_dat};

#[test]
fn all_42_opcodes_encode_and_decode_round_trip() {
    let all = [
        Instruction::Add,
        Instruction::Sub,
        Instruction::Mul,
        Instruction::Div,
        Instruction::Mod,
        Instruction::Or,
        Instruction::AndB,
        Instruction::Lt,
        Instruction::Gt,
        Instruction::MovI,
        Instruction::Orr,
        Instruction::And,
        Instruction::Lsl,
        Instruction::Lsr,
        Instruction::Lte,
        Instruction::Eq,
        Instruction::Neq,
        Instruction::Gte,
        Instruction::AddMovI,
        Instruction::SubMovI,
        Instruction::MulMovI,
        Instruction::DivMovI,
        Instruction::Plus,
        Instruction::Negate,
        Instruction::Not,
        Instruction::Cmpl,
        Instruction::Nop,
        Instruction::Rsr,
        Instruction::Bl(0x1234),
        Instruction::Be(SymbolId(77)),
        Instruction::PushI(-42),
        Instruction::PushV(SymbolId(12)),
        Instruction::PushVi(SymbolId(13)),
        Instruction::MovS,
        Instruction::MovSs,
        Instruction::MovVf,
        Instruction::MovF,
        Instruction::MovVi,
        Instruction::B(0x5678),
        Instruction::Bz(0x9ABC),
        Instruction::GMovI(SymbolId(99)),
        Instruction::PushVv {
            symbol: SymbolId(55),
            index: 7,
        },
    ];
    assert_eq!(all.len(), 42);

    let mut code = Vec::new();
    for inst in all {
        inst.encode(&mut code);
    }

    let mut pc = 0usize;
    let mut decoded = Vec::new();
    while pc < code.len() {
        let (inst, len) = decode_instruction(&code, pc).unwrap();
        decoded.push(inst);
        pc += len;
    }
    assert_eq!(decoded, all);
}

#[test]
fn dat_builder_round_trips_classes_members_functions_and_arena() {
    let mut b = DatBuilder::new();
    let cls = b.add_class("C_NPC");
    let field_id = b.add_member(cls, "id", DataType::Int, 1);
    let f_name = b.add_member(cls, "name", DataType::String, 5);
    let f_attr = b.add_member(cls, "attribute", DataType::Int, 8);
    let (fn_id, params, locals) = b.declare_function(
        "TEST_FN",
        &[("x", DataType::Int)],
        &[("tmp", DataType::Int)],
        DataType::Int,
    );
    b.set_function_body(fn_id, &[Instruction::PushV(params[0]), Instruction::Rsr]);
    let bytes = b.build();

    let script = parse_dat(&bytes).unwrap();
    assert_eq!(script.find_symbol("c_npc"), Some(cls));
    assert_eq!(script.function_params(fn_id).len(), 1);
    assert_eq!(script.function_locals(fn_id).len(), 1);
    assert_eq!(script.function_locals(fn_id)[0].id, locals[0]);

    let layout = script.class_layout(cls).unwrap();
    assert_eq!(layout.int_len, 9);
    assert_eq!(layout.string_len, 5);

    let mut arena = InstanceArena::default();
    let inst_id = arena.allocate(layout.allocate_data(cls));
    {
        let data = arena.get_mut(inst_id).unwrap();
        assert!(data.set_int(layout.field_by_symbol(field_id).unwrap(), 0, 100));
        assert!(data.set_int(layout.field_by_symbol(f_attr).unwrap(), 3, 45));
        assert!(data.set_string(
            layout.field_by_symbol(f_name).unwrap(),
            0,
            "Diego".to_string()
        ));
    }
    {
        let data = arena.get(inst_id).unwrap();
        assert_eq!(
            data.get_int(layout.field_by_symbol(field_id).unwrap(), 0),
            Some(100)
        );
        assert_eq!(
            data.get_int(layout.field_by_symbol(f_attr).unwrap(), 3),
            Some(45)
        );
        assert_eq!(
            data.get_string(layout.field_by_symbol(f_name).unwrap(), 0),
            Some("Diego")
        );
    }

    assert!(arena.free(inst_id));
    assert!(
        arena.get(inst_id).is_none(),
        "stale handle must be invalidated"
    );
}
