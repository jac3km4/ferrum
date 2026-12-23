use super::{
    ActiveCameraMode, ActiveOverlay, Actor, ActorIdentity, ActorIntent, ActorVisual,
    AnimController, AppliedCameraMode, AtmosphereState, AudioZone, BspIndex, CameraMode,
    CollisionWorld, CombatFxAssets, CombatHealth, CommandBuffer, CompactString, ConsoleState,
    CutsceneLibraryResource, DaedalusRef, DaedalusRegistryResource, DaedalusVm, DebugGizmos,
    DialogInfoCatalogResource, EngineCommand, EnhancementsPreset, EquippedBy,
    FerrumSurfaceMaterial, FerrumWaterMaterial, FocusedOn, FreePointRegistry, FxAnchor,
    GameLaunchConfig, HashMap, HashSet, Hero, HeroRigState, InstanceEntityMap, InstanceId,
    InteractiveObject, InventoryOf, ItemVisualCache, KinematicBody, Lockable, LockpickActive,
    LogicalTransform, LuauRuntime, MainSceneCamera, MaterialCache, MaterialLoaderCtx, MobsiBounds,
    MobsiId, ModelScriptAsset, MorphAnchor, MorphController, MotorState, MusicDirector,
    NpcAnimState, NpcReaction, NpcRig, NpcRigSpec, NullDispatcher, Occupying, OrbitCamera,
    PendingActorVisuals, PendingConsoleEvals, PendingDamage, PendingDamageEntry,
    PendingInstanceCommands, PendingTriggerVobs, PfxEmitter, PrevTransform, Projectile,
    ProjectileKind, RenderEnhancements, ScriptEvent, ScriptEventQueue, ScriptSlot, SectorTable,
    SfxPlayRequest, SfxTable, SkeletonAsset, SkeletonJoints, SpatialAudioQueue, SymbolId,
    SystemParam, TickContext, TriggerOutput, TriggerOutputQueue, TriggerRuntime, UiActionQueue,
    UiPatch, UiViewModel, VfsRegistry, VfxInstance, VobId, VobIndex, WayNet, WorldAssetCache,
    WorldClock, WorldItem, WorldItemMetadata, WorldObject, WorldReadView, WorldScoped,
    WorldTravelIntent, cached_model_script_handle, cached_skeleton_handle,
    equip_slot_from_item_flags, insert_npc_anim_controller, instance_bits_from_entity_bits,
    load_npc_body_parts, load_npc_head_parts, normalize_world_name, spawn_npc_entity,
    spawn_npc_parts, spawn_world_item, visual_stem,
};
use bevy::prelude::*;
use ferrum_audio::music_zone_tag;
use ferrum_scripting::{
    BridgeActor, BridgeAudioZone, BridgeEntityKind, BridgeItem, BridgeVob, BridgeWorld,
    BridgeWorldIndex, EngineSetting, GameplayConfig, ItemCategories,
};

pub(super) fn parse_projectile_kind_label(kind: ProjectileKind) -> &'static str {
    match kind {
        ProjectileKind::Arrow => "arrow",
        ProjectileKind::Bolt => "bolt",
        ProjectileKind::Spell => "spell",
    }
}

