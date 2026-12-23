//! Stack-borrowed [`TickContext`] passed safely into Luau via `mlua::Lua::scope` (zero `Arc<Mutex>`).

use bevy_ecs::prelude::Entity;
use bevy_transform::components::Transform;
use compact_str::CompactString;
use ferrum_assets::CutsceneLibraryAsset;
use ferrum_audio::TransitionTiming;
use ferrum_core::{
    ActorIntent, EquipSlot, FreePointId, GameVersion, TriggerKind, WaypointId, WorldClock,
};
use ferrum_kinematics::{CollisionMask, CollisionWorld, ProjectileKind};
use ferrum_render::{CameraMode, FxAnchor};
use ferrum_ui::{
    PanelContent, PanelRow, PanelRowStyle, UiDialogChoice, UiFocusPrompt, UiInventorySlot,
    UiMenuItem, UiPanel, UiPatch, UiQuestEntry, UiStatBar,
};
use ferrum_vm::{
    DaedalusRegistry, DaedalusVm, DataType, ExternalDispatcher, InstanceId, MemberId,
    ScopeOverrides, ScriptSlot, SymbolId, VmError, VmValue,
};
use ferrum_world::{BspIndex, FreePointRegistry, PathScratch, SectorTable, VobId, WayNet};
use glam::{Quat, Vec3};
use mlua::{FromLua, Function, Lua, MultiValue, Scope, Table, Value};

use crate::commands::{CameraRigSpec, EngineCommand, EngineSetting};
use crate::dialog::DialogInfoCatalog;
use crate::vec_bridge::{
    entity_from_instance_bits, handle_bits_to_luau, luau_to_handle_bits, luau_to_vec3,
    pack_instance_luau, unpack_instance, unpack_instance_luau, vec3_to_luau,
};

/// Hard cap on nested Luau <-> Daedalus cross-VM re-entrancy depth.
pub const MAX_BRIDGE_DEPTH: u32 = 32;

/// Read-only view of world spatial indices borrowed for one deterministic tick.
#[derive(Clone, Copy, Debug)]
pub struct WorldReadView<'a> {
    pub waynet: &'a WayNet,
    pub sectors: &'a SectorTable,
}

/// Entity category returned by `engine.world.query_sphere`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BridgeEntityKind {
    Actor,
    Vob,
    Item,
}

/// Read-only actor pose/stat snapshot exposed to Luau on demand.
#[derive(Clone, Debug)]
pub struct BridgeActor {
    pub entity: Entity,
    pub instance: InstanceId,
    pub name: CompactString,
    pub pos: Vec3,
    pub forward: Vec3,
    pub yaw: f32,
    pub velocity: Vec3,
    pub motor_state: CompactString,
    pub occupying_vob: Option<u32>,
    pub guild: i32,
    pub is_human: bool,
    pub hp: f32,
    pub max_hp: f32,
}

/// Read-only VOB/item descriptor exposed to Luau focus and interaction modules.
#[derive(Clone, Debug)]
pub struct BridgeVob {
    pub entity: Entity,
    pub id: VobId,
    pub kind: BridgeEntityKind,
    pub instance: Option<InstanceId>,
    pub scheme: CompactString,
    pub class_name: CompactString,
    pub focus_name: CompactString,
    pub pos: Vec3,
    pub bottom_y: f32,
    pub top_y: f32,
    pub state: u8,
    pub state_count: u8,
    pub locked: bool,
    pub key_instance: CompactString,
    pub pick_sequence: CompactString,
    pub use_with_item: CompactString,
    pub trigger_target: CompactString,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
}

/// Read-only acoustic/music zone row exposed to Luau music policy.
#[derive(Clone, Debug)]
pub struct BridgeAudioZone {
    pub min: Vec3,
    pub max: Vec3,
    pub prefix: CompactString,
    pub priority: i32,
    pub is_default: bool,
}

/// Read-only inventory item row exposed to Luau UI/action modules.
#[derive(Clone, Debug)]
pub struct BridgeItem {
    pub instance: InstanceId,
    pub owner: Option<InstanceId>,
    pub owner_vob: Option<u32>,
    pub name: CompactString,
    pub visual: CompactString,
    pub stack_count: u32,
    pub item_type: i32,
    pub mainflag: i32,
    pub equip_slot: CompactString,
    pub equipped: bool,
    pub symbol: u32,
}

/// Reusable O(1) lookup indices over a `BridgeWorld` snapshot.
#[derive(Clone, Debug, Default)]
pub struct BridgeWorldIndex {
    actors_by_instance: std::collections::HashMap<InstanceId, usize>,
    vobs_by_id: std::collections::HashMap<u32, usize>,
    vobs_by_instance: std::collections::HashMap<InstanceId, usize>,
    item_counts: std::collections::HashMap<(InstanceId, u32), u32>,
    vob_item_counts: std::collections::HashMap<(u32, u32), u32>,
}

impl BridgeWorldIndex {
    /// Clears all indices while preserving map capacity.
    pub fn clear(&mut self) {
        self.actors_by_instance.clear();
        self.vobs_by_id.clear();
        self.vobs_by_instance.clear();
        self.item_counts.clear();
        self.vob_item_counts.clear();
    }

    /// Accumulates stack counts for an actor-owned or container-owned item.
    pub fn index_item(
        &mut self,
        owner: Option<InstanceId>,
        owner_vob: Option<u32>,
        symbol: u32,
        count: u32,
    ) {
        if symbol == 0 {
            return;
        }
        if let Some(owner) = owner {
            *self.item_counts.entry((owner, symbol)).or_default() += count;
        }
        if let Some(vob) = owner_vob {
            *self.vob_item_counts.entry((vob, symbol)).or_default() += count;
        }
    }

    /// Registers the slice position of an actor instance.
    pub fn index_actor(&mut self, instance: InstanceId, slice_index: usize) {
        self.actors_by_instance.insert(instance, slice_index);
    }

    /// Registers the slice position of a VOB ID and optional Daedalus instance.
    pub fn index_vob(&mut self, vob_id: VobId, instance: Option<InstanceId>, slice_index: usize) {
        self.vobs_by_id.insert(vob_id.0, slice_index);
        if let Some(instance) = instance {
            self.vobs_by_instance.insert(instance, slice_index);
        }
    }
}

/// Complete read-only ECS snapshot passed into one deterministic script tick.
#[derive(Clone, Debug, Default)]
pub struct BridgeWorld<'a> {
    pub hero: Option<BridgeActor>,
    pub actors: &'a [BridgeActor],
    pub vobs: &'a [BridgeVob],
    pub items: &'a [BridgeItem],
    pub audio_zones: &'a [BridgeAudioZone],
    pub menu_items: &'a [UiMenuItem],
    pub bsp: Option<&'a BspIndex>,
    pub cutscenes: Option<&'a CutsceneLibraryAsset>,
    pub index: Option<&'a BridgeWorldIndex>,
}

impl BridgeWorld<'_> {
    /// O(1) actor lookup by Daedalus instance with a linear fallback for index-less snapshots.
    #[must_use]
    pub fn actor(&self, instance: InstanceId) -> Option<&BridgeActor> {
        if let Some(hero) = &self.hero
            && hero.instance == instance
        {
            return Some(hero);
        }
        if let Some(index) = self.index
            && let Some(&slot) = index.actors_by_instance.get(&instance)
            && let Some(actor) = self.actors.get(slot)
        {
            return Some(actor);
        }
        self.actors.iter().find(|actor| actor.instance == instance)
    }

    /// O(1) VOB lookup by `VobId`.
    #[must_use]
    pub fn vob_by_id(&self, vob_id: u32) -> Option<&BridgeVob> {
        if let Some(index) = self.index
            && let Some(&slot) = index.vobs_by_id.get(&vob_id)
            && let Some(vob) = self.vobs.get(slot)
        {
            return Some(vob);
        }
        self.vobs.iter().find(|vob| vob.id.0 == vob_id)
    }

    /// O(1) VOB/item lookup by Daedalus instance.
    #[must_use]
    pub fn vob_by_instance(&self, instance: InstanceId) -> Option<&BridgeVob> {
        if let Some(index) = self.index
            && let Some(&slot) = index.vobs_by_instance.get(&instance)
            && let Some(vob) = self.vobs.get(slot)
        {
            return Some(vob);
        }
        self.vobs.iter().find(|vob| vob.instance == Some(instance))
    }

    /// Returns total stack count of item symbol owned by an actor.
    #[must_use]
    pub fn item_count(&self, owner: InstanceId, symbol: u32) -> u32 {
        if let Some(index) = self.index {
            return index
                .item_counts
                .get(&(owner, symbol))
                .copied()
                .unwrap_or(0);
        }
        self.items
            .iter()
            .filter(|item| item.owner == Some(owner) && item.symbol == symbol)
            .map(|item| item.stack_count)
            .sum()
    }

    /// Returns total stack count of item symbol stored in a container VOB.
    #[must_use]
    pub fn vob_item_count(&self, vob_id: u32, symbol: u32) -> u32 {
        if let Some(index) = self.index {
            return index
                .vob_item_counts
                .get(&(vob_id, symbol))
                .copied()
                .unwrap_or(0);
        }
        self.items
            .iter()
            .filter(|item| item.owner_vob == Some(vob_id) && item.symbol == symbol)
            .map(|item| item.stack_count)
            .sum()
    }
}

/// Stack-lived mutable context exposed inside `mlua::Lua::scope` for a single `SimSet::ScriptTick`.
///
/// Automatically invalidated when the scope exits; never `'static`, never wrapped in `Arc<Mutex>`.
#[derive(Debug)]
pub struct TickContext<'a> {
    pub game_version: GameVersion,
    pub clock: &'a WorldClock,
    pub world_view: WorldReadView<'a>,
    pub free_points: &'a mut FreePointRegistry,
    pub collision: &'a CollisionWorld,
    pub vm_registry: &'a mut DaedalusRegistry,
    pub commands: &'a mut Vec<EngineCommand>,
    pub dialog_infos: Option<&'a DialogInfoCatalog>,
    pub bridge_depth: u32,
    pub bridge: Option<&'a BridgeWorld<'a>>,
}

pub(crate) enum VmAccess<'a> {
    Registry(&'a mut DaedalusRegistry),
    Active {
        slot: ScriptSlot,
        vm: &'a mut DaedalusVm,
        /// All other slots stay borrowable during an external callback (active slot is
        /// temporarily removed from this registry to avoid aliasing).
        others: Option<&'a mut DaedalusRegistry>,
    },
}

/// Unified stack-lived borrow backing both top-level `TickContext` and nested
/// Daedalus -> Luau external callbacks.
pub(crate) struct BridgeContext<'a> {
    pub(crate) game_version: GameVersion,
    pub(crate) clock: &'a WorldClock,
    pub(crate) world_view: WorldReadView<'a>,
    pub(crate) free_points: &'a mut FreePointRegistry,
    pub(crate) collision: &'a CollisionWorld,
    pub(crate) vm_access: VmAccess<'a>,
    pub(crate) commands: &'a mut Vec<EngineCommand>,
    pub(crate) dialog_infos: Option<&'a DialogInfoCatalog>,
    pub(crate) bridge_depth: u32,
    pub(crate) bridge: Option<&'a BridgeWorld<'a>>,
    pub(crate) path_scratch: PathScratch,
    pub(crate) path_buf: Vec<WaypointId>,
}

impl<'a> BridgeContext<'a> {
    pub(crate) fn from_tick(ctx: &'a mut TickContext<'_>) -> Self {
        Self {
            game_version: ctx.game_version,
            clock: ctx.clock,
            world_view: ctx.world_view,
            free_points: &mut *ctx.free_points,
            collision: ctx.collision,
            vm_access: VmAccess::Registry(ctx.vm_registry),
            commands: ctx.commands,
            dialog_infos: ctx.dialog_infos,
            bridge_depth: ctx.bridge_depth,
            bridge: ctx.bridge,
            path_scratch: PathScratch::default(),
            path_buf: Vec::new(),
        }
    }

    fn vm(&self, slot_name: &str) -> Option<&DaedalusVm> {
        let slot = ScriptSlot::from_name(slot_name)?;
        self.vm_slot(slot)
    }

    fn vm_slot(&self, slot: ScriptSlot) -> Option<&DaedalusVm> {
        match &self.vm_access {
            VmAccess::Registry(reg) => reg.get(slot),
            VmAccess::Active {
                slot: active,
                vm,
                others,
            } if *active == slot => Some(vm),
            VmAccess::Active {
                slot: _,
                vm: _,
                others,
            } => others.as_deref().and_then(|reg| reg.get(slot)),
        }
    }

    fn vm_slot_mut(&mut self, slot: ScriptSlot) -> Option<&mut DaedalusVm> {
        match &mut self.vm_access {
            VmAccess::Registry(reg) => reg.get_mut(slot),
            VmAccess::Active {
                slot: active,
                vm,
                others,
            } if slot == *active => Some(&mut **vm),
            VmAccess::Active {
                slot: _,
                vm: _,
                others,
            } => others.as_deref_mut().and_then(|reg| reg.get_mut(slot)),
        }
    }

