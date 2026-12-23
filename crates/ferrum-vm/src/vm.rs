//! Core Daedalus VM execution engine, RAII global scopes, external dispatcher, and 8-slot registry.

use crate::error::{DiagnosticLog, ExecutionMode, VmError};
use crate::format::{DaedalusScript, DataType, SymbolId, SymbolValue};
use crate::instance::{ClassFieldLayout, InstanceArena, InstanceId, MemberId};
use crate::intrinsics::{VmRng, try_invoke_intrinsic};
use crate::opcode::{Instruction, decode_instruction};
use crate::snapshot::VmSnapshot;
use crate::stack::{CallFrame, DataStack, SavedGlobalValue, SavedLocal, StackSlot};
use std::collections::HashMap;

/// Dynamic value passed across the Rust <-> Daedalus call boundary.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum VmValue {
    #[default]
    Void,
    Int(i32),
    Float(f32),
    String(String),
    Instance(Option<InstanceId>),
}

/// Scoped overrides for built-in Daedalus global instance variables (`SELF`, `OTHER`, etc.).
#[derive(Clone, Copy, Debug, Default)]
pub struct ScopeOverrides {
    pub self_inst: Option<Option<InstanceId>>,
    pub other: Option<Option<InstanceId>>,
    pub victim: Option<Option<InstanceId>>,
    pub hero: Option<Option<InstanceId>>,
    pub item: Option<Option<InstanceId>>,
}

/// Host callback trait invoked whenever bytecode executes `BE(external_symbol)`.
pub trait ExternalDispatcher {
    fn invoke(
        &mut self,
        vm: &mut DaedalusVm,
        symbol: SymbolId,
        name: &str,
        args: &[VmValue],
    ) -> Result<VmValue, VmError>;
}

/// No-op external dispatcher returning `VmValue::Void` (useful for pure tests and probing).
#[derive(Clone, Copy, Debug, Default)]
pub struct NullDispatcher;

impl ExternalDispatcher for NullDispatcher {
    fn invoke(
        &mut self,
        _vm: &mut DaedalusVm,
        _symbol: SymbolId,
        _name: &str,
        _args: &[VmValue],
    ) -> Result<VmValue, VmError> {
        Ok(VmValue::Void)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EqualityOperand {
    Int(i32),
    Instance(Option<InstanceId>),
}

impl EqualityOperand {
    fn equals(self, other: Self) -> bool {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => a == b,
            (Self::Instance(a), Self::Instance(b)) => a == b,
            (Self::Instance(a), Self::Int(v)) | (Self::Int(v), Self::Instance(a)) => {
                if a.is_some() { v == 1 } else { v == 0 }
            }
        }
    }

    fn is_truthy(self) -> bool {
        match self {
            Self::Int(v) => v != 0,
            Self::Instance(id) => id.is_some(),
        }
    }
}

#[derive(Clone, Debug)]
enum GlobalStorage {
    None,
    Ints(Vec<i32>),
    Floats(Vec<f32>),
    Strings(Vec<String>),
    Instance(Option<InstanceId>),
}

/// Pure-Rust, Bevy-independent Daedalus stack bytecode virtual machine.
#[derive(Debug)]
pub struct DaedalusVm {
    script: DaedalusScript,
    mode: ExecutionMode,
    arena: InstanceArena,
    globals: Vec<GlobalStorage>,
    stack: DataStack,
    call_stack: Vec<CallFrame>,
    active_instance: Option<InstanceId>,
    diagnostics: DiagnosticLog,
    rng: VmRng,
    /// Maximum bytecode instructions allowed per top-level VM invocation.
    max_instructions: usize,
    /// Pre-resolved `SELF`, `OTHER`, `VICTIM`, `HERO`, and `ITEM` global symbols.
    scope_symbols: [Option<SymbolId>; 5],
    /// Reusable argument scratch for external bytecode calls.
    scratch_args: Vec<VmValue>,
}

const SCOPE_SELF: usize = 0;

/// Default per-invocation instruction budget preventing runaway script loops from freezing frames.
pub const DEFAULT_MAX_INSTRUCTIONS: usize = 1_000_000;
/// Maximum Daedalus call-stack depth before returning [`VmError::CallStackOverflow`].
pub const MAX_CALL_DEPTH: usize = 256;

impl DaedalusVm {
    /// Initializes a new VM from a parsed [`DaedalusScript`].
    pub fn new(script: DaedalusScript, mode: ExecutionMode) -> Self {
        let mut globals = Vec::with_capacity(script.symbols.len());
        for sym in &script.symbols {
            let slot = if sym.is_member() {
                GlobalStorage::None
            } else {
                match (&sym.initial_value, sym.data_type) {
                    (SymbolValue::Ints(v), _) => GlobalStorage::Ints(v.clone()),
                    (SymbolValue::Floats(v), _) => GlobalStorage::Floats(v.clone()),
                    (SymbolValue::Strings(v), _) => GlobalStorage::Strings(v.clone()),
                    (SymbolValue::None, DataType::Instance) => GlobalStorage::Instance(None),
                    (SymbolValue::None, DataType::Int) => {
                        GlobalStorage::Ints(vec![0; usize::from(sym.count.max(1))])
                    }
                    (SymbolValue::None, DataType::Float) => {
                        GlobalStorage::Floats(vec![0.0; usize::from(sym.count.max(1))])
                    }
                    (SymbolValue::None, DataType::String) => {
                        GlobalStorage::Strings(vec![String::new(); usize::from(sym.count.max(1))])
                    }
                    (SymbolValue::None, DataType::Function) if !sym.is_const() => {
                        GlobalStorage::Ints(vec![0])
                    }
                    _ => GlobalStorage::None,
                }
            };
            globals.push(slot);
        }

        let scope_symbols =
            ["SELF", "OTHER", "VICTIM", "HERO", "ITEM"].map(|name| script.find_symbol(name));

        Self {
            script,
            mode,
            arena: InstanceArena::default(),
            globals,
            stack: DataStack::default(),
            call_stack: Vec::new(),
            active_instance: None,
            diagnostics: DiagnosticLog::default(),
            rng: VmRng::default(),
            max_instructions: DEFAULT_MAX_INSTRUCTIONS,
            scope_symbols,
            scratch_args: Vec::new(),
        }
    }

    /// Overrides the per-invocation instruction budget.
    pub fn set_max_instructions(&mut self, max_instructions: usize) {
        self.max_instructions = max_instructions;
    }

    /// Current per-invocation instruction budget.
    #[must_use]
    pub fn max_instructions(&self) -> usize {
        self.max_instructions
    }

