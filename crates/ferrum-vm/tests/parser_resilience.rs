#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_testkit::DatBuilder;
use ferrum_vm::{DataType, Instruction, parse_dat};

fn valid_dat() -> (Vec<u8>, usize) {
    let mut b = DatBuilder::new();
    let cls = b.add_class("C_NPC");
    b.add_member(cls, "name", DataType::String, 1);
    let (func, _, _) = b.declare_function("TEST_FN", &[], &[], DataType::Int);
    b.set_function_body(func, &[Instruction::PushI(7), Instruction::Rsr]);
    b.add_instance_def("TEST_NPC", cls, &[Instruction::Rsr]);
    let code_len = b.code_len() as usize;
    (b.build(), code_len)
}

#[test]
fn dat_parser_accepts_golden_and_rejects_every_truncation() {
    let (bytes, _) = valid_dat();
    let script = parse_dat(&bytes).unwrap();
    assert!(script.find_symbol("TEST_NPC").is_some());
    for len in ferrum_testkit::truncation_lengths(bytes.len()) {
        assert!(
            parse_dat(&bytes[..len]).is_err(),
            "truncated DAT at {len}/{} must be rejected",
            bytes.len()
        );
    }
}

#[test]
fn dat_parser_rejects_allocation_bomb_symbol_count_before_reserving() {
    let (bytes, code_len) = valid_dat();
    let mut bomb = bytes[..5.min(bytes.len())].to_vec();
    bomb[1..5].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(parse_dat(&bomb).is_err());
    let mut huge_code = bytes;
    let code_len_offset = huge_code.len() - code_len - 4;
    huge_code[code_len_offset..code_len_offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(parse_dat(&huge_code).is_err());
}
