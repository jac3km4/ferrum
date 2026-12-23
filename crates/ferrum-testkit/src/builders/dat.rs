//! Synthetic Daedalus .DAT fixture builder.

use ferrum_vm::{DataType, Instruction, SymbolFlags, SymbolId, SymbolValue};

#[derive(Clone, Debug)]
struct DatSymbolDef {
    name: String,
    count: u16,
    data_type: DataType,
    flags: SymbolFlags,
    vary: u32,
    parent: i32,
    address: i32,
    initial_value: SymbolValue,
}

/// Synthetic Daedalus `.DAT` bytecode assembler for fast `ferrum-vm` unit tests.
#[derive(Clone, Debug, Default)]
pub struct DatBuilder {
    symbols: Vec<DatSymbolDef>,
    code: Vec<u8>,
}

impl DatBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Declares an external function symbol (chainable builder style).
    pub fn external(mut self, name: &str, params: &[DataType], ret: DataType) -> Self {
        let _ = self.add_external(name, params, ret);
        self
    }

    /// Declares an external function symbol and returns its [`SymbolId`].
    pub fn add_external(&mut self, name: &str, params: &[DataType], ret: DataType) -> SymbolId {
        let flags = SymbolFlags::EXTERNAL
            | SymbolFlags::CONST
            | if ret == DataType::Void {
                SymbolFlags::empty()
            } else {
                SymbolFlags::RETURN
            };
        let fn_id = self.push_sym(DatSymbolDef {
            name: name.to_ascii_uppercase(),
            count: params.len() as u16,
            data_type: DataType::Function,
            flags,
            vary: ret as u32,
            parent: -1,
            address: -1,
            initial_value: SymbolValue::None,
        });
        for (i, &dt) in params.iter().enumerate() {
            let init = match dt {
                DataType::Int => SymbolValue::Ints(vec![0]),
                DataType::Float => SymbolValue::Floats(vec![0.0]),
                DataType::String => SymbolValue::Strings(vec![String::new()]),
                _ => SymbolValue::None,
            };
            self.push_sym(DatSymbolDef {
                name: format!("{}.P{i}", name.to_ascii_uppercase()),
                count: 1,
                data_type: dt,
                flags: SymbolFlags::empty(),
                vary: 0,
                parent: -1,
                address: -1,
                initial_value: init,
            });
        }
        fn_id
    }

    /// Declares a global `INT` variable or constant (supports arrays via `values`).
    pub fn add_int(&mut self, name: &str, values: Vec<i32>, is_const: bool) -> SymbolId {
        self.push_sym(DatSymbolDef {
            name: name.to_ascii_uppercase(),
            count: values.len().max(1) as u16,
            data_type: DataType::Int,
            flags: if is_const {
                SymbolFlags::CONST
            } else {
                SymbolFlags::empty()
            },
            vary: 0,
            parent: -1,
            address: 0,
            initial_value: SymbolValue::Ints(values),
        })
    }

    /// Declares a global `FLOAT` variable or constant.
    pub fn add_float(&mut self, name: &str, values: Vec<f32>, is_const: bool) -> SymbolId {
        self.push_sym(DatSymbolDef {
            name: name.to_ascii_uppercase(),
            count: values.len().max(1) as u16,
            data_type: DataType::Float,
            flags: if is_const {
                SymbolFlags::CONST
            } else {
                SymbolFlags::empty()
            },
            vary: 0,
            parent: -1,
            address: 0,
            initial_value: SymbolValue::Floats(values),
        })
    }

    /// Declares a global `STRING` variable or constant.
    pub fn add_string(&mut self, name: &str, values: Vec<String>, is_const: bool) -> SymbolId {
        self.push_sym(DatSymbolDef {
            name: name.to_ascii_uppercase(),
            count: values.len().max(1) as u16,
            data_type: DataType::String,
            flags: if is_const {
                SymbolFlags::CONST
            } else {
                SymbolFlags::empty()
            },
            vary: 0,
            parent: -1,
            address: 0,
            initial_value: SymbolValue::Strings(values),
        })
    }

    /// Declares a `CLASS` symbol.
    pub fn add_class(&mut self, name: &str) -> SymbolId {
        self.push_sym(DatSymbolDef {
            name: name.to_ascii_uppercase(),
            count: 0,
            data_type: DataType::Class,
            flags: SymbolFlags::empty(),
            vary: 0,
            parent: -1,
            address: 0,
            initial_value: SymbolValue::None,
        })
    }

    /// Declares a `MEMBER` field on `class_id`.
    pub fn add_member(
        &mut self,
        class_id: SymbolId,
        name: &str,
        data_type: DataType,
        count: u16,
    ) -> SymbolId {
        let class_name = self.symbols[class_id.0 as usize].name.clone();
        self.push_sym(DatSymbolDef {
            name: format!("{class_name}.{}", name.to_ascii_uppercase()),
            count: count.max(1),
            data_type,
            flags: SymbolFlags::MEMBER,
            vary: 0,
            parent: class_id.0.cast_signed(),
            address: 0,
            initial_value: SymbolValue::None,
        })
    }

    /// Declares a mutable global `INSTANCE` variable (e.g. `SELF`, `OTHER`, `HERO`, `ITEM`).
    pub fn add_instance_var(&mut self, name: &str, class_id: SymbolId) -> SymbolId {
        self.push_sym(DatSymbolDef {
            name: name.to_ascii_uppercase(),
            count: 1,
            data_type: DataType::Instance,
            flags: SymbolFlags::empty(),
            vary: 0,
            parent: class_id.0.cast_signed(),
            address: -1,
            initial_value: SymbolValue::None,
        })
    }

    /// Declares a script `INSTANCE` with constructor bytecode and returns `(SymbolId, entry_addr)`.
    pub fn add_instance_def(
        &mut self,
        name: &str,
        parent_id: SymbolId,
        body: &[Instruction],
    ) -> (SymbolId, u32) {
        let addr = self.code.len() as u32;
        for inst in body {
            inst.encode(&mut self.code);
        }
        let id = self.push_sym(DatSymbolDef {
            name: name.to_ascii_uppercase(),
            count: 1,
            data_type: DataType::Instance,
            flags: SymbolFlags::CONST,
            vary: 0,
            parent: parent_id.0.cast_signed(),
            address: addr.cast_signed(),
            initial_value: SymbolValue::None,
        });
        (id, addr)
    }

    /// Reserves a function symbol together with its parameter and local variable symbols.
    /// Call [`Self::set_function_body`] once all target addresses/symbols are known.
    pub fn declare_function(
        &mut self,
        name: &str,
        params: &[(&str, DataType)],
        locals: &[(&str, DataType)],
        ret: DataType,
    ) -> (SymbolId, Vec<SymbolId>, Vec<SymbolId>) {
        let upper = name.to_ascii_uppercase();
        let flags = SymbolFlags::CONST
            | if ret == DataType::Void {
                SymbolFlags::empty()
            } else {
                SymbolFlags::RETURN
            };
        let fn_id = self.push_sym(DatSymbolDef {
            name: upper.clone(),
            count: params.len() as u16,
            data_type: DataType::Function,
            flags,
            vary: ret as u32,
            parent: -1,
            address: 0,
            initial_value: SymbolValue::None,
        });
        let mut param_ids = Vec::with_capacity(params.len());
        for &(pname, dt) in params {
            param_ids
                .push(self.push_var_sym(&format!("{upper}.{}", pname.to_ascii_uppercase()), dt));
        }
        let mut local_ids = Vec::with_capacity(locals.len());
        for &(lname, dt) in locals {
            local_ids
                .push(self.push_var_sym(&format!("{upper}.{}", lname.to_ascii_uppercase()), dt));
        }
        (fn_id, param_ids, local_ids)
    }

    /// Emits `body` instructions into the bytecode buffer and binds `fn_id`'s entry address.
    pub fn set_function_body(&mut self, fn_id: SymbolId, body: &[Instruction]) -> u32 {
        let addr = self.code.len() as u32;
        for inst in body {
            inst.encode(&mut self.code);
        }
        self.symbols[fn_id.0 as usize].address = addr.cast_signed();
        addr
    }

    /// Current bytecode cursor offset (useful for computing jump targets).
    pub fn code_len(&self) -> u32 {
        self.code.len() as u32
    }

    /// Assembles the binary `.DAT` buffer.
    pub fn build(self) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(50u8); // ZenGin G1/G2 .DAT version byte
        out.extend_from_slice(&(self.symbols.len() as u32).to_le_bytes());

        // Sort table (identity order).
        for i in 0..self.symbols.len() {
            out.extend_from_slice(&(i as u32).to_le_bytes());
        }

        for sym in &self.symbols {
            if sym.name.is_empty() {
                out.extend_from_slice(&0u32.to_le_bytes());
            } else {
                out.extend_from_slice(&1u32.to_le_bytes());
                out.extend_from_slice(sym.name.as_bytes());
                out.push(b'\n');
            }

            out.extend_from_slice(&sym.vary.to_le_bytes());
            let props = u32::from(sym.count & 0xFFF)
                | ((sym.data_type as u32 & 0xF) << 12)
                | ((u32::from(sym.flags.bits()) & 0x3F) << 16);
            out.extend_from_slice(&props.to_le_bytes());

            // 5 debug metadata u32 fields.
            out.extend_from_slice(&[0u8; 20]);

            if !sym.flags.contains(SymbolFlags::MEMBER) {
                match sym.data_type {
                    DataType::Float => {
                        if let SymbolValue::Floats(vals) = &sym.initial_value {
                            for &v in vals {
                                out.extend_from_slice(&v.to_le_bytes());
                            }
                        } else {
                            for _ in 0..sym.count {
                                out.extend_from_slice(&0.0f32.to_le_bytes());
                            }
                        }
                    }
                    DataType::Int => {
                        if let SymbolValue::Ints(vals) = &sym.initial_value {
                            for &v in vals {
                                out.extend_from_slice(&v.to_le_bytes());
                            }
                        } else {
                            for _ in 0..sym.count {
                                out.extend_from_slice(&0i32.to_le_bytes());
                            }
                        }
                    }
                    DataType::String => {
                        if let SymbolValue::Strings(vals) = &sym.initial_value {
                            for s in vals {
                                out.extend_from_slice(s.as_bytes());
                                out.push(b'\n');
                            }
                        } else {
                            out.extend(std::iter::repeat_n(b'\n', usize::from(sym.count)));
                        }
                    }
                    DataType::Class => {
                        out.extend_from_slice(&0i32.to_le_bytes());
                    }
                    DataType::Instance | DataType::Prototype | DataType::Function => {
                        out.extend_from_slice(&sym.address.to_le_bytes());
                    }
                    DataType::Void => {}
                }
            }

            out.extend_from_slice(&sym.parent.to_le_bytes());
        }

        out.extend_from_slice(&(self.code.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.code);
        out
    }

    fn push_sym(&mut self, def: DatSymbolDef) -> SymbolId {
        let id = SymbolId(self.symbols.len() as u32);
        self.symbols.push(def);
        id
    }

    fn push_var_sym(&mut self, name: &str, dt: DataType) -> SymbolId {
        let init = match dt {
            DataType::Int => SymbolValue::Ints(vec![0]),
            DataType::Float => SymbolValue::Floats(vec![0.0]),
            DataType::String => SymbolValue::Strings(vec![String::new()]),
            _ => SymbolValue::None,
        };
        self.push_sym(DatSymbolDef {
            name: name.to_string(),
            count: 1,
            data_type: dt,
            flags: SymbolFlags::empty(),
            vary: 0,
            parent: -1,
            address: -1,
            initial_value: init,
        })
    }
}