pub(super) fn flush_pending_trigger_vobs(
    mut pending: ResMut<PendingTriggerVobs>,
    names: Query<(Entity, &WorldObject)>,
    mut runtime: ResMut<TriggerRuntime>,
) {
    if pending.0.is_empty() {
        return;
    }
    let map: HashMap<String, Entity> = names
        .iter()
        .filter(|(_, obj)| !obj.name.is_empty())
        .map(|(entity, obj)| (obj.name.to_ascii_uppercase(), entity))
        .collect();
    for (name, sender, kind) in pending.0.drain(..) {
        if let Some(&entity) = map.get(name.to_ascii_uppercase().as_str()) {
            runtime.push_signal(entity, kind, sender);
        } else {
            debug!("TriggerVob target '{name}' not found");
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_pending_damage(
    mut pending: ResMut<PendingDamage>,
    mut health: Query<(&mut CombatHealth, Option<&DaedalusRef>)>,
    refs: Query<&DaedalusRef>,
    mut events: ResMut<ScriptEventQueue>,
    mut vm_registry: Option<ResMut<DaedalusRegistryResource>>,
) {
    for entry in pending.0.drain(..) {
        let entity = entry.entity;
        let Ok((mut hp, victim_ref)) = health.get_mut(entity) else {
            continue;
        };
        hp.hp = (hp.hp - entry.amount).max(0.0);
        // Ruleset/script combat owns BS_UNCONSCIOUS vs BS_DEAD; ECS must not force every
        // zero-HP actor unconscious (which would make BS_DEAD unreachable).
        if hp.hp <= 0.0 {
            hp.unconscious = false;
        }
        debug!(
            "CombatHealth {:?}: -{} -> {:.0}/{:.0} hp",
            entity, entry.amount, hp.hp, hp.max_hp
        );

        // Mirror the authoritative damage into the Daedalus VM attribute and notify Luau AI.
        if let Some(victim_ref) = victim_ref {
            let victim_inst = InstanceId::from(*victim_ref);
            if let Some(registry) = vm_registry.as_deref_mut()
                && let Some(vm) = registry.0.get_mut(ScriptSlot::Gothic)
            {
                vm.set_member_int(victim_inst, "attribute", 0, hp.hp.round() as i32);
            }
            let attacker_inst = entry
                .attacker
                .and_then(|attacker| refs.get(attacker).ok())
                .map(|reference| InstanceId::from(*reference));
            events.push(ScriptEvent::Damage {
                victim: victim_inst,
                attacker: attacker_inst,
                amount: entry.amount,
            });
        }
    }
}
/// Forwards remaining UI actions (dialog choices, skips, script console commands) into the
/// deterministic script event queue immediately after the frame's UI systems run.
pub(super) fn forward_ui_actions_to_scripts(
    mut ui_actions: ResMut<UiActionQueue>,
    mut events: ResMut<ScriptEventQueue>,
) {
    for action in ui_actions.drain_all() {
        events.push(ScriptEvent::Ui(action));
    }
}

/// Canonical lowercase motor-state name exposed to Luau via `hero_pose`/`actor_pose`.
fn motor_state_name(state: MotorState) -> &'static str {
    match state {
        MotorState::Grounded => "grounded",
        MotorState::Sliding => "sliding",
        MotorState::InAir => "in_air",
        MotorState::Falling => "falling",
        MotorState::Jumping => "jumping",
        MotorState::JumpUp => "jump_up",
        MotorState::ClimbUp => "climb_up",
        MotorState::Ladder => "ladder",
        MotorState::Wading => "wading",
        MotorState::Swimming => "swimming",
        MotorState::Diving => "diving",
    }
}

/// Read-only ECS/LuaBridge queries feeding on-demand world views into one script tick.
#[derive(SystemParam)]
pub(super) struct ScriptWorldSnapshot<'w, 's> {
    pub(super) bsp: Res<'w, BspIndex>,
    pub(super) cutscenes: Res<'w, CutsceneLibraryResource>,
    pub(super) ui: Res<'w, UiViewModel>,
    pub(super) audio_zones: Query<'w, 's, &'static AudioZone>,
    pub(super) heroes: Query<
        'w,
        's,
        (
            Entity,
            &'static Transform,
            Option<&'static LogicalTransform>,
            Option<&'static KinematicBody>,
            Option<&'static DaedalusRef>,
            Option<&'static CombatHealth>,
            Option<&'static ActorIdentity>,
            Option<&'static Occupying>,
            Option<&'static WorldObject>,
        ),
        With<Hero>,
    >,
    pub(super) actors: Query<
        'w,
        's,
        (
            Entity,
            &'static Transform,
            Option<&'static LogicalTransform>,
            Option<&'static KinematicBody>,
            Option<&'static DaedalusRef>,
            Option<&'static CombatHealth>,
            Option<&'static ActorIdentity>,
            Option<&'static Occupying>,
            Option<&'static WorldObject>,
        ),
        (With<Actor>, Without<Hero>),
    >,
    pub(super) interactives: Query<
        'w,
        's,
        (
            Entity,
            &'static Transform,
            &'static InteractiveObject,
            Option<&'static Lockable>,
            Option<&'static MobsiId>,
            Option<&'static MobsiBounds>,
            Option<&'static WorldObject>,
            Option<&'static DaedalusRef>,
        ),
        With<InteractiveObject>,
    >,
    pub(super) world_items: Query<
        'w,
        's,
        (
            Entity,
            &'static Transform,
            Option<&'static LogicalTransform>,
            &'static WorldItem,
            Option<&'static WorldItemMetadata>,
            &'static WorldObject,
            &'static DaedalusRef,
            Option<&'static InventoryOf>,
            Option<&'static EquippedBy>,
        ),
        With<WorldItem>,
    >,
}

/// Reused per-tick snapshot buffers for the Lua bridge.
#[derive(Default)]
pub(super) struct ScriptBuffers {
    actors: Vec<BridgeActor>,
    vobs: Vec<BridgeVob>,
    items: Vec<BridgeItem>,
    zones: Vec<BridgeAudioZone>,
    index: BridgeWorldIndex,
}

/// Executes the deterministic Luau gameplay tick and appends emitted [`EngineCommand`]s to the
/// shared buffer consumed by [`apply_living_world_commands`].
#[allow(clippy::too_many_arguments)]
pub(super) fn tick_living_world_scripts(
    launch: Res<GameLaunchConfig>,
    clock: Res<WorldClock>,
    waynet: Res<WayNet>,
    mut free_points: ResMut<FreePointRegistry>,
    sectors: Res<SectorTable>,
    collision: Res<CollisionWorld>,
    dialog_infos: Res<DialogInfoCatalogResource>,
    mut vm_registry: ResMut<DaedalusRegistryResource>,
    mut events: ResMut<ScriptEventQueue>,
    mut command_buffer: ResMut<CommandBuffer>,
    snapshot: ScriptWorldSnapshot,
    mut vob_index: ResMut<VobIndex>,
    mut buffers: Local<ScriptBuffers>,
    runtime: Option<ResMut<LuauRuntime>>,
    gameplay: Option<Res<GameplayConfig>>,
) {
    let Some(mut runtime) = runtime else {
        for _ in events.drain() {}
        return;
    };
    let item_categories = gameplay
        .as_deref()
        .map(|config| config.item_categories.clone())
        .unwrap_or_default();
    buffers.actors.clear();
    buffers.vobs.clear();
    buffers.items.clear();
    buffers.zones.clear();
    buffers.index.clear();
    for zone in &snapshot.audio_zones {
        buffers.zones.push(BridgeAudioZone {
            min: zone.bounds.min,
            max: zone.bounds.max,
            prefix: CompactString::from(music_zone_tag(&zone.theme_prefix)),
            priority: zone.priority,
            is_default: zone.is_default,
        });
    }
    let mut actor_instances: HashMap<Entity, InstanceId> = HashMap::new();
    if let Ok((entity, _, _, _, reference, _, _, _, _)) = snapshot.heroes.single()
        && let Some(reference) = reference
    {
        actor_instances.insert(entity, InstanceId::from(*reference));
    }
    for (entity, _, _, _, reference, _, _, _, _) in &snapshot.actors {
        if let Some(reference) = reference {
            actor_instances.insert(entity, InstanceId::from(*reference));
        }
    }
    for (entity, tf, obj, lock, mob_id, bounds, world_obj, reference) in &snapshot.interactives {
        let id = vob_index.register(entity, mob_id.map(|id| VobId(id.0)));
        let (bottom_y, top_y, anchor) = bounds.map_or(
            (tf.translation.y, tf.translation.y + 3.0, tf.translation),
            |bounds| (bounds.bottom_y, bounds.top_y, bounds.anchor_pos),
        );
        let focus_name = if obj.focus_name.is_empty() {
            world_obj.map(|obj| obj.name.clone()).unwrap_or_default()
        } else {
            obj.focus_name.clone()
        };
        let vob_slot = buffers.vobs.len();
        buffers
            .index
            .index_vob(id, reference.map(|r| InstanceId::from(*r)), vob_slot);
        buffers.vobs.push(BridgeVob {
            entity,
            id,
            kind: BridgeEntityKind::Vob,
            instance: reference.map(|r| InstanceId::from(*r)),
            scheme: CompactString::from(obj.scheme.as_str()),
            class_name: CompactString::from(obj.scheme.as_str()),
            focus_name: CompactString::from(focus_name.as_str()),
            pos: anchor,
            bottom_y,
            top_y,
            state: obj.state,
            state_count: obj.state_count.max(1),
            locked: lock.is_some_and(|l| l.locked),
            key_instance: lock.map_or(CompactString::default(), |l| l.key_instance.as_str().into()),
            pick_sequence: lock.map_or(CompactString::default(), |l| {
                l.pick_sequence.as_str().into()
            }),
            use_with_item: obj.use_with_item.as_str().into(),
            trigger_target: obj.trigger_target.as_str().into(),
            bounds_min: Vec3::new(anchor.x - 1.0, bottom_y, anchor.z - 1.0),
            bounds_max: Vec3::new(anchor.x + 1.0, top_y, anchor.z + 1.0),
        });
    }
    for (entity, tf, logical, item, metadata, obj, reference, owner, equipped_ref) in
        &snapshot.world_items
    {
        let id = vob_index.register(entity, None);
        let pos = logical.map_or(tf.translation, |lt| lt.0.translation);
        let instance = InstanceId::from(*reference);
        let owner_entity = owner.map(|owner| owner.0);
        let equipped = equipped_ref.is_some_and(|eq| Some(eq.wearer) == owner_entity);
        let vm = vm_registry.0.get(ScriptSlot::Gothic);
        let symbol = vm
            .and_then(|vm| vm.instance_symbol(instance))
            .map_or(0, |symbol| symbol.0);
        let (visual, item_type, main_flag, flags) = if let Some(metadata) = metadata {
            (
                if metadata.visual.is_empty() {
                    CompactString::from(metadata.visual_change.as_str())
                } else {
                    CompactString::from(metadata.visual.as_str())
                },
                metadata.item_type,
                metadata.mainflag,
                metadata.flags,
            )
        } else {
            let visual = vm
                .and_then(|vm| {
                    vm.get_member_string(instance, "visual", 0)
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            vm.get_member_string(instance, "visual_change", 0)
                                .filter(|s| !s.is_empty())
                        })
                })
                .map_or_else(CompactString::default, CompactString::from);
            let item_type = vm
                .and_then(|vm| vm.get_member_int(instance, "type", 0))
                .unwrap_or(0);
            let main_flag = vm
                .and_then(|vm| vm.get_member_int(instance, "mainflag", 0))
                .unwrap_or(0);
            let flags = vm
                .and_then(|vm| vm.get_member_int(instance, "flags", 0))
                .unwrap_or(0);
            (visual, item_type, main_flag, flags)
        };
        let slot = equip_slot_from_item_flags(main_flag, flags, &item_categories);
        let equip_slot = match slot {
            ferrum_core::EquipSlot::Armor => "armor",
            ferrum_core::EquipSlot::MeleeWeapon => "melee",
            ferrum_core::EquipSlot::RangedWeapon => "ranged",
            ferrum_core::EquipSlot::Shield => "shield",
            ferrum_core::EquipSlot::RingLeft => "ring_left",
            ferrum_core::EquipSlot::RingRight => "ring_right",
            ferrum_core::EquipSlot::Amulet => "amulet",
            ferrum_core::EquipSlot::Belt => "belt",
            ferrum_core::EquipSlot::Spell(_) => "spell",
        };
        if owner_entity.is_some() {
            let owner_instance =
                owner_entity.and_then(|owner| actor_instances.get(&owner).copied());
            let owner_vob = owner_entity
                .and_then(|owner| vob_index.id_for(owner))
                .map(|id| id.0);
            let stack_count = item.stack_count.max(1);
            buffers
                .index
                .index_item(owner_instance, owner_vob, symbol, stack_count);
            buffers.items.push(BridgeItem {
                instance,
                owner: owner_instance,
                owner_vob,
                name: CompactString::from(obj.name.as_str()),
                visual,
                stack_count,
                item_type,
                mainflag: main_flag,
                equip_slot: CompactString::from(equip_slot),
                equipped,
                symbol,
            });
        }
        if owner_entity.is_some() {
            continue;
        }
        let vob_slot = buffers.vobs.len();
        buffers.index.index_vob(id, Some(instance), vob_slot);
        buffers.vobs.push(BridgeVob {
            entity,
            id,
            kind: BridgeEntityKind::Item,
            instance: Some(instance),
            scheme: CompactString::default(),
            class_name: CompactString::from("item"),
            focus_name: CompactString::from(obj.name.as_str()),
            pos,
            bottom_y: pos.y,
            top_y: pos.y + 0.4,
            state: 1,
            state_count: 1,
            locked: false,
            key_instance: CompactString::default(),
            pick_sequence: CompactString::default(),
            use_with_item: CompactString::default(),
            trigger_target: CompactString::default(),
            bounds_min: pos - Vec3::splat(0.4),
            bounds_max: pos + Vec3::splat(0.4),
        });
    }
    let build_actor = |entity: Entity,
                       instance: InstanceId,
                       transform: &Transform,
                       logical: Option<&LogicalTransform>,
                       body: Option<&KinematicBody>,
                       health: Option<&CombatHealth>,
                       identity: Option<&ActorIdentity>,
                       occupying: Option<&Occupying>,
                       world_obj: Option<&WorldObject>|
     -> BridgeActor {
        let ltf = logical.map_or(*transform, |lt| lt.0);
        let (yaw, _, _) = ltf.rotation.to_euler(EulerRot::YXZ);
        let yaw = body.map_or(yaw, |body| body.facing_yaw);
        let forward = body.map_or_else(|| ltf.rotation * Vec3::NEG_Z, |body| body.forward_xz());
        BridgeActor {
            entity,
            instance,
            name: world_obj.map_or(CompactString::default(), |obj| {
                CompactString::from(obj.name.as_str())
            }),
            pos: ltf.translation,
            forward,
            yaw,
            velocity: body.map_or(Vec3::ZERO, |body| body.velocity),
            motor_state: CompactString::from(motor_state_name(
                body.map_or(MotorState::Grounded, |body| body.state),
            )),
            occupying_vob: occupying
                .and_then(|occ| vob_index.id_for(occ.0))
                .map(|id| id.0),
            guild: identity.map_or(0, |identity| identity.guild),
            is_human: identity.is_some_and(|identity| identity.is_human),
            hp: health.map_or(100.0, |health| health.hp),
            max_hp: health.map_or(100.0, |health| health.max_hp),
        }
    };
    let hero_bridge = snapshot.heroes.single().ok().and_then(
        |(entity, transform, logical, body, reference, health, identity, occupying, world_obj)| {
            let reference = reference?;
            Some(build_actor(
                entity,
                InstanceId::from(*reference),
                transform,
                logical,
                body,
                health,
                identity,
                occupying,
                world_obj,
            ))
        },
    );
    for (entity, transform, logical, body, reference, health, identity, occupying, world_obj) in
        &snapshot.actors
    {
        let Some(reference) = reference else {
            continue;
        };
        let built = build_actor(
            entity,
            InstanceId::from(*reference),
            transform,
            logical,
            body,
            health,
            identity,
            occupying,
            world_obj,
        );
        let actor_slot = buffers.actors.len();
        buffers.index.index_actor(built.instance, actor_slot);
        buffers.actors.push(built);
    }
    let bridge = BridgeWorld {
        hero: hero_bridge,
        actors: buffers.actors.as_slice(),
        vobs: buffers.vobs.as_slice(),
        items: buffers.items.as_slice(),
        audio_zones: buffers.zones.as_slice(),
        menu_items: snapshot.ui.menu_items.as_slice(),
        bsp: Some(&snapshot.bsp),
        cutscenes: Some(&snapshot.cutscenes.0),
        index: Some(&buffers.index),
    };
    let script_events: Vec<ScriptEvent> = events.drain().collect();
    {
        let mut ctx = TickContext {
            game_version: launch.version,
            clock: &clock,
            world_view: WorldReadView {
                waynet: &waynet,
                sectors: &sectors,
            },
            free_points: &mut free_points,
            collision: &collision,
            vm_registry: &mut vm_registry.0,
            commands: command_buffer.commands_mut(),
            dialog_infos: Some(&dialog_infos.0),
            bridge_depth: 0,
            bridge: Some(&bridge),
        };
        if let Err(err) = runtime.tick(&mut ctx, &script_events) {
            warn!("Luau living-world tick error: {err}");
        }
    }
}