    /// Invokes `f` with a mutable borrow of `slot` plus an external dispatcher whose
    /// [`VmAccess::Active`] keeps the remaining seven VM slots accessible to Luau callbacks.
    fn with_vm<R>(
        &mut self,
        lua: &Lua,
        slot: ScriptSlot,
        f: impl FnOnce(&mut DaedalusVm, &mut LuauExternalDispatcher<'_, '_>) -> Result<R, mlua::Error>,
    ) -> Result<Option<R>, mlua::Error> {
        let Self {
            game_version,
            clock,
            world_view,
            free_points,
            collision,
            commands,
            dialog_infos,
            bridge_depth,
            bridge,
            vm_access,
            ..
        } = self;
        let mut owned: Option<DaedalusVm> = None;
        let mut reinsert_into_others = false;
        let (vm_opt, others_opt): (Option<&mut DaedalusVm>, Option<&mut DaedalusRegistry>) =
            match vm_access {
                VmAccess::Registry(reg) => {
                    owned = reg.take(slot);
                    (owned.as_mut(), Some(&mut **reg))
                }
                VmAccess::Active {
                    slot: active,
                    vm,
                    others,
                } if *active == slot => (Some(&mut **vm), others.as_deref_mut()),
                VmAccess::Active {
                    slot: _,
                    vm: _,
                    others,
                } => {
                    owned = others.as_deref_mut().and_then(|reg| reg.take(slot));
                    reinsert_into_others = true;
                    (owned.as_mut(), others.as_deref_mut())
                }
            };
        let Some(vm) = vm_opt else {
            return Ok(None);
        };
        let mut dispatcher = LuauExternalDispatcher {
            lua,
            slot,
            game_version: *game_version,
            clock,
            world_view: *world_view,
            free_points,
            collision,
            commands,
            dialog_infos: *dialog_infos,
            bridge_depth: *bridge_depth,
            bridge: *bridge,
            others: others_opt,
        };
        let result = f(vm, &mut dispatcher)?;
        if let Some(owned_vm) = owned {
            if reinsert_into_others {
                if let VmAccess::Active { others, .. } = vm_access
                    && let Some(reg) = others.as_deref_mut()
                {
                    reg.insert(slot, owned_vm);
                }
            } else if let VmAccess::Registry(reg) = vm_access {
                reg.insert(slot, owned_vm);
            }
        }
        Ok(Some(result))
    }
}

fn engine_abi_methods() -> &'static [BridgeMethod] {
    use std::sync::OnceLock;
    static METHODS: OnceLock<Vec<BridgeMethod>> = OnceLock::new();
    METHODS.get_or_init(|| {
        crate::typegen::ENGINE_ABI_SIGNATURES
            .iter()
            .map(|sig| {
                let key = if sig.namespace.is_empty() {
                    sig.name.to_string()
                } else {
                    format!("{}_{}", sig.namespace, sig.name)
                };
                BridgeMethod::from_key(&key).unwrap_or(BridgeMethod::GameVersion)
            })
            .collect()
    })
}

/// Builds the permanent `engine` API table once per Lua runtime. Each function forwards to
/// the active scoped dispatch closure via the single `__ferrum_dispatch` global slot.
pub(crate) fn create_engine_tables(lua: &Lua) -> mlua::Result<Table> {
    use std::collections::HashMap;

    let root = lua.create_table()?;
    let mut namespaces: HashMap<&'static str, Table> = HashMap::new();
    for (index, sig) in crate::typegen::ENGINE_ABI_SIGNATURES.iter().enumerate() {
        let id = i64::try_from(index).map_err(|_| mlua::Error::external("ABI table too large"))?;
        let function = lua.create_function(move |lua, mut args: MultiValue| {
            let dispatch: Value = lua.globals().get("__ferrum_dispatch")?;
            let Value::Function(dispatch) = dispatch else {
                return Err(mlua::Error::external(
                    "engine API called outside an active script scope",
                ));
            };
            args.push_front(Value::Integer(id));
            dispatch.call::<MultiValue>(args)
        })?;
        if sig.namespace.is_empty() {
            root.set(sig.name, function)?;
        } else {
            let ns = if let Some(table) = namespaces.get(sig.namespace) {
                table.clone()
            } else {
                let table = lua.create_table()?;
                root.set(sig.namespace, table.clone())?;
                namespaces.insert(sig.namespace, table.clone());
                table
            };
            ns.set(sig.name, function)?;
        }
    }
    Ok(root)
}

/// Creates the single per-scope dispatch closure bound to the active `BridgeContext`.
pub(crate) fn create_scoped_dispatch<'scope, 'env: 'scope>(
    scope: &'scope Scope<'scope, 'env>,
    ctx: &'env mut BridgeContext<'env>,
) -> mlua::Result<Function> {
    use std::cell::RefCell;
    use std::rc::Rc;

    let cell = Rc::new(RefCell::new(ctx));
    scope.create_function(move |lua, mut args: MultiValue| {
        let Some(Value::Integer(id)) = args.pop_front() else {
            return Err(mlua::Error::external("missing engine ABI method id"));
        };
        let index = usize::try_from(id)
            .map_err(|_| mlua::Error::external("invalid engine ABI method id"))?;
        let Some(&method) = engine_abi_methods().get(index) else {
            return Err(mlua::Error::external("unknown engine ABI method id"));
        };
        let mut guard = cell.borrow_mut();
        dispatch_bridge_call(lua, &mut guard, method, args)
    })
}

struct LuauExternalDispatcher<'lua, 'a> {
    lua: &'lua Lua,
    slot: ScriptSlot,
    game_version: GameVersion,
    clock: &'a WorldClock,
    world_view: WorldReadView<'a>,
    free_points: &'a mut FreePointRegistry,
    collision: &'a CollisionWorld,
    commands: &'a mut Vec<EngineCommand>,
    dialog_infos: Option<&'a DialogInfoCatalog>,
    bridge_depth: u32,
    bridge: Option<&'a BridgeWorld<'a>>,
    others: Option<&'a mut DaedalusRegistry>,
}

impl ExternalDispatcher for LuauExternalDispatcher<'_, '_> {
    fn invoke(
        &mut self,
        vm: &mut DaedalusVm,
        symbol: SymbolId,
        name: &str,
        args: &[VmValue],
    ) -> Result<VmValue, VmError> {
        if self.bridge_depth >= MAX_BRIDGE_DEPTH {
            return Err(VmError::ExternalFailed {
                name: name.to_string(),
                message: format!("Dual-VM recursion limit ({MAX_BRIDGE_DEPTH}) exceeded"),
            });
        }

        let globals = self.lua.globals();
        let Ok(dispatch_fn) = globals.get::<Function>("__ferrum_dispatch_external") else {
            return Ok(VmValue::Int(0));
        };

        let expected_return = vm
            .script()
            .symbol(symbol)
            .map(|s| s.return_type)
            .filter(|dt| *dt != DataType::Void);
        let mut nested = BridgeContext {
            game_version: self.game_version,
            clock: self.clock,
            world_view: self.world_view,
            free_points: &mut *self.free_points,
            collision: self.collision,
            vm_access: VmAccess::Active {
                slot: self.slot,
                vm,
                others: self.others.as_deref_mut(),
            },
            commands: self.commands,
            dialog_infos: self.dialog_infos,
            bridge_depth: self.bridge_depth + 1,
            bridge: self.bridge,
            path_scratch: PathScratch::default(),
            path_buf: Vec::new(),
        };

        let call_res: mlua::Result<VmValue> = self.lua.scope(|scope| {
            let prev_dispatch: Value = globals.get("__ferrum_dispatch")?;
            let dispatch = create_scoped_dispatch(scope, &mut nested)?;
            globals.set("__ferrum_dispatch", dispatch)?;

            let lua_args = self.lua.create_table()?;
            for (i, arg) in args.iter().enumerate() {
                lua_args.set(i + 1, vm_value_to_lua(self.lua, arg)?)?;
            }

            let res = dispatch_fn.call::<Value>((name, lua_args));
            let _ = globals.set("__ferrum_dispatch", prev_dispatch);
            let val = res?;
            Ok(lua_to_vm_value(val, expected_return))
        });

        call_res.map_err(|e| VmError::ExternalFailed {
            name: name.to_string(),
            message: e.to_string(),
        })
    }
}

