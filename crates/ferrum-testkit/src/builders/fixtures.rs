//! High-level Daedalus fixture builders for common test scenarios.

use ferrum_vm::{DataType, Instruction};

use crate::builders::DatBuilder;

/// Builds a synthetic Gothic `.DAT` with a configurable NPC archetype and startup hook.
#[derive(Clone, Debug)]
pub struct NpcDatFixture {
    pub symbol: String,
    pub name: String,
    pub guild: i32,
    pub hp: i32,
    pub waypoint: String,
    pub visual: String,
}

impl Default for NpcDatFixture {
    fn default() -> Self {
        Self {
            symbol: "VLK_100_TEST".to_string(),
            name: "Test NPC".to_string(),
            guild: 1,
            hp: 100,
            waypoint: "WP_START".to_string(),
            visual: "HUMANS.MDS".to_string(),
        }
    }
}

impl NpcDatFixture {
    #[must_use]
    pub fn new(symbol: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            symbol: symbol.into(),
            name: name.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn guild(mut self, guild: i32) -> Self {
        self.guild = guild;
        self
    }

    #[must_use]
    pub fn hp(mut self, hp: i32) -> Self {
        self.hp = hp;
        self
    }

    #[must_use]
    pub fn waypoint(mut self, waypoint: impl Into<String>) -> Self {
        self.waypoint = waypoint.into();
        self
    }

    #[must_use]
    pub fn visual(mut self, visual: impl Into<String>) -> Self {
        self.visual = visual.into();
        self
    }

    /// Emits a `.DAT` containing the NPC class, attributes, and instance definition.
    #[must_use]
    pub fn build(&self) -> Vec<u8> {
        let mut b = DatBuilder::new();
        let cls = b.add_class("C_NPC");
        let m_name = b.add_member(cls, "name", DataType::String, 1);
        let m_guild = b.add_member(cls, "guild", DataType::Int, 1);
        let m_attr = b.add_member(cls, "attribute", DataType::Int, 8);
        let _ = b.add_instance_var("SELF", cls);
        let s_name = b.add_string("NPC_NAME", vec![self.name.clone()], true);
        b.add_instance_def(
            &self.symbol,
            cls,
            &[
                Instruction::PushV(s_name),
                Instruction::PushV(m_name),
                Instruction::MovS,
                Instruction::PushI(self.guild),
                Instruction::PushV(m_guild),
                Instruction::MovI,
                Instruction::PushI(self.hp),
                Instruction::PushV(m_attr),
                Instruction::PushI(0x4D4F_5649),
                Instruction::MovI,
                Instruction::Rsr,
            ],
        );
        b.build()
    }
}

/// Minimal configurable dialog fixture builder.
#[derive(Clone, Debug)]
pub struct DialogDatFixture {
    pub npc_symbol: String,
    pub info_symbol: String,
    pub description: String,
}

impl Default for DialogDatFixture {
    fn default() -> Self {
        Self {
            npc_symbol: "VLK_100_TEST".to_string(),
            info_symbol: "INFO_TEST".to_string(),
            description: "Test info".to_string(),
        }
    }
}

impl DialogDatFixture {
    #[must_use]
    pub fn new(npc_symbol: impl Into<String>, info_symbol: impl Into<String>) -> Self {
        Self {
            npc_symbol: npc_symbol.into(),
            info_symbol: info_symbol.into(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Emits a `.DAT` with `C_NPC` and `C_INFO` classes and one info instance.
    #[must_use]
    pub fn build(&self) -> Vec<u8> {
        let mut b = DatBuilder::new();
        let npc = b.add_class("C_NPC");
        let _ = b.add_member(npc, "name", DataType::String, 1);
        b.add_instance_def(&self.npc_symbol, npc, &[Instruction::Rsr]);
        let info = b.add_class("C_INFO");
        let m_desc = b.add_member(info, "description", DataType::String, 1);
        let m_nr = b.add_member(info, "nr", DataType::Int, 1);
        let desc = b.add_string("INFO_DESC", vec![self.description.clone()], true);
        b.add_instance_def(
            &self.info_symbol,
            info,
            &[
                Instruction::PushV(desc),
                Instruction::PushV(m_desc),
                Instruction::MovS,
                Instruction::PushI(1),
                Instruction::PushV(m_nr),
                Instruction::MovI,
                Instruction::Rsr,
            ],
        );
        b.build()
    }
}

/// Minimal fixture emitting `MENU.DAT` bytecode with named menu entries.
#[derive(Clone, Debug, Default)]
pub struct MenuDatFixture {
    pub items: Vec<(String, String)>,
}

impl MenuDatFixture {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn item(mut self, id: impl Into<String>, label: impl Into<String>) -> Self {
        self.items.push((id.into(), label.into()));
        self
    }

    /// Emits a `.DAT` containing `C_MENU` instances for each configured item.
    #[must_use]
    pub fn build(&self) -> Vec<u8> {
        let mut b = DatBuilder::new();
        let cls = b.add_class("C_MENU");
        let _ = b.add_member(cls, "back", DataType::String, 1);
        let mut symbols: Vec<String> = Vec::new();
        for (id, _) in &self.items {
            symbols.push(id.clone());
        }
        for (idx, id) in self.items.iter().enumerate() {
            let text_key = format!("MENU_TEXT_{idx}");
            let _ = b.add_string(&text_key, vec![id.1.clone()], true);
            b.add_instance_def(&format!("MENU_{}", id.0), cls, &[Instruction::Rsr]);
        }
        b.build()
    }
}