    /// Resolves a member field layout by class symbol and member name.
    fn member_field(&self, class_sym: SymbolId, member_name: &str) -> Option<ClassFieldLayout> {
        self.script
            .class_layout(class_sym)?
            .field_by_name(member_name)
            .copied()
    }

    fn cached_global_instance(&self, symbol: Option<SymbolId>) -> Option<InstanceId> {
        match symbol.and_then(|sym| self.globals.get(sym.0 as usize)) {
            Some(GlobalStorage::Instance(id)) => *id,
            _ => None,
        }
    }

    fn set_cached_global_instance(
        &mut self,
        symbol: Option<SymbolId>,
        inst: Option<InstanceId>,
    ) -> bool {
        if let Some(sym) = symbol
            && let Some(GlobalStorage::Instance(slot)) = self.globals.get_mut(sym.0 as usize)
        {
            *slot = inst;
            true
        } else {
            false
        }
    }

    pub fn script(&self) -> &DaedalusScript {
        &self.script
    }

    pub fn mode(&self) -> ExecutionMode {
        self.mode
    }

    pub fn arena(&self) -> &InstanceArena {
        &self.arena
    }

    pub fn arena_mut(&mut self) -> &mut InstanceArena {
        &mut self.arena
    }

    pub fn diagnostics(&self) -> &DiagnosticLog {
        &self.diagnostics
    }

    pub fn active_instance(&self) -> Option<InstanceId> {
        self.active_instance
    }

    pub fn call_depth(&self) -> usize {
        self.call_stack.len()
    }

    pub fn stack_depth(&self) -> usize {
        self.stack.len()
    }

    /// Reads a global `INSTANCE` symbol (e.g. `SELF`, `OTHER`, `HERO`, `ITEM`).
    pub fn get_global_instance(&self, name: &str) -> Option<InstanceId> {
        let sym = self.script.find_symbol(name)?;
        match self.globals.get(sym.0 as usize) {
            Some(GlobalStorage::Instance(id)) => *id,
            _ => None,
        }
    }

    /// Writes a global `INSTANCE` symbol (e.g. `SELF`, `OTHER`, `HERO`, `ITEM`).
    pub fn set_global_instance(&mut self, name: &str, inst: Option<InstanceId>) -> bool {
        let Some(sym) = self.script.find_symbol(name) else {
            return false;
        };
        if let Some(GlobalStorage::Instance(slot)) = self.globals.get_mut(sym.0 as usize) {
            *slot = inst;
            true
        } else {
            false
        }
    }

    /// Reads a global `INT` symbol element.
    pub fn get_global_int(&self, name: &str, index: usize) -> Option<i32> {
        let sym = self.script.find_symbol(name)?;
        match self.globals.get(sym.0 as usize) {
            Some(GlobalStorage::Ints(vals)) => vals.get(index).copied(),
            _ => None,
        }
    }

    /// Returns the Daedalus symbol of the instance `inst` (e.g. `ITMI_GOLD`).
    pub fn instance_symbol(&self, inst: InstanceId) -> Option<SymbolId> {
        self.arena.get(inst).map(|data| data.symbol)
    }

    /// Reads a global `INT` array symbol (e.g. `GIL_ATTITUDES`) as a slice.
    pub fn get_global_int_array(&self, name: &str) -> Option<&[i32]> {
        let sym = self.script.find_symbol(name)?;
        match self.globals.get(sym.0 as usize) {
            Some(GlobalStorage::Ints(vals)) => Some(vals.as_slice()),
            _ => None,
        }
    }

    /// Writes a global `INT` symbol element.
    pub fn set_global_int(&mut self, name: &str, index: usize, value: i32) -> bool {
        let Some(sym) = self.script.find_symbol(name) else {
            return false;
        };
        if let Some(GlobalStorage::Ints(vals)) = self.globals.get_mut(sym.0 as usize)
            && let Some(slot) = vals.get_mut(index)
        {
            *slot = value;
            return true;
        }
        false
    }

    /// Resolves a class member `(class_name, member_name)` into a reusable [`MemberId`].
    pub fn resolve_member(&self, class_name: &str, member_name: &str) -> Option<MemberId> {
        let class_sym = self.script.find_symbol(class_name)?;
        let layout = self.script.class_layout(class_sym)?;
        let field = layout.field_by_name(member_name)?;
        let field_slot = *layout.by_symbol.get(&field.symbol)?;
        Some(MemberId {
            class_sym,
            field_slot: u16::try_from(field_slot).ok()?,
        })
    }

    /// Reads an `INT`/function field element using a pre-resolved [`MemberId`].
    pub fn get_member_int_fast(
        &self,
        inst: InstanceId,
        member: MemberId,
        index: usize,
    ) -> Option<i32> {
        let data = self.arena.get(inst)?;
        let layout = self.script.class_layout(member.class_sym)?;
        let field = layout.fields.get(usize::from(member.field_slot))?;
        data.get_int(field, index)
    }

    /// Writes an `INT`/function field element using a pre-resolved [`MemberId`].
    pub fn set_member_int_fast(
        &mut self,
        inst: InstanceId,
        member: MemberId,
        index: usize,
        value: i32,
    ) -> bool {
        let Some(layout) = self.script.class_layout(member.class_sym) else {
            return false;
        };
        let Some(field) = layout.fields.get(usize::from(member.field_slot)).copied() else {
            return false;
        };
        self.arena
            .get_mut(inst)
            .is_some_and(|data| data.set_int(&field, index, value))
    }

    /// Reads a member `INT` field by member name (e.g. `"id"`, `"attribute"`, `"wp"`) on `inst`.
    pub fn get_member_int(&self, inst: InstanceId, member_name: &str, index: usize) -> Option<i32> {
        let data = self.arena.get(inst)?;
        let field = self.member_field(data.class_sym, member_name)?;
        data.get_int(&field, index)
    }

    /// Writes a member `INT` field by member name on `inst`.
    pub fn set_member_int(
        &mut self,
        inst: InstanceId,
        member_name: &str,
        index: usize,
        value: i32,
    ) -> bool {
        let Some(class_sym) = self.arena.get(inst).map(|d| d.class_sym) else {
            return false;
        };
        let Some(field) = self.member_field(class_sym, member_name) else {
            return false;
        };
        self.arena
            .get_mut(inst)
            .is_some_and(|d| d.set_int(&field, index, value))
    }

    /// Reads a member `FLOAT` field by member name on `inst`.
    pub fn get_member_float(
        &self,
        inst: InstanceId,
        member_name: &str,
        index: usize,
    ) -> Option<f32> {
        let data = self.arena.get(inst)?;
        let field = self.member_field(data.class_sym, member_name)?;
        data.get_float(&field, index)
    }