/// Executes an NPC instance's `daily_routine` function with `SELF` bound to the new instance,
/// mirroring Gothic's `initializeInstanceNpc` so `TA_Min` schedule entries populate `State`.
fn run_daily_routine_if_present(
    vm: &mut DaedalusVm,
    inst: InstanceId,
    disp: &mut dyn ExternalDispatcher,
) {
    let Some(raw) = vm.get_member_int(inst, "daily_routine", 0) else {
        return;
    };
    let Ok(raw_u) = u32::try_from(raw) else {
        return;
    };
    if raw_u == 0 {
        return;
    }
    let sym_id = SymbolId(raw_u);
    if vm.script().symbol(sym_id).is_none() {
        return;
    }
    let _ = vm.with_scope(
        ScopeOverrides {
            self_inst: Some(Some(inst)),
            ..Default::default()
        },
        |vm| vm.call_func_by_id(sym_id, &[], disp),
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BridgeMethod {
    GameVersion,
    ClockDay,
    ClockHour,
    ClockMinute,
    WorldFindWaypoint,
    WorldWaypointPos,
    WorldWaypointName,
    WorldNearestWaypoint,
    WorldFindPath,
    WorldFindFreePoint,
    WorldAcquireFreePoint,
    WorldReleaseFreePoint,
    WorldWaypointNeighbors,
    WorldFindVob,
    WorldInventory,
    WorldVobInventory,
    RelItemCount,
    RelHasItem,
    RelVobItemCount,
    WorldMusicZone,
    WorldHasLos,
    VmCall,
    VmCallById,
    VmCallScoped,
    VmFindSymbol,
    VmInstantiate,
    VmInstantiateById,
    VmSymbolName,
    VmInstanceSymbol,
    VmGetInt,
    VmSetInt,
    VmGetString,
    VmSetString,
    VmGetGlobalInstance,
    VmGetGlobalIntArray,
    VmSetGlobalInstance,
    VmGetNpcInfos,
    CmdSpawnActor,
    CmdSpawnItem,
    CmdSetInstanceVisual,
    CmdSetInstanceBodyVisual,
    CmdSetInstanceScale,
    CmdGiveInstanceItem,
    CmdEquipInstanceItem,
    CmdPrint,
    CmdPlaySfx,
    CmdPlayVoice,
    CmdShowSubtitle,
    CmdSetDialogChoices,
    CmdSetActivePanel,
    CmdPlayAnim,
    CmdStopAnim,
    CmdStartMorph,
    CmdTeleport,
    CmdSetMoveIntent,
    CmdSetFocus,
    CmdTriggerVob,
    CmdPushOverlay,
    CmdPopOverlay,
    CmdLaunchProjectile,
    CmdSpawnPfx,
    CmdSpawnVfx,
    CmdAdvanceTime,
    CmdSetOccupying,
    CmdDespawn,
    CmdTransferInventory,
    CmdDropItem,
    CmdEquipItem,
    CmdUnequipItem,
    CmdSetCameraMode,
    CmdSetMusicTheme,
    WorldHeroPose,
    WorldActorPose,
    WorldQuerySphere,
    WorldQueryWeaponArc,
    WorldVobInfo,
    WorldSectorAt,
    WorldSectorName,
    CutsceneLookup,
    VmResolveMember,
    VmGetIntFast,
    VmGetActorCombatStats,
    VmCallItemUse,
    UiSetPanel,
    UiSetSubtitle,
    UiSetFocusPrompt,
    UiSetDialogChoices,
    UiSetStatBar,
    UiSetQuestLog,
    UiSetCharacterStats,
    UiSetInventory,
    UiSetTradeOffer,
    UiSetMenuItems,
    UiMenuItems,
    UiToast,
    CmdSetHealthBar,
    CmdSetVobState,
    CmdSetLockpickActive,
    CmdConsumeItem,
    CmdRemoveInventoryItem,
    CmdTransferItemToVob,
    CmdGiveVobItem,
    CmdEnterLadder,
    CmdExitLadder,
    CmdStopVoice,
    CmdSetWeaponDrawn,
    CmdSetCameraRig,
    CmdSetMusicDirective,
    CmdSetMusicPolicy,
    CmdConsoleOutput,
    CmdEvalScript,
    CmdOpenMenuScreen,
    CmdSetEngineSetting,
}

impl BridgeMethod {
    fn from_key(key: &str) -> Option<Self> {
        match key {
            "game_version" => Some(Self::GameVersion),
            "clock_day" => Some(Self::ClockDay),
            "clock_hour" => Some(Self::ClockHour),
            "clock_minute" => Some(Self::ClockMinute),
            "world_find_waypoint" => Some(Self::WorldFindWaypoint),
            "world_waypoint_pos" => Some(Self::WorldWaypointPos),
            "world_waypoint_name" => Some(Self::WorldWaypointName),
            "world_nearest_waypoint" => Some(Self::WorldNearestWaypoint),
            "world_find_path" => Some(Self::WorldFindPath),
            "world_find_free_point" => Some(Self::WorldFindFreePoint),
            "world_acquire_free_point" => Some(Self::WorldAcquireFreePoint),
            "world_release_free_point" => Some(Self::WorldReleaseFreePoint),
            "world_waypoint_neighbors" => Some(Self::WorldWaypointNeighbors),
            "world_find_vob" => Some(Self::WorldFindVob),
            "world_inventory" => Some(Self::WorldInventory),
            "world_vob_inventory" => Some(Self::WorldVobInventory),
            "rel_item_count" => Some(Self::RelItemCount),
            "rel_has_item" => Some(Self::RelHasItem),
            "rel_vob_item_count" => Some(Self::RelVobItemCount),
            "world_music_zone" => Some(Self::WorldMusicZone),
            "world_has_los" => Some(Self::WorldHasLos),
            "vm_call" => Some(Self::VmCall),
            "vm_call_by_id" => Some(Self::VmCallById),
            "vm_call_scoped" => Some(Self::VmCallScoped),
            "vm_find_symbol" => Some(Self::VmFindSymbol),
            "vm_instantiate" => Some(Self::VmInstantiate),
            "vm_instantiate_by_id" => Some(Self::VmInstantiateById),
            "vm_symbol_name" => Some(Self::VmSymbolName),
            "vm_instance_symbol" => Some(Self::VmInstanceSymbol),
            "vm_get_int" => Some(Self::VmGetInt),
            "vm_set_int" => Some(Self::VmSetInt),
            "vm_get_string" => Some(Self::VmGetString),
            "vm_set_string" => Some(Self::VmSetString),
            "vm_get_global_instance" => Some(Self::VmGetGlobalInstance),
            "vm_get_global_int_array" => Some(Self::VmGetGlobalIntArray),
            "vm_set_global_instance" => Some(Self::VmSetGlobalInstance),
            "vm_get_npc_infos" => Some(Self::VmGetNpcInfos),
            "cmd_spawn_actor" => Some(Self::CmdSpawnActor),
            "cmd_spawn_item" => Some(Self::CmdSpawnItem),
            "cmd_set_instance_visual" => Some(Self::CmdSetInstanceVisual),
            "cmd_set_instance_body_visual" => Some(Self::CmdSetInstanceBodyVisual),
            "cmd_set_instance_scale" => Some(Self::CmdSetInstanceScale),
            "cmd_give_instance_item" => Some(Self::CmdGiveInstanceItem),
            "cmd_equip_instance_item" => Some(Self::CmdEquipInstanceItem),
            "cmd_print" => Some(Self::CmdPrint),
            "cmd_play_sfx" => Some(Self::CmdPlaySfx),
            "cmd_play_voice" => Some(Self::CmdPlayVoice),
            "cmd_show_subtitle" => Some(Self::CmdShowSubtitle),
            "cmd_set_dialog_choices" => Some(Self::CmdSetDialogChoices),
            "cmd_set_active_panel" => Some(Self::CmdSetActivePanel),
            "cmd_play_anim" => Some(Self::CmdPlayAnim),
            "cmd_stop_anim" => Some(Self::CmdStopAnim),
            "cmd_start_morph" => Some(Self::CmdStartMorph),
            "cmd_teleport" => Some(Self::CmdTeleport),
            "cmd_set_move_intent" => Some(Self::CmdSetMoveIntent),
            "cmd_set_focus" => Some(Self::CmdSetFocus),
            "cmd_trigger_vob" => Some(Self::CmdTriggerVob),
            "cmd_push_overlay" => Some(Self::CmdPushOverlay),
            "cmd_pop_overlay" => Some(Self::CmdPopOverlay),
            "cmd_launch_projectile" => Some(Self::CmdLaunchProjectile),
            "cmd_spawn_pfx" => Some(Self::CmdSpawnPfx),
            "cmd_spawn_vfx" => Some(Self::CmdSpawnVfx),
            "cmd_advance_time" => Some(Self::CmdAdvanceTime),
            "cmd_set_occupying" => Some(Self::CmdSetOccupying),
            "cmd_despawn" => Some(Self::CmdDespawn),
            "cmd_transfer_inventory" => Some(Self::CmdTransferInventory),
            "cmd_drop_item" => Some(Self::CmdDropItem),
            "cmd_equip_item" => Some(Self::CmdEquipItem),
            "cmd_unequip_item" => Some(Self::CmdUnequipItem),
            "cmd_set_camera_mode" => Some(Self::CmdSetCameraMode),
            "cmd_set_music_theme" => Some(Self::CmdSetMusicTheme),
            "world_hero_pose" => Some(Self::WorldHeroPose),
            "world_actor_pose" => Some(Self::WorldActorPose),
            "world_query_sphere" => Some(Self::WorldQuerySphere),
            "world_query_weapon_arc" => Some(Self::WorldQueryWeaponArc),
            "world_vob_info" => Some(Self::WorldVobInfo),
            "world_sector_at" => Some(Self::WorldSectorAt),
            "world_sector_name" => Some(Self::WorldSectorName),
            "cutscene_lookup" => Some(Self::CutsceneLookup),
            "vm_resolve_member" => Some(Self::VmResolveMember),
            "vm_get_int_fast" => Some(Self::VmGetIntFast),
            "vm_get_actor_combat_stats" => Some(Self::VmGetActorCombatStats),
            "vm_call_item_use" => Some(Self::VmCallItemUse),
            "ui_set_panel" => Some(Self::UiSetPanel),
            "ui_set_subtitle" => Some(Self::UiSetSubtitle),
            "ui_set_focus_prompt" => Some(Self::UiSetFocusPrompt),
            "ui_set_dialog_choices" => Some(Self::UiSetDialogChoices),
            "ui_set_stat_bar" => Some(Self::UiSetStatBar),
            "ui_set_quest_log" => Some(Self::UiSetQuestLog),
            "ui_set_character_stats" => Some(Self::UiSetCharacterStats),
            "ui_set_inventory" => Some(Self::UiSetInventory),
            "ui_set_trade_offer" => Some(Self::UiSetTradeOffer),
            "ui_set_menu_items" => Some(Self::UiSetMenuItems),
            "ui_menu_items" => Some(Self::UiMenuItems),
            "ui_toast" => Some(Self::UiToast),
            "cmd_set_health_bar" => Some(Self::CmdSetHealthBar),
            "cmd_set_vob_state" => Some(Self::CmdSetVobState),
            "cmd_set_lockpick_active" => Some(Self::CmdSetLockpickActive),
            "cmd_consume_item" => Some(Self::CmdConsumeItem),
            "cmd_remove_inventory_item" => Some(Self::CmdRemoveInventoryItem),
            "cmd_transfer_item_to_vob" => Some(Self::CmdTransferItemToVob),
            "cmd_give_vob_item" => Some(Self::CmdGiveVobItem),
            "cmd_enter_ladder" => Some(Self::CmdEnterLadder),
            "cmd_exit_ladder" => Some(Self::CmdExitLadder),
            "cmd_stop_voice" => Some(Self::CmdStopVoice),
            "cmd_set_weapon_drawn" => Some(Self::CmdSetWeaponDrawn),
            "cmd_set_camera_rig" => Some(Self::CmdSetCameraRig),
            "cmd_set_music_directive" => Some(Self::CmdSetMusicDirective),
            "cmd_set_music_policy" => Some(Self::CmdSetMusicPolicy),
            "cmd_console_output" => Some(Self::CmdConsoleOutput),
            "cmd_eval_script" => Some(Self::CmdEvalScript),
            "cmd_open_menu_screen" => Some(Self::CmdOpenMenuScreen),
            "cmd_set_engine_setting" => Some(Self::CmdSetEngineSetting),
            _ => None,
        }
    }
}

fn dispatch_bridge_call(
    lua: &Lua,
    ctx: &mut BridgeContext<'_>,
    method: BridgeMethod,
    args: MultiValue,
) -> mlua::Result<MultiValue> {
    let mut out = MultiValue::new();

    match method {
        BridgeMethod::GameVersion => {
            let v = match ctx.game_version {
                GameVersion::Gothic1 => "g1",
                GameVersion::Gothic2 => "g2",
            };
            out.push_back(Value::String(lua.create_string(v)?));
        }
        BridgeMethod::ClockDay => out.push_back(Value::Integer(i64::from(ctx.clock.day))),
        BridgeMethod::ClockHour => out.push_back(Value::Integer(i64::from(ctx.clock.hour()))),
        BridgeMethod::ClockMinute => out.push_back(Value::Integer(i64::from(ctx.clock.minute()))),
        BridgeMethod::WorldFindWaypoint => {
            let name = arg_str(&args, 0);
            if let Some(id) = ctx.world_view.waynet.find_by_name(&name)
                && let Some(node) = ctx.world_view.waynet.node(id)
            {
                out.push_back(Value::Integer(i64::from(id.0)));
                out.push_back(Value::Vector(vec3_to_luau(node.position)));
                out.push_back(Value::Vector(vec3_to_luau(node.direction)));
            }
        }
        BridgeMethod::WorldWaypointPos => {
            let id = WaypointId(arg_u32(&args, 0));
            if let Some(node) = ctx.world_view.waynet.node(id) {
                out.push_back(Value::Vector(vec3_to_luau(node.position)));
                out.push_back(Value::Vector(vec3_to_luau(node.direction)));
            }
        }
        BridgeMethod::WorldWaypointName => {
            let id = WaypointId(arg_u32(&args, 0));
            if let Some(node) = ctx.world_view.waynet.node(id) {
                out.push_back(Value::String(lua.create_string(node.name.as_str())?));
            }
        }
        BridgeMethod::WorldNearestWaypoint => {
            let pos = arg_vec3(&args, 0, lua);
            if let Some(id) = ctx.world_view.waynet.nearest(pos)
                && let Some(node) = ctx.world_view.waynet.node(id)
            {
                out.push_back(Value::Integer(i64::from(id.0)));
                out.push_back(Value::Vector(vec3_to_luau(node.position)));
            }
        }
        BridgeMethod::WorldFindPath => {
            let from = WaypointId(arg_u32(&args, 0));
            let to = WaypointId(arg_u32(&args, 1));
            let tbl = lua.create_table()?;
            if ctx
                .world_view
                .waynet
                .find_path(from, to, &mut ctx.path_scratch, &mut ctx.path_buf)
            {
                for (i, wp) in ctx.path_buf.iter().enumerate() {
                    tbl.set(i + 1, i64::from(wp.0))?;
                }
            }
            out.push_back(Value::Table(tbl));
        }
        BridgeMethod::WorldFindFreePoint => {
            let origin = arg_vec3(&args, 0, lua);
            let prefix = arg_str(&args, 1);
            let max_dist = arg_f32(&args, 2);
            let requester = arg_entity(&args, 3);
            let exclude = arg_opt_u32(&args, 4).map(FreePointId);
            if let Some(fp_id) = ctx
                .free_points
                .find_nearest_free_excluding(&prefix, origin, max_dist, requester, exclude)
                && let Some(fp) = ctx.free_points.get(fp_id)
            {
                out.push_back(Value::Integer(i64::from(fp_id.0)));
                out.push_back(Value::Vector(vec3_to_luau(fp.position)));
                out.push_back(Value::Vector(vec3_to_luau(fp.direction)));
            }
        }
        BridgeMethod::WorldAcquireFreePoint => {
            let fp_id = FreePointId(arg_u32(&args, 0));
            let requester = arg_entity(&args, 1);
            out.push_back(Value::Boolean(
                ctx.free_points.try_acquire(fp_id, requester),
            ));
        }
        BridgeMethod::WorldReleaseFreePoint => {
            let fp_id = FreePointId(arg_u32(&args, 0));
            let requester = arg_entity(&args, 1);
            out.push_back(Value::Boolean(
                ctx.free_points.try_release(fp_id, requester),
            ));
        }
        BridgeMethod::WorldWaypointNeighbors => {
            let id = WaypointId(arg_u32(&args, 0));
            let tbl = lua.create_table()?;
            for (i, neighbor) in ctx.world_view.waynet.neighbors(id).iter().enumerate() {
                if let Some(node) = ctx.world_view.waynet.node(*neighbor) {
                    tbl.set(i + 1, lua.create_string(node.name.as_str())?)?;
                }
            }
            out.push_back(Value::Table(tbl));
        }
        BridgeMethod::WorldHasLos => {
            let from = arg_vec3(&args, 0, lua);
            let to = arg_vec3(&args, 1, lua);
            out.push_back(Value::Boolean(ctx.collision.has_los(
                from,
                to,
                CollisionMask::SOLID,
            )));
        }
        BridgeMethod::WorldFindVob => {
            let wanted = arg_str(&args, 0).to_ascii_uppercase();
            let unlocked_only = arg_bool(args.get(1));
            if let Some(bridge) = ctx.bridge
                && let Some(vob) = bridge.vobs.iter().find(|vob| {
                    vob.kind == BridgeEntityKind::Vob && (!unlocked_only || !vob.locked) && {
                        let scheme = vob.scheme.to_ascii_uppercase();
                        let class = vob.class_name.to_ascii_uppercase();
                        let focus = vob.focus_name.to_ascii_uppercase();
                        scheme == wanted
                            || class == wanted
                            || focus == wanted
                            || (!wanted.is_empty() && scheme.starts_with(&wanted))
                    }
                })
            {
                out.push_back(Value::Integer(i64::from(vob.id.0)));
            }
        }
        BridgeMethod::WorldInventory => {
            let actor = match args.front() {
                Some(Value::Integer(i)) if *i > 0 => Some(unpack_instance((*i).cast_unsigned())),
                Some(Value::Number(n)) if *n > 0.0 => Some(unpack_instance_luau(*n)),
                _ => None,
            };
            let vob_id = arg_opt_u32(&args, 1);
            let tbl = lua.create_table()?;
            if let Some(bridge) = ctx.bridge {
                let mut idx = 1usize;
                for item in bridge.items {
                    let matches = match (actor, vob_id) {
                        (Some(actor), _) => item.owner == Some(actor),
                        (None, Some(vob)) => item.owner_vob == Some(vob),
                        (None, None) => item.owner.is_some() || item.owner_vob.is_some(),
                    };
                    if !matches {
                        continue;
                    }
                    let row = lua.create_table()?;
                    row.set("item", pack_instance_luau(item.instance))?;
                    row.set("name", item.name.as_str())?;
                    row.set("visual", item.visual.as_str())?;
                    row.set("stack_count", item.stack_count)?;
                    row.set("equipped", item.equipped)?;
                    row.set("symbol", item.symbol)?;
                    row.set("item_type", item.item_type)?;
                    row.set("mainflag", item.mainflag)?;
                    row.set("equip_slot", item.equip_slot.as_str())?;
                    tbl.set(idx, row)?;
                    idx += 1;
                }
            }
            out.push_back(Value::Table(tbl));
        }
        BridgeMethod::WorldVobInventory => {
            let vob_id = arg_u32(&args, 0);
            let tbl = lua.create_table()?;
            if let Some(bridge) = ctx.bridge {
                let mut idx = 1usize;
                for item in bridge.items {
                    if item.owner_vob != Some(vob_id) {
                        continue;
                    }
                    let row = lua.create_table()?;
                    row.set("item", pack_instance_luau(item.instance))?;
                    row.set("name", item.name.as_str())?;
                    row.set("symbol", item.symbol)?;
                    row.set("stack_count", item.stack_count)?;
                    tbl.set(idx, row)?;
                    idx += 1;
                }
            }
            out.push_back(Value::Table(tbl));
        }
        BridgeMethod::RelItemCount => {
            let owner = arg_instance(&args, 0);
            let symbol = arg_u32(&args, 1);
            let count = ctx
                .bridge
                .map_or(0, |bridge| bridge.item_count(owner, symbol));
            out.push_back(Value::Integer(i64::from(count)));
        }
        BridgeMethod::RelHasItem => {
            let owner = arg_instance(&args, 0);
            let symbol = arg_u32(&args, 1);
            let has = ctx
                .bridge
                .is_some_and(|bridge| bridge.item_count(owner, symbol) > 0);
            out.push_back(Value::Boolean(has));
        }
        BridgeMethod::RelVobItemCount => {
            let vob_id = arg_u32(&args, 0);
            let symbol = arg_u32(&args, 1);
            let count = ctx
                .bridge
                .map_or(0, |bridge| bridge.vob_item_count(vob_id, symbol));
            out.push_back(Value::Integer(i64::from(count)));
        }
        BridgeMethod::WorldMusicZone => {
            let pos = arg_vec3(&args, 0, lua);
            let mut active: Option<&BridgeAudioZone> = None;
            let mut default = None;
            if let Some(bridge) = ctx.bridge {
                for zone in bridge.audio_zones {
                    if zone.is_default {
                        default = Some(zone);
                    } else if pos.x >= zone.min.x
                        && pos.x <= zone.max.x
                        && pos.y >= zone.min.y
                        && pos.y <= zone.max.y
                        && pos.z >= zone.min.z
                        && pos.z <= zone.max.z
                        && active.is_none_or(|current| zone.priority > current.priority)
                    {
                        active = Some(zone);
                    }
                }
            }
            match active {
                Some(zone) => {
                    out.push_back(Value::String(lua.create_string(zone.prefix.as_str())?));
                }
                None => out.push_back(Value::Nil),
            }
            match default {
                Some(zone) => {
                    out.push_back(Value::String(lua.create_string(zone.prefix.as_str())?));
                }
                None => out.push_back(Value::Nil),
            }
        }
        BridgeMethod::VmCall => {
            let slot_name = arg_str(&args, 0);
            let fn_name = arg_str(&args, 1);
            let Some(slot) = ScriptSlot::from_name(&slot_name) else {
                return Ok(out);
            };
            let raw_args = collect_lua_arg_values(&args)?;
            if let Some(ret) = ctx.with_vm(lua, slot, |vm, disp| {
                let vm_args = convert_lua_args(&raw_args, vm, vm.script().find_symbol(&fn_name));
                vm.call_func(&fn_name, &vm_args, disp)
                    .map_err(mlua::Error::external)
            })? {
                out.push_back(vm_value_to_lua(lua, &ret)?);
            }
        }
        BridgeMethod::VmCallById => {
            let slot_name = arg_str(&args, 0);
            let sym_id = SymbolId(arg_u32(&args, 1));
            let Some(slot) = ScriptSlot::from_name(&slot_name) else {
                return Ok(out);
            };
            let raw_args = collect_lua_arg_values(&args)?;
            if let Some(ret) = ctx.with_vm(lua, slot, |vm, disp| {
                let vm_args = convert_lua_args(&raw_args, vm, Some(sym_id));
                vm.call_func_by_id(sym_id, &vm_args, disp)
                    .map_err(mlua::Error::external)
            })? {
                out.push_back(vm_value_to_lua(lua, &ret)?);
            }
        }
        BridgeMethod::VmFindSymbol => {
            let slot_name = arg_str(&args, 0);
            let name = arg_str(&args, 1);
            if let Some(id) = ctx
                .vm(&slot_name)
                .and_then(|vm| vm.script().find_symbol(&name))
            {
                out.push_back(Value::Integer(i64::from(id.0)));
            }
        }
        BridgeMethod::VmInstantiate => {
            let slot_name = arg_str(&args, 0);
            let sym_name = arg_str(&args, 1);
            if let Some(slot) = ScriptSlot::from_name(&slot_name)
                && let Some(id) = ctx.with_vm(lua, slot, |vm, disp| {
                    let id = vm
                        .instantiate(&sym_name, disp)
                        .map_err(mlua::Error::external)?;
                    run_daily_routine_if_present(vm, id, disp);
                    Ok(id)
                })?
            {
                out.push_back(Value::Number(pack_instance_luau(id)));
            }
        }
        BridgeMethod::VmInstantiateById => {
            let slot_name = arg_str(&args, 0);
            let sym_id = arg_u32(&args, 1);
            if let Some(slot) = ScriptSlot::from_name(&slot_name)
                && let Some(id) = ctx.with_vm(lua, slot, |vm, disp| {
                    let id = vm
                        .instantiate_by_id(SymbolId(sym_id), disp)
                        .map_err(mlua::Error::external)?;
                    run_daily_routine_if_present(vm, id, disp);
                    Ok(id)
                })?
            {
                out.push_back(Value::Number(pack_instance_luau(id)));
            }
        }
        BridgeMethod::VmSymbolName => {
            let slot_name = arg_str(&args, 0);
            let sym_id = arg_u32(&args, 1);
            if let Some(name) = ctx
                .vm(&slot_name)
                .and_then(|vm| vm.script().symbol(SymbolId(sym_id)))
                .map(|s| s.name.as_str())
            {
                out.push_back(Value::String(lua.create_string(name)?));
            }
        }
        BridgeMethod::VmInstanceSymbol => {
            let slot_name = arg_str(&args, 0);
            let id = arg_instance(&args, 1);
            if let Some(sym) = ctx
                .vm(&slot_name)
                .and_then(|vm| vm.arena().get(id))
                .map(|d| d.symbol.0)
            {
                out.push_back(Value::Integer(i64::from(sym)));
            }
        }
        BridgeMethod::VmGetInt => {
            let slot_name = arg_str(&args, 0);
            let id = arg_instance(&args, 1);
            let member = arg_str(&args, 2);
            let idx = arg_u32(&args, 3) as usize;
            if let Some(v) = ctx
                .vm(&slot_name)
                .and_then(|vm| vm.get_member_int(id, &member, idx))
            {
                out.push_back(Value::Integer(i64::from(v)));
            }
        }
        BridgeMethod::VmSetInt => {
            let slot_name = arg_str(&args, 0);
            let id = arg_instance(&args, 1);
            let member = arg_str(&args, 2);
            let val = arg_i32(&args, 3);
            let idx = arg_u32(&args, 4) as usize;
            let ok = ScriptSlot::from_name(&slot_name)
                .and_then(|slot| ctx.vm_slot_mut(slot))
                .is_some_and(|vm| vm.set_member_int(id, &member, idx, val));
            out.push_back(Value::Boolean(ok));
        }
        BridgeMethod::VmGetString => {
            let slot_name = arg_str(&args, 0);
            let id = arg_instance(&args, 1);
            let member = arg_str(&args, 2);
            let idx = arg_u32(&args, 3) as usize;
            if let Some(s) = ctx
                .vm(&slot_name)
                .and_then(|vm| vm.get_member_string(id, &member, idx))
            {
                out.push_back(Value::String(lua.create_string(s)?));
            }
        }
        BridgeMethod::VmSetString => {
            let slot_name = arg_str(&args, 0);
            let id = arg_instance(&args, 1);
            let member = arg_str(&args, 2);
            let val = arg_str(&args, 3);
            let idx = arg_u32(&args, 4) as usize;
            let ok = ScriptSlot::from_name(&slot_name)
                .and_then(|slot| ctx.vm_slot_mut(slot))
                .is_some_and(|vm| vm.set_member_string(id, &member, idx, val));
            out.push_back(Value::Boolean(ok));
        }
        BridgeMethod::VmGetGlobalInstance => {
            let slot_name = arg_str(&args, 0);
            let name = arg_str(&args, 1);
            if let Some(id) = ctx
                .vm(&slot_name)
                .and_then(|vm| vm.get_global_instance(&name))
            {
                out.push_back(Value::Number(pack_instance_luau(id)));
            }
        }
        BridgeMethod::VmGetGlobalIntArray => {
            let slot_name = arg_str(&args, 0);
            let name = arg_str(&args, 1);
            if let Some(vals) = ctx
                .vm(&slot_name)
                .and_then(|vm| vm.get_global_int_array(&name))
            {
                let tbl = lua.create_table_with_capacity(vals.len(), 0)?;
                for (i, value) in vals.iter().enumerate() {
                    tbl.set(i + 1, i64::from(*value))?;
                }
                out.push_back(Value::Table(tbl));
            }
        }
        BridgeMethod::VmSetGlobalInstance => {
            let slot_name = arg_str(&args, 0);
            let name = arg_str(&args, 1);
            let value = match args.get(2) {
                Some(Value::Integer(i)) if *i > 0 => Some(unpack_instance((*i).cast_unsigned())),
                Some(Value::Number(n)) if *n > 0.0 => Some(unpack_instance_luau(*n)),
                _ => None,
            };
            let ok = ScriptSlot::from_name(&slot_name)
                .and_then(|slot| ctx.vm_slot_mut(slot))
                .is_some_and(|vm| vm.set_global_instance(&name, value));
            out.push_back(Value::Boolean(ok));
        }
        BridgeMethod::VmCallScoped => {
            let slot_name = arg_str(&args, 0);
            let sym_id = SymbolId(arg_u32(&args, 1));
            let Some(slot) = ScriptSlot::from_name(&slot_name) else {
                return Ok(out);
            };
            let mut overrides = ScopeOverrides::default();
            for (idx, field) in [
                (3, &mut overrides.self_inst),
                (4, &mut overrides.other),
                (5, &mut overrides.victim),
            ] {
                let (set, value) = arg_scope_instance(&args, idx).into_override();
                if set {
                    *field = Some(value);
                }
            }
            let raw_args = collect_lua_arg_values(&args)?;
            if let Some(ret) = ctx.with_vm(lua, slot, |vm, disp| {
                let vm_args = convert_lua_args(&raw_args, vm, Some(sym_id));
                vm.with_scope(overrides, |vm| vm.call_func_by_id(sym_id, &vm_args, disp))
                    .map_err(mlua::Error::external)
            })? {
                out.push_back(vm_value_to_lua(lua, &ret)?);
            }
        }
        BridgeMethod::VmGetNpcInfos => {
            let slot_name = arg_str(&args, 0);
            let npc_sym = SymbolId(arg_u32(&args, 1));
            let _ = slot_name;
            let entries = ctx
                .dialog_infos
                .map_or(&[][..], |catalog| catalog.for_npc(npc_sym));
            let list = lua.create_table()?;
            for (idx, entry) in entries.iter().enumerate() {
                let row = lua.create_table()?;
                row.set("symbol", i64::from(entry.symbol.0))?;
                row.set("npc_symbol", i64::from(entry.npc_symbol.0))?;
                row.set("instance", pack_instance_luau(entry.instance))?;
                row.set("nr", i64::from(entry.nr))?;
                row.set("important", entry.important)?;
                row.set("permanent", entry.permanent)?;
                row.set("condition", i64::from(entry.condition_fn.0))?;
                row.set("information", i64::from(entry.information_fn.0))?;
                row.set("description", lua.create_string(&entry.description)?)?;
                list.set(idx + 1, row)?;
            }
            out.push_back(Value::Table(list));
        }
        BridgeMethod::WorldHeroPose => {
            if let Some(bridge) = ctx.bridge
                && let Some(hero) = &bridge.hero
            {
                out.push_back(Value::Number(pack_instance_luau(hero.instance)));
                out.push_back(Value::Vector(vec3_to_luau(hero.pos)));
                out.push_back(Value::Vector(vec3_to_luau(hero.forward)));
                out.push_back(Value::String(lua.create_string(hero.motor_state.as_str())?));
                out.push_back(Value::Number(f64::from(hero.yaw)));
            }
        }
        BridgeMethod::WorldActorPose => {
            let id = arg_instance(&args, 0);
            if let Some(bridge) = ctx.bridge
                && let Some(actor) = bridge.actor(id)
            {
                out.push_back(Value::Vector(vec3_to_luau(actor.pos)));
                out.push_back(Value::Number(f64::from(actor.yaw)));
                out.push_back(Value::Vector(vec3_to_luau(actor.velocity)));
                out.push_back(Value::String(
                    lua.create_string(actor.motor_state.as_str())?,
                ));
                if let Some(vob) = actor.occupying_vob {
                    out.push_back(Value::Integer(i64::from(vob)));
                }
            }
        }
        BridgeMethod::WorldQuerySphere => {
            let center = arg_vec3(&args, 0, lua);
            let radius = arg_f32(&args, 1).max(0.0);
            let mask = parse_query_mask(args.get(2));
            let tbl = lua.create_table()?;
            let mut rows: Vec<(f32, Table)> = Vec::new();
            if let Some(bridge) = ctx.bridge {
                let use_bvh = ctx.collision.actor_count() > 0 || ctx.collision.dynamic_count() > 0;
                let mut bvh_hits = Vec::new();
                if use_bvh {
                    ctx.collision.overlap_sphere(
                        center,
                        radius,
                        CollisionMask::ACTOR | CollisionMask::DYNAMIC,
                        &mut bvh_hits,
                    );
                }
                let mut consider =
                    |kind: BridgeEntityKind, id: u64, pos: Vec3, entity: Entity, _is_hero: bool| {
                        let bit = query_kind_bit(kind);
                        if mask & bit == 0 {
                            return;
                        }
                        if use_bvh && kind == BridgeEntityKind::Actor && !bvh_hits.contains(&entity)
                        {
                            return;
                        }
                        let dist = pos.distance(center);
                        if dist > radius {
                            return;
                        }
                        let Ok(row) = lua.create_table() else {
                            return;
                        };
                        let kind_name = match kind {
                            BridgeEntityKind::Actor => "actor",
                            BridgeEntityKind::Vob => "vob",
                            BridgeEntityKind::Item => "item",
                        };
                        let _ = row.set("kind", kind_name);
                        let _ = row.set("id", handle_bits_to_luau(id));
                        let _ = row.set("pos", mlua::Vector::new(pos.x, pos.y, pos.z));
                        let _ = row.set("dist", f64::from(dist));
                        if kind == BridgeEntityKind::Actor
                            && let Some(actor) = bridge.actor(unpack_instance(id))
                        {
                            let _ = row.set("name", actor.name.as_str());
                            let _ = row.set("is_human", actor.is_human);
                            let _ = row.set("hp", f64::from(actor.hp));
                            let _ = row.set("max_hp", f64::from(actor.max_hp));
                        }
                        if kind != BridgeEntityKind::Actor {
                            let vob = if kind == BridgeEntityKind::Item {
                                bridge.vob_by_instance(unpack_instance(id))
                            } else {
                                bridge.vob_by_id(id as u32)
                            };
                            if let Some(vob) = vob {
                                let _ = row.set("name", vob.focus_name.as_str());
                                let _ = row.set("scheme", vob.scheme.as_str());
                            }
                        }
                        rows.push((dist, row));
                    };
                if let Some(hero) = &bridge.hero {
                    consider(
                        BridgeEntityKind::Actor,
                        crate::vec_bridge::pack_instance(hero.instance),
                        hero.pos,
                        hero.entity,
                        true,
                    );
                }
                for actor in bridge.actors {
                    consider(
                        BridgeEntityKind::Actor,
                        crate::vec_bridge::pack_instance(actor.instance),
                        actor.pos,
                        actor.entity,
                        false,
                    );
                }
                for vob in bridge.vobs {
                    let (kind, id) = match (vob.kind, vob.instance) {
                        (BridgeEntityKind::Item, Some(inst)) => (
                            BridgeEntityKind::Item,
                            crate::vec_bridge::pack_instance(inst),
                        ),
                        (kind, _) => (kind, u64::from(vob.id.0)),
                    };
                    // VOBs/items are not always in the collision BVH; include by snapshot.
                    consider(kind, id, vob.pos, vob.entity, false);
                }
            }
            rows.sort_by_key(|(dist, _)| dist.to_bits());
            for (i, (_, row)) in rows.into_iter().enumerate() {
                tbl.set(i + 1, row)?;
            }
            out.push_back(Value::Table(tbl));
        }
        BridgeMethod::WorldQueryWeaponArc => {
            let origin = arg_vec3(&args, 0, lua);
            let fwd = arg_vec3(&args, 1, lua);
            let range = arg_f32(&args, 2).max(0.0);
            let arc_deg = arg_f32(&args, 3).max(0.0);
            let exclude_bits = arg_handle_bits(&args, 4);
            let exclude_instance = (exclude_bits != 0).then(|| unpack_instance(exclude_bits));
            let fwd_xz = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
            let tbl = lua.create_table()?;
            let mut rows: Vec<(f32, Table)> = Vec::new();
            if let Some(bridge) = ctx.bridge {
                let mut actor_hits: Vec<(Entity, f32, f32)> = Vec::new();
                if ctx.collision.actor_count() > 0 {
                    let exclude_entity = exclude_instance
                        .and_then(|wanted| bridge.actor(wanted))
                        .map(|actor| actor.entity);
                    let arc = ferrum_kinematics::WeaponArc {
                        origin,
                        forward: fwd_xz,
                        range,
                        arc_degrees: arc_deg,
                        vertical_tolerance: 2.0,
                        exclude: exclude_entity,
                    };
                    let mut hits = Vec::new();
                    ferrum_kinematics::query_weapon_arc(ctx.collision, &arc, &mut hits);
                    actor_hits.extend(
                        hits.into_iter()
                            .map(|hit| (hit.entity, hit.distance, hit.angle_degrees)),
                    );
                } else {
                    let mut actors: Vec<&BridgeActor> = Vec::new();
                    if let Some(hero) = &bridge.hero {
                        actors.push(hero);
                    }
                    actors.extend(bridge.actors.iter());
                    for actor in actors {
                        let delta = actor.pos - origin;
                        let delta_xz = Vec3::new(delta.x, 0.0, delta.z);
                        let dist = delta.length();
                        if dist > range || dist < 1e-4 {
                            continue;
                        }
                        let angle =
                            if delta_xz.length_squared() > 1e-8 && fwd_xz.length_squared() > 1e-8 {
                                delta_xz
                                    .normalize()
                                    .dot(fwd_xz)
                                    .clamp(-1.0, 1.0)
                                    .acos()
                                    .to_degrees()
                            } else {
                                0.0
                            };
                        if angle <= arc_deg * 0.5 {
                            actor_hits.push((actor.entity, dist, angle));
                        }
                    }
                }
                let mut actors: Vec<&BridgeActor> = Vec::new();
                if let Some(hero) = &bridge.hero {
                    actors.push(hero);
                }
                actors.extend(bridge.actors.iter());
                for actor in actors {
                    let packed = crate::vec_bridge::pack_instance(actor.instance);
                    if exclude_instance.is_some_and(|wanted| actor.instance == wanted) {
                        continue;
                    }
                    let Some(&(_, dist, angle)) = actor_hits
                        .iter()
                        .find(|&&(entity, _, _)| entity == actor.entity)
                    else {
                        continue;
                    };
                    if angle > arc_deg * 0.5 + 1e-4 || dist > range {
                        continue;
                    }
                    let Ok(row) = lua.create_table() else {
                        continue;
                    };
                    let _ = row.set("inst", pack_instance_luau(actor.instance));
                    let _ = row.set("id", handle_bits_to_luau(packed));
                    let _ = row.set("dist", f64::from(dist));
                    let _ = row.set("angle", f64::from(angle));
                    rows.push((dist, row));
                }
            }
            rows.sort_by_key(|(dist, _)| dist.to_bits());
            for (i, (_, row)) in rows.into_iter().enumerate() {
                tbl.set(i + 1, row)?;
            }
            out.push_back(Value::Table(tbl));
        }
        BridgeMethod::WorldVobInfo => {
            let vob_id = arg_u32(&args, 0);
            if let Some(vob) = ctx.bridge.and_then(|bridge| bridge.vob_by_id(vob_id)) {
                out.push_back(Value::String(lua.create_string(vob.scheme.as_str())?));
                out.push_back(Value::String(lua.create_string(vob.class_name.as_str())?));
                out.push_back(Value::String(lua.create_string(vob.focus_name.as_str())?));
                out.push_back(Value::Vector(vec3_to_luau(vob.pos)));
                out.push_back(Value::Number(f64::from(vob.bottom_y)));
                out.push_back(Value::Number(f64::from(vob.top_y)));
                out.push_back(Value::Integer(i64::from(vob.state)));
                out.push_back(Value::Integer(i64::from(vob.state_count)));
                out.push_back(Value::Boolean(vob.locked));
                out.push_back(Value::String(lua.create_string(vob.key_instance.as_str())?));
                out.push_back(Value::String(
                    lua.create_string(vob.pick_sequence.as_str())?,
                ));
                out.push_back(Value::String(
                    lua.create_string(vob.use_with_item.as_str())?,
                ));
                out.push_back(Value::String(
                    lua.create_string(vob.trigger_target.as_str())?,
                ));
            }
        }
        BridgeMethod::WorldSectorAt => {
            let pos = arg_vec3(&args, 0, lua);
            if let Some(sector) = ctx
                .bridge
                .and_then(|bridge| bridge.bsp)
                .and_then(|bsp| bsp.sector_at(pos))
            {
                out.push_back(Value::Integer(i64::from(sector.0)));
            }
        }
        BridgeMethod::WorldSectorName => {
            let id = ferrum_core::SectorId(arg_u32(&args, 0));
            if let Some(name) = ctx.world_view.sectors.name_of(id) {
                out.push_back(Value::String(lua.create_string(name)?));
            }
        }
        BridgeMethod::CutsceneLookup => {
            let key = arg_str(&args, 0);
            if let Some(line) = ctx
                .bridge
                .and_then(|bridge| bridge.cutscenes)
                .and_then(|lines| lines.get(&key))
            {
                out.push_back(Value::String(lua.create_string(&line.text)?));
                out.push_back(Value::String(lua.create_string(line.wav_name.as_str())?));
            }
        }
        BridgeMethod::VmResolveMember => {
            let slot_name = arg_str(&args, 0);
            let class_name = arg_str(&args, 1);
            let member = arg_str(&args, 2);
            if let Some(id) = ctx
                .vm(&slot_name)
                .and_then(|vm| vm.resolve_member(&class_name, &member))
            {
                out.push_back(Value::Integer(id.to_bits().cast_signed()));
            }
        }
        BridgeMethod::VmGetIntFast => {
            let slot_name = arg_str(&args, 0);
            let inst = arg_instance(&args, 1);
            let member_bits = arg_u64(&args, 2);
            let idx = arg_u32(&args, 3) as usize;
            let member = MemberId::from_bits(member_bits);
            if let Some(v) = ctx
                .vm(&slot_name)
                .and_then(|vm| vm.get_member_int_fast(inst, member, idx))
            {
                out.push_back(Value::Integer(i64::from(v)));
            }
        }
        BridgeMethod::VmGetActorCombatStats => {
            let inst = arg_instance(&args, 0);
            let Some(vm) = ctx.vm("gothic") else {
                return Ok(out);
            };
            let get = |member: &str, idx: usize| vm.get_member_int(inst, member, idx).unwrap_or(0);
            let row = lua.create_table()?;
            row.set("hp", get("attribute", 0))?;
            row.set("max_hp", get("attribute", 1))?;
            row.set("mana", get("attribute", 2))?;
            row.set("max_mana", get("attribute", 3))?;
            row.set("strength", get("attribute", 4))?;
            row.set("dexterity", get("attribute", 5))?;
            row.set("protection_edge", get("protection", 2))?;
            row.set("protection_blunt", get("protection", 1))?;
            row.set("protection_point", get("protection", 6))?;
            row.set("protection_fire", get("protection", 3))?;
            row.set("protection_magic", get("protection", 5))?;
            row.set("level", get("level", 0))?;
            row.set("guild", get("guild", 0))?;
            out.push_back(Value::Table(row));
        }
        BridgeMethod::VmCallItemUse => {
            let actor = arg_instance(&args, 0);
            let item = arg_instance(&args, 1);
            let state = arg_u32(&args, 2) as usize;
            if let Some(slot) = ScriptSlot::from_name("gothic")
                && let Some(ret) = ctx.with_vm(lua, slot, |vm, disp| {
                    let Some(raw) = vm
                        .get_member_int(item, "on_state", state)
                        .filter(|&s| s > 0)
                    else {
                        return Ok(None);
                    };
                    let overrides = ScopeOverrides {
                        self_inst: Some(Some(item)),
                        other: Some(Some(actor)),
                        ..Default::default()
                    };
                    let res = vm
                        .with_scope(overrides, |vm| {
                            vm.call_func_by_id(SymbolId(raw.cast_unsigned()), &[], disp)
                        })
                        .map_err(mlua::Error::external)?;
                    Ok(Some(res))
                })?
                && let Some(ret) = ret
            {
                out.push_back(vm_value_to_lua(lua, &ret)?);
            }
        }
        BridgeMethod::UiSetPanel => {
            let panel = UiPanel::from_name(&arg_str(&args, 0));
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetActivePanel(panel)));
            if let Some(Value::Table(tbl)) = args.get(1) {
                let content = parse_panel_content(tbl)?;
                ctx.commands
                    .push(EngineCommand::PushUiPatch(UiPatch::SetPanelContent(Some(
                        content,
                    ))));
            } else {
                ctx.commands
                    .push(EngineCommand::PushUiPatch(UiPatch::SetPanelContent(None)));
            }
        }
        BridgeMethod::UiSetSubtitle => {
            let speaker = arg_opt_string(args.front());
            let text = arg_opt_string(args.get(1));
            let is_hero = arg_bool(args.get(2));
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetSubtitle {
                    speaker,
                    text,
                    is_hero,
                }));
        }
        BridgeMethod::UiSetFocusPrompt => {
            let prompt = arg_opt_string(args.front()).map(|label| {
                let hint = arg_opt_string(args.get(1));
                let mut prompt = UiFocusPrompt::new(label, hint.as_deref());
                if let Some(hp) = arg_opt_f32_value(args.get(2)) {
                    prompt = prompt.with_hp_fraction(hp);
                }
                prompt
            });
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetFocusPrompt(prompt)));
        }
        BridgeMethod::UiSetDialogChoices => {
            let choices = parse_dialog_choices(args.front())?;
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetDialogChoices(
                    choices,
                )));
        }
        BridgeMethod::UiSetStatBar => {
            let id = arg_str(&args, 0);
            let current = arg_f32(&args, 1);
            let max = arg_f32(&args, 2);
            let visible = args
                .get(3)
                .is_none_or(|v| !matches!(v, Value::Boolean(false)));
            let id = CompactString::from(id);
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetStatBar(UiStatBar {
                    id: id.clone(),
                    current,
                    max,
                })));
            if id == "mana" || id == "breath" {
                ctx.commands
                    .push(EngineCommand::PushUiPatch(UiPatch::SetStatBarVisible {
                        id,
                        visible,
                    }));
            }
        }
        BridgeMethod::UiSetQuestLog => {
            let entries = parse_quest_log(args.front())?;
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetQuestLog(entries)));
        }
        BridgeMethod::UiSetCharacterStats => {
            let stats = parse_character_stats(args.front())?;
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetCharacterStats(
                    stats,
                )));
        }
        BridgeMethod::UiSetInventory => {
            let slots = parse_inventory_slots(args.front())?;
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetInventory(slots)));
            let selected = args.get(1).and_then(|v| match v {
                Value::Integer(i) if *i >= 0 => Some(*i as usize),
                Value::Number(n) if *n >= 0.0 => Some(*n as usize),
                _ => None,
            });
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SelectInventorySlot(
                    selected,
                )));
        }
        BridgeMethod::UiSetTradeOffer => {
            let slots = parse_inventory_slots(args.front())?;
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetTradeOffer(slots)));
        }
        BridgeMethod::UiSetMenuItems => {
            let items = parse_menu_items(args.front())?;
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetMenuItems(items)));
        }
        BridgeMethod::UiMenuItems => {
            let tbl = lua.create_table()?;
            if let Some(bridge) = ctx.bridge {
                for (idx, item) in bridge.menu_items.iter().enumerate() {
                    let row = lua.create_table()?;
                    row.set("id", item.id.as_str())?;
                    row.set("label", item.label.as_str())?;
                    row.set("enabled", item.enabled)?;
                    tbl.set(idx + 1, row)?;
                }
            }
            out.push_back(Value::Table(tbl));
        }
        BridgeMethod::UiToast => {
            let text = arg_str(&args, 0);
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::PushToast(text)));
        }
        BridgeMethod::CmdSetHealthBar => {
            let entity = arg_entity(&args, 0);
            let hp = arg_f32(&args, 1);
            let max_hp = arg_opt_f32_value(args.get(2));
            let unconscious = match args.get(3) {
                Some(Value::Boolean(b)) => Some(*b),
                _ => None,
            };
            ctx.commands.push(EngineCommand::SetHealthBar {
                entity,
                hp,
                max_hp,
                unconscious,
            });
        }
        BridgeMethod::CmdSetVobState => {
            let vob_id = arg_u32(&args, 0);
            let state = arg_u32(&args, 1) as u8;
            let locked = match args.get(2) {
                Some(Value::Boolean(b)) => Some(*b),
                _ => None,
            };
            ctx.commands.push(EngineCommand::SetVobState {
                vob_id,
                state,
                locked,
            });
        }
        BridgeMethod::CmdSetLockpickActive => {
            let active = arg_bool(args.front());
            ctx.commands
                .push(EngineCommand::SetLockpickActive { active });
        }
        BridgeMethod::CmdConsumeItem => {
            let entity = arg_entity(&args, 0);
            ctx.commands.push(EngineCommand::ConsumeItem { entity });
        }
        BridgeMethod::CmdRemoveInventoryItem => {
            let owner = arg_entity(&args, 0);
            let symbol = arg_u32(&args, 1);
            let count = arg_u32(&args, 2).max(1);
            ctx.commands.push(EngineCommand::RemoveInventoryItem {
                owner,
                symbol,
                count,
            });
        }
        BridgeMethod::CmdGiveVobItem => {
            let vob_id = arg_u32(&args, 0);
            let item_symbol = arg_u32(&args, 1);
            let count = arg_u32(&args, 2).max(1);
            ctx.commands.push(EngineCommand::GiveVobItem {
                vob_id,
                item_symbol,
                count,
            });
        }
        BridgeMethod::CmdTransferItemToVob => {
            let item = arg_entity(&args, 0);
            let vob_id = arg_u32(&args, 1);
            ctx.commands
                .push(EngineCommand::TransferItemToVob { item, vob_id });
        }
        BridgeMethod::CmdEnterLadder => {
            let actor = arg_entity(&args, 0);
            let vob_id = arg_u32(&args, 1);
            ctx.commands
                .push(EngineCommand::EnterLadder { actor, vob_id });
        }
        BridgeMethod::CmdExitLadder => {
            let actor = arg_entity(&args, 0);
            ctx.commands.push(EngineCommand::ExitLadder { actor });
        }
        BridgeMethod::CmdStopVoice => {
            let speaker = arg_entity(&args, 0);
            ctx.commands.push(EngineCommand::StopVoice { speaker });
        }
        BridgeMethod::CmdSetWeaponDrawn => {
            let actor = arg_entity(&args, 0);
            let drawn = arg_bool(args.get(1));
            let slot = arg_opt_string(args.get(2)).map(CompactString::from);
            ctx.commands
                .push(EngineCommand::SetWeaponDrawn { actor, drawn, slot });
        }
        BridgeMethod::CmdSetCameraRig => {
            let rig = match args.front() {
                Some(Value::Table(tbl)) => parse_camera_rig(tbl)?,
                _ => CameraRigSpec::default(),
            };
            ctx.commands.push(EngineCommand::SetCameraRig { rig });
        }
        BridgeMethod::CmdSetMusicDirective => {
            let file = arg_opt_string(args.front()).map(CompactString::from);
            let volume = arg_opt_f32_value(args.get(1)).unwrap_or(1.0);
            let timing = match arg_opt_string(args.get(2))
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "immediate" | "instant" => TransitionTiming::Immediate,
                "beat" => TransitionTiming::Beat,
                _ => TransitionTiming::Measure,
            };
            let embellishment = arg_opt_string(args.get(3)).map(CompactString::from);
            ctx.commands.push(EngineCommand::SetMusicDirective {
                file,
                volume,
                timing,
                embellishment,
            });
        }
        BridgeMethod::CmdSetMusicPolicy => {
            let zone_prefix = arg_opt_string(args.front())
                .filter(|value| !value.is_empty())
                .map(CompactString::from);
            let default_prefix = arg_opt_string(args.get(1))
                .filter(|value| !value.is_empty())
                .map(CompactString::from);
            let urgency = CompactString::from(arg_str(&args, 2));
            let volume = arg_opt_f32_value(args.get(3))
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            ctx.commands.push(EngineCommand::SetMusicPolicy {
                zone_prefix,
                default_prefix,
                urgency,
                volume,
            });
        }
        BridgeMethod::CmdConsoleOutput => {
            let text = CompactString::from(arg_str(&args, 0));
            ctx.commands.push(EngineCommand::PushConsoleOutput { text });
        }
        BridgeMethod::CmdEvalScript => {
            let code = CompactString::from(arg_str(&args, 0));
            ctx.commands.push(EngineCommand::EvalConsoleScript { code });
        }
        BridgeMethod::CmdOpenMenuScreen => {
            let name = CompactString::from(arg_str(&args, 0));
            ctx.commands.push(EngineCommand::OpenMenuScreen { name });
        }
        BridgeMethod::CmdSetEngineSetting => {
            let setting = parse_engine_setting(args.front(), args.get(1))?;
            ctx.commands
                .push(EngineCommand::SetEngineSetting { setting });
        }
        BridgeMethod::CmdSpawnActor => {
            let instance = arg_instance(&args, 0);
            let pos = arg_vec3(&args, 1, lua);
            let yaw = arg_f32(&args, 2);
            let wp = arg_opt_u32(&args, 3).map(WaypointId);
            let guild = arg_i32(&args, 4);
            let is_human = !matches!(args.get(5), Some(Value::Boolean(false)));
            let transform =
                Transform::from_translation(pos).with_rotation(Quat::from_rotation_y(yaw));
            ctx.commands.push(EngineCommand::SpawnActor {
                instance,
                transform,
                waypoint: wp,
                guild,
                is_human,
            });
        }
        BridgeMethod::CmdSpawnItem => {
            let instance = arg_instance(&args, 0);
            let pos = arg_vec3(&args, 1, lua);
            let count = arg_opt_u32(&args, 2).unwrap_or(1);
            ctx.commands.push(EngineCommand::SpawnItem {
                instance,
                transform: Transform::from_translation(pos),
                count,
            });
        }
        BridgeMethod::CmdSetInstanceVisual => {
            let instance = arg_instance(&args, 0);
            let mds = CompactString::from(arg_str(&args, 1));
            ctx.commands
                .push(EngineCommand::SetInstanceModelScript { instance, mds });
        }
        BridgeMethod::CmdSetInstanceBodyVisual => {
            let instance = arg_instance(&args, 0);
            let body = CompactString::from(arg_str(&args, 1));
            let head = CompactString::from(arg_str(&args, 2));
            let body_tex = arg_u32(&args, 3) as u16;
            let body_color = arg_u32(&args, 4) as u16;
            let head_tex = arg_u32(&args, 5) as u16;
            let teeth_tex = arg_u32(&args, 6) as u16;
            ctx.commands.push(EngineCommand::SetInstanceBodyVisual {
                instance,
                body,
                head,
                body_tex,
                body_color,
                head_tex,
                teeth_tex,
            });
        }
        BridgeMethod::CmdSetInstanceScale => {
            let instance = arg_instance(&args, 0);
            let scale = arg_vec3(&args, 1, lua);
            ctx.commands
                .push(EngineCommand::SetInstanceScale { instance, scale });
        }
        BridgeMethod::CmdGiveInstanceItem => {
            let owner = arg_instance(&args, 0);
            let item_symbol = arg_u32(&args, 1);
            let count = arg_u32(&args, 2).max(1);
            ctx.commands.push(EngineCommand::GiveInstanceItem {
                owner,
                item_symbol,
                count,
            });
        }
        BridgeMethod::CmdEquipInstanceItem => {
            let owner = arg_instance(&args, 0);
            let item_symbol = arg_u32(&args, 1);
            ctx.commands
                .push(EngineCommand::EquipInstanceItem { owner, item_symbol });
        }
        BridgeMethod::CmdPrint => {
            let text = CompactString::from(arg_str(&args, 0));
            ctx.commands.push(EngineCommand::PrintMessage { text });
        }
        BridgeMethod::CmdPlaySfx => {
            let name = CompactString::from(arg_str(&args, 0));
            let pos = args.get(1).and_then(|v| match v {
                Value::Vector(vec) => Some(luau_to_vec3(*vec)),
                _ => None,
            });
            let range = args.get(2).and_then(|v| match v {
                Value::Number(n) => Some(*n as f32),
                Value::Integer(i) => Some(*i as f32),
                _ => None,
            });
            ctx.commands
                .push(EngineCommand::PlaySfx { name, pos, range });
        }
        BridgeMethod::CmdPlayVoice => {
            let speaker = arg_entity(&args, 0);
            let wav = CompactString::from(arg_str(&args, 1));
            ctx.commands.push(EngineCommand::PlayVoice { speaker, wav });
        }
        BridgeMethod::CmdShowSubtitle => {
            let speaker = match args.front() {
                Some(Value::String(s)) => s.to_str().ok().map(|v| v.to_string()),
                _ => None,
            };
            let text = match args.get(1) {
                Some(Value::String(s)) => s.to_str().ok().map(|v| v.to_string()),
                _ => None,
            };
            let is_hero = matches!(args.get(2), Some(Value::Boolean(true)));
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetSubtitle {
                    speaker,
                    text,
                    is_hero,
                }));
        }
        BridgeMethod::CmdSetDialogChoices => {
            let mut choices = Vec::new();
            if let Some(Value::Table(tbl)) = args.front() {
                for entry in tbl.sequence_values::<mlua::Table>() {
                    let row = entry?;
                    let index: u32 = row.get("index").unwrap_or(0);
                    let label: String = row.get("label").unwrap_or_default();
                    let important: bool = row.get("important").unwrap_or(false);
                    choices.push(UiDialogChoice {
                        index,
                        label,
                        important,
                    });
                }
            }
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetDialogChoices(
                    choices,
                )));
        }
        BridgeMethod::CmdSetActivePanel => {
            let panel = UiPanel::from_name(&arg_str(&args, 0));
            ctx.commands
                .push(EngineCommand::PushUiPatch(UiPatch::SetActivePanel(panel)));
        }
        BridgeMethod::CmdPlayAnim => {
            let entity = arg_entity(&args, 0);
            let name = CompactString::from(arg_str(&args, 1));
            let layer = arg_opt_u32(&args, 2).map(|v| v as u8);
            let force = matches!(args.get(3), Some(Value::Boolean(true)));
            ctx.commands.push(EngineCommand::PlayAnim {
                entity,
                name,
                layer,
                force,
            });
        }
        BridgeMethod::CmdStopAnim => {
            let entity = arg_entity(&args, 0);
            let layer = arg_opt_u32(&args, 1).map(|v| v as u8);
            ctx.commands.push(EngineCommand::StopAnim { entity, layer });
        }
        BridgeMethod::CmdStartMorph => {
            let entity = arg_entity(&args, 0);
            let anim = CompactString::from(arg_str(&args, 1));
            let duration_ms = arg_opt_u32(&args, 2);
            ctx.commands.push(EngineCommand::StartMorph {
                entity,
                anim,
                duration_ms,
            });
        }
        BridgeMethod::CmdTeleport => {
            let entity = arg_entity(&args, 0);
            let pos = arg_vec3(&args, 1, lua);
            let yaw = arg_f32(&args, 2);
            ctx.commands
                .push(EngineCommand::Teleport { entity, pos, yaw });
        }
        BridgeMethod::CmdSetMoveIntent => {
            let entity = arg_entity(&args, 0);
            let dir = arg_vec3(&args, 1, lua);
            let speed = arg_opt_f32(&args, 2).filter(|s| s.is_finite() && *s > 0.0);
            let turn_yaw = arg_opt_f32(&args, 3).filter(|y| y.is_finite());
            let speed_value = speed.unwrap_or(0.0);
            ctx.commands.push(EngineCommand::SetMoveIntent {
                entity,
                intent: ActorIntent {
                    move_dir: dir,
                    turn_rate: 0.0,
                    desired_yaw: turn_yaw,
                    // Preserve an explicit gait hint for HUD/anim while retaining exact speed.
                    sprint: speed_value > 4.0,
                    jump: false,
                    sneak: false,
                    dive_delta: 0.0,
                    climb_input: None,
                    speed,
                },
            });
        }
        BridgeMethod::CmdSetFocus => {
            let actor = arg_entity(&args, 0);
            let target = arg_opt_entity(&args, 1);
            ctx.commands.push(EngineCommand::SetFocus { actor, target });
        }
        BridgeMethod::CmdSetOccupying => {
            let actor = arg_entity(&args, 0);
            let target = arg_opt_entity(&args, 1);
            ctx.commands
                .push(EngineCommand::SetOccupying { actor, target });
        }
        BridgeMethod::CmdDespawn => {
            let entity = arg_entity(&args, 0);
            ctx.commands.push(EngineCommand::Despawn(entity));
        }
        BridgeMethod::CmdTransferInventory => {
            let item = arg_entity(&args, 0);
            let new_owner = arg_entity(&args, 1);
            ctx.commands
                .push(EngineCommand::TransferInventory { item, new_owner });
        }
        BridgeMethod::CmdDropItem => {
            let item = arg_entity(&args, 0);
            let pos = arg_vec3(&args, 1, lua);
            ctx.commands.push(EngineCommand::DropItem { item, pos });
        }
        BridgeMethod::CmdEquipItem => {
            let actor = arg_entity(&args, 0);
            let item = arg_entity(&args, 1);
            let slot = parse_equip_slot(&arg_str(&args, 2));
            ctx.commands
                .push(EngineCommand::EquipItem { actor, item, slot });
        }
        BridgeMethod::CmdUnequipItem => {
            let actor = arg_entity(&args, 0);
            let item = arg_entity(&args, 1);
            ctx.commands
                .push(EngineCommand::UnequipItem { actor, item });
        }
        BridgeMethod::CmdSetCameraMode => {
            let mode = parse_camera_mode(&arg_str(&args, 0));
            ctx.commands.push(EngineCommand::SetCameraMode { mode });
        }
        BridgeMethod::CmdSetMusicTheme => {
            let theme = CompactString::from(arg_str(&args, 0));
            let transition = match arg_str(&args, 1).to_ascii_lowercase().as_str() {
                "immediate" => TransitionTiming::Immediate,
                "beat" => TransitionTiming::Beat,
                _ => TransitionTiming::Measure,
            };
            ctx.commands
                .push(EngineCommand::SetMusicTheme { theme, transition });
        }
        BridgeMethod::CmdTriggerVob => {
            let target_name = CompactString::from(arg_str(&args, 0));
            let sender = arg_opt_entity(&args, 1);
            let kind = match arg_str(&args, 2).to_ascii_lowercase().as_str() {
                "untrigger" | "onuntrigger" => TriggerKind::OnUntrigger,
                "touch" | "ontouch" => TriggerKind::OnTouch,
                "untouch" | "onuntouch" => TriggerKind::OnUntouch,
                "damage" | "ondamage" => TriggerKind::OnDamage,
                _ => TriggerKind::OnTrigger,
            };
            ctx.commands.push(EngineCommand::TriggerVob {
                target_name,
                sender,
                kind,
            });
        }
        BridgeMethod::CmdPushOverlay => {
            let entity = arg_entity(&args, 0);
            let mds = CompactString::from(arg_str(&args, 1));
            let duration_ms = arg_opt_u32(&args, 2);
            ctx.commands.push(EngineCommand::PushOverlay {
                entity,
                mds,
                duration_ms,
            });
        }
        BridgeMethod::CmdPopOverlay => {
            let entity = arg_entity(&args, 0);
            let mds = CompactString::from(arg_str(&args, 1));
            ctx.commands.push(EngineCommand::PopOverlay { entity, mds });
        }
        BridgeMethod::CmdLaunchProjectile => {
            let owner = arg_entity(&args, 0);
            let origin = arg_vec3(&args, 1, lua);
            let velocity = arg_vec3(&args, 2, lua);
            let kind = match arg_str(&args, 3).to_ascii_lowercase().as_str() {
                "bolt" => ProjectileKind::Bolt,
                "spell" => ProjectileKind::Spell,
                _ => ProjectileKind::Arrow,
            };
            ctx.commands.push(EngineCommand::LaunchProjectile {
                owner,
                origin,
                velocity,
                kind,
            });
        }
        BridgeMethod::CmdSpawnPfx => {
            let name = CompactString::from(arg_str(&args, 0));
            let pos = arg_vec3(&args, 1, lua);
            let entity = arg_opt_entity(&args, 2);
            let anchor = if let Some(entity) = entity {
                FxAnchor::Entity(entity)
            } else {
                FxAnchor::WorldPos(pos)
            };
            ctx.commands.push(EngineCommand::SpawnPfx { name, anchor });
        }
        BridgeMethod::CmdSpawnVfx => {
            let name = CompactString::from(arg_str(&args, 0));
            let caster = arg_entity(&args, 1);
            let target = arg_opt_entity(&args, 2);
            ctx.commands.push(EngineCommand::SpawnVfx {
                name,
                caster,
                target,
            });
        }
        BridgeMethod::CmdAdvanceTime => {
            let seconds = arg_f32(&args, 0);
            ctx.commands.push(EngineCommand::AdvanceTime { seconds });
        }
    }

    Ok(out)
}