#[derive(SystemParam)]
pub(super) struct ApplyCommandResources<'w> {
    pub(super) clock: ResMut<'w, WorldClock>,
    pub(super) lockpick_active: ResMut<'w, LockpickActive>,
    pub(super) vob_index: Res<'w, VobIndex>,
    pub(super) trigger_outputs: ResMut<'w, TriggerOutputQueue>,
    pub(super) pending_triggers: ResMut<'w, PendingTriggerVobs>,
    pub(super) pending_damage: ResMut<'w, PendingDamage>,
    pub(super) fx_assets: Res<'w, CombatFxAssets>,
    pub(super) active_camera: ResMut<'w, ActiveCameraMode>,
    pub(super) travel_intent: ResMut<'w, WorldTravelIntent>,
    pub(super) music_director: ResMut<'w, MusicDirector>,
    pub(super) vfs: Res<'w, VfsRegistry>,
    pub(super) asset_server: Res<'w, AssetServer>,
    pub(super) meshes: ResMut<'w, Assets<Mesh>>,
    pub(super) surface_mats: ResMut<'w, Assets<FerrumSurfaceMaterial>>,
    pub(super) water_mats: ResMut<'w, Assets<FerrumWaterMaterial>>,
    pub(super) material_cache: ResMut<'w, MaterialCache>,
    pub(super) vm_registry: ResMut<'w, DaedalusRegistryResource>,
    pub(super) launch: Res<'w, GameLaunchConfig>,
    pub(super) collision_world: Res<'w, CollisionWorld>,
    pub(super) instance_map: ResMut<'w, InstanceEntityMap>,
    pub(super) item_visual_cache: ResMut<'w, ItemVisualCache>,
    pub(super) scripts: ResMut<'w, Assets<ModelScriptAsset>>,
    pub(super) skeletons: ResMut<'w, Assets<SkeletonAsset>>,
    pub(super) pending_visuals: ResMut<'w, PendingActorVisuals>,
    pub(super) pending_instance: ResMut<'w, PendingInstanceCommands>,
    pub(super) asset_cache: ResMut<'w, WorldAssetCache>,
    pub(super) gameplay: Option<Res<'w, GameplayConfig>>,
}

/// Grouped resources/queries consumed by `apply_living_world_commands`.
#[derive(SystemParam)]
pub(super) struct ApplyCommandContext<'w, 's> {
    pub(super) pending_console: ResMut<'w, PendingConsoleEvals>,
    pub(super) cutscenes: Res<'w, CutsceneLibraryResource>,
    pub(super) sfx_table: Res<'w, SfxTable>,
    pub(super) ui_vm: ResMut<'w, UiViewModel>,
    pub(super) audio_queue: ResMut<'w, SpatialAudioQueue>,
    pub(super) script_events: ResMut<'w, ScriptEventQueue>,
    pub(super) living: ApplyCommandResources<'w>,
    pub(super) actors: Query<
        'w,
        's,
        (
            Option<&'static mut Transform>,
            Option<&'static mut PrevTransform>,
            Option<&'static mut LogicalTransform>,
            Option<&'static mut KinematicBody>,
            Option<&'static mut ActorIntent>,
            Option<&'static mut AnimController>,
            Option<&'static MorphAnchor>,
            Option<&'static mut SkeletonJoints>,
            Has<Hero>,
        ),
    >,
    pub(super) morphs: Query<'w, 's, &'static mut MorphController>,
    pub(super) npc_specs: Query<'w, 's, &'static mut NpcRigSpec, Without<Hero>>,
    pub(super) warned_subtitle_keys: Local<'s, HashSet<String>>,
}

