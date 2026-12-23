//! `.DAT` binary symbol table, data types, symbol flags, and script loader.

use std::collections::HashMap;

use bitflags::bitflags;
use compact_str::CompactString;
use serde::{Deserialize, Serialize};

use crate::error::VmError;
use crate::instance::{ClassFieldLayout, ClassLayout, FieldStorageKind};

/// Compact index into a [`DaedalusScript`]'s symbol table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SymbolId(pub u32);

/// Primitive/composite symbol type encoded in bits `12..16` of `.DAT` symbol properties.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum DataType {
    #[default]
    Void = 0,
    Float = 1,
    Int = 2,
    String = 3,
    Class = 4,
    Function = 5,
    Prototype = 6,
    Instance = 7,
}

impl DataType {
    /// Converts a raw 4-bit `.DAT` type tag into [`DataType`].
    pub const fn from_raw(raw: u32) -> Self {
        match raw & 0xF {
            1 => Self::Float,
            2 => Self::Int,
            3 => Self::String,
            4 => Self::Class,
            5 => Self::Function,
            6 => Self::Prototype,
            7 => Self::Instance,
            _ => Self::Void,
        }
    }
}

bitflags! {
    /// Symbol property flags encoded in bits `16..22` of `.DAT` symbol properties.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub struct SymbolFlags: u16 {
        const CONST       = 0x01;
        const RETURN      = 0x02;
        const MEMBER      = 0x04;
        const EXTERNAL    = 0x08;
        const MERGED      = 0x10;
        const FUNC_LOCALS = 0x40;
    }
}

use crate::instance::InstanceId;

/// Initial static value payload stored with a `.DAT` symbol.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum SymbolValue {
    #[default]
    None,
    Ints(Vec<i32>),
    Floats(Vec<f32>),
    Strings(Vec<String>),
    Instance(Option<InstanceId>),
}

/// Decoded symbol entry from a compiled `.DAT` script.
#[derive(Clone, Debug)]
pub struct Symbol {
    pub id: SymbolId,
    pub name: CompactString,
    pub count: u16,
    pub data_type: DataType,
    pub flags: SymbolFlags,
    pub parent: Option<SymbolId>,
    pub address: Option<u32>,
    pub return_type: DataType,
    pub initial_value: SymbolValue,
}

impl Symbol {
    #[inline]
    pub const fn is_const(&self) -> bool {
        self.flags.contains(SymbolFlags::CONST)
    }

    #[inline]
    pub const fn is_member(&self) -> bool {
        self.flags.contains(SymbolFlags::MEMBER)
    }

    #[inline]
    pub const fn is_external(&self) -> bool {
        self.flags.contains(SymbolFlags::EXTERNAL)
    }

    #[inline]
    pub const fn has_return(&self) -> bool {
        self.flags.contains(SymbolFlags::RETURN)
    }
}

/// Parsed `.DAT` compiled Daedalus script (immutable bytecode + symbol table + class layouts).
#[derive(Clone, Debug, Default)]
pub struct DaedalusScript {
    pub version: u8,
    pub symbols: Vec<Symbol>,
    pub by_name: HashMap<CompactString, SymbolId>,
    pub by_address: HashMap<u32, SymbolId>,
    pub class_layouts: HashMap<SymbolId, ClassLayout>,
    pub code: Vec<u8>,
}

impl DaedalusScript {
    /// Looks up a symbol by ASCII-case-insensitive name without heap allocation for
    /// common (`<= 128` ASCII byte) identifiers.
    pub fn find_symbol(&self, name: &str) -> Option<SymbolId> {
        const STACK_CAP: usize = 128;
        if name.len() <= STACK_CAP && name.is_ascii() {
            let mut buf = [0u8; STACK_CAP];
            for (slot, byte) in buf.iter_mut().zip(name.bytes()) {
                *slot = byte.to_ascii_uppercase();
            }
            let upper = std::str::from_utf8(&buf[..name.len()]).ok()?;
            self.by_name.get(upper).copied()
        } else {
            let upper = name.to_ascii_uppercase();
            self.by_name.get(upper.as_str()).copied()
        }
    }