fn arg_opt_string(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(s)) => s.to_str().ok().map(|v| v.to_string()),
        _ => None,
    }
}

fn arg_bool(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Boolean(true)))
}

fn arg_opt_f32_value(value: Option<&Value>) -> Option<f32> {
    match value {
        Some(Value::Number(n)) if n.is_finite() => Some(*n as f32),
        Some(Value::Integer(i)) => Some(*i as f32),
        _ => None,
    }
}

fn parse_query_mask(value: Option<&Value>) -> u8 {
    let all = 0b111;
    match value {
        Some(Value::String(s)) => match s.to_str().map(|v| v.to_ascii_lowercase()) {
            Ok(v) if v == "actor" || v == "npc" => 0b001,
            Ok(v) if v == "vob" => 0b010,
            Ok(v) if v == "item" => 0b100,
            _ => all,
        },
        Some(Value::Integer(i)) => (*i as u8) & all,
        Some(Value::Number(n)) => (*n as u8) & all,
        _ => all,
    }
}

fn query_kind_bit(kind: BridgeEntityKind) -> u8 {
    match kind {
        BridgeEntityKind::Actor => 0b001,
        BridgeEntityKind::Vob => 0b010,
        BridgeEntityKind::Item => 0b100,
    }
}

fn parse_panel_content(tbl: &Table) -> mlua::Result<PanelContent> {
    let title = tbl.get::<Option<String>>("title")?.unwrap_or_default();
    let background_key = tbl
        .get::<Option<String>>("background_key")?
        .unwrap_or_default()
        .into();
    let mut rows = Vec::new();
    if let Ok(row_table) = tbl.get::<Table>("rows") {
        for entry in row_table.sequence_values::<Table>() {
            let row = entry?;
            let label: String = row.get("label").unwrap_or_default();
            let style = match row.get::<Option<String>>("style")?.as_deref() {
                Some("selected") => PanelRowStyle::Selected,
                Some("important") => PanelRowStyle::Important,
                Some("dim") => PanelRowStyle::Dim,
                _ => PanelRowStyle::Normal,
            };
            rows.push(PanelRow { label, style });
        }
    }
    Ok(PanelContent {
        title,
        background_key,
        rows,
    })
}

