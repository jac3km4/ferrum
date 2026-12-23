//! Exhaustive 42-opcode Daedalus bytecode instruction enum and zero-copy decoder.

use crate::error::VmError;
use crate::format::SymbolId;

/// Complete 42-opcode Daedalus instruction set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Instruction {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Or,
    AndB,
    Lt,
    Gt,
    MovI,
    Orr,
    And,
    Lsl,
    Lsr,
    Lte,
    Eq,
    Neq,
    Gte,
    AddMovI,
    SubMovI,
    MulMovI,
    DivMovI,
    Plus,
    Negate,
    Not,
    Cmpl,
    Nop,
    Rsr,
    Bl(u32),
    Be(SymbolId),
    PushI(i32),
    PushV(SymbolId),
    PushVi(SymbolId),
    MovS,
    MovSs,
    MovVf,
    MovF,
    MovVi,
    B(u32),
    Bz(u32),
    GMovI(SymbolId),
    PushVv { symbol: SymbolId, index: u8 },
}

impl Instruction {
    /// Encodes this instruction into little-endian `.DAT` bytecode bytes.
    pub fn encode(&self, out: &mut Vec<u8>) {
        match *self {
            Self::Add => out.push(0),
            Self::Sub => out.push(1),
            Self::Mul => out.push(2),
            Self::Div => out.push(3),
            Self::Mod => out.push(4),
            Self::Or => out.push(5),
            Self::AndB => out.push(6),
            Self::Lt => out.push(7),
            Self::Gt => out.push(8),
            Self::MovI => out.push(9),
            Self::Orr => out.push(11),
            Self::And => out.push(12),
            Self::Lsl => out.push(13),
            Self::Lsr => out.push(14),
            Self::Lte => out.push(15),
            Self::Eq => out.push(16),
            Self::Neq => out.push(17),
            Self::Gte => out.push(18),
            Self::AddMovI => out.push(19),
            Self::SubMovI => out.push(20),
            Self::MulMovI => out.push(21),
            Self::DivMovI => out.push(22),
            Self::Plus => out.push(30),
            Self::Negate => out.push(31),
            Self::Not => out.push(32),
            Self::Cmpl => out.push(33),
            Self::Nop => out.push(45),
            Self::Rsr => out.push(60),
            Self::Bl(addr) => {
                out.push(61);
                out.extend_from_slice(&addr.to_le_bytes());
            }
            Self::Be(sym) => {
                out.push(62);
                out.extend_from_slice(&sym.0.to_le_bytes());
            }
            Self::PushI(imm) => {
                out.push(64);
                out.extend_from_slice(&imm.to_le_bytes());
            }
            Self::PushV(sym) => {
                out.push(65);
                out.extend_from_slice(&sym.0.to_le_bytes());
            }
            Self::PushVi(sym) => {
                out.push(67);
                out.extend_from_slice(&sym.0.to_le_bytes());
            }
            Self::MovS => out.push(70),
            Self::MovSs => out.push(71),
            Self::MovVf => out.push(72),
            Self::MovF => out.push(73),
            Self::MovVi => out.push(74),
            Self::B(addr) => {
                out.push(75);
                out.extend_from_slice(&addr.to_le_bytes());
            }
            Self::Bz(addr) => {
                out.push(76);
                out.extend_from_slice(&addr.to_le_bytes());
            }
            Self::GMovI(sym) => {
                out.push(80);
                out.extend_from_slice(&sym.0.to_le_bytes());
            }
            Self::PushVv { symbol, index } => {
                out.push(245);
                out.extend_from_slice(&symbol.0.to_le_bytes());
                out.push(index);
            }
        }
    }
}

/// Decodes one instruction at byte offset `pc`, returning `(instruction, byte_len)`.
pub fn decode_instruction(code: &[u8], pc: usize) -> Result<(Instruction, usize), VmError> {
    let Some(&op) = code.get(pc) else {
        return Err(VmError::Truncated {
            offset: pc,
            needed: 1,
            remaining: code.len().saturating_sub(pc),
        });
    };

    let read_u32 = |off: usize| -> Result<u32, VmError> {
        let end = off + 4;
        if end > code.len() {
            return Err(VmError::Truncated {
                offset: off,
                needed: 4,
                remaining: code.len().saturating_sub(off),
            });
        }
        Ok(u32::from_le_bytes([
            code[off],
            code[off + 1],
            code[off + 2],
            code[off + 3],
        ]))
    };

    let inst = match op {
        0 => (Instruction::Add, 1),
        1 => (Instruction::Sub, 1),
        2 => (Instruction::Mul, 1),
        3 => (Instruction::Div, 1),
        4 => (Instruction::Mod, 1),
        5 => (Instruction::Or, 1),
        6 => (Instruction::AndB, 1),
        7 => (Instruction::Lt, 1),
        8 => (Instruction::Gt, 1),
        9 => (Instruction::MovI, 1),
        11 => (Instruction::Orr, 1),
        12 => (Instruction::And, 1),
        13 => (Instruction::Lsl, 1),
        14 => (Instruction::Lsr, 1),
        15 => (Instruction::Lte, 1),
        16 => (Instruction::Eq, 1),
        17 => (Instruction::Neq, 1),
        18 => (Instruction::Gte, 1),
        19 => (Instruction::AddMovI, 1),
        20 => (Instruction::SubMovI, 1),
        21 => (Instruction::MulMovI, 1),
        22 => (Instruction::DivMovI, 1),
        30 => (Instruction::Plus, 1),
        31 => (Instruction::Negate, 1),
        32 => (Instruction::Not, 1),
        33 => (Instruction::Cmpl, 1),
        45 => (Instruction::Nop, 1),
        60 => (Instruction::Rsr, 1),
        61 => (Instruction::Bl(read_u32(pc + 1)?), 5),
        62 => (Instruction::Be(SymbolId(read_u32(pc + 1)?)), 5),
        64 => (Instruction::PushI(read_u32(pc + 1)?.cast_signed()), 5),
        65 => (Instruction::PushV(SymbolId(read_u32(pc + 1)?)), 5),
        67 => (Instruction::PushVi(SymbolId(read_u32(pc + 1)?)), 5),
        70 => (Instruction::MovS, 1),
        71 => (Instruction::MovSs, 1),
        72 => (Instruction::MovVf, 1),
        73 => (Instruction::MovF, 1),
        74 => (Instruction::MovVi, 1),
        75 => (Instruction::B(read_u32(pc + 1)?), 5),
        76 => (Instruction::Bz(read_u32(pc + 1)?), 5),
        80 => (Instruction::GMovI(SymbolId(read_u32(pc + 1)?)), 5),
        245 => {
            let sym = SymbolId(read_u32(pc + 1)?);
            let Some(&idx) = code.get(pc + 5) else {
                return Err(VmError::Truncated {
                    offset: pc + 5,
                    needed: 1,
                    remaining: 0,
                });
            };
            (
                Instruction::PushVv {
                    symbol: sym,
                    index: idx,
                },
                6,
            )
        }
        other => {
            return Err(VmError::InvalidOpcode { pc, opcode: other });
        }
    };

    Ok(inst)
}
