//! Daedalus `C_INFO` dialogue catalog indexing and lookup.

use bevy_ecs::prelude::Resource;
use ferrum_vm::{DaedalusVm, DataType, InstanceId, NullDispatcher, SymbolId};

/// Decoded `C_INFO` instance entry used to populate and resolve NPC conversations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogInfoEntry {
    pub symbol: SymbolId,
    pub instance: InstanceId,
    pub npc_symbol: SymbolId,
    pub nr: i32,
    pub important: bool,
    pub permanent: bool,
    pub condition_fn: SymbolId,
    pub information_fn: SymbolId,
    pub description: String,
}

/// Pre-indexed `C_INFO` table sorted by `nr`, grouped by owning NPC symbol.
#[derive(Clone, Debug, Default)]
pub struct DialogInfoCatalog {
    entries: Vec<DialogInfoEntry>,
}

impl DialogInfoCatalog {
    /// Scans `vm` for every `C_INFO` instance and materializes its dialogue metadata.
    pub fn build(vm: &mut DaedalusVm) -> Self {
        let Some(class_id) = vm.script().find_symbol("C_INFO") else {
            return Self::default();
        };
        let info_ids: Vec<SymbolId> = vm
            .script()
            .symbols
            .iter()
            .filter(|sym| {
                sym.data_type == DataType::Instance
                    && vm.script().resolve_class_symbol(sym.id) == Some(class_id)
            })
            .map(|sym| sym.id)
            .collect();

        let mut entries = Vec::with_capacity(info_ids.len());
        let mut null = NullDispatcher;
        for symbol in info_ids {
            let Ok(instance) = vm.instantiate_by_id(symbol, &mut null) else {
                continue;
            };
            let npc_raw = vm.get_member_int(instance, "npc", 0).unwrap_or(0);
            let nr = vm.get_member_int(instance, "nr", 0).unwrap_or(0);
            let important = vm.get_member_int(instance, "important", 0).unwrap_or(0) != 0;
            let permanent = vm.get_member_int(instance, "permanent", 0).unwrap_or(0) != 0;
            let condition_raw = vm.get_member_int(instance, "condition", 0).unwrap_or(0);
            let information_raw = vm.get_member_int(instance, "information", 0).unwrap_or(0);
            let description = vm
                .get_member_string(instance, "description", 0)
                .unwrap_or("")
                .to_string();
            if npc_raw <= 0 {
                continue;
            }
            entries.push(DialogInfoEntry {
                symbol,
                instance,
                npc_symbol: SymbolId(npc_raw as u32),
                nr,
                important,
                permanent,
                condition_fn: SymbolId(condition_raw.max(0) as u32),
                information_fn: SymbolId(information_raw.max(0) as u32),
                description,
            });
        }
        entries.sort_by_key(|entry| (entry.npc_symbol.0, entry.nr, entry.symbol.0));
        Self { entries }
    }

    /// Returns all dialogue entries owned by `npc_symbol` in `nr` order as a zero-copy slice.
    pub fn for_npc(&self, npc_symbol: SymbolId) -> &[DialogInfoEntry] {
        let start = self
            .entries
            .partition_point(|entry| entry.npc_symbol.0 < npc_symbol.0);
        let end = self
            .entries
            .partition_point(|entry| entry.npc_symbol.0 <= npc_symbol.0);
        &self.entries[start..end]
    }

    /// Returns all indexed `C_INFO` entries.
    pub fn entries(&self) -> &[DialogInfoEntry] {
        &self.entries
    }

    /// Returns the total number of indexed dialogue entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no dialogue entries are indexed.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Bevy resource wrapper holding the startup-built [`DialogInfoCatalog`].
#[derive(Resource, Clone, Debug, Default)]
pub struct DialogInfoCatalogResource(pub DialogInfoCatalog);

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use ferrum_testkit::DatBuilder;
    use ferrum_vm::{ExecutionMode, Instruction, parse_dat};