fn parse_dialog_choices(value: Option<&Value>) -> mlua::Result<Vec<UiDialogChoice>> {
    let mut choices = Vec::new();
    if let Some(Value::Table(tbl)) = value {
        for entry in tbl.sequence_values::<Table>() {
            let row = entry?;
            let index: u32 = row.get("index").unwrap_or(0);
            let label: String = row.get("label").unwrap_or_default();
            let important: bool = row.get("important").unwrap_or(false);
            choices.push(UiDialogChoice {
                index,
                label,
                important,
            });
        }
    }
    Ok(choices)
}

fn parse_quest_log(value: Option<&Value>) -> mlua::Result<Vec<UiQuestEntry>> {
    let mut entries = Vec::new();
    if let Some(Value::Table(tbl)) = value {
        for entry in tbl.sequence_values::<Table>() {
            let row = entry?;
            let topic: String = row.get("topic").unwrap_or_default();
            let status: String = row.get("status").unwrap_or_else(|_| "RUNNING".into());
            let mut notes = Vec::new();
            if let Ok(list) = row.get::<Table>("notes") {
                for note in list.sequence_values::<String>() {
                    notes.push(note?);
                }
            }
            entries.push(UiQuestEntry {
                topic,
                status: status.into(),
                notes,
            });
        }
    }
    Ok(entries)
}