    /// Looks up a function/prototype/instance symbol by bytecode entry address.
    pub fn find_symbol_by_address(&self, addr: u32) -> Option<SymbolId> {
        self.by_address.get(&addr).copied()
    }

    /// Returns symbol metadata for `id`.
    pub fn symbol(&self, id: SymbolId) -> Option<&Symbol> {
        self.symbols.get(id.0 as usize)
    }

    /// Returns the parameter symbol slice for a function symbol `fn_id`.
    pub fn function_params(&self, fn_id: SymbolId) -> &[Symbol] {
        let Some(sym) = self.symbol(fn_id) else {
            return &[];
        };
        let start = fn_id.0 as usize + 1;
        let end = (start + usize::from(sym.count)).min(self.symbols.len());
        &self.symbols[start..end]
    }

    /// Returns the local variable symbol slice (`<FN>.*`) for a function symbol `fn_id`.
    pub fn function_locals(&self, fn_id: SymbolId) -> &[Symbol] {
        let Some(sym) = self.symbol(fn_id) else {
            return &[];
        };
        let start = fn_id.0 as usize + 1 + usize::from(sym.count);
        if start >= self.symbols.len() {
            return &[];
        }
        let prefix = sym.name.as_str();
        let mut end = start;
        while end < self.symbols.len() {
            let name = self.symbols[end].name.as_str();
            if name.len() > prefix.len()
                && name.as_bytes()[prefix.len()] == b'.'
                && name[..prefix.len()].eq_ignore_ascii_case(prefix)
            {
                end += 1;
            } else {
                break;
            }
        }
        &self.symbols[start..end]
    }

    /// Resolves the root `CLASS` symbol for an `INSTANCE`, `PROTOTYPE`, or `CLASS` symbol.
    pub fn resolve_class_symbol(&self, mut id: SymbolId) -> Option<SymbolId> {
        for _ in 0..16 {
            let sym = self.symbol(id)?;
            if sym.data_type == DataType::Class {
                return Some(id);
            }
            id = sym.parent?;
        }
        None
    }

    /// Returns the computed [`ClassLayout`] for `class_sym`.
    pub fn class_layout(&self, class_sym: SymbolId) -> Option<&ClassLayout> {
        self.class_layouts.get(&class_sym)
    }
}