    /// Reads a member `STRING` field by member name on `inst`.
    pub fn get_member_string(
        &self,
        inst: InstanceId,
        member_name: &str,
        index: usize,
    ) -> Option<&str> {
        let data = self.arena.get(inst)?;
        let field = self.member_field(data.class_sym, member_name)?;
        data.get_string(&field, index)
    }

    /// Writes a member `STRING` field by member name on `inst`.
    pub fn set_member_string(
        &mut self,
        inst: InstanceId,
        member_name: &str,
        index: usize,
        value: String,
    ) -> bool {
        let Some(class_sym) = self.arena.get(inst).map(|d| d.class_sym) else {
            return false;
        };
        let Some(field) = self.member_field(class_sym, member_name) else {
            return false;
        };
        self.arena
            .get_mut(inst)
            .is_some_and(|d| d.set_string(&field, index, value))
    }

    /// Instantiates a Daedalus `INSTANCE` symbol by name and executes its constructor bytecode.
    pub fn instantiate(
        &mut self,
        symbol_name: &str,
        dispatcher: &mut dyn ExternalDispatcher,
    ) -> Result<InstanceId, VmError> {
        let sym_id = self
            .script
            .find_symbol(symbol_name)
            .ok_or_else(|| VmError::UnknownSymbol(symbol_name.to_string()))?;
        self.instantiate_by_id(sym_id, dispatcher)
    }

    /// Instantiates a Daedalus `INSTANCE` symbol by [`SymbolId`] and executes its constructor bytecode.
    pub fn instantiate_by_id(
        &mut self,
        sym_id: SymbolId,
        dispatcher: &mut dyn ExternalDispatcher,
    ) -> Result<InstanceId, VmError> {
        let sym = self
            .script
            .symbol(sym_id)
            .ok_or_else(|| VmError::UnknownSymbol(format!("#{}", sym_id.0)))?
            .clone();
        let class_sym = self
            .script
            .resolve_class_symbol(sym_id)
            .ok_or_else(|| VmError::UnknownSymbol(format!("class for {}", sym.name)))?;
        let layout = self
            .script
            .class_layout(class_sym)
            .ok_or_else(|| VmError::UnknownSymbol(format!("layout for #{}", class_sym.0)))?;

        let inst_id = self.arena.allocate(layout.allocate_data(sym_id));
        if let Some(GlobalStorage::Instance(slot)) = self.globals.get_mut(sym_id.0 as usize) {
            *slot = Some(inst_id);
        }

        if let Some(entry_addr) = sym.address {
            let prev_active = self.active_instance;
            let self_symbol = self.scope_symbols[SCOPE_SELF];
            let prev_self = self.cached_global_instance(self_symbol);
            self.active_instance = Some(inst_id);
            let _ = self.set_cached_global_instance(self_symbol, Some(inst_id));

            let run_res = self.execute_from(sym_id, entry_addr as usize, dispatcher);

            self.active_instance = prev_active;
            let _ = self.set_cached_global_instance(self_symbol, prev_self);
            run_res?;
        }

        Ok(inst_id)
    }

    /// Invokes a Daedalus script function by name with typed arguments.
    pub fn call_func(
        &mut self,
        func_name: &str,
        args: &[VmValue],
        dispatcher: &mut dyn ExternalDispatcher,
    ) -> Result<VmValue, VmError> {
        let fn_id = self
            .script
            .find_symbol(func_name)
            .ok_or_else(|| VmError::UnknownSymbol(func_name.to_string()))?;
        self.call_func_by_id(fn_id, args, dispatcher)
    }

    /// Invokes a Daedalus script function by [`SymbolId`] with typed arguments.
    pub fn call_func_by_id(
        &mut self,
        fn_id: SymbolId,
        args: &[VmValue],
        dispatcher: &mut dyn ExternalDispatcher,
    ) -> Result<VmValue, VmError> {
        let (name, is_external, address, has_return, return_type) = {
            let sym = self
                .script
                .symbol(fn_id)
                .ok_or_else(|| VmError::UnknownSymbol(format!("#{}", fn_id.0)))?;
            (
                sym.name.clone(),
                sym.is_external(),
                sym.address,
                sym.has_return(),
                sym.return_type,
            )
        };

        if is_external {
            if let Some(val) = try_invoke_intrinsic(name.as_str(), args, &mut self.rng)? {
                return Ok(val);
            }
            return dispatcher.invoke(self, fn_id, name.as_str(), args);
        }

        let Some(entry_addr) = address else {
            return Ok(VmValue::Void);
        };

        let base_sp = self.stack.len();
        for arg in args {
            self.push_vm_value(arg.clone())?;
        }

        self.execute_from(fn_id, entry_addr as usize, dispatcher)?;

        if has_return && return_type != DataType::Void {
            let ret = self.pop_typed_value(return_type, entry_addr as usize)?;
            self.stack.truncate(base_sp);
            Ok(ret)
        } else {
            self.stack.truncate(base_sp);
            Ok(VmValue::Void)
        }
    }

    /// Executes `f` with temporary `SELF`/`OTHER`/`VICTIM`/`HERO`/`ITEM` overrides,
    /// restoring previous global values unconditionally on return or error.
    pub fn with_scope<R>(
        &mut self,
        overrides: ScopeOverrides,
        f: impl FnOnce(&mut Self) -> Result<R, VmError>,
    ) -> Result<R, VmError> {
        let prev_active = self.active_instance;
        let scope_symbols = self.scope_symbols;
        let prev = scope_symbols.map(|symbol| self.cached_global_instance(symbol));

        let overrides = [
            overrides.self_inst,
            overrides.other,
            overrides.victim,
            overrides.hero,
            overrides.item,
        ];
        if let Some(v) = overrides[SCOPE_SELF] {
            self.active_instance = v;
        }
        for (index, value) in overrides.into_iter().enumerate() {
            if let Some(v) = value {
                let _ = self.set_cached_global_instance(scope_symbols[index], v);
            }
        }

        let result = f(self);

        self.active_instance = prev_active;
        for (index, value) in prev.into_iter().enumerate() {
            let _ = self.set_cached_global_instance(scope_symbols[index], value);
        }

        result
    }