fn parse_character_stats(value: Option<&Value>) -> mlua::Result<Vec<(CompactString, String)>> {
    let mut stats = Vec::new();
    if let Some(Value::Table(tbl)) = value {
        let seq: Vec<Table> = tbl
            .clone()
            .sequence_values::<Table>()
            .filter_map(Result::ok)
            .collect();
        if seq.is_empty() {
            let mut pairs = Vec::new();
            for pair in tbl.pairs::<String, Value>() {
                let (key, val) = pair?;
                let text = match val {
                    Value::String(s) => s.to_str().map(|v| v.to_string()).unwrap_or_default(),
                    Value::Integer(i) => i.to_string(),
                    Value::Number(n) => n.to_string(),
                    Value::Boolean(b) => b.to_string(),
                    _ => continue,
                };
                pairs.push((CompactString::from(key), text));
            }
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            stats.extend(pairs);
        } else {
            for row in seq {
                if let (Some(key), Some(val)) = (
                    row.get::<Option<String>>("key")?,
                    row.get::<Option<String>>("value")?,
                ) {
                    stats.push((CompactString::from(key), val));
                } else if let (Some(key), Some(val)) = (
                    row.get::<Option<String>>("name")?,
                    row.get::<Option<String>>("value")?,
                ) {
                    stats.push((CompactString::from(key), val));
                }
            }
        }
    }
    Ok(stats)
}