    fn build_info_dat() -> Vec<u8> {
        let mut b = DatBuilder::new();
        let c_info = b.add_class("C_INFO");
        let m_npc = b.add_member(c_info, "npc", DataType::Int, 1);
        let m_nr = b.add_member(c_info, "nr", DataType::Int, 1);
        let m_important = b.add_member(c_info, "important", DataType::Int, 1);
        let m_permanent = b.add_member(c_info, "permanent", DataType::Int, 1);
        let m_condition = b.add_member(c_info, "condition", DataType::Int, 1);
        let m_information = b.add_member(c_info, "information", DataType::Int, 1);
        let m_description = b.add_member(c_info, "description", DataType::String, 1);
        let description_text = b.add_string("INFO_TEXT", vec!["Speak to me".to_string()], true);

        let mut instance = |name: &str, npc: i32, nr: i32, important: i32| {
            b.add_instance_def(
                name,
                c_info,
                &[
                    Instruction::PushI(npc),
                    Instruction::PushV(m_npc),
                    Instruction::MovI,
                    Instruction::PushI(nr),
                    Instruction::PushV(m_nr),
                    Instruction::MovI,
                    Instruction::PushI(important),
                    Instruction::PushV(m_important),
                    Instruction::MovI,
                    Instruction::PushI(1),
                    Instruction::PushV(m_permanent),
                    Instruction::MovI,
                    Instruction::PushI(100 + nr),
                    Instruction::PushV(m_condition),
                    Instruction::MovI,
                    Instruction::PushI(200 + nr),
                    Instruction::PushV(m_information),
                    Instruction::MovI,
                    Instruction::PushV(description_text),
                    Instruction::PushV(m_description),
                    Instruction::MovS,
                    Instruction::Rsr,
                ],
            );
        };
        instance("INFO_HIGH", 7, 20, 1);
        instance("INFO_LOW", 7, 5, 0);
        instance("INFO_OTHER", 9, 3, 1);
        instance("INFO_INVALID", 0, 1, 1);
        b.build()
    }

    #[test]
    fn catalog_groups_by_npc_and_sorts_by_nr() {
        let script = parse_dat(&build_info_dat()).expect("synthetic DAT parses");
        let mut vm = DaedalusVm::new(script, ExecutionMode::Strict);
        let catalog = DialogInfoCatalog::build(&mut vm);

        assert_eq!(catalog.len(), 3, "invalid npc<=0 entries must be skipped");
        let diego = vm.script().find_symbol("INFO_HIGH").expect("INFO_HIGH");
        let diego_npc = catalog
            .entries()
            .iter()
            .find(|e| e.symbol == diego)
            .expect("INFO_HIGH indexed");
        assert_eq!(diego_npc.npc_symbol, SymbolId(7));
        assert_eq!(diego_npc.nr, 20);
        assert!(diego_npc.important);
        assert!(diego_npc.permanent);
        assert_eq!(diego_npc.condition_fn, SymbolId(120));
        assert_eq!(diego_npc.information_fn, SymbolId(220));

        let for_diego = catalog.for_npc(SymbolId(7));
        assert_eq!(for_diego.len(), 2);
        assert_eq!(for_diego[0].nr, 5);
        assert_eq!(for_diego[1].nr, 20);
        assert_eq!(for_diego[0].condition_fn, SymbolId(105));
    }

    #[test]
    fn catalog_copies_description_from_member() {
        let script = parse_dat(&build_info_dat()).expect("synthetic DAT parses");
        let mut vm = DaedalusVm::new(script, ExecutionMode::Strict);
        let catalog = DialogInfoCatalog::build(&mut vm);

        let sym = vm.script().find_symbol("INFO_OTHER").expect("INFO_OTHER");
        let entry = catalog
            .entries()
            .iter()
            .find(|e| e.symbol == sym)
            .expect("INFO_OTHER indexed");
        assert_eq!(entry.description, "Speak to me");
        assert!(vm.set_member_string(entry.instance, "description", 0, "Hi there".into()));
        assert_eq!(
            vm.get_member_string(entry.instance, "description", 0),
            Some("Hi there")
        );
    }
}