/// Parses a compiled `.DAT` bytecode buffer into a [`DaedalusScript`].
pub fn parse_dat(bytes: &[u8]) -> Result<DaedalusScript, VmError> {
    let mut r = DatReader::new(bytes);
    let version = r.read_u8()?;
    let symbol_count = r.read_u32()? as usize;

    // Skip lexicographical sort table (`symbol_count * u32`).
    let sort_bytes = symbol_count.checked_mul(4).ok_or(VmError::InvalidCount {
        offset: r.pos,
        count: symbol_count as u32,
    })?;
    r.skip(sort_bytes)?;

    let mut symbols = Vec::with_capacity(symbol_count.min(r.remaining() / 24 + 1));
    let mut by_name = HashMap::with_capacity(symbol_count.min(65_536));
    let mut by_address = HashMap::new();

    for idx in 0..symbol_count {
        let sym = parse_symbol(&mut r, SymbolId(idx as u32))?;
        if !sym.name.is_empty() {
            by_name.insert(CompactString::new(sym.name.to_ascii_uppercase()), sym.id);
        }
        if let Some(addr) = sym.address
            && !sym.is_external()
            && ((matches!(sym.data_type, DataType::Prototype | DataType::Instance) && addr > 0)
                || (sym.data_type == DataType::Function && sym.is_const() && !sym.is_member()))
        {
            by_address.insert(addr, sym.id);
        }
        symbols.push(sym);
    }

    let text_size = r.read_u32()? as usize;
    let code = r.read_bytes(text_size)?.to_vec();

    // Precompute flat packed ClassLayout for every CLASS symbol.
    let mut class_layouts: HashMap<SymbolId, ClassLayout> = HashMap::new();
    for sym in &symbols {
        if sym.data_type == DataType::Class {
            class_layouts.insert(
                sym.id,
                ClassLayout {
                    class_sym: sym.id,
                    ..ClassLayout::default()
                },
            );
        }
    }
    for sym in &symbols {
        if sym.is_member()
            && let Some(parent_id) = sym.parent
            && let Some(layout) = class_layouts.get_mut(&parent_id)
        {
            let count = sym.count.max(1);
            let (storage, base_offset) = match sym.data_type {
                DataType::Float => {
                    let off = layout.float_len as u32;
                    layout.float_len += usize::from(count);
                    (FieldStorageKind::Float, off)
                }
                DataType::String => {
                    let off = layout.string_len as u32;
                    layout.string_len += usize::from(count);
                    (FieldStorageKind::String, off)
                }
                _ => {
                    let off = layout.int_len as u32;
                    layout.int_len += usize::from(count);
                    (FieldStorageKind::Int, off)
                }
            };
            let field_slot = layout.fields.len();
            layout.fields.push(ClassFieldLayout {
                symbol: sym.id,
                storage,
                data_type: sym.data_type,
                base_offset,
                count,
            });
            layout.by_symbol.insert(sym.id, field_slot);
            let member_name = sym
                .name
                .rsplit_once('.')
                .map_or(sym.name.as_str(), |(_, member)| member);
            layout
                .by_name
                .insert(member_name.to_ascii_lowercase(), field_slot);
        }
    }

    Ok(DaedalusScript {
        version,
        symbols,
        by_name,
        by_address,
        class_layouts,
        code,
    })
}

fn parse_symbol(r: &mut DatReader<'_>, id: SymbolId) -> Result<Symbol, VmError> {
    let name = if r.read_u32()? != 0 {
        let raw = r.read_line()?;
        let mut s = decode_dat_string(raw);
        if raw.first() == Some(&0xFF) {
            // Compiler-generated anonymous symbol (`\xFF...` -> `$...`).
            let mut patched = Vec::with_capacity(raw.len());
            patched.push(b'$');
            patched.extend_from_slice(&raw[1..]);
            s = decode_dat_string(&patched);
        }
        CompactString::from(s)
    } else {
        CompactString::default()
    };

    let vary = r.read_u32()?;
    let properties = r.read_u32()?;
    let count = (properties & 0xFFF) as u16;
    let data_type = DataType::from_raw((properties >> 12) & 0xF);
    let flags = SymbolFlags::from_bits_truncate(((properties >> 16) & 0x3F) as u16);

    let return_type = if !flags.contains(SymbolFlags::MEMBER) && data_type == DataType::Function {
        DataType::from_raw(vary)
    } else {
        DataType::Void
    };

    // Skip debug source metadata (file_index, line_start, line_count, char_start, char_count).
    r.skip(20)?;

    let mut address = None;
    let mut initial_value = SymbolValue::None;

    if !flags.contains(SymbolFlags::MEMBER) {
        match data_type {
            DataType::Float => {
                let mut vals = Vec::with_capacity(usize::from(count));
                for _ in 0..count {
                    vals.push(r.read_f32()?);
                }
                initial_value = SymbolValue::Floats(vals);
            }
            DataType::Int => {
                let mut vals = Vec::with_capacity(usize::from(count));
                for _ in 0..count {
                    vals.push(r.read_i32()?);
                }
                initial_value = SymbolValue::Ints(vals);
            }
            DataType::String => {
                let mut vals = Vec::with_capacity(usize::from(count));
                for _ in 0..count {
                    let raw = r.read_line()?;
                    vals.push(unescape_daedalus_string(&decode_dat_string(raw)));
                }
                initial_value = SymbolValue::Strings(vals);
            }
            DataType::Class => {
                let _class_offset = r.read_i32()?;
            }
            DataType::Instance | DataType::Prototype => {
                let raw_addr = r.read_i32()?;
                if raw_addr >= 0 {
                    address = Some(raw_addr as u32);
                }
            }
            DataType::Function => {
                let raw_addr = r.read_i32()?;
                if raw_addr >= 0 {
                    address = Some(raw_addr as u32);
                }
                if !flags.contains(SymbolFlags::CONST) {
                    initial_value = SymbolValue::Ints(vec![0]);
                }
            }
            DataType::Void => {}
        }
    }

    let mut parent_raw = r.read_i32()?;

    // Vanilla Gothic `.DAT` quirk: a `CONST STRING` occasionally contains raw embedded newline bytes
    // causing `read_line` to stop early. Apply a 4-byte lookahead heuristic for `parent == -1`.
    if data_type == DataType::String
        && !flags.contains(SymbolFlags::MEMBER)
        && flags.contains(SymbolFlags::CONST)
        && is_c_whitespace((parent_raw & 0xFF) as u8)
    {
        let savepoint = r.pos;
        let mut recovered = false;
        for _ in 0..4 {
            if r.pos >= 3 {
                r.pos -= 3;
                if let Ok(candidate) = r.read_i32()
                    && candidate == -1
                {
                    parent_raw = candidate;
                    recovered = true;
                    break;
                }
            }
        }
        if !recovered {
            r.pos = savepoint;
        }
    }

    let parent = if parent_raw < 0 {
        None
    } else {
        Some(SymbolId(parent_raw as u32))
    };

    Ok(Symbol {
        id,
        name,
        count,
        data_type,
        flags,
        parent,
        address,
        return_type,
        initial_value,
    })
}