fn parse_inventory_slots(value: Option<&Value>) -> mlua::Result<Vec<UiInventorySlot>> {
    let mut slots = Vec::new();
    if let Some(Value::Table(tbl)) = value {
        for entry in tbl.sequence_values::<Table>() {
            let row = entry?;
            let raw_item = row
                .get::<Option<f64>>("item")
                .ok()
                .flatten()
                .or(row.get::<Option<f64>>("entity").ok().flatten())
                .unwrap_or(0.0);
            let item = if raw_item > 0.0 {
                entity_from_instance_bits(luau_to_handle_bits(raw_item))
            } else {
                Entity::PLACEHOLDER
            };
            slots.push(UiInventorySlot {
                item,
                name: row.get("name").unwrap_or_default(),
                visual: row
                    .get::<Option<String>>("visual")?
                    .unwrap_or_default()
                    .into(),
                stack_count: row.get::<u32>("stack_count").unwrap_or(1),
                equipped: row.get("equipped").unwrap_or(false),
            });
        }
    }
    Ok(slots)
}

fn parse_menu_items(value: Option<&Value>) -> mlua::Result<Vec<UiMenuItem>> {
    let mut items = Vec::new();
    if let Some(Value::Table(tbl)) = value {
        for entry in tbl.sequence_values::<Table>() {
            let row = entry?;
            items.push(UiMenuItem {
                id: row.get::<Option<String>>("id")?.unwrap_or_default().into(),
                label: row.get("label").unwrap_or_default(),
                enabled: row.get("enabled").unwrap_or(true),
            });
        }
    }
    Ok(items)
}