    /// Captures a deterministic snapshot of mutable globals and live instances.
    pub fn snapshot(&self) -> VmSnapshot {
        let mut mutable_globals = Vec::new();
        for (idx, storage) in self.globals.iter().enumerate() {
            let sym = &self.script.symbols[idx];
            if sym.is_member() || (sym.is_const() && !matches!(storage, GlobalStorage::Instance(_)))
            {
                continue;
            }
            let val = match storage {
                GlobalStorage::Ints(v) => SymbolValue::Ints(v.clone()),
                GlobalStorage::Floats(v) => SymbolValue::Floats(v.clone()),
                GlobalStorage::Strings(v) => SymbolValue::Strings(v.clone()),
                GlobalStorage::Instance(v) => SymbolValue::Instance(*v),
                GlobalStorage::None => continue,
            };
            mutable_globals.push((sym.id, val));
        }

        VmSnapshot {
            mutable_globals,
            instances: self.arena.clone(),
        }
    }

    /// Restores mutable globals and live instances from a previously saved snapshot.
    pub fn restore(&mut self, snapshot: &VmSnapshot) -> Result<(), VmError> {
        self.arena = snapshot.instances.clone();
        for (sym_id, val) in &snapshot.mutable_globals {
            let Some(slot) = self.globals.get_mut(sym_id.0 as usize) else {
                continue;
            };
            match val {
                SymbolValue::Ints(v) => *slot = GlobalStorage::Ints(v.clone()),
                SymbolValue::Floats(v) => *slot = GlobalStorage::Floats(v.clone()),
                SymbolValue::Strings(v) => *slot = GlobalStorage::Strings(v.clone()),
                SymbolValue::Instance(v) => *slot = GlobalStorage::Instance(*v),
                SymbolValue::None => {}
            }
        }
        Ok(())
    }

    // ======================== Internal Bytecode Loop ======================== //

    fn execute_from(
        &mut self,
        fn_id: SymbolId,
        entry_pc: usize,
        dispatcher: &mut dyn ExternalDispatcher,
    ) -> Result<(), VmError> {
        let target_depth = self.call_stack.len();
        if target_depth >= MAX_CALL_DEPTH {
            return Err(VmError::CallStackOverflow {
                limit: MAX_CALL_DEPTH,
            });
        }
        let saved_locals = self.maybe_save_recursive_locals(fn_id);
        let is_function = self
            .script
            .symbol(fn_id)
            .is_some_and(|s| s.data_type == DataType::Function);
        let initial_base_sp = self.stack.len().saturating_sub(usize::from(if is_function {
            self.script.symbol(fn_id).map_or(0, |s| s.count)
        } else {
            0
        }));
        let base_sp = initial_base_sp;

        self.call_stack.push(CallFrame {
            function: fn_id,
            return_pc: usize::MAX,
            base_sp,
            saved_instance: self.active_instance,
            saved_locals,
        });

        let mut pc = entry_pc;
        let mut executed = 0usize;
        let result = loop {
            if pc >= self.script.code.len() {
                break Ok(());
            }
            if executed >= self.max_instructions {
                break Err(VmError::ExecutionLimitExceeded {
                    limit: self.max_instructions,
                });
            }
            executed += 1;
            let (inst, len) = match decode_instruction(&self.script.code, pc) {
                Ok(v) => v,
                Err(e) => break Err(e),
            };
            let next_pc = pc + len;

            match self.step_instruction(inst, pc, next_pc, dispatcher) {
                Ok(StepControl::Continue(npc)) => pc = npc,
                Ok(StepControl::Return) => {
                    let Some(frame) = self.call_stack.pop() else {
                        break Ok(());
                    };
                    self.normalize_return_stack(&frame);
                    self.restore_saved_locals(frame.saved_locals);
                    self.active_instance = frame.saved_instance;

                    if self.call_stack.len() == target_depth || frame.return_pc == usize::MAX {
                        break Ok(());
                    }
                    pc = frame.return_pc;
                }
                Err(err) => {
                    if self.mode == ExecutionMode::Lenient && !err.is_execution_limit() {
                        self.diagnostics.record_once(
                            pc,
                            "runtime_error",
                            format!("lenient recovery at pc=0x{pc:08x}: {err}"),
                        );
                        if produces_value(inst) {
                            let _ = self.stack.push(StackSlot::Int(0));
                        } else if let Instruction::Be(sym_id) = inst
                            && let Some(sym) = self.script.symbol(sym_id)
                            && sym.has_return()
                            && sym.return_type != DataType::Void
                        {
                            let default = match sym.return_type {
                                DataType::Float => StackSlot::Float(0.0),
                                DataType::String => StackSlot::String(String::new()),
                                DataType::Instance => StackSlot::Instance(None),
                                _ => StackSlot::Int(0),
                            };
                            let _ = self.stack.push(default);
                        }
                        pc = next_pc;
                    } else {
                        break Err(err);
                    }
                }
            }
        };

        // Unwind any frames pushed inside this invocation if an error occurred.
        while self.call_stack.len() > target_depth {
            if let Some(frame) = self.call_stack.pop() {
                self.restore_saved_locals(frame.saved_locals);
                self.active_instance = frame.saved_instance;
            }
        }
        if result.is_err() {
            // Failed calls must not leave partial operands/args on the shared data stack.
            self.stack.truncate(initial_base_sp);
        }

        result
    }