fn is_c_whitespace(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn unescape_daedalus_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek() {
                Some('n') => {
                    let _ = chars.next();
                    out.push('\n');
                }
                Some('t') => {
                    let _ = chars.next();
                    out.push('\t');
                }
                _ => out.push(ch),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

struct DatReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> DatReader<'a> {
    const fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    const fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn skip(&mut self, len: usize) -> Result<(), VmError> {
        let _ = self.read_bytes(len)?;
        Ok(())
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], VmError> {
        let rem = self.remaining();
        if len > rem {
            return Err(VmError::Truncated {
                offset: self.pos,
                needed: len,
                remaining: rem,
            });
        }
        let start = self.pos;
        self.pos += len;
        Ok(&self.data[start..self.pos])
    }

    fn read_u8(&mut self) -> Result<u8, VmError> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u32(&mut self) -> Result<u32, VmError> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i32(&mut self) -> Result<i32, VmError> {
        Ok(self.read_u32()?.cast_signed())
    }

    fn read_f32(&mut self) -> Result<f32, VmError> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    fn read_line(&mut self) -> Result<&'a [u8], VmError> {
        let rest = &self.data[self.pos..];
        if rest.is_empty() {
            return Err(VmError::Truncated {
                offset: self.pos,
                needed: 1,
                remaining: 0,
            });
        }
        let start = self.pos;
        if let Some(rel) = rest
            .iter()
            .position(|&b| b == 0 || b == b'\r' || b == b'\n')
        {
            self.pos += rel + 1;
            Ok(&self.data[start..start + rel])
        } else {
            self.pos = self.data.len();
            Ok(&self.data[start..])
        }
    }
}

/// Decodes a legacy Gothic .DAT byte string as Windows-1252 (cp1252). Gothic 1/2 were
/// authored on Western European Windows systems; UTF-8 replacement characters corrupt
/// umlauts and punctuation in dialogue and item names.
fn decode_dat_string(bytes: &[u8]) -> String {
    const CP1252: [char; 32] = [
        '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}',
        '\u{017D}', '\u{008F}', '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}',
        '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}',
        '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
    ];
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if (0x80..=0x9F).contains(&b) {
            out.push(CP1252[usize::from(b - 0x80)]);
        } else {
            out.push(char::from(b));
        }
    }
    out
}