/// Drains buffered `EngineCommand`s and applies them to the live ECS world, UI, audio, and
/// trigger graph in `SimSet::ApplyCommands`.
pub(super) fn apply_living_world_commands(
    mut command_buffer: ResMut<CommandBuffer>,
    mut commands_out: Commands,
    context: ApplyCommandContext,
) {
    let ApplyCommandContext {
        mut pending_console,
        cutscenes,
        sfx_table,
        mut ui_vm,
        mut audio_queue,
        mut script_events,
        mut living,
        mut actors,
        mut morphs,
        mut npc_specs,
        mut warned_subtitle_keys,
    } = context;

    // Drain trigger graph outputs produced in `SimSet::WorldQueries` of the previous tick.
    for output in living.trigger_outputs.drain() {
        match output {
            TriggerOutput::Damage {
                trigger,
                target: Some(target),
                amount,
            } => living.pending_damage.0.push(PendingDamageEntry {
                entity: target,
                amount,
                attacker: Some(trigger),
            }),
            TriggerOutput::Message { text, .. } => {
                debug!("MessageFilter: {text}");
            }
            TriggerOutput::ScriptCall {
                trigger,
                function_name,
                target,
            } => {
                debug!("TriggerScript '{function_name}' target={target:?}");
                let sender = living.instance_map.instance_for(trigger);
                let target = target.and_then(|entity| living.instance_map.instance_for(entity));
                script_events.push(ScriptEvent::TriggerScript {
                    fn_name: function_name,
                    sender,
                    target,
                });
            }
            TriggerOutput::ChangeLevel {
                level_name,
                start_vob,
                ..
            } => {
                info!("TriggerChangeLevel '{}' start='{}'", level_name, start_vob);
                living.travel_intent.destination = Some(normalize_world_name(&level_name));
                living.travel_intent.start_vob =
                    (!start_vob.is_empty()).then(|| start_vob.to_string());
            }
            TriggerOutput::Earthquake {
                origin,
                radius,
                duration_secs,
                ..
            } => debug!("Earthquake at {origin:?} radius={radius} duration={duration_secs}s"),
            TriggerOutput::Mover {
                trigger,
                open,
                keyframe,
                progress,
            } => debug!(
                "Mover trigger={trigger:?} open={open} keyframe={keyframe} progress={progress:.2}"
            ),
            TriggerOutput::Damage { target: None, .. } | TriggerOutput::Signal { .. } => {}
        }
    }

    let commands: Vec<EngineCommand> = command_buffer.drain().collect();
    for cmd in commands {
        match cmd {
            EngineCommand::PushUiPatch(mut patch) => {
                if let UiPatch::SetSubtitle {
                    speaker,
                    text,
                    is_hero,
                } = &mut patch
                {
                    let mut clear = false;
                    if let Some(key) = text.as_deref() {
                        let trimmed = key.trim();
                        if trimmed.is_empty() {
                            clear = true;
                        } else if let Some(line) = cutscenes.0.get(trimmed) {
                            *text = Some(line.text.clone());
                        } else if trimmed.starts_with('$')
                            || trimmed.to_ascii_uppercase().starts_with("SVM_")
                        {
                            // Never surface internal SVM/cutscene keys as subtitle text.
                            if warned_subtitle_keys.insert(trimmed.to_string()) {
                                warn!(
                                    "Unresolved dialogue subtitle key '{trimmed}'; hiding subtitle"
                                );
                            }
                            clear = true;
                        }
                    }
                    if clear {
                        *speaker = None;
                        *text = None;
                        *is_hero = false;
                    }
                }
                ui_vm.apply_patch(patch);
            }
            EngineCommand::PlayVoice { speaker, wav } => {
                let Some(speaker) = living.instance_map.resolve(speaker) else {
                    continue;
                };
                audio_queue.play_voice(speaker, wav, None, 1.5);
            }
            EngineCommand::PlaySfx { name, pos, range } => {
                if let Some(sel) = sfx_table.pick_variant(&name, living.clock.tick) {
                    audio_queue.play_sfx(SfxPlayRequest {
                        file: sel.file,
                        position: pos,
                        range: range.unwrap_or(sel.range),
                        volume: sel.volume,
                        pitch: sel.pitch,
                        looping: sel.looping,
                        duration_secs: 1.0,
                    });
                }
            }
            EngineCommand::PrintMessage { text } => {
                ui_vm.apply_patch(UiPatch::PushToast(text.to_string()));
            }
            EngineCommand::PushConsoleOutput { text } => {
                commands_out.queue(move |world: &mut World| {
                    if let Some(mut console) = world.get_resource_mut::<ConsoleState>() {
                        console.push_output(text.to_string());
                    }
                });
            }
            EngineCommand::EvalConsoleScript { code } => {
                pending_console.0.push(code);
            }
            EngineCommand::OpenMenuScreen { name } => {
                commands_out.queue(move |world: &mut World| {
                    let Some(items) = (|| {
                        let mut menu = world.get_resource_mut::<ferrum_ui::MenuState>()?;
                        menu.open_screen(name.as_str()).then(|| {
                            menu.active().map(|(screen, _)| {
                                screen
                                    .items
                                    .iter()
                                    .filter(|item| item.selectable)
                                    .map(|item| ferrum_ui::UiMenuItem {
                                        id: item.id.clone(),
                                        label: item.text.clone(),
                                        enabled: item.enabled,
                                    })
                                    .collect::<Vec<_>>()
                            })
                        })?
                    })() else {
                        return;
                    };
                    if let Some(mut vm) = world.get_resource_mut::<UiViewModel>() {
                        vm.menu_items = items;
                    }
                });
            }
            EngineCommand::SetMoveIntent { entity, intent } => {
                let Some(entity) = living.instance_map.resolve(entity) else {
                    continue;
                };
                if let Ok((_, _, _, _, Some(mut actor_intent), _, _, _, _)) = actors.get_mut(entity)
                {
                    *actor_intent = intent;
                }
            }
            EngineCommand::Teleport { entity, pos, yaw } => {
                let Some(entity) = living.instance_map.resolve(entity) else {
                    continue;
                };
                if let Ok((transform, prev, logical, body, _, _, _, _, _)) = actors.get_mut(entity)
                {
                    let tf =
                        Transform::from_translation(pos).with_rotation(Quat::from_rotation_y(yaw));
                    if let Some(mut transform) = transform {
                        *transform = tf;
                    }
                    if let Some(mut prev) = prev {
                        prev.0 = tf;
                    }
                    if let Some(mut logical) = logical {
                        logical.0 = tf;
                    }
                    if let Some(mut body) = body {
                        body.facing_yaw = yaw;
                        body.velocity = Vec3::ZERO;
                    }
                }
            }
            EngineCommand::PlayAnim {
                entity,
                name,
                layer,
                force,
            } => {
                let Some(entity) = living.instance_map.resolve(entity) else {
                    continue;
                };
                let mut played = false;
                if let Ok((_, _, _, _, _, Some(mut controller), _, joints, _)) =
                    actors.get_mut(entity)
                {
                    controller.request_play(name.as_str(), layer.map(u32::from), force);
                    played = joints.is_some();
                }
                if !played && let Some(reaction) = NpcReaction::from_anim(name.as_str()) {
                    commands_out.entity(entity).insert(reaction);
                }
            }
            EngineCommand::StopAnim { entity, layer } => {
                let Some(entity) = living.instance_map.resolve(entity) else {
                    continue;
                };
                commands_out.queue(move |world: &mut World| {
                    if let Some(mut controller) = world.get_mut::<AnimController>(entity) {
                        if let Some(layer) = layer {
                            controller.stop_layer(u32::from(layer));
                        } else {
                            controller.stop_layer(0);
                            controller.clear_above(0);
                        }
                    }
                });
            }
            EngineCommand::StartMorph {
                entity,
                anim,
                duration_ms,
            } => {
                let Some(entity) = living.instance_map.resolve(entity) else {
                    continue;
                };
                let head = actors
                    .get(entity)
                    .ok()
                    .and_then(|(_, _, _, _, _, _, anchor, _, _)| anchor.and_then(|a| a.0));
                if let Some(head) = head
                    && let Ok(mut morph) = morphs.get_mut(head)
                {
                    morph.start(anim, 1, duration_ms.map(|ms| ms as f32 / 1000.0));
                }
            }
            EngineCommand::SetHealthBar {
                entity,
                hp,
                max_hp,
                unconscious,
            } => {
                let Some(entity) = living.instance_map.resolve(entity) else {
                    continue;
                };
                commands_out.queue(move |world: &mut World| {
                    if let Some(mut health) = world.get_mut::<CombatHealth>(entity) {
                        health.hp = hp.max(0.0);
                        if let Some(max_hp) = max_hp {
                            health.max_hp = max_hp.max(health.hp).max(1.0);
                        }
                        if let Some(unconscious) = unconscious {
                            health.unconscious = unconscious;
                        } else if health.hp > 0.0 {
                            health.unconscious = false;
                        }
                    }
                    let reference = world.get::<DaedalusRef>(entity).copied();
                    if let Some(reference) = reference
                        && let Some(mut registry) =
                            world.get_resource_mut::<DaedalusRegistryResource>()
                        && let Some(vm) = registry.0.get_mut(ScriptSlot::Gothic)
                    {
                        vm.set_member_int(
                            InstanceId::from(reference),
                            "attribute",
                            0,
                            hp.round() as i32,
                        );
                    }
                });
            }
            EngineCommand::TriggerVob {
                target_name,
                sender,
                kind,
            } => {
                let sender = sender.and_then(|e| living.instance_map.resolve(e));
                living
                    .pending_triggers
                    .0
                    .push((target_name.to_string(), sender, kind));
            }
            EngineCommand::SetVobState {
                vob_id,
                state,
                locked,
            } => {
                let Some(entity) = living.vob_index.entity_for(VobId(vob_id)) else {
                    continue;
                };
                commands_out.queue(move |world: &mut World| {
                    if let Some(mut obj) = world.get_mut::<ferrum_world::InteractiveObject>(entity)
                    {
                        obj.state = state.min(obj.state_count);
                    }
                    if let Some(locked) = locked
                        && let Some(mut lock) = world.get_mut::<ferrum_world::Lockable>(entity)
                    {
                        lock.locked = locked;
                    }
                });
            }
            EngineCommand::SetLockpickActive { active } => {
                living.lockpick_active.0 = active;
            }
            EngineCommand::EnterLadder { actor, vob_id } => {
                let Some(actor) = living.instance_map.resolve(actor) else {
                    continue;
                };
                let Some(ladder_entity) = living.vob_index.entity_for(VobId(vob_id)) else {
                    continue;
                };
                commands_out.queue(move |world: &mut World| {
                    let bounds = world
                        .get::<ferrum_world::MobsiBounds>(ladder_entity)
                        .copied();
                    let transform = world
                        .get::<Transform>(ladder_entity)
                        .copied()
                        .unwrap_or_default();
                    let collider = world
                        .get::<ferrum_world::MobsiCollider>(ladder_entity)
                        .map(|c| c.0);
                    let Some(bounds) = bounds else {
                        return;
                    };
                    let ladder = ferrum_kinematics::LadderAttach {
                        entity: ladder_entity,
                        collider,
                        anchor_xz: bounds.anchor_pos,
                        bottom_y: bounds.bottom_y,
                        top_y: bounds.top_y,
                        facing_yaw: bounds.facing_yaw,
                    };
                    let current = world
                        .get::<LogicalTransform>(actor)
                        .map_or(transform.translation, |lt| lt.0.translation);
                    let Some(mut body) = world.get_mut::<KinematicBody>(actor).map(|b| *b) else {
                        return;
                    };
                    let new_pos = ferrum_kinematics::enter_ladder(&mut body, ladder, current);
                    if let Some(mut body_mut) = world.get_mut::<KinematicBody>(actor) {
                        *body_mut = body;
                    }
                    let tf = Transform::from_translation(new_pos)
                        .with_rotation(Quat::from_rotation_y(ladder.facing_yaw));
                    if let Some(mut t) = world.get_mut::<Transform>(actor) {
                        *t = tf;
                    }
                    if let Some(mut lt) = world.get_mut::<LogicalTransform>(actor) {
                        lt.0 = tf;
                    }
                    if let Some(mut pt) = world.get_mut::<PrevTransform>(actor) {
                        pt.0 = tf;
                    }
                    world.entity_mut(actor).insert(Occupying(ladder_entity));
                });
            }
            EngineCommand::ExitLadder { actor } => {
                let Some(actor) = living.instance_map.resolve(actor) else {
                    continue;
                };
                commands_out.queue(move |world: &mut World| {
                    let current = world
                        .get::<LogicalTransform>(actor)
                        .map_or(Vec3::ZERO, |transform| transform.0.translation);
                    let Some(mut body) = world.get_mut::<KinematicBody>(actor).map(|body| *body)
                    else {
                        world.entity_mut(actor).remove::<Occupying>();
                        return;
                    };
                    let (detached, _) = {
                        let collision = world.resource::<CollisionWorld>();
                        ferrum_kinematics::dismount_ladder_status(current, &mut body, collision)
                    };
                    if let Some(mut entity_body) = world.get_mut::<KinematicBody>(actor) {
                        *entity_body = body;
                    }
                    let tf = Transform::from_translation(detached)
                        .with_rotation(Quat::from_rotation_y(body.facing_yaw));
                    if let Some(mut transform) = world.get_mut::<Transform>(actor) {
                        *transform = tf;
                    }
                    if let Some(mut logical) = world.get_mut::<LogicalTransform>(actor) {
                        logical.0 = tf;
                    }
                    if let Some(mut prev) = world.get_mut::<PrevTransform>(actor) {
                        prev.0 = tf;
                    }
                    world.entity_mut(actor).remove::<Occupying>();
                });
            }
            EngineCommand::StopVoice { speaker } => {
                let Some(speaker) = living.instance_map.resolve(speaker) else {
                    continue;
                };
                audio_queue.stop_voice(speaker);
            }
            EngineCommand::SetWeaponDrawn { actor, drawn, slot } => {
                let Some(actor) = living.instance_map.resolve(actor) else {
                    continue;
                };
                commands_out.queue(move |world: &mut World| {
                    if let Some(mut rig) = world.get_mut::<HeroRigState>(actor) {
                        rig.weapon_drawn = drawn;
                        rig.weapon_swap_timer = 0.0;
                        if let Some(slot) = slot {
                            let mode = match slot.to_ascii_lowercase().as_str() {
                                "2h" | "two_handed" | "twohanded" => "2H",
                                "bow" | "ranged" => "BOW",
                                "crossbow" | "cbow" => "CBOW",
                                "magic" | "spell" | "mag" => "MAG",
                                _ => "1H",
                            };
                            rig.weapon_mode = CompactString::from(mode);
                        }
                    }
                });
            }
            EngineCommand::AdvanceTime { seconds } => {
                let total = living.clock.seconds_of_day + seconds.max(0.0);
                let extra_days = (total / WorldClock::SECONDS_PER_DAY).floor() as u32;
                living.clock.seconds_of_day = total % WorldClock::SECONDS_PER_DAY;
                living.clock.day = living.clock.day.saturating_add(extra_days);
            }
            EngineCommand::SetCameraMode { mode } => {
                living.active_camera.0 = mode;
            }
            EngineCommand::SetCameraRig { rig } => {
                let mode = match rig.mode.to_ascii_lowercase().as_str() {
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
                    _ => CameraMode::ThirdPerson,
                };
                living.active_camera.0 = mode;
                commands_out.queue(move |world: &mut World| {
                    if let Some(mut applied) = world.get_resource_mut::<AppliedCameraMode>() {
                        applied.0 = Some(mode);
                    }
                    let collision = rig.collision;
                    for mut orbit in world
                        .query_filtered::<&mut OrbitCamera, With<MainSceneCamera>>()
                        .iter_mut(world)
                    {
                        if let Some(min) = rig.min_distance {
                            orbit.min_distance = min.max(0.05);
                        }
                        if let Some(max) = rig.max_distance {
                            orbit.max_distance = max.max(orbit.min_distance);
                        }
                        if let Some(desired) = rig.desired_distance {
                            orbit.desired_distance =
                                desired.clamp(orbit.min_distance, orbit.max_distance);
                        }
                        if let Some(offset) = rig.target_offset {
                            orbit.target_offset = offset;
                        }
                        if let Some(pitch) = rig.pitch {
                            orbit.pitch = pitch;
                        }
                        if let Some(yaw) = rig.yaw_offset {
                            orbit.yaw = yaw;
                        }
                        if let Some(collision) = collision {
                            orbit.collision_enabled = collision;
                        }
                    }
                });
            }
            EngineCommand::SetEngineSetting { setting } => {
                commands_out.queue(move |world: &mut World| match setting {
                    EngineSetting::Clock {
                        day,
                        seconds_of_day,
                    } => {
                        if let Some(mut clock) = world.get_resource_mut::<WorldClock>() {
                            if let Some(day) = day {
                                clock.day = day;
                            }
                            if let Some(seconds) = seconds_of_day {
                                clock.seconds_of_day =
                                    seconds.rem_euclid(WorldClock::SECONDS_PER_DAY);
                            }
                        }
                    }
                    EngineSetting::Weather { kind, intensity } => {
                        if let Some(mut atmosphere) = world.get_resource_mut::<AtmosphereState>() {
                            atmosphere.weather = match kind.as_str() {
                                "storm" => ferrum_render::WeatherKind::Storm,
                                "rain" => ferrum_render::WeatherKind::Rain,
                                "snow" => ferrum_render::WeatherKind::Snow,
                                "overcast" | "cloudy" => ferrum_render::WeatherKind::Overcast,
                                _ => ferrum_render::WeatherKind::Clear,
                            };
                            atmosphere.weather_intensity = intensity.clamp(0.0, 1.0);
                        }
                    }
                    EngineSetting::Gizmos {
                        waynet,
                        bsp,
                        lights,
                    } => {
                        if let Some(mut gizmos) = world.get_resource_mut::<DebugGizmos>() {
                            gizmos.show_waynet = waynet;
                            gizmos.show_bsp = bsp;
                            gizmos.show_lights = lights;
                        }
                    }
                    EngineSetting::RenderPreset(name) => {
                        if let Some(preset) = EnhancementsPreset::from_name(name.as_str())
                            && let Some(mut enhancements) =
                                world.get_resource_mut::<RenderEnhancements>()
                        {
                            enhancements.apply_preset(preset);
                        }
                    }
                    EngineSetting::RenderFeature { feature, enabled } => {
                        if let Some(mut enhancements) =
                            world.get_resource_mut::<RenderEnhancements>()
                        {
                            enhancements.set_named_feature(&feature, enabled);
                        }
                    }
                    EngineSetting::AppExit => {
                        world.write_message(AppExit::Success);
                    }
                });
            }
            EngineCommand::SetMusicDirective {
                file,
                volume: _,
                timing,
                embellishment,
            } => {
                living.music_director.forced_theme = file;
                living.music_director.forced_timing = Some(timing);
                living.music_director.last_embellishment =
                    embellishment.as_deref().and_then(|name| {
                        match name.to_ascii_lowercase().as_str() {
                            "groove" => Some(ferrum_audio::Embellishment::Groove),
                            "intro" => Some(ferrum_audio::Embellishment::Intro),
                            "fill" => Some(ferrum_audio::Embellishment::Fill),
                            "break" => Some(ferrum_audio::Embellishment::Break),
                            "end" => Some(ferrum_audio::Embellishment::End),
                            "end_and_intro" | "endandintro" => {
                                Some(ferrum_audio::Embellishment::EndAndIntro)
                            }
                            "none" => Some(ferrum_audio::Embellishment::None),
                            _ => None,
                        }
                    });
            }
            EngineCommand::SetMusicPolicy {
                zone_prefix,
                default_prefix,
                urgency,
                volume,
            } => {
                living.music_director.zone_prefix = zone_prefix;
                living.music_director.default_prefix = default_prefix;
                living.music_director.urgency = match urgency.to_ascii_lowercase().as_str() {
                    "fight" => ferrum_audio::CombatUrgency::Fight,
                    "threat" => ferrum_audio::CombatUrgency::Threat,
                    _ => ferrum_audio::CombatUrgency::Standard,
                };
                living.music_director.volume = volume.clamp(0.0, 1.0);
                living.music_director.forced_theme = None;
                living.music_director.forced_timing = None;
                living.music_director.enabled = true;
            }
            EngineCommand::SetMusicTheme { theme, transition } => {
                debug!("SetMusicTheme '{theme}' ({transition:?})");
                living.music_director.forced_theme = Some(theme);
                living.music_director.forced_timing = Some(transition);
            }
            EngineCommand::LaunchProjectile {
                owner,
                origin,
                velocity,
                kind,
            } => {
                let Some(owner) = living.instance_map.resolve(owner) else {
                    continue;
                };
                let mat = if kind == ProjectileKind::Spell {
                    living.fx_assets.spell_mat.clone()
                } else {
                    living.fx_assets.projectile_mat.clone()
                };
                let transform = Transform::from_translation(origin);
                let kind_label = parse_projectile_kind_label(kind);
                commands_out.spawn((
                    Projectile {
                        owner,
                        kind,
                        velocity,
                        gravity: if kind == ProjectileKind::Spell {
                            0.0
                        } else {
                            9.81
                        },
                        lifetime_secs: 5.0,
                    },
                    transform,
                    PrevTransform(transform),
                    LogicalTransform(transform),
                    Visibility::default(),
                    Mesh3d(living.fx_assets.projectile_mesh.clone()),
                    MeshMaterial3d(mat),
                ));
                debug!("Launched {kind_label} projectile from {origin:?} velocity={velocity:?}");
            }
            EngineCommand::SpawnPfx { name, anchor } => {
                let anchor = match anchor {
                    FxAnchor::Entity(entity) => {
                        let Some(entity) = living.instance_map.resolve(entity) else {
                            continue;
                        };
                        FxAnchor::Entity(entity)
                    }
                    other => other,
                };
                let position = match &anchor {
                    FxAnchor::WorldPos(pos) => Some(*pos),
                    FxAnchor::Entity(_) | FxAnchor::BoneSlot { .. } => None,
                };
                let transform = position.map_or(Transform::IDENTITY, Transform::from_translation);
                let mut emitter = commands_out.spawn((
                    PfxEmitter::new(name, anchor, false, Some(2.0)),
                    transform,
                    Visibility::default(),
                ));
                if position.is_some() {
                    emitter.insert((
                        Mesh3d(living.fx_assets.pfx_mesh.clone()),
                        MeshMaterial3d(living.fx_assets.spell_mat.clone()),
                    ));
                }
            }
            EngineCommand::SpawnVfx {
                name,
                caster,
                target,
            } => {
                let Some(caster) = living.instance_map.resolve(caster) else {
                    continue;
                };
                let target = target.and_then(|e| living.instance_map.resolve(e));
                commands_out.spawn((
                    VfxInstance::new(name, caster, target),
                    Visibility::default(),
                ));
            }
            EngineCommand::Despawn(entity) => {
                let Some(entity) = living.instance_map.resolve(entity) else {
                    continue;
                };
                // Unregister before despawning so reused instance ids never resolve dangingly.
                living.instance_map.unregister(entity);
                commands_out.entity(entity).despawn();
            }
            EngineCommand::TransferInventory { item, new_owner } => {
                let Some(item) = living.instance_map.resolve(item) else {
                    continue;
                };
                let Some(owner) = living.instance_map.resolve(new_owner) else {
                    continue;
                };
                commands_out
                    .entity(item)
                    .remove::<EquippedBy>()
                    .insert((InventoryOf(owner), Visibility::Hidden));
            }
            EngineCommand::DropItem { item, pos } => {
                let Some(item) = living.instance_map.resolve(item) else {
                    continue;
                };
                let tf = Transform::from_translation(pos);
                commands_out
                    .entity(item)
                    .remove::<(InventoryOf, EquippedBy)>()
                    .insert((
                        tf,
                        PrevTransform(tf),
                        LogicalTransform(tf),
                        Visibility::Inherited,
                    ));
            }
            EngineCommand::EquipItem { actor, item, slot } => {
                let Some(actor) = living.instance_map.resolve(actor) else {
                    continue;
                };
                let Some(item) = living.instance_map.resolve(item) else {
                    continue;
                };
                commands_out.queue(move |world: &mut World| {
                    let previous: Vec<Entity> = world
                        .get::<ferrum_core::Equipment>(actor)
                        .map(|equipment| {
                            equipment
                                .iter()
                                .filter(|&old| old != item)
                                .filter(|&old| {
                                    world
                                        .get::<EquippedBy>(old)
                                        .is_some_and(|eq| eq.wearer == actor && eq.slot == slot)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    for old in previous {
                        world.entity_mut(old).remove::<EquippedBy>();
                    }
                    world.entity_mut(item).insert(EquippedBy {
                        wearer: actor,
                        slot,
                    });
                });
            }
            EngineCommand::ConsumeItem { entity } => {
                let Some(entity) = living.instance_map.resolve(entity) else {
                    continue;
                };
                commands_out.queue(move |world: &mut World| {
                    let remaining = world.get_mut::<WorldItem>(entity).is_some_and(|mut item| {
                        if item.stack_count > 1 {
                            item.stack_count -= 1;
                            true
                        } else {
                            false
                        }
                    });
                    if !remaining {
                        world.entity_mut(entity).despawn();
                        if let Some(mut map) = world.get_resource_mut::<InstanceEntityMap>() {
                            map.unregister(entity);
                        }
                    }
                });
            }
            EngineCommand::RemoveInventoryItem {
                owner,
                symbol,
                count,
            } => {
                let Some(owner) = living.instance_map.resolve(owner) else {
                    continue;
                };
                commands_out.queue(move |world: &mut World| {
                    let item_instances: Vec<Entity> = world
                        .get::<ferrum_core::Inventory>(owner)
                        .map(|inventory| inventory.iter().collect())
                        .unwrap_or_default();
                    let mut remaining = count;
                    let mut despawned = Vec::new();
                    for entity in item_instances {
                        if remaining == 0 {
                            break;
                        }
                        let Some(reference) = world.get::<DaedalusRef>(entity).copied() else {
                            continue;
                        };
                        let matches = world
                            .get_resource::<DaedalusRegistryResource>()
                            .and_then(|registry| registry.0.get(ScriptSlot::Gothic))
                            .and_then(|vm| vm.instance_symbol(InstanceId::from(reference)))
                            .is_some_and(|inst_symbol| inst_symbol.0 == symbol);
                        if !matches {
                            continue;
                        }
                        let stack = world
                            .get::<WorldItem>(entity)
                            .map_or(0, |item| item.stack_count);
                        if stack <= remaining {
                            remaining = remaining.saturating_sub(stack);
                            despawned.push(entity);
                        } else if let Some(mut item) = world.get_mut::<WorldItem>(entity) {
                            item.stack_count -= remaining;
                            remaining = 0;
                        }
                    }
                    for entity in despawned {
                        world.despawn(entity);
                        if let Some(mut map) = world.get_resource_mut::<InstanceEntityMap>() {
                            map.unregister(entity);
                        }
                    }
                });
            }
            EngineCommand::TransferItemToVob { item, vob_id } => {
                let Some(item) = living.instance_map.resolve(item) else {
                    continue;
                };
                let Some(owner) = living.vob_index.entity_for(VobId(vob_id)) else {
                    continue;
                };
                commands_out
                    .entity(item)
                    .remove::<EquippedBy>()
                    .insert((InventoryOf(owner), Visibility::Hidden));
            }
            EngineCommand::GiveVobItem {
                vob_id,
                item_symbol,
                count,
            } => {
                let Some(owner) = living.vob_index.entity_for(VobId(vob_id)) else {
                    continue;
                };
                spawn_owned_instance_item(
                    &mut living,
                    &mut commands_out,
                    owner,
                    item_symbol,
                    count,
                    false,
                );
            }
            EngineCommand::UnequipItem { item, .. } => {
                let Some(item) = living.instance_map.resolve(item) else {
                    continue;
                };
                commands_out.entity(item).remove::<EquippedBy>();
            }
            EngineCommand::SetFocus { actor, target } => {
                let Some(actor) = living.instance_map.resolve(actor) else {
                    continue;
                };
                if let Some(target) = target {
                    let Some(target) = living.instance_map.resolve(target) else {
                        continue;
                    };
                    commands_out.entity(actor).insert(FocusedOn(target));
                } else {
                    commands_out.entity(actor).remove::<FocusedOn>();
                }
            }
            EngineCommand::SetOccupying { actor, target } => {
                let Some(actor) = living.instance_map.resolve(actor) else {
                    continue;
                };
                if let Some(target) = target {
                    let Some(target) = living.instance_map.resolve(target) else {
                        continue;
                    };
                    commands_out.entity(actor).insert(Occupying(target));
                } else {
                    commands_out.entity(actor).remove::<Occupying>();
                }
            }
            EngineCommand::PushOverlay {
                entity,
                mds,
                duration_ms,
            } => {
                let Some(entity) = living.instance_map.resolve(entity) else {
                    let owner =
                        InstanceId::from_bits(instance_bits_from_entity_bits(entity.to_bits()));
                    living
                        .pending_instance
                        .overlays
                        .push((owner, mds, duration_ms));
                    continue;
                };
                if let Some(script_handle) = cached_model_script_handle(
                    &mut living.asset_cache.scripts,
                    &living.vfs,
                    &mut living.scripts,
                    mds.as_str(),
                ) && let Ok((_, _, _, _, _, Some(mut controller), _, _, _)) =
                    actors.get_mut(entity)
                {
                    controller.overlays.push(ferrum_animation::ActiveOverlay {
                        name: mds.clone(),
                        script: script_handle,
                        remaining_ms: duration_ms,
                    });
                }
            }
            EngineCommand::PopOverlay { entity, mds } => {
                let Some(entity) = living.instance_map.resolve(entity) else {
                    continue;
                };
                if let Ok((_, _, _, _, _, Some(mut controller), _, _, _)) = actors.get_mut(entity) {
                    controller.overlays.remove_by_name(mds.as_str());
                }
            }
            EngineCommand::SetInstanceModelScript { instance, mds } => {
                if let Some(entity) = living.instance_map.entity_for(instance) {
                    if let Some(script_handle) = cached_model_script_handle(
                        &mut living.asset_cache.scripts,
                        &living.vfs,
                        &mut living.scripts,
                        mds.as_str(),
                    ) && let Ok((_, _, _, _, _, Some(mut controller), _, _, _)) =
                        actors.get_mut(entity)
                    {
                        controller.overlays.set_base(Some(script_handle));
                        controller.skeleton_prefix = CompactString::from(visual_stem(mds.as_str()));
                    }
                } else {
                    living.pending_visuals.0.entry(instance).or_default().mds =
                        Some(mds.to_string());
                }
            }
            EngineCommand::SetInstanceBodyVisual {
                instance,
                body,
                head,
                body_tex,
                body_color,
                head_tex,
                teeth_tex,
            } => {
                if let Some(entity) = living.instance_map.entity_for(instance) {
                    if let Ok(mut spec) = npc_specs.get_mut(entity) {
                        spec.body_stem = (!body.is_empty()).then(|| visual_stem(body.as_str()));
                        spec.head_stem = (!head.is_empty()).then(|| visual_stem(head.as_str()));
                        spec.body_tex = body_tex;
                        spec.body_color = body_color;
                        spec.head_tex = head_tex;
                        spec.teeth_tex = teeth_tex;
                    }
                } else {
                    let entry = living.pending_visuals.0.entry(instance).or_default();
                    if !body.is_empty() {
                        entry.body = Some(body.to_string());
                    }
                    if !head.is_empty() {
                        entry.head = Some(head.to_string());
                    }
                    entry.body_tex = body_tex;
                    entry.body_color = body_color;
                    entry.head_tex = head_tex;
                    entry.teeth_tex = teeth_tex;
                }
            }
            EngineCommand::SetInstanceScale { instance, scale } => {
                if let Some(entity) = living.instance_map.entity_for(instance) {
                    if let Ok((transform, prev, logical, _, _, _, _, _, _)) = actors.get_mut(entity)
                    {
                        if let Some(mut transform) = transform {
                            transform.scale = scale;
                        }
                        if let Some(mut prev) = prev {
                            prev.0.scale = scale;
                        }
                        if let Some(mut logical) = logical {
                            logical.0.scale = scale;
                        }
                    }
                } else {
                    living.pending_visuals.0.entry(instance).or_default().scale = scale;
                }
            }
            EngineCommand::GiveInstanceItem {
                owner,
                item_symbol,
                count,
            } => {
                let Some(owner_entity) = living.instance_map.entity_for(owner) else {
                    // Wld_InsertNpc emits GiveInstanceItem before SpawnActor; queue until spawn.
                    living
                        .pending_instance
                        .give_items
                        .push((owner, item_symbol, count));
                    continue;
                };
                spawn_owned_instance_item(
                    &mut living,
                    &mut commands_out,
                    owner_entity,
                    item_symbol,
                    count,
                    false,
                );
            }
            EngineCommand::EquipInstanceItem { owner, item_symbol } => {
                commands_out.queue(move |world: &mut World| {
                    let Some(owner_entity) = world
                        .get_resource::<InstanceEntityMap>()
                        .and_then(|map| map.entity_for(owner))
                    else {
                        if let Some(mut pending) =
                            world.get_resource_mut::<PendingInstanceCommands>()
                        {
                            pending.equip_items.push((owner, item_symbol));
                        }
                        return;
                    };
                    let Some(vm) = world
                        .get_resource::<DaedalusRegistryResource>()
                        .and_then(|registry| registry.0.get(ScriptSlot::Gothic))
                    else {
                        return;
                    };
                    let categories = world
                        .get_resource::<GameplayConfig>()
                        .map(|config| config.item_categories.clone())
                        .unwrap_or_default();
                    let mut found = None;
                    if let Some(inventory) = world.get::<ferrum_core::Inventory>(owner_entity) {
                        for entity in inventory.iter() {
                            let Some(reference) = world.get::<DaedalusRef>(entity) else {
                                continue;
                            };
                            let instance = InstanceId::from(*reference);
                            if vm.instance_symbol(instance) != Some(SymbolId(item_symbol)) {
                                continue;
                            }
                            found = Some((entity, item_equip_slot(vm, instance, &categories)));
                            break;
                        }
                    }
                    if let Some((item_entity, slot)) = found {
                        world.entity_mut(item_entity).insert(EquippedBy {
                            wearer: owner_entity,
                            slot,
                        });
                    } else if let Some(mut pending) =
                        world.get_resource_mut::<PendingInstanceCommands>()
                    {
                        pending.equip_items.push((owner, item_symbol));
                    }
                });
            }
            EngineCommand::SpawnItem {
                instance,
                transform,
                count,
            } => {
                let mut mat_ctx = MaterialLoaderCtx {
                    vfs: &living.vfs,
                    asset_server: &living.asset_server,
                    commands: &mut commands_out,
                    surface_mats: &mut living.surface_mats,
                    water_mats: &mut living.water_mats,
                    cache: &mut living.material_cache,
                };
                let entity = living.vm_registry.0.get(ScriptSlot::Gothic).map(|vm| {
                    spawn_world_item(
                        &mut mat_ctx,
                        &mut living.meshes,
                        &mut living.item_visual_cache.visuals,
                        vm,
                        instance,
                        transform,
                        count,
                        living.launch.version,
                        Some(&living.collision_world),
                    )
                });
                if let Some(entity) = entity {
                    living.instance_map.register(instance, entity);
                }
            }
            EngineCommand::SpawnActor {
                instance,
                mut transform,
                guild,
                is_human,
                ..
            } => {
                let visual = living.pending_visuals.0.remove(&instance);
                if let Some(v) = &visual
                    && v.scale.length_squared() > 0.01
                {
                    transform.scale = v.scale;
                }
                let (yaw, _, _) = transform.rotation.to_euler(EulerRot::YXZ);
                let mut body = KinematicBody::humanoid();
                body.facing_yaw = yaw;
                let name = living
                    .vm_registry
                    .0
                    .get(ScriptSlot::Gothic)
                    .and_then(|vm| vm.get_member_string(instance, "name", 0))
                    .unwrap_or("NPC")
                    .to_string();
                let hp = living
                    .vm_registry
                    .0
                    .get(ScriptSlot::Gothic)
                    .and_then(|vm| vm.get_member_int(instance, "attribute", 0))
                    .filter(|&v| v > 0)
                    .map_or(100.0, |v| v as f32);
                let entity = spawn_npc_entity(
                    &mut commands_out,
                    instance,
                    transform,
                    guild,
                    is_human,
                    hp,
                    name,
                    body,
                );
                living.instance_map.register(instance, entity);
                let pending_gives: Vec<(u32, u32)> = living
                    .pending_instance
                    .give_items
                    .iter()
                    .filter(|(owner, _, _)| *owner == instance)
                    .map(|&(_, sym, count)| (sym, count))
                    .collect();
                living
                    .pending_instance
                    .give_items
                    .retain(|(owner, _, _)| *owner != instance);
                let mut pending_equips: Vec<u32> = living
                    .pending_instance
                    .equip_items
                    .iter()
                    .filter(|(owner, _)| *owner == instance)
                    .map(|&(_, sym)| sym)
                    .collect();
                living
                    .pending_instance
                    .equip_items
                    .retain(|(owner, _)| *owner != instance);
                for (symbol, count) in pending_gives {
                    let equip = pending_equips.contains(&symbol);
                    if equip {
                        pending_equips.retain(|&s| s != symbol);
                    }
                    spawn_owned_instance_item(
                        &mut living,
                        &mut commands_out,
                        entity,
                        symbol,
                        count,
                        equip,
                    );
                }
                for symbol in pending_equips {
                    spawn_owned_instance_item(
                        &mut living,
                        &mut commands_out,
                        entity,
                        symbol,
                        1,
                        true,
                    );
                }
                let pending_overlays: Vec<(CompactString, Option<u32>)> = living
                    .pending_instance
                    .overlays
                    .iter()
                    .filter(|(owner, _, _)| *owner == instance)
                    .map(|(_, mds, dur)| (mds.clone(), *dur))
                    .collect();
                living
                    .pending_instance
                    .overlays
                    .retain(|(owner, _, _)| *owner != instance);
                let visual_root = commands_out
                    .spawn((
                        WorldScoped,
                        Transform::IDENTITY,
                        Visibility::default(),
                        ChildOf(entity),
                    ))
                    .id();
                let skel_stem = visual
                    .as_ref()
                    .and_then(|v| v.mds.as_deref())
                    .map_or_else(|| "HUMANS".to_string(), visual_stem);
                let skeleton_handle = cached_skeleton_handle(
                    &mut living.asset_cache.skeletons,
                    &living.vfs,
                    &mut living.skeletons,
                    &skel_stem,
                );
                let skeleton_opt = skeleton_handle
                    .as_ref()
                    .and_then(|handle| living.skeletons.get(handle))
                    .cloned();
                let script_handle =
                    visual
                        .as_ref()
                        .and_then(|v| v.mds.as_deref())
                        .and_then(|mds| {
                            cached_model_script_handle(
                                &mut living.asset_cache.scripts,
                                &living.vfs,
                                &mut living.scripts,
                                mds,
                            )
                        });
                let mut body_stem = None;
                let mut head_stem = None;
                let mut static_parts = Vec::new();
                if let Some(v) = &visual {
                    let mut mat_ctx = MaterialLoaderCtx {
                        vfs: &living.vfs,
                        asset_server: &living.asset_server,
                        commands: &mut commands_out,
                        surface_mats: &mut living.surface_mats,
                        water_mats: &mut living.water_mats,
                        cache: &mut living.material_cache,
                    };
                    if let Some(body_raw) = &v.body {
                        let stem = visual_stem(body_raw);
                        let parts = load_npc_body_parts(
                            &living.vfs,
                            &mut living.meshes,
                            &mut mat_ctx,
                            skeleton_opt.as_ref(),
                            &stem,
                            v.body_tex,
                            v.body_color,
                        )
                        .unwrap_or_default();
                        static_parts.extend(spawn_npc_parts(mat_ctx.commands, visual_root, &parts));
                        body_stem = Some(stem);
                    }
                    if let Some(head_raw) = &v.head {
                        let stem = visual_stem(head_raw);
                        let parts = load_npc_head_parts(
                            &living.vfs,
                            &mut living.meshes,
                            &mut mat_ctx,
                            skeleton_opt.as_ref(),
                            &stem,
                            v.head_tex,
                            v.teeth_tex,
                            v.body_color,
                        )
                        .unwrap_or_default();
                        static_parts.extend(spawn_npc_parts(mat_ctx.commands, visual_root, &parts));
                        head_stem = Some(stem);
                    }
                }
                commands_out
                    .entity(entity)
                    .insert(NpcRig { body, visual_root });
                insert_npc_anim_controller(
                    &mut commands_out,
                    entity,
                    skeleton_handle,
                    script_handle,
                    skel_stem.as_str(),
                );
                commands_out.entity(entity).insert((
                    NpcAnimState::default(),
                    NpcRigSpec {
                        is_human,
                        body_stem,
                        body_tex: visual.as_ref().map_or(0, |v| v.body_tex),
                        body_color: visual.as_ref().map_or(0, |v| v.body_color),
                        head_stem,
                        head_tex: visual.as_ref().map_or(0, |v| v.head_tex),
                        teeth_tex: visual.as_ref().map_or(0, |v| v.teeth_tex),
                        static_parts,
                    },
                    ActorVisual {
                        skeleton_prefix: skel_stem,
                        is_human,
                        body_stem: visual
                            .as_ref()
                            .and_then(|v| v.body.as_deref())
                            .map(visual_stem)
                            .unwrap_or_default(),
                        head_stem: visual
                            .as_ref()
                            .and_then(|v| v.head.as_deref())
                            .map(visual_stem)
                            .unwrap_or_default(),
                        body_tex: visual.as_ref().map_or(0, |v| v.body_tex),
                        body_color: visual.as_ref().map_or(0, |v| v.body_color),
                        head_tex: visual.as_ref().map_or(0, |v| v.head_tex),
                        teeth_tex: visual.as_ref().map_or(0, |v| v.teeth_tex),
                    },
                ));
                if !pending_overlays.is_empty() {
                    let mut overlays_for_entity = Vec::new();
                    for (mds, duration_ms) in pending_overlays {
                        if let Some(handle) = cached_model_script_handle(
                            &mut living.asset_cache.scripts,
                            &living.vfs,
                            &mut living.scripts,
                            mds.as_str(),
                        ) {
                            overlays_for_entity.push(ActiveOverlay {
                                name: mds,
                                script: handle,
                                remaining_ms: duration_ms,
                            });
                        }
                    }
                    if !overlays_for_entity.is_empty() {
                        commands_out.queue(move |world: &mut World| {
                            if let Some(mut controller) = world.get_mut::<AnimController>(entity) {
                                controller.overlays.extend_overlays(overlays_for_entity);
                            }
                        });
                    }
                }
            }
        }
    }
}

/// Spawns an item symbol into the owner's ECS inventory (and optionally equips it).
fn spawn_owned_instance_item(
    living: &mut ApplyCommandResources,
    commands_out: &mut Commands,
    owner_entity: Entity,
    item_symbol: u32,
    count: u32,
    equip: bool,
) {
    let item_instance = living
        .vm_registry
        .0
        .get_mut(ScriptSlot::Gothic)
        .and_then(|vm| {
            let mut null = NullDispatcher;
            vm.instantiate_by_id(SymbolId(item_symbol), &mut null).ok()
        });
    let Some(instance) = item_instance else {
        return;
    };
    let mut mat_ctx = MaterialLoaderCtx {
        vfs: &living.vfs,
        asset_server: &living.asset_server,
        commands: commands_out,
        surface_mats: &mut living.surface_mats,
        water_mats: &mut living.water_mats,
        cache: &mut living.material_cache,
    };
    let entity = living.vm_registry.0.get(ScriptSlot::Gothic).map(|vm| {
        spawn_world_item(
            &mut mat_ctx,
            &mut living.meshes,
            &mut living.item_visual_cache.visuals,
            vm,
            instance,
            Transform::IDENTITY,
            count,
            living.launch.version,
            None,
        )
    });
    let Some(entity) = entity else {
        return;
    };
    commands_out
        .entity(entity)
        .insert((InventoryOf(owner_entity), Visibility::Hidden));
    living.instance_map.register(instance, entity);
    if equip {
        let categories = living
            .gameplay
            .as_deref()
            .map(|config| config.item_categories.clone())
            .unwrap_or_default();
        let slot = living
            .vm_registry
            .0
            .get(ScriptSlot::Gothic)
            .map_or(ferrum_core::EquipSlot::Armor, |vm| {
                item_equip_slot(vm, instance, &categories)
            });
        commands_out.entity(entity).insert(EquippedBy {
            wearer: owner_entity,
            slot,
        });
    }
}

pub(super) fn item_equip_slot(
    vm: &DaedalusVm,
    instance: InstanceId,
    categories: &ItemCategories,
) -> ferrum_core::EquipSlot {
    let main_flag = vm.get_member_int(instance, "mainflag", 0).unwrap_or(0);
    let flags = vm.get_member_int(instance, "flags", 0).unwrap_or(0);
    equip_slot_from_item_flags(main_flag, flags, categories)
}

/// Throttled live script hot-reload in debug builds (checks file mtimes every ~0.5 s).
pub(super) fn hot_reload_scripts(
    time: Res<Time>,
    runtime: Option<ResMut<LuauRuntime>>,
    mut since_check: Local<f32>,
) {
    let Some(mut runtime) = runtime else {
        return;
    };
    *since_check += time.delta_secs();
    if *since_check < 0.5 {
        return;
    }
    *since_check = 0.0;
    match runtime.reload_if_changed() {
        Ok(true) => info!("Luau scripts hot-reloaded"),
        Ok(false) => {}
        Err(err) => warn!("Luau hot-reload failed: {err}"),
    }
}

#[derive(SystemParam)]
pub(super) struct ConsoleEvalResources<'w> {
    pub(super) waynet: Res<'w, WayNet>,
    pub(super) sectors: Res<'w, SectorTable>,
    pub(super) free_points: ResMut<'w, FreePointRegistry>,
    pub(super) collision: Res<'w, CollisionWorld>,
    pub(super) vm_registry: ResMut<'w, DaedalusRegistryResource>,
    pub(super) commands: ResMut<'w, CommandBuffer>,
    pub(super) dialog_infos: Option<Res<'w, DialogInfoCatalogResource>>,
    pub(super) runtime: Option<ResMut<'w, LuauRuntime>>,
    pub(super) console: Option<ResMut<'w, ConsoleState>>,
    pub(super) launch: Res<'w, GameLaunchConfig>,
}

/// Evaluates queued console REPL lines in the sandboxed Luau runtime with live script context.
pub(super) fn run_console_evals(
    clock: Res<WorldClock>,
    mut pending: ResMut<PendingConsoleEvals>,
    mut res: ConsoleEvalResources<'_>,
) {
    if pending.0.is_empty() {
        return;
    }
    let codes: Vec<CompactString> = std::mem::take(&mut pending.0);
    let Some(mut runtime) = res.runtime.take() else {
        return;
    };
    for code in codes {
        let result = {
            let mut ctx = TickContext {
                game_version: res.launch.version,
                clock: &clock,
                world_view: WorldReadView {
                    waynet: &res.waynet,
                    sectors: &res.sectors,
                },
                free_points: &mut res.free_points,
                collision: &res.collision,
                vm_registry: &mut res.vm_registry.0,
                commands: res.commands.commands_mut(),
                dialog_infos: res.dialog_infos.as_deref().map(|catalog| &catalog.0),
                bridge_depth: 0,
                bridge: None,
            };
            runtime.eval_console_script(&mut ctx, code.as_str())
        };
        let line = match result {
            Ok(text) => text,
            Err(err) => format!("error: {err}"),
        };
        if let Some(console) = res.console.as_deref_mut() {
            console.push_output(line);
        }
    }
}
