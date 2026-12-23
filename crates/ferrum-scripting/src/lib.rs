//! Dual-VM Luau scripting host, scoped ABI, command buffer, and `.d.luau` codegen.

pub mod camera_dat;
pub mod commands;
pub mod config;
pub mod context;
pub mod dialog;
pub mod error;
pub mod events;
pub mod menu;
pub mod music_dat;
pub mod runtime;
pub mod sfx_dat;
pub mod typegen;
pub mod vec_bridge;

use std::collections::HashMap;

use bevy_app::{App, Plugin};
use bevy_ecs::prelude::{Component, Entity, ReflectComponent, Resource};
use bevy_reflect::Reflect;

pub use camera_dat::{camera_presets_from_script, is_canonical_camera_preset, load_camera_presets};
pub use commands::{CameraRigSpec, CommandBuffer, EngineCommand, EngineSetting};
pub use config::{GameplayConfig, HeroSpawnConfig, ItemCategories};
pub use context::{
    BridgeActor, BridgeAudioZone, BridgeEntityKind, BridgeItem, BridgeVob, BridgeWorld,
    BridgeWorldIndex, MAX_BRIDGE_DEPTH, TickContext, WorldReadView, value_as_vec3,
};
pub use dialog::{DialogInfoCatalog, DialogInfoCatalogResource, DialogInfoEntry};
pub use error::ScriptError;
pub use events::{HeroAction, ScriptEvent, ScriptEventQueue};
pub use ferrum_vm::{
    DaedalusRegistry, DaedalusVm, ExecutionMode, InstanceId, NullDispatcher, ScriptSlot, SymbolId,
    parse_dat,
};
pub use menu::load_menu_dat;
pub use music_dat::{load_music_table, music_table_from_script};
pub use runtime::{DaedalusRegistryResource, LuauRuntime, ScriptConfig};
pub use sfx_dat::{load_sfx_table, sfx_table_from_script};
pub use typegen::{
    AbiParam, AbiSignature, ENGINE_ABI_SIGNATURES, emit_definitions, emit_state_definitions,
    emit_state_module,
};
pub use vec_bridge::{
    entity_bits_from_instance, entity_from_instance_bits, handle_bits_to_luau,
    instance_bits_from_entity_bits, luau_to_handle_bits, luau_to_vec3, pack_entity,
    pack_entity_luau, pack_instance, pack_instance_luau, unpack_entity, unpack_entity_luau,
    unpack_instance, unpack_instance_luau, vec3_to_luau,
};

/// Persistent ECS link associating an actor or item entity with its `ferrum-vm` [`InstanceId`].
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct DaedalusRef {
    pub index: u32,
    pub generation: u32,
}

impl From<InstanceId> for DaedalusRef {
    fn from(id: InstanceId) -> Self {
        Self {
            index: id.index,
            generation: id.generation,
        }
    }
}

impl From<DaedalusRef> for InstanceId {
    fn from(r: DaedalusRef) -> Self {
        Self {
            index: r.index,
            generation: r.generation,
        }
    }
}

/// Bidirectional map between live Daedalus [`InstanceId`] handles and Bevy [`Entity`] handles.
///
/// Script commands carry packed `InstanceId` values as raw entity bits; [`Self::resolve`]
/// translates those back to the spawned ECS entity before command application.
#[derive(Resource, Debug, Default)]
pub struct InstanceEntityMap {
    by_instance: HashMap<u64, Entity>,
    by_entity: HashMap<Entity, u64>,
}

impl InstanceEntityMap {
    /// Registers (or updates) the ECS entity that owns Daedalus instance `id`.
    pub fn register(&mut self, id: InstanceId, entity: Entity) {
        let key = entity_bits_from_instance(pack_instance(id));
        if let Some(previous) = self.by_instance.insert(key, entity) {
            self.by_entity.remove(&previous);
        }
        self.by_entity.insert(entity, key);
    }

    /// Removes any mapping for `entity`.
    pub fn unregister(&mut self, entity: Entity) {
        if let Some(key) = self.by_entity.remove(&entity) {
            self.by_instance.remove(&key);
        }
    }

    /// Resolves a raw command entity handle (packed `InstanceId`) to the live ECS entity,
    /// returning `None` for unresolved synthetic handles instead of panicking downstream.
    #[must_use]
    pub fn resolve(&self, raw: Entity) -> Option<Entity> {
        self.by_instance.get(&raw.to_bits()).copied()
    }

    /// Looks up the ECS entity for a Daedalus instance.
    pub fn entity_for(&self, id: InstanceId) -> Option<Entity> {
        self.by_instance
            .get(&entity_bits_from_instance(pack_instance(id)))
            .copied()
    }

    /// Looks up the Daedalus instance owned by an ECS entity.
    pub fn instance_for(&self, entity: Entity) -> Option<InstanceId> {
        self.by_entity
            .get(&entity)
            .copied()
            .map(|bits| unpack_instance(instance_bits_from_entity_bits(bits)))
    }

    /// Returns the number of registered instance links.
    pub fn len(&self) -> usize {
        self.by_instance.len()
    }

    /// Returns `true` if no links are registered.
    pub fn is_empty(&self) -> bool {
        self.by_instance.is_empty()
    }
}

/// Registers scripting resources (`CommandBuffer`, `ScriptEventQueue`, `DaedalusRegistryResource`).
///
/// The game shell owns the single deterministic `SimSet::ScriptTick` producer and `ApplyCommands`
/// consumer; this plugin only initializes shared bridge resources.
#[derive(Debug, Default, Clone)]
pub struct ScriptingPlugin {
    pub config: ScriptConfig,
}

impl Plugin for ScriptingPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.config.clone());
        app.init_resource::<CommandBuffer>()
            .init_resource::<ScriptEventQueue>()
            .init_resource::<DaedalusRegistryResource>()
            .init_resource::<InstanceEntityMap>()
            .init_resource::<DialogInfoCatalogResource>()
            .register_type::<DaedalusRef>();
    }
}