    fn step_instruction(
        &mut self,
        inst: Instruction,
        pc: usize,
        next_pc: usize,
        dispatcher: &mut dyn ExternalDispatcher,
    ) -> Result<StepControl, VmError> {
        match inst {
            // Binary integer arithmetic (1st pop = left `a`, 2nd pop = right `b`)
            Instruction::Add => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(a.wrapping_add(b)))?;
            }
            Instruction::Sub => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(a.wrapping_sub(b)))?;
            }
            Instruction::Mul => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(a.wrapping_mul(b)))?;
            }
            Instruction::Div => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                if b == 0 {
                    return Err(VmError::DivisionByZero { pc });
                }
                self.stack.push(StackSlot::Int(a.wrapping_div(b)))?;
            }
            Instruction::Mod => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                if b == 0 {
                    return Err(VmError::DivisionByZero { pc });
                }
                self.stack.push(StackSlot::Int(a.wrapping_rem(b)))?;
            }
            Instruction::Or => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(a | b))?;
            }
            Instruction::AndB => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(a & b))?;
            }
            Instruction::Lt => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(i32::from(a < b)))?;
            }
            Instruction::Gt => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(i32::from(a > b)))?;
            }
            Instruction::Orr => {
                let a = self.pop_truthy(pc)?;
                let b = self.pop_truthy(pc)?;
                self.stack.push(StackSlot::Int(i32::from(a || b)))?;
            }
            Instruction::And => {
                let a = self.pop_truthy(pc)?;
                let b = self.pop_truthy(pc)?;
                self.stack.push(StackSlot::Int(i32::from(a && b)))?;
            }
            Instruction::Lsl => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(a.wrapping_shl(b as u32)))?;
            }
            Instruction::Lsr => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(a.wrapping_shr(b as u32)))?;
            }
            Instruction::Lte => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(i32::from(a <= b)))?;
            }
            Instruction::Eq => {
                let a = self.pop_equality_operand(pc)?;
                let b = self.pop_equality_operand(pc)?;
                self.stack.push(StackSlot::Int(i32::from(a.equals(b))))?;
            }
            Instruction::Neq => {
                let a = self.pop_equality_operand(pc)?;
                let b = self.pop_equality_operand(pc)?;
                self.stack.push(StackSlot::Int(i32::from(!a.equals(b))))?;
            }
            Instruction::Gte => {
                let a = self.pop_int(pc)?;
                let b = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(i32::from(a >= b)))?;
            }

            // Unary ops
            Instruction::Plus => {
                let a = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(a))?;
            }
            Instruction::Negate => {
                let a = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(a.wrapping_neg()))?;
            }
            Instruction::Not => {
                let a = self.pop_truthy(pc)?;
                self.stack.push(StackSlot::Int(i32::from(!a)))?;
            }
            Instruction::Cmpl => {
                let a = self.pop_int(pc)?;
                self.stack.push(StackSlot::Int(!a))?;
            }

            // Assignments (1st pop = target Ref, 2nd pop = RHS value)
            Instruction::MovI | Instruction::MovVf => {
                let (sym, idx, ctx) = self.pop_ref(pc)?;
                let val = self.pop_int(pc)?;
                self.write_int(sym, idx, ctx, val, pc)?;
            }
            Instruction::AddMovI => {
                let (sym, idx, ctx) = self.pop_ref(pc)?;
                let rhs = self.pop_int(pc)?;
                let cur = self.read_int(sym, idx, ctx, pc)?;
                self.write_int(sym, idx, ctx, cur.wrapping_add(rhs), pc)?;
            }
            Instruction::SubMovI => {
                let (sym, idx, ctx) = self.pop_ref(pc)?;
                let rhs = self.pop_int(pc)?;
                let cur = self.read_int(sym, idx, ctx, pc)?;
                self.write_int(sym, idx, ctx, cur.wrapping_sub(rhs), pc)?;
            }
            Instruction::MulMovI => {
                let (sym, idx, ctx) = self.pop_ref(pc)?;
                let rhs = self.pop_int(pc)?;
                let cur = self.read_int(sym, idx, ctx, pc)?;
                self.write_int(sym, idx, ctx, cur.wrapping_mul(rhs), pc)?;
            }
            Instruction::DivMovI => {
                let (sym, idx, ctx) = self.pop_ref(pc)?;
                let rhs = self.pop_int(pc)?;
                if rhs == 0 {
                    return Err(VmError::DivisionByZero { pc });
                }
                let cur = self.read_int(sym, idx, ctx, pc)?;
                self.write_int(sym, idx, ctx, cur.wrapping_div(rhs), pc)?;
            }
            Instruction::MovS => {
                let (sym, idx, ctx) = self.pop_ref(pc)?;
                let val = self.pop_string(pc)?;
                self.write_string(sym, idx, ctx, val, pc)?;
            }
            Instruction::MovSs => {
                return Err(VmError::UnsupportedOpcode { pc, opcode: 71 });
            }
            Instruction::MovF => {
                let (sym, idx, ctx) = self.pop_ref(pc)?;
                let val = self.pop_float(pc)?;
                self.write_float(sym, idx, ctx, val, pc)?;
            }
            Instruction::MovVi => {
                let (sym, idx, ctx) = self.pop_ref(pc)?;
                let val = self.pop_instance(pc)?;
                self.write_instance(sym, idx, ctx, val);
            }

            // Stack pushes
            Instruction::PushI(imm) => {
                self.stack.push(StackSlot::Int(imm))?;
            }
            Instruction::PushV(sym) | Instruction::PushVi(sym) => {
                self.stack.push(StackSlot::Ref {
                    symbol: sym,
                    index: 0,
                    context: self.active_instance,
                })?;
            }
            Instruction::PushVv { symbol, index } => {
                self.stack.push(StackSlot::Ref {
                    symbol,
                    index: u16::from(index),
                    context: self.active_instance,
                })?;
            }

            // Control flow
            Instruction::Nop => {}
            Instruction::Rsr => return Ok(StepControl::Return),
            Instruction::B(addr) => return Ok(StepControl::Continue(addr as usize)),
            Instruction::Bz(addr) => {
                let cond = self.pop_truthy(pc)?;
                if !cond {
                    return Ok(StepControl::Continue(addr as usize));
                }
            }
            Instruction::GMovI(sym) => {
                self.active_instance = self.read_instance(sym);
            }
            Instruction::Bl(addr) => {
                if self.call_stack.len() >= MAX_CALL_DEPTH {
                    return Err(VmError::CallStackOverflow {
                        limit: MAX_CALL_DEPTH,
                    });
                }
                let callee = self
                    .script
                    .find_symbol_by_address(addr)
                    .unwrap_or(SymbolId(u32::MAX));
                let saved_locals = if callee.0 == u32::MAX {
                    Vec::new()
                } else {
                    self.maybe_save_recursive_locals(callee)
                };
                let param_count = self
                    .script
                    .symbol(callee)
                    .filter(|s| s.data_type == DataType::Function)
                    .map_or(0, |s| usize::from(s.count));
                let base_sp = self.stack.len().saturating_sub(param_count);

                self.call_stack.push(CallFrame {
                    function: callee,
                    return_pc: next_pc,
                    base_sp,
                    saved_instance: self.active_instance,
                    saved_locals,
                });
                return Ok(StepControl::Continue(addr as usize));
            }
            Instruction::Be(sym_id) => {
                let (name, has_return, return_type, param_count) = {
                    let sym = self
                        .script
                        .symbol(sym_id)
                        .ok_or_else(|| VmError::UnknownSymbol(format!("#{}", sym_id.0)))?;
                    (
                        sym.name.clone(),
                        sym.has_return(),
                        sym.return_type,
                        self.script.function_params(sym_id).len(),
                    )
                };
                let mut args = std::mem::take(&mut self.scratch_args);
                args.clear();
                args.resize(param_count, VmValue::Void);
                let outcome = (|| -> Result<(), VmError> {
                    // Arguments were pushed in forward order; pop in reverse order.
                    for i in (0..param_count).rev() {
                        let dt = self.script.function_params(sym_id)[i].data_type;
                        args[i] = self.pop_typed_value(dt, pc)?;
                    }

                    let ret = if let Some(val) =
                        try_invoke_intrinsic(name.as_str(), &args, &mut self.rng)?
                    {
                        val
                    } else {
                        dispatcher.invoke(self, sym_id, name.as_str(), &args)?
                    };

                    if has_return && return_type != DataType::Void {
                        self.push_vm_value(ret)?;
                    }
                    Ok(())
                })();
                self.scratch_args = args;
                outcome?;
            }
        }

        Ok(StepControl::Continue(next_pc))
    }

    fn normalize_return_stack(&mut self, frame: &CallFrame) {
        let Some(sym) = self.script.symbol(frame.function) else {
            return;
        };
        if sym.has_return() && sym.return_type != DataType::Void {
            if self.stack.len() > frame.base_sp + 1 {
                if let Ok(top) = self.stack.pop(0) {
                    self.stack.truncate(frame.base_sp);
                    let _ = self.stack.push(top);
                }
            } else if self.stack.len() <= frame.base_sp {
                let default_slot = match sym.return_type {
                    DataType::Float => StackSlot::Float(0.0),
                    DataType::String => StackSlot::String(String::new()),
                    DataType::Instance => StackSlot::Instance(None),
                    _ => StackSlot::Int(0),
                };
                let _ = self.stack.push(default_slot);
            }
        } else {
            self.stack.truncate(frame.base_sp);
        }
    }

    fn maybe_save_recursive_locals(&self, fn_id: SymbolId) -> Vec<SavedLocal> {
        let is_recursive = self.call_stack.iter().any(|f| f.function == fn_id);
        if !is_recursive {
            return Vec::new();
        }
        let mut saved = Vec::new();
        for sym in self
            .script
            .function_params(fn_id)
            .iter()
            .chain(self.script.function_locals(fn_id))
        {
            if let Some(val) = self.snapshot_global_slot(sym.id) {
                saved.push(SavedLocal {
                    symbol: sym.id,
                    value: val,
                });
            }
        }
        saved
    }

    fn snapshot_global_slot(&self, sym: SymbolId) -> Option<SavedGlobalValue> {
        match self.globals.get(sym.0 as usize)? {
            GlobalStorage::Ints(v) => Some(SavedGlobalValue::Ints(v.clone())),
            GlobalStorage::Floats(v) => Some(SavedGlobalValue::Floats(v.clone())),
            GlobalStorage::Strings(v) => Some(SavedGlobalValue::Strings(v.clone())),
            GlobalStorage::Instance(id) => Some(SavedGlobalValue::Instance(*id)),
            GlobalStorage::None => None,
        }
    }

    fn restore_saved_locals(&mut self, saved: Vec<SavedLocal>) {
        for item in saved {
            if let Some(slot) = self.globals.get_mut(item.symbol.0 as usize) {
                match item.value {
                    SavedGlobalValue::Ints(v) => *slot = GlobalStorage::Ints(v),
                    SavedGlobalValue::Floats(v) => *slot = GlobalStorage::Floats(v),
                    SavedGlobalValue::Strings(v) => *slot = GlobalStorage::Strings(v),
                    SavedGlobalValue::Instance(id) => *slot = GlobalStorage::Instance(id),
                }
            }
        }
    }

    fn push_vm_value(&mut self, val: VmValue) -> Result<(), VmError> {
        match val {
            VmValue::Void => Ok(()),
            VmValue::Int(v) => self.stack.push(StackSlot::Int(v)),
            VmValue::Float(v) => self.stack.push(StackSlot::Float(v)),
            VmValue::String(s) => self.stack.push(StackSlot::String(s)),
            VmValue::Instance(id) => self.stack.push(StackSlot::Instance(id)),
        }
    }

    fn pop_typed_value(&mut self, dt: DataType, pc: usize) -> Result<VmValue, VmError> {
        match dt {
            DataType::Float => Ok(VmValue::Float(self.pop_float(pc)?)),
            DataType::String => Ok(VmValue::String(self.pop_string(pc)?)),
            DataType::Instance => Ok(VmValue::Instance(self.pop_instance(pc)?)),
            DataType::Void => Ok(VmValue::Void),
            _ => Ok(VmValue::Int(self.pop_int(pc)?)),
        }
    }

    fn pop_truthy(&mut self, pc: usize) -> Result<bool, VmError> {
        Ok(self.pop_equality_operand(pc)?.is_truthy())
    }

    fn pop_equality_operand(&mut self, pc: usize) -> Result<EqualityOperand, VmError> {
        match self.stack.pop(pc)? {
            StackSlot::Instance(id) => Ok(EqualityOperand::Instance(id)),
            StackSlot::Int(v) => Ok(EqualityOperand::Int(v)),
            StackSlot::Float(f) => Ok(EqualityOperand::Int(f.to_bits().cast_signed())),
            StackSlot::String(_) => Ok(EqualityOperand::Int(0)),
            StackSlot::Ref {
                symbol,
                index,
                context,
            } => {
                let is_instance = self
                    .script
                    .symbol(symbol)
                    .is_some_and(|sym| sym.data_type == DataType::Instance);
                if is_instance {
                    Ok(EqualityOperand::Instance(self.read_instance(symbol)))
                } else {
                    Ok(EqualityOperand::Int(
                        self.read_int(symbol, index, context, pc)?,
                    ))
                }
            }
        }
    }

    fn pop_ref(&mut self, pc: usize) -> Result<(SymbolId, u16, Option<InstanceId>), VmError> {
        match self.stack.pop(pc)? {
            StackSlot::Ref {
                symbol,
                index,
                context,
            } => Ok((symbol, index, context)),
            _ => Err(VmError::StackUnderflow { pc }),
        }
    }

    fn pop_int(&mut self, pc: usize) -> Result<i32, VmError> {
        match self.stack.pop(pc)? {
            StackSlot::Int(v) => Ok(v),
            StackSlot::Float(f) => Ok(f.to_bits().cast_signed()),
            StackSlot::Ref {
                symbol,
                index,
                context,
            } => self.read_int(symbol, index, context, pc),
            StackSlot::Instance(_) | StackSlot::String(_) => Ok(0),
        }
    }

    fn pop_float(&mut self, pc: usize) -> Result<f32, VmError> {
        match self.stack.pop(pc)? {
            StackSlot::Float(f) => Ok(f),
            StackSlot::Int(bits) => Ok(f32::from_bits(bits.cast_unsigned())),
            StackSlot::Ref {
                symbol,
                index,
                context,
            } => self.read_float(symbol, index, context, pc),
            StackSlot::Instance(_) | StackSlot::String(_) => Ok(0.0),
        }
    }

    fn pop_string(&mut self, pc: usize) -> Result<String, VmError> {
        match self.stack.pop(pc)? {
            StackSlot::String(s) => Ok(s),
            StackSlot::Ref {
                symbol,
                index,
                context,
            } => self.read_string(symbol, index, context, pc),
            _ => Ok(String::new()),
        }
    }

    fn pop_instance(&mut self, pc: usize) -> Result<Option<InstanceId>, VmError> {
        match self.stack.pop(pc)? {
            StackSlot::Instance(id) => Ok(id),
            StackSlot::Ref { symbol, .. } => Ok(self.read_instance(symbol)),
            _ => Ok(None),
        }
    }

    fn read_int(
        &mut self,
        sym_id: SymbolId,
        index: u16,
        ctx: Option<InstanceId>,
        pc: usize,
    ) -> Result<i32, VmError> {
        let Some(sym) = self.script.symbol(sym_id) else {
            return Err(VmError::UnknownSymbol(format!("#{}", sym_id.0)));
        };
        if sym.is_member() {
            let Some(inst_id) = ctx else {
                return self.handle_null_read(pc, sym_id, 0);
            };
            let Some(data) = self.arena.get(inst_id) else {
                return self.handle_null_read(pc, sym_id, 0);
            };
            let Some(layout) = self.script.class_layout(data.class_sym) else {
                return self.handle_null_read(pc, sym_id, 0);
            };
            let Some(field) = layout.field_by_symbol(sym_id) else {
                return self.handle_null_read(pc, sym_id, 0);
            };
            return Ok(data.get_int(field, usize::from(index)).unwrap_or(0));
        }

        if (sym.data_type == DataType::Function
            || sym.data_type == DataType::Prototype
            || sym.data_type == DataType::Instance)
            && sym.is_const()
        {
            return Ok(sym_id.0.cast_signed());
        }

        match self.globals.get(sym_id.0 as usize) {
            Some(GlobalStorage::Ints(vals)) => {
                Ok(vals.get(usize::from(index)).copied().unwrap_or(0))
            }
            Some(GlobalStorage::Floats(vals)) => Ok(vals
                .get(usize::from(index))
                .copied()
                .unwrap_or(0.0)
                .to_bits()
                .cast_signed()),
            _ => Ok(0),
        }
    }

    fn write_int(
        &mut self,
        sym_id: SymbolId,
        index: u16,
        ctx: Option<InstanceId>,
        val: i32,
        pc: usize,
    ) -> Result<(), VmError> {
        let Some(sym) = self.script.symbol(sym_id) else {
            return Err(VmError::UnknownSymbol(format!("#{}", sym_id.0)));
        };
        if sym.is_const() {
            if self.mode == ExecutionMode::Strict {
                return Err(VmError::WriteToConst { symbol: sym_id.0 });
            }
            self.diagnostics.record_once(
                pc,
                "write_const",
                format!("lenient write to const symbol {}", sym.name),
            );
        }
        if sym.is_member() {
            let Some(inst_id) = ctx else {
                return self.handle_null_write(pc, sym_id);
            };
            let Some(class_sym) = self.arena.get(inst_id).map(|d| d.class_sym) else {
                return self.handle_null_write(pc, sym_id);
            };
            let Some(field) = self
                .script
                .class_layout(class_sym)
                .and_then(|l| l.field_by_symbol(sym_id))
                .copied()
            else {
                return self.handle_null_write(pc, sym_id);
            };
            if let Some(data) = self.arena.get_mut(inst_id) {
                let _ = data.set_int(&field, usize::from(index), val);
            }
            return Ok(());
        }

        if let Some(GlobalStorage::Ints(vals)) = self.globals.get_mut(sym_id.0 as usize)
            && let Some(slot) = vals.get_mut(usize::from(index))
        {
            *slot = val;
        }
        Ok(())
    }

    fn read_float(
        &mut self,
        sym_id: SymbolId,
        index: u16,
        ctx: Option<InstanceId>,
        pc: usize,
    ) -> Result<f32, VmError> {
        let Some(sym) = self.script.symbol(sym_id) else {
            return Err(VmError::UnknownSymbol(format!("#{}", sym_id.0)));
        };
        if sym.is_member() {
            let Some(inst_id) = ctx else {
                return self.handle_null_read(pc, sym_id, 0.0);
            };
            let Some(data) = self.arena.get(inst_id) else {
                return self.handle_null_read(pc, sym_id, 0.0);
            };
            let Some(layout) = self.script.class_layout(data.class_sym) else {
                return self.handle_null_read(pc, sym_id, 0.0);
            };
            let Some(field) = layout.field_by_symbol(sym_id) else {
                return self.handle_null_read(pc, sym_id, 0.0);
            };
            return Ok(data.get_float(field, usize::from(index)).unwrap_or(0.0));
        }

        match self.globals.get(sym_id.0 as usize) {
            Some(GlobalStorage::Floats(vals)) => {
                Ok(vals.get(usize::from(index)).copied().unwrap_or(0.0))
            }
            Some(GlobalStorage::Ints(vals)) => Ok(f32::from_bits(
                vals.get(usize::from(index))
                    .copied()
                    .unwrap_or(0)
                    .cast_unsigned(),
            )),
            _ => Ok(0.0),
        }
    }

    fn write_float(
        &mut self,
        sym_id: SymbolId,
        index: u16,
        ctx: Option<InstanceId>,
        val: f32,
        pc: usize,
    ) -> Result<(), VmError> {
        let Some(sym) = self.script.symbol(sym_id) else {
            return Err(VmError::UnknownSymbol(format!("#{}", sym_id.0)));
        };
        if sym.is_const() && self.mode == ExecutionMode::Strict {
            return Err(VmError::WriteToConst { symbol: sym_id.0 });
        }
        if sym.is_member() {
            let Some(inst_id) = ctx else {
                return self.handle_null_write(pc, sym_id);
            };
            let Some(class_sym) = self.arena.get(inst_id).map(|d| d.class_sym) else {
                return self.handle_null_write(pc, sym_id);
            };
            let Some(field) = self
                .script
                .class_layout(class_sym)
                .and_then(|l| l.field_by_symbol(sym_id))
                .copied()
            else {
                return self.handle_null_write(pc, sym_id);
            };
            if let Some(data) = self.arena.get_mut(inst_id) {
                let _ = data.set_float(&field, usize::from(index), val);
            }
            return Ok(());
        }

        if let Some(GlobalStorage::Floats(vals)) = self.globals.get_mut(sym_id.0 as usize)
            && let Some(slot) = vals.get_mut(usize::from(index))
        {
            *slot = val;
        }
        Ok(())
    }

    fn read_string(
        &mut self,
        sym_id: SymbolId,
        index: u16,
        ctx: Option<InstanceId>,
        pc: usize,
    ) -> Result<String, VmError> {
        let Some(sym) = self.script.symbol(sym_id) else {
            return Err(VmError::UnknownSymbol(format!("#{}", sym_id.0)));
        };
        if sym.is_member() {
            let Some(inst_id) = ctx else {
                return self.handle_null_read(pc, sym_id, String::new());
            };
            let Some(data) = self.arena.get(inst_id) else {
                return self.handle_null_read(pc, sym_id, String::new());
            };
            let Some(layout) = self.script.class_layout(data.class_sym) else {
                return self.handle_null_read(pc, sym_id, String::new());
            };
            let Some(field) = layout.field_by_symbol(sym_id) else {
                return self.handle_null_read(pc, sym_id, String::new());
            };
            return Ok(data
                .get_string(field, usize::from(index))
                .unwrap_or("")
                .to_string());
        }

        match self.globals.get(sym_id.0 as usize) {
            Some(GlobalStorage::Strings(vals)) => {
                Ok(vals.get(usize::from(index)).cloned().unwrap_or_default())
            }
            _ => Ok(String::new()),
        }
    }

    fn write_string(
        &mut self,
        sym_id: SymbolId,
        index: u16,
        ctx: Option<InstanceId>,
        val: String,
        pc: usize,
    ) -> Result<(), VmError> {
        let Some(sym) = self.script.symbol(sym_id) else {
            return Err(VmError::UnknownSymbol(format!("#{}", sym_id.0)));
        };
        if sym.is_const() && self.mode == ExecutionMode::Strict {
            return Err(VmError::WriteToConst { symbol: sym_id.0 });
        }
        if sym.is_member() {
            let Some(inst_id) = ctx else {
                return self.handle_null_write(pc, sym_id);
            };
            let Some(class_sym) = self.arena.get(inst_id).map(|d| d.class_sym) else {
                return self.handle_null_write(pc, sym_id);
            };
            let Some(field) = self
                .script
                .class_layout(class_sym)
                .and_then(|l| l.field_by_symbol(sym_id))
                .copied()
            else {
                return self.handle_null_write(pc, sym_id);
            };
            if let Some(data) = self.arena.get_mut(inst_id) {
                let _ = data.set_string(&field, usize::from(index), val);
            }
            return Ok(());
        }

        if let Some(GlobalStorage::Strings(vals)) = self.globals.get_mut(sym_id.0 as usize)
            && let Some(slot) = vals.get_mut(usize::from(index))
        {
            *slot = val;
        }
        Ok(())
    }

    fn read_instance(&self, sym_id: SymbolId) -> Option<InstanceId> {
        match self.globals.get(sym_id.0 as usize) {
            Some(GlobalStorage::Instance(id)) => *id,
            _ => None,
        }
    }

    fn write_instance(
        &mut self,
        sym_id: SymbolId,
        _index: u16,
        _ctx: Option<InstanceId>,
        val: Option<InstanceId>,
    ) {
        if let Some(GlobalStorage::Instance(slot)) = self.globals.get_mut(sym_id.0 as usize) {
            *slot = val;
        }
    }

    fn handle_null_read<T>(
        &mut self,
        pc: usize,
        sym_id: SymbolId,
        default: T,
    ) -> Result<T, VmError> {
        if self.mode == ExecutionMode::Strict {
            return Err(VmError::NullInstance {
                pc,
                symbol: sym_id.0,
            });
        }
        self.diagnostics.record_once(
            pc,
            "null_instance_read",
            format!(
                "null instance read of member #{} at pc=0x{pc:08x}",
                sym_id.0
            ),
        );
        Ok(default)
    }

    fn handle_null_write(&mut self, pc: usize, sym_id: SymbolId) -> Result<(), VmError> {
        if self.mode == ExecutionMode::Strict {
            return Err(VmError::NullInstance {
                pc,
                symbol: sym_id.0,
            });
        }
        self.diagnostics.record_once(
            pc,
            "null_instance_write",
            format!(
                "null instance write of member #{} at pc=0x{pc:08x}",
                sym_id.0
            ),
        );
        Ok(())
    }
}