fn parse_camera_rig(tbl: &Table) -> mlua::Result<CameraRigSpec> {
    let vec3 = |key: &str| -> mlua::Result<Option<Vec3>> {
        match tbl.get::<Option<mlua::Vector>>(key)? {
            Some(v) => Ok(Some(luau_to_vec3(v))),
            None => Ok(None),
        }
    };
    Ok(CameraRigSpec {
        mode: tbl
            .get::<Option<String>>("mode")?
            .unwrap_or_else(|| "third_person".into())
            .into(),
        min_distance: tbl.get::<Option<f32>>("min_distance")?,
        max_distance: tbl.get::<Option<f32>>("max_distance")?,
        desired_distance: tbl.get::<Option<f32>>("desired_distance")?,
        target_offset: vec3("target_offset")?,
        pitch: tbl.get::<Option<f32>>("pitch")?,
        yaw_offset: tbl.get::<Option<f32>>("yaw_offset")?,
        collision: tbl.get::<Option<bool>>("collision")?,
    })
}

fn parse_engine_setting(
    kind: Option<&Value>,
    value: Option<&Value>,
) -> mlua::Result<EngineSetting> {
    let kind = match kind {
        Some(Value::String(s)) => s.to_str()?.to_ascii_lowercase(),
        _ => String::new(),
    };
    match kind.as_str() {
        "clock" => {
            let (day, seconds_of_day) = match value {
                Some(Value::Table(tbl)) => (
                    tbl.get::<Option<u32>>("day")?,
                    tbl.get::<Option<f32>>("seconds_of_day")?,
                ),
                Some(Value::Number(seconds)) => (None, Some(*seconds as f32)),
                Some(Value::Integer(seconds)) => (None, Some(*seconds as f32)),
                _ => (None, None),
            };
            Ok(EngineSetting::Clock {
                day,
                seconds_of_day,
            })
        }
        "weather" => {
            let (weather_kind, intensity) = match value {
                Some(Value::Table(tbl)) => (
                    tbl.get::<Option<String>>("kind")?
                        .unwrap_or_else(|| "clear".into()),
                    tbl.get::<Option<f32>>("intensity")?.unwrap_or(1.0),
                ),
                Some(Value::String(s)) => (s.to_str()?.to_string(), 1.0),
                _ => ("clear".into(), 0.0),
            };
            Ok(EngineSetting::Weather {
                kind: weather_kind.into(),
                intensity,
            })
        }
        "gizmos" => match value {
            Some(Value::Table(tbl)) => Ok(EngineSetting::Gizmos {
                waynet: tbl.get::<Option<bool>>("waynet")?.unwrap_or(false),
                bsp: tbl.get::<Option<bool>>("bsp")?.unwrap_or(false),
                lights: tbl.get::<Option<bool>>("lights")?.unwrap_or(false),
            }),
            Some(v) => {
                let on = arg_bool(Some(v));
                Ok(EngineSetting::Gizmos {
                    waynet: on,
                    bsp: on,
                    lights: on,
                })
            }
            None => Ok(EngineSetting::Gizmos {
                waynet: false,
                bsp: false,
                lights: false,
            }),
        },
        "render_preset" => Ok(EngineSetting::RenderPreset(
            arg_opt_string(value)
                .unwrap_or_else(|| "modern".into())
                .into(),
        )),
        "render_feature" => match value {
            Some(Value::Table(tbl)) => Ok(EngineSetting::RenderFeature {
                feature: tbl
                    .get::<Option<String>>("feature")?
                    .unwrap_or_default()
                    .into(),
                enabled: tbl.get::<Option<bool>>("enabled")?.unwrap_or(true),
            }),
            _ => Ok(EngineSetting::RenderFeature {
                feature: arg_opt_string(value).unwrap_or_default().into(),
                enabled: true,
            }),
        },
        "app_exit" => Ok(EngineSetting::AppExit),
        _ => Err(mlua::Error::external(format!(
            "unknown engine setting '{kind}'"
        ))),
    }
}

fn arg_str(args: &MultiValue, idx: usize) -> String {
    match args.get(idx) {
        Some(Value::String(s)) => s.to_str().map(|v| v.to_string()).unwrap_or_default(),
        _ => String::new(),
    }
}

fn arg_handle_bits(args: &MultiValue, idx: usize) -> u64 {
    match args.get(idx) {
        Some(Value::Integer(i)) => (*i).max(0) as u64,
        Some(Value::Number(n)) => luau_to_handle_bits(*n),
        _ => 0,
    }
}

fn arg_instance(args: &MultiValue, idx: usize) -> InstanceId {
    unpack_instance(arg_handle_bits(args, idx))
}

fn arg_entity(args: &MultiValue, idx: usize) -> Entity {
    entity_from_instance_bits(arg_handle_bits(args, idx))
}

fn arg_opt_entity(args: &MultiValue, idx: usize) -> Option<Entity> {
    match args.get(idx) {
        Some(Value::Number(n)) if *n > 0.0 => {
            Some(entity_from_instance_bits(luau_to_handle_bits(*n)))
        }
        Some(Value::Integer(i)) if *i > 0 => Some(entity_from_instance_bits((*i).cast_unsigned())),
        _ => None,
    }
}

fn arg_u64(args: &MultiValue, idx: usize) -> u64 {
    match args.get(idx) {
        Some(Value::Integer(i)) => (*i).max(0) as u64,
        Some(Value::Number(n)) => n.max(0.0) as u64,
        _ => 0,
    }
}

fn arg_u32(args: &MultiValue, idx: usize) -> u32 {
    arg_u64(args, idx) as u32
}

fn arg_opt_u32(args: &MultiValue, idx: usize) -> Option<u32> {
    match args.get(idx) {
        Some(Value::Integer(i)) if *i >= 0 => Some(*i as u32),
        Some(Value::Number(n)) if *n >= 0.0 => Some(*n as u32),
        _ => None,
    }
}

fn arg_i32(args: &MultiValue, idx: usize) -> i32 {
    match args.get(idx) {
        Some(Value::Integer(i)) => *i as i32,
        Some(Value::Number(n)) => *n as i32,
        _ => 0,
    }
}

fn arg_opt_f32(args: &MultiValue, idx: usize) -> Option<f32> {
    match args.get(idx) {
        Some(Value::Number(n)) => Some(*n as f32),
        Some(Value::Integer(i)) => Some(*i as f32),
        _ => None,
    }
}

fn arg_f32(args: &MultiValue, idx: usize) -> f32 {
    match args.get(idx) {
        Some(Value::Number(n)) => *n as f32,
        Some(Value::Integer(i)) => *i as f32,
        _ => 0.0,
    }
}

fn parse_equip_slot(name: &str) -> EquipSlot {
    match name.trim().to_ascii_lowercase().as_str() {
        "melee" | "melee_weapon" => EquipSlot::MeleeWeapon,
        "ranged" | "ranged_weapon" => EquipSlot::RangedWeapon,
        "shield" => EquipSlot::Shield,
        "ring" | "ring_left" => EquipSlot::RingLeft,
        "ring_right" => EquipSlot::RingRight,
        "amulet" => EquipSlot::Amulet,
        "belt" => EquipSlot::Belt,
        "spell" => EquipSlot::Spell(0),
        _ => EquipSlot::Armor,
    }
}

fn parse_camera_mode(name: &str) -> CameraMode {
    let lower = name.trim().to_ascii_lowercase();
    let preset = lower.replace('-', "_");
    match preset.as_str() {
        "third_person" | "normal" => CameraMode::ThirdPerson,
        "first_person" => CameraMode::FirstPerson,
        "free_fly" | "freefly" => CameraMode::FreeFly,
        "dialog" => CameraMode::Dialog,
        "inventory" => CameraMode::Inventory,
        "fight" | "melee" => CameraMode::Fight,
        "magic" => CameraMode::Magic,
        "ranged" => CameraMode::Ranged,
        "climb" => CameraMode::Climb,
        "swim" => CameraMode::Swim,
        "dive" => CameraMode::Dive,
        "fall" | "jump" => CameraMode::Fall,
        "death" => CameraMode::Death,
        "cutscene" => CameraMode::Cutscene,
        "mobsi" | "mob" => CameraMode::Mobsi,
        _ => CameraMode::from_preset_name(&lower.to_ascii_uppercase())
            .unwrap_or(CameraMode::ThirdPerson),
    }
}

/// Tri-state scope argument: absent/nil (leave unchanged), `0` (clear to null),
/// or a packed `InstanceId` (override with that live handle).
enum ScopeArg {
    Unset,
    Null,
    Instance(InstanceId),
}

impl ScopeArg {
    fn into_override(self) -> (bool, Option<InstanceId>) {
        match self {
            Self::Unset => (false, None),
            Self::Null => (true, None),
            Self::Instance(id) => (true, Some(id)),
        }
    }
}

fn arg_scope_instance(args: &MultiValue, idx: usize) -> ScopeArg {
    match args.get(idx) {
        Some(Value::Integer(i)) if *i > 0 => {
            ScopeArg::Instance(unpack_instance((*i).cast_unsigned()))
        }
        Some(Value::Number(n)) if *n > 0.0 => ScopeArg::Instance(unpack_instance_luau(*n)),
        Some(Value::Integer(_) | Value::Number(_)) => ScopeArg::Null,
        _ => ScopeArg::Unset,
    }
}

fn arg_vec3(args: &MultiValue, idx: usize, lua: &Lua) -> glam::Vec3 {
    args.get(idx)
        .and_then(|v| mlua::Vector::from_lua(v.clone(), lua).ok())
        .map_or(glam::Vec3::ZERO, luau_to_vec3)
}

pub(crate) fn vm_value_to_lua(lua: &Lua, val: &VmValue) -> mlua::Result<Value> {
    match val {
        VmValue::Void | VmValue::Instance(None) => Ok(Value::Nil),
        VmValue::Int(i) => Ok(Value::Integer(i64::from(*i))),
        VmValue::Float(f) => Ok(Value::Number(f64::from(*f))),
        VmValue::String(s) => Ok(Value::String(lua.create_string(s)?)),
        VmValue::Instance(Some(id)) => Ok(Value::Number(pack_instance_luau(*id))),
    }
}

fn collect_lua_arg_values(args: &MultiValue) -> mlua::Result<Vec<Value>> {
    let mut raw_args = Vec::new();
    if let Some(Value::Table(tbl)) = args.get(2) {
        for pair in tbl.sequence_values::<Value>() {
            raw_args.push(pair?);
        }
    }
    Ok(raw_args)
}

fn convert_lua_args(raw_args: &[Value], vm: &DaedalusVm, sym_id: Option<SymbolId>) -> Vec<VmValue> {
    let expected: Vec<DataType> = sym_id.map_or_else(Vec::new, |id| {
        vm.script()
            .function_params(id)
            .iter()
            .map(|p| p.data_type)
            .collect()
    });
    raw_args
        .iter()
        .cloned()
        .enumerate()
        .map(|(idx, value)| lua_to_vm_value(value, expected.get(idx).copied()))
        .collect()
}

/// Converts a Luau value using the destination Daedalus type when known, preventing whole
/// float literals (`2.0`) from being encoded as `VmValue::Int(2)` and reinterpreted as bits.
pub(crate) fn lua_to_vm_value(val: Value, expected: Option<DataType>) -> VmValue {
    match expected {
        Some(DataType::Float) => match val {
            Value::Number(n) => VmValue::Float(n as f32),
            Value::Integer(i) => VmValue::Float(i as f32),
            Value::Boolean(b) => VmValue::Float(f32::from(b)),
            _ => VmValue::Float(0.0),
        },
        Some(DataType::Int) => match val {
            Value::Integer(i) => VmValue::Int(i as i32),
            Value::Number(n) => VmValue::Int(n as i32),
            Value::Boolean(b) => VmValue::Int(i32::from(b)),
            _ => VmValue::Int(0),
        },
        Some(DataType::String) => match val {
            Value::String(s) => {
                VmValue::String(s.to_str().map(|v| v.to_string()).unwrap_or_default())
            }
            _ => VmValue::String(String::new()),
        },
        Some(DataType::Instance) => {
            // A null/invalid external instance result must still push an Instance slot;
            // returning Void leaves the caller's stack underflowed.
            let instance = match val {
                Value::Integer(i) if i > 0 => Some(unpack_instance(i.cast_unsigned())),
                Value::Number(n) if n > 0.0 => Some(unpack_instance_luau(n)),
                _ => None,
            };
            VmValue::Instance(instance)
        }
        _ => match val {
            Value::Boolean(b) => VmValue::Int(i32::from(b)),
            Value::Integer(i) => VmValue::Int(i as i32),
            Value::Number(n) => {
                if n.fract() == 0.0 && n >= f64::from(i32::MIN) && n <= f64::from(i32::MAX) {
                    VmValue::Int(n as i32)
                } else {
                    VmValue::Float(n as f32)
                }
            }
            Value::String(s) => {
                VmValue::String(s.to_str().map(|v| v.to_string()).unwrap_or_default())
            }
            _ => VmValue::Void,
        },
    }
}

/// Helper to read a `mlua::Vector` cleanly when needed by tests or scripts.
pub fn value_as_vec3(val: Value, lua: &Lua) -> Option<glam::Vec3> {
    mlua::Vector::from_lua(val, lua).ok().map(luau_to_vec3)
}

#[cfg(test)]
mod bridge_method_tests {
    use super::BridgeMethod;

    #[test]
    fn bridge_method_covers_every_registered_abi_signature() {
        for sig in crate::typegen::ENGINE_ABI_SIGNATURES {
            let key = if sig.namespace.is_empty() {
                sig.name.to_string()
            } else {
                format!("{}_{}", sig.namespace, sig.name)
            };
            assert!(
                BridgeMethod::from_key(&key).is_some(),
                "missing BridgeMethod variant for ABI key {key}"
            );
        }
    }
}