enum StepControl {
    Continue(usize),
    Return,
}

const fn produces_value(inst: Instruction) -> bool {
    matches!(
        inst,
        Instruction::Add
            | Instruction::Sub
            | Instruction::Mul
            | Instruction::Div
            | Instruction::Mod
            | Instruction::Or
            | Instruction::AndB
            | Instruction::Lt
            | Instruction::Gt
            | Instruction::Orr
            | Instruction::And
            | Instruction::Lsl
            | Instruction::Lsr
            | Instruction::Lte
            | Instruction::Eq
            | Instruction::Neq
            | Instruction::Gte
            | Instruction::Plus
            | Instruction::Negate
            | Instruction::Not
            | Instruction::Cmpl
            | Instruction::PushI(_)
            | Instruction::PushV(_)
            | Instruction::PushVi(_)
            | Instruction::PushVv { .. }
    )
}

/// Identifies each of the 8 standard compiled `.DAT` script domains.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ScriptSlot {
    Gothic = 0,
    Menu = 1,
    Sfx = 2,
    Music = 3,
    ParticleFx = 4,
    VisualFx = 5,
    Camera = 6,
    Fight = 7,
}

impl ScriptSlot {
    /// Parses a slot name (e.g. `"gothic"`, `"menu"`, `"sfx"`).
    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "gothic" => Some(Self::Gothic),
            "menu" => Some(Self::Menu),
            "sfx" => Some(Self::Sfx),
            "music" => Some(Self::Music),
            "particlefx" | "pfx" => Some(Self::ParticleFx),
            "visualfx" | "vfx" => Some(Self::VisualFx),
            "camera" => Some(Self::Camera),
            "fight" => Some(Self::Fight),
            _ => None,
        }
    }
}

/// Registry holding all 8 compiled `.DAT` VM instances.
#[derive(Debug, Default)]
pub struct DaedalusRegistry {
    vms: HashMap<ScriptSlot, DaedalusVm>,
}

impl DaedalusRegistry {
    pub fn insert(&mut self, slot: ScriptSlot, vm: DaedalusVm) {
        self.vms.insert(slot, vm);
    }

    pub fn get(&self, slot: ScriptSlot) -> Option<&DaedalusVm> {
        self.vms.get(&slot)
    }

    pub fn get_mut(&mut self, slot: ScriptSlot) -> Option<&mut DaedalusVm> {
        self.vms.get_mut(&slot)
    }

    /// Temporarily removes `slot` so another slot can be borrowed alongside it.
    pub fn take(&mut self, slot: ScriptSlot) -> Option<DaedalusVm> {
        self.vms.remove(&slot)
    }
}
