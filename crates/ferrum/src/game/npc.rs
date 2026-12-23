use super::{
    ActiveOverlay, Actor, ActorIntent, ActorVisual, AnimController, AnimationClipAsset,
    CachedMatHandle, CachedNpcPart, ClipLibrary, CollisionMask, CombatHealth, CompactString,
    DaedalusRef, DaedalusVm, DialogInfoCatalog, EngineCommand, EquippedBy, ExecutionMode,
    FRAC_PI_2, FerrumSurfaceMaterial, FerrumWaterMaterial, GameLaunchConfig, GameVersion, HashMap,
    HashSet, Hero, InstanceId, InventoryOf, ItemVisualCache, ItemVobSpec, KinematicBody,
    LogicalTransform, LuauRuntime, MaterialCache, MaterialLoaderCtx, MobVobSpec, MobsiId,
    ModelScriptAsset, MotorState, MotorTuning, NullDispatcher, ObjectFlags, OverlayStack,
    PendingNpcVisual, Persistent, PrevTransform, ScriptConfig, ScriptSlot, SkeletonAsset,
    SkeletonJoints, SkinnedMesh, SkinnedMeshInverseBindposes, SymbolId, TickContext, TriggerKind,
    VfsRegistry, WorldObject, WorldReadView, WorldResources, WorldScoped,
    cached_model_script_handle, decode_cutscene_lib, decode_fnt, decode_man, decode_mdh,
    decode_mdm, decode_mds, decode_mmb, decode_msb, instance_bits_from_entity_bits,
    item_equip_slot, load_npc_body_parts, load_npc_head_parts, locomotion_clip_candidates,
    parse_dat, resolve_item_instance, skeleton_inverse_bindposes, spawn_cached_part,
    spawn_npc_parts, spawn_world_item, submesh_to_bevy_mesh, submesh_to_skinned_bevy_mesh,
    visual_stem,
};
use bevy::prelude::*;
use ferrum_scripting::GameplayConfig;

/// Distance at which an NPC enters the skeletal/kinematic LOD band.
pub const NPC_LOD_ENTER_METERS: f32 = 45.0;
/// Distance at which an NPC leaves the skeletal/kinematic LOD band (hysteresis).
pub const NPC_LOD_EXIT_METERS: f32 = 52.0;

/// Source visual metadata retained on each NPC so near-LOD actors can be upgraded to
/// fully skinned `.MDM` + `SkeletonJoints` rigs on demand.
#[derive(Component, Debug, Clone)]
pub(super) struct NpcRigSpec {
    pub(super) is_human: bool,
    pub(super) body_stem: Option<String>,
    pub(super) body_tex: u16,
    pub(super) body_color: u16,
    pub(super) head_stem: Option<String>,
    pub(super) head_tex: u16,
    pub(super) teeth_tex: u16,
    pub(super) static_parts: Vec<Entity>,
}

/// Tracks the spawned skinned rig entities for an NPC currently in the near LOD band.
#[derive(Component, Debug, Clone, Default)]
pub(super) struct NpcSkinnedRig {
    pub(super) entities: Vec<Entity>,
}

/// Marks an NPC whose skinned model failed to build so LOD never retries decoding every frame.
#[derive(Component, Debug, Clone, Copy)]
pub(super) struct NpcSkinnedFailed;

/// Per-NPC locomotion clip cache so AI animation overrides are not stomped each tick.
#[derive(Component, Debug, Clone, Default)]
pub(super) struct NpcAnimState {
    pub(super) last_clip: Option<CompactString>,
    pub(super) throttle_accum: f32,
}

/// Negative-cache for on-demand `{PREFIX}-{CLIP}.MAN` loads from the VFS.
#[derive(Resource, Default, Debug)]
pub(super) struct OnDemandClipCache {
    pub(super) attempted: HashSet<(CompactString, CompactString)>,
}

/// Persistent cache of decoded skinned visuals (`Mesh`, inverse bindposes, materials) shared
/// across NPCs and LOD re-entries so 35 m crossings never re-decode or duplicate GPU assets.
#[derive(Resource, Default, Debug)]
pub(super) struct NpcSkinnedAssetCache {
    templates: HashMap<NpcSkinnedKey, Option<NpcSkinnedTemplate>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct NpcSkinnedKey {
    skeleton: bevy::asset::AssetId<SkeletonAsset>,
    body_stem: Option<CompactString>,
    body_tex: u16,
    body_color: u16,
    head_stem: Option<CompactString>,
    head_tex: u16,
    teeth_tex: u16,
}

#[derive(Clone, Debug)]
struct NpcSkinnedTemplate {
    inverse_bindposes: Handle<SkinnedMeshInverseBindposes>,
    body_parts: Vec<(Handle<Mesh>, CachedMatHandle)>,
    head_parts: Vec<(Handle<Mesh>, CachedMatHandle)>,
}

/// Skeletal/kinematic template retained on each living NPC so LOD can re-attach runtime state.
#[derive(Component, Debug, Clone)]
pub(crate) struct NpcRig {
    pub(crate) body: KinematicBody,
    pub(crate) visual_root: Entity,
}

/// Spawn-time guild/talkability identity derived from the Daedalus NPC record.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActorIdentity {
    pub(crate) guild: i32,
    pub(crate) is_human: bool,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NpcReactionKind {
    Hit,
    Dead,
}

/// Procedural hit/stagger/death reaction applied to an NPC's visual root when no skeletal
/// controller is present.
#[derive(Component, Debug, Clone)]
pub(crate) struct NpcReaction {
    pub(crate) kind: NpcReactionKind,
    pub(crate) elapsed: f32,
    pub(crate) duration: f32,
}

impl NpcReaction {
    pub(super) fn from_anim(name: &str) -> Option<Self> {
        let upper = name.to_ascii_uppercase();
        if upper.contains("DEAD") || upper.contains("DIE") {
            Some(Self {
                kind: NpcReactionKind::Dead,
                elapsed: 0.0,
                duration: 0.65,
            })
        } else if upper.contains("HIT") || upper.contains("HURT") || upper.contains("FALL") {
            Some(Self {
                kind: NpcReactionKind::Hit,
                elapsed: 0.0,
                duration: 0.35,
            })
        } else {
            None
        }
    }
}

/// Shared NPC ECS root spawner used by startup, runtime `SpawnActor`, and world loads.
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_npc_entity(
    commands: &mut Commands,
    instance: InstanceId,
    transform: Transform,
    guild: i32,
    is_human: bool,
    hp: f32,
    name: String,
    body: KinematicBody,
) -> Entity {
    commands
        .spawn((
            WorldScoped,
            Actor,
            Persistent,
            DaedalusRef::from(instance),
            ActorIdentity { guild, is_human },
            CombatHealth::new(hp),
            WorldObject {
                name,
                flags: ObjectFlags::SHOW_VISUAL,
            },
            transform,
            PrevTransform(transform),
            LogicalTransform(transform),
            Visibility::default(),
            body,
            MotorTuning::default(),
            ActorIntent::default(),
        ))
        .id()
}

/// Attaches the shared animation controller to an NPC when skeleton/script assets exist.
pub(super) fn insert_npc_anim_controller(
    commands: &mut Commands,
    entity: Entity,
    skeleton: Option<Handle<SkeletonAsset>>,
    script: Option<Handle<ModelScriptAsset>>,
    skeleton_prefix: &str,
) {
    if skeleton.is_none() && script.is_none() {
        return;
    }
    commands.entity(entity).insert(AnimController {
        skeleton,
        skeleton_prefix: CompactString::from(skeleton_prefix),
        overlays: OverlayStack {
            base: script,
            ..Default::default()
        },
        ..Default::default()
    });
}

pub(super) fn initialize_vm_registry(vfs: &VfsRegistry, world_res: &mut WorldResources<'_>) {
    let dat_slots = [
        ("GOTHIC.DAT", ScriptSlot::Gothic),
        ("MENU.DAT", ScriptSlot::Menu),
        ("SFX.DAT", ScriptSlot::Sfx),
        ("MUSIC.DAT", ScriptSlot::Music),
        ("PARTICLEFX.DAT", ScriptSlot::ParticleFx),
        ("VISUALFX.DAT", ScriptSlot::VisualFx),
        ("CAMERA.DAT", ScriptSlot::Camera),
        ("FIGHT.DAT", ScriptSlot::Fight),
    ];
    for (filename, slot) in dat_slots {
        if let Ok(bytes) = vfs.read_by_basename(filename)
            && let Ok(script) = parse_dat(&bytes)
        {
            world_res
                .vm_registry
                .0
                .insert(slot, DaedalusVm::new(script, ExecutionMode::Lenient));
        }
    }
}

fn parse_container_contents(raw: &str) -> Vec<(CompactString, u32)> {
    let mut out = Vec::new();
    for entry in raw.split(',') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let (name, count) = match entry.split_once(':') {
            Some((name, count)) => {
                let count = count.trim().parse::<u32>().unwrap_or(1).max(1);
                (name.trim(), count)
            }
            None => (entry, 1),
        };
        if !name.is_empty() {
            out.push((CompactString::from(name), count));
        }
    }
    out
}

pub(super) fn create_luau_runtime(config: &ScriptConfig) -> Option<LuauRuntime> {
    let mut runtime = LuauRuntime::new(config.clone()).ok()?;
    if let Err(err) = runtime.load_entrypoint() {
        warn!("failed to load Luau entrypoint: {err}");
        return None;
    }
    Some(runtime)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_world_startup_and_spawn_npcs(
    launch: &GameLaunchConfig,
    world_name: &str,
    hero_entity: Entity,
    mat_ctx: &mut MaterialLoaderCtx<'_, '_, '_>,
    meshes: &mut Assets<Mesh>,
    world_res: &mut WorldResources<'_>,
    runtime: &mut LuauRuntime,
    skeleton_assets: &mut Assets<SkeletonAsset>,
    script_assets: &mut Assets<ModelScriptAsset>,
    item_visual_cache: &mut ItemVisualCache,
    item_specs: &[ItemVobSpec],
    mob_specs: &[MobVobSpec],
    gameplay: &GameplayConfig,
) {
    if world_res.vm_registry.0.get(ScriptSlot::Gothic).is_none() {
        return;
    }

    if let Some(vm) = world_res.vm_registry.0.get_mut(ScriptSlot::Gothic) {
        world_res.dialog_infos.0 = DialogInfoCatalog::build(vm);
        info!(
            "Indexed {} C_INFO dialogue entries from GOTHIC.DAT",
            world_res.dialog_infos.0.len()
        );
    }

    let mut startup_cmds = Vec::new();
    {
        let mut ctx = TickContext {
            game_version: launch.version,
            clock: &world_res.clock,
            world_view: WorldReadView {
                waynet: &world_res.waynet,
                sectors: &world_res.sector_table,
            },
            free_points: &mut world_res.free_points,
            collision: &world_res.collision_world,
            vm_registry: &mut world_res.vm_registry.0,
            commands: &mut startup_cmds,
            dialog_infos: Some(&world_res.dialog_infos.0),
            bridge_depth: 0,
            bridge: None,
        };
        if let Err(err) = runtime.call_world_startup(&mut ctx, world_name) {
            warn!("Dual-VM STARTUP_{world_name} failed: {err}");
            return;
        }
    }

    if let Some(hero_inst) = world_res
        .vm_registry
        .0
        .get(ScriptSlot::Gothic)
        .and_then(|vm| vm.get_global_instance("HERO"))
    {
        world_res.instance_map.register(hero_inst, hero_entity);
        mat_ctx
            .commands
            .entity(hero_entity)
            .insert(DaedalusRef::from(hero_inst));
        info!("Linked HERO Daedalus instance to ECS hero entity");
    }

    // Collect visual metadata emitted during NPC constructors.
    let mut visuals: HashMap<InstanceId, PendingNpcVisual> = HashMap::new();
    let mut equipped: HashMap<InstanceId, Vec<u32>> = HashMap::new();
    let mut spawns: Vec<(InstanceId, Transform, i32, bool)> = Vec::new();
    let mut item_spawns: Vec<(InstanceId, Transform, u32)> = Vec::new();
    let mut give_items: Vec<(InstanceId, u32, u32)> = Vec::new();
    let mut pending_overlays: Vec<(InstanceId, CompactString, Option<u32>)> = Vec::new();
    let mut pending_vob_triggers: Vec<(CompactString, Option<InstanceId>, TriggerKind)> =
        Vec::new();
    for cmd in startup_cmds {
        match cmd {
            EngineCommand::SetInstanceModelScript { instance, mds } => {
                visuals.entry(instance).or_default().mds = Some(mds.to_string());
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
                let entry = visuals.entry(instance).or_default();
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
            EngineCommand::SetInstanceScale { instance, scale } => {
                visuals.entry(instance).or_default().scale = scale;
            }
            EngineCommand::EquipInstanceItem { owner, item_symbol } => {
                equipped.entry(owner).or_default().push(item_symbol);
            }
            EngineCommand::SpawnActor {
                instance,
                transform,
                guild,
                is_human,
                ..
            } => {
                spawns.push((instance, transform, guild, is_human));
            }
            EngineCommand::SpawnItem {
                instance,
                transform,
                count,
            } => {
                item_spawns.push((instance, transform, count));
            }
            EngineCommand::GiveInstanceItem {
                owner,
                item_symbol,
                count,
            } => {
                give_items.push((owner, item_symbol, count));
            }
            EngineCommand::PushOverlay {
                entity,
                mds,
                duration_ms,
            } => {
                let owner = InstanceId::from_bits(instance_bits_from_entity_bits(entity.to_bits()));
                pending_overlays.push((owner, mds, duration_ms));
            }
            EngineCommand::TriggerVob {
                target_name,
                sender,
                kind,
            } => {
                let sender = sender
                    .map(|e| InstanceId::from_bits(instance_bits_from_entity_bits(e.to_bits())));
                pending_vob_triggers.push((target_name, sender, kind));
            }
            _ => {}
        }
    }
    // Spawn `Wld_InsertItem` startup items and `.ZEN` `oCItem` VOBs in the Gothic VM.
    for (instance, transform, count) in item_spawns {
        spawn_world_item_from_vm(
            world_res,
            mat_ctx,
            meshes,
            item_visual_cache,
            launch.version,
            instance,
            transform,
            count,
        );
    }
    for spec in item_specs {
        let resolved = world_res
            .vm_registry
            .0
            .get_mut(ScriptSlot::Gothic)
            .and_then(|vm| resolve_item_instance(vm, spec.item_instance.as_str()));
        let Some(instance) = resolved else {
            debug!("Skipped unresolved .ZEN oCItem '{}'", spec.item_instance);
            continue;
        };
        spawn_world_item_from_vm(
            world_res,
            mat_ctx,
            meshes,
            item_visual_cache,
            launch.version,
            instance,
            spec.transform,
            1,
        );
    }

    // Seed stable interactive VobIds and spawn chest contents.
    for (idx, spec) in mob_specs.iter().enumerate() {
        let mob_id = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        mat_ctx.commands.entity(spec.entity).insert(MobsiId(mob_id));
        if spec.contents.trim().is_empty() {
            continue;
        }
        for (item_name, count) in parse_container_contents(spec.contents.as_str()) {
            let resolved = world_res
                .vm_registry
                .0
                .get_mut(ScriptSlot::Gothic)
                .and_then(|vm| resolve_item_instance(vm, item_name.as_str()));
            let Some(instance) = resolved else {
                debug!("Skipped unresolved chest item '{item_name}'");
                continue;
            };
            let Some(item_entity) = spawn_world_item_from_vm(
                world_res,
                mat_ctx,
                meshes,
                item_visual_cache,
                launch.version,
                instance,
                spec.transform,
                count,
            ) else {
                continue;
            };
            mat_ctx
                .commands
                .entity(item_entity)
                .insert((InventoryOf(spec.entity), Visibility::Hidden));
        }
    }
    // Cache decoded equipped item symbols to armor meshes before NPC spawning.

    // Resolve equipped item symbols to armor body visual meshes (e.g. `Hum_ORGL_ARMOR.asc`).
    let mut armor_visual_by_symbol: HashMap<u32, Option<String>> = HashMap::new();
    if let Some(vm) = world_res.vm_registry.0.get_mut(ScriptSlot::Gothic) {
        let mut null = NullDispatcher;
        for symbols in equipped.values() {
            for &symbol in symbols {
                if armor_visual_by_symbol.contains_key(&symbol) {
                    continue;
                }
                let visual = vm
                    .instantiate_by_id(SymbolId(symbol), &mut null)
                    .ok()
                    .and_then(|inst| {
                        vm.get_member_string(inst, "visual_change", 0)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    });
                armor_visual_by_symbol.insert(symbol, visual);
            }
        }
    }

    // Cache decoded body/armor/head geometry by (stem + texture variant) so 1,000+ NPCs
    // share GPU buffers while still showing distinct heads, skin tints, and armor.
    let mut skel_cache: HashMap<String, Option<SkeletonAsset>> = HashMap::new();
    let mut npc_skel_handles: HashMap<String, Option<Handle<SkeletonAsset>>> = HashMap::new();
    let mut npc_script_handles: HashMap<String, Option<Handle<ModelScriptAsset>>> = HashMap::new();
    let mut body_cache: HashMap<(String, u16, u16), Vec<CachedNpcPart>> = HashMap::new();
    let mut armor_cache: HashMap<(String, u16, u16), Vec<CachedNpcPart>> = HashMap::new();
    let mut head_cache: HashMap<(String, u16, u16, u16), Vec<CachedNpcPart>> = HashMap::new();

    let mut spawned_npcs = 0usize;
    for (inst, mut tf, guild, is_human) in spawns {
        // Snap NPC cleanly onto landscape floor below its waypoint.
        if let Some(hit) = world_res.collision_world.raycast(
            tf.translation + Vec3::Y * 2.5,
            Vec3::NEG_Y,
            15.0,
            CollisionMask::LANDSCAPE,
        ) {
            tf.translation.y = hit.point.y;
        }

        let vis = visuals.get(&inst);
        if let Some(v) = vis
            && v.scale.length_squared() > 0.01
        {
            tf.scale = v.scale;
        }

        let npc_name = world_res
            .vm_registry
            .0
            .get(ScriptSlot::Gothic)
            .and_then(|vm| vm.get_member_string(inst, "name", 0))
            .unwrap_or("NPC")
            .to_string();

        let (npc_yaw, _, _) = tf.rotation.to_euler(EulerRot::YXZ);
        let mut npc_body = KinematicBody::humanoid();
        npc_body.facing_yaw = npc_yaw;
        let npc_skel_stem = vis
            .and_then(|v| v.mds.as_deref())
            .map_or_else(|| "HUMANS".to_string(), visual_stem);
        let npc_skel_handle = npc_skel_handles
            .entry(npc_skel_stem.clone())
            .or_insert_with(|| {
                mat_ctx
                    .vfs
                    .read_by_basename(&format!("{npc_skel_stem}.MDH"))
                    .ok()
                    .and_then(|bytes| decode_mdh(&bytes).ok())
                    .map(|skeleton| skeleton_assets.add(skeleton))
            })
            .clone();
        let npc_script_handle = npc_script_handles
            .entry(npc_skel_stem.clone())
            .or_insert_with(|| {
                let script = if let Ok(bytes) = mat_ctx
                    .vfs
                    .read_by_basename(&format!("{npc_skel_stem}.MSB"))
                {
                    decode_msb(&bytes).ok()
                } else if let Ok(bytes) = mat_ctx
                    .vfs
                    .read_by_basename(&format!("{npc_skel_stem}.MDS"))
                {
                    decode_mds(&String::from_utf8_lossy(&bytes)).ok()
                } else {
                    None
                };
                script.map(|script| script_assets.add(script))
            })
            .clone();
        let hp = world_res
            .vm_registry
            .0
            .get(ScriptSlot::Gothic)
            .and_then(|vm| vm.get_member_int(inst, "attribute", 0))
            .filter(|&v| v > 0)
            .map_or(100.0, |v| v as f32);
        let npc_entity = spawn_npc_entity(
            mat_ctx.commands,
            inst,
            tf,
            guild,
            is_human,
            hp,
            npc_name,
            npc_body,
        );
        world_res.instance_map.register(inst, npc_entity);
        let visual_root = mat_ctx
            .commands
            .spawn((
                WorldScoped,
                Transform::IDENTITY,
                Visibility::default(),
                ChildOf(npc_entity),
            ))
            .id();
        mat_ctx.commands.entity(npc_entity).insert(NpcRig {
            body: npc_body,
            visual_root,
        });
        insert_npc_anim_controller(
            mat_ctx.commands,
            npc_entity,
            npc_skel_handle,
            npc_script_handle,
            npc_skel_stem.as_str(),
        );

        let mut static_parts = Vec::new();
        let mut body_visual_stem: Option<String> = None;
        let mut head_visual_stem: Option<String> = None;
        let mut body_tex_out = 0u16;
        let mut body_color_out = 0u16;
        let mut head_tex_out = 0u16;
        let mut teeth_tex_out = 0u16;
        if let Some(v) = vis {
            body_tex_out = v.body_tex;
            body_color_out = v.body_color;
            head_tex_out = v.head_tex;
            teeth_tex_out = v.teeth_tex;
            let skel_stem = v
                .mds
                .as_deref()
                .map_or_else(|| "HUMANS".to_string(), visual_stem);
            let skel_opt = skel_cache.entry(skel_stem.clone()).or_insert_with(|| {
                mat_ctx
                    .vfs
                    .read_by_basename(&format!("{skel_stem}.MDH"))
                    .ok()
                    .and_then(|b| decode_mdh(&b).ok())
            });

            let armor_stem = equipped.get(&inst).and_then(|symbols| {
                symbols.iter().find_map(|symbol| {
                    armor_visual_by_symbol
                        .get(symbol)
                        .and_then(|visual| visual.as_deref())
                        .map(visual_stem)
                })
            });

            if let Some(armor_stem) = armor_stem {
                let key = (armor_stem, v.body_tex, v.body_color);
                body_visual_stem = Some(key.0.clone());
                if !armor_cache.contains_key(&key) {
                    let parts = load_npc_body_parts(
                        mat_ctx.vfs,
                        meshes,
                        mat_ctx,
                        skel_opt.as_ref(),
                        &key.0,
                        key.1,
                        key.2,
                    )
                    .unwrap_or_default();
                    armor_cache.insert(key.clone(), parts);
                }
                if let Some(parts) = armor_cache.get(&key) {
                    static_parts.extend(spawn_npc_parts(mat_ctx.commands, visual_root, parts));
                }
            } else if let Some(body_raw) = &v.body {
                let body_stem = visual_stem(body_raw);
                let key = (body_stem, v.body_tex, v.body_color);
                body_visual_stem = Some(key.0.clone());
                if !body_cache.contains_key(&key) {
                    let parts = load_npc_body_parts(
                        mat_ctx.vfs,
                        meshes,
                        mat_ctx,
                        skel_opt.as_ref(),
                        &key.0,
                        key.1,
                        key.2,
                    )
                    .unwrap_or_default();
                    body_cache.insert(key.clone(), parts);
                }
                if let Some(parts) = body_cache.get(&key) {
                    static_parts.extend(spawn_npc_parts(mat_ctx.commands, visual_root, parts));
                }
            }

            if let Some(head_raw) = &v.head {
                let head_stem = visual_stem(head_raw);
                let key = (head_stem, v.head_tex, v.teeth_tex, v.body_color);
                head_visual_stem = Some(key.0.clone());
                if !head_cache.contains_key(&key) {
                    let parts = load_npc_head_parts(
                        mat_ctx.vfs,
                        meshes,
                        mat_ctx,
                        skel_opt.as_ref(),
                        &key.0,
                        key.1,
                        key.2,
                        key.3,
                    )
                    .unwrap_or_default();
                    head_cache.insert(key.clone(), parts);
                }
                if let Some(parts) = head_cache.get(&key) {
                    static_parts.extend(spawn_npc_parts(mat_ctx.commands, visual_root, parts));
                }
            }
        }
        mat_ctx.commands.entity(npc_entity).insert((
            NpcRigSpec {
                is_human,
                body_stem: body_visual_stem.clone(),
                body_tex: body_tex_out,
                body_color: body_color_out,
                head_stem: head_visual_stem.clone(),
                head_tex: head_tex_out,
                teeth_tex: teeth_tex_out,
                static_parts,
            },
            ActorVisual {
                skeleton_prefix: npc_skel_stem.clone(),
                is_human,
                body_stem: body_visual_stem.unwrap_or_default(),
                head_stem: head_visual_stem.unwrap_or_default(),
                body_tex: body_tex_out,
                body_color: body_color_out,
                head_tex: head_tex_out,
                teeth_tex: teeth_tex_out,
            },
            NpcAnimState::default(),
        ));

        spawned_npcs += 1;
    }

    // Spawn startup GiveInstanceItem commands (and equip them when requested).
    let mut given_symbols: HashSet<(InstanceId, u32)> = HashSet::new();
    for (owner, item_symbol, count) in give_items {
        let Some(owner_entity) = world_res.instance_map.entity_for(owner) else {
            continue;
        };
        let item_instance = world_res
            .vm_registry
            .0
            .get_mut(ScriptSlot::Gothic)
            .and_then(|vm| {
                let mut null = NullDispatcher;
                vm.instantiate_by_id(SymbolId(item_symbol), &mut null).ok()
            });
        let Some(item_instance) = item_instance else {
            continue;
        };
        let Some(item_entity) = spawn_world_item_from_vm(
            world_res,
            mat_ctx,
            meshes,
            item_visual_cache,
            launch.version,
            item_instance,
            Transform::IDENTITY,
            count,
        ) else {
            continue;
        };
        mat_ctx
            .commands
            .entity(item_entity)
            .insert((InventoryOf(owner_entity), Visibility::Hidden));
        given_symbols.insert((owner, item_symbol));
        if equipped
            .get(&owner)
            .is_some_and(|symbols| symbols.contains(&item_symbol))
        {
            let slot = world_res
                .vm_registry
                .0
                .get(ScriptSlot::Gothic)
                .map_or(ferrum_core::EquipSlot::Armor, |vm| {
                    item_equip_slot(vm, item_instance, &gameplay.item_categories)
                });
            mat_ctx.commands.entity(item_entity).insert(EquippedBy {
                wearer: owner_entity,
                slot,
            });
        }
    }
    // EquipInstanceItem commands without a matching GiveInstanceItem still materialize an item.
    for (&owner, symbols) in &equipped {
        let Some(owner_entity) = world_res.instance_map.entity_for(owner) else {
            continue;
        };
        for &item_symbol in symbols {
            if given_symbols.contains(&(owner, item_symbol)) {
                continue;
            }
            let item_instance = world_res
                .vm_registry
                .0
                .get_mut(ScriptSlot::Gothic)
                .and_then(|vm| {
                    let mut null = NullDispatcher;
                    vm.instantiate_by_id(SymbolId(item_symbol), &mut null).ok()
                });
            let Some(item_instance) = item_instance else {
                continue;
            };
            let Some(item_entity) = spawn_world_item_from_vm(
                world_res,
                mat_ctx,
                meshes,
                item_visual_cache,
                launch.version,
                item_instance,
                Transform::IDENTITY,
                1,
            ) else {
                continue;
            };
            let slot = world_res
                .vm_registry
                .0
                .get(ScriptSlot::Gothic)
                .map_or(ferrum_core::EquipSlot::Armor, |vm| {
                    item_equip_slot(vm, item_instance, &gameplay.item_categories)
                });
            mat_ctx.commands.entity(item_entity).insert((
                InventoryOf(owner_entity),
                Visibility::Hidden,
                EquippedBy {
                    wearer: owner_entity,
                    slot,
                },
            ));
        }
    }
    // Apply startup PushOverlay commands to the freshly spawned actors.
    for (owner, mds, duration_ms) in pending_overlays {
        let Some(owner_entity) = world_res.instance_map.entity_for(owner) else {
            continue;
        };
        let script_handle = cached_model_script_handle(
            &mut world_res.asset_cache.scripts,
            mat_ctx.vfs,
            script_assets,
            mds.as_str(),
        );
        if let Some(script) = script_handle {
            mat_ctx.commands.queue(move |world: &mut World| {
                if let Some(mut controller) = world.get_mut::<AnimController>(owner_entity) {
                    controller.overlays.push(ActiveOverlay {
                        name: mds,
                        script,
                        remaining_ms: duration_ms,
                    });
                }
            });
        }
    }
    for (target_name, sender, kind) in pending_vob_triggers {
        let sender = sender.and_then(|id| world_res.instance_map.entity_for(id));
        world_res
            .pending_triggers
            .0
            .push((target_name.to_string(), sender, kind));
    }

    // Load OU.BIN cutscene table and .FNT bitmap fonts.
    if let Ok(ou_bytes) = mat_ctx.vfs.read_by_basename("OU.BIN")
        && let Ok(lib) = decode_cutscene_lib(&ou_bytes)
    {
        info!("Loaded OU.BIN with {} dialogue lines", lib.len());
        world_res.cutscenes.0 = lib;
    }
    let fnt_paths: Vec<String> = mat_ctx
        .vfs
        .iter_by_ext("FNT")
        .map(|e| e.path.as_str().to_owned())
        .collect();
    for path in &fnt_paths {
        if let Ok(bytes) = mat_ctx.vfs.read_bytes(path)
            && let Ok(font) = decode_fnt(&bytes)
        {
            let name = path.rsplit('/').next().unwrap_or(path.as_str());
            world_res.fonts.insert(name, font);
        }
    }
    if !world_res.fonts.is_empty() {
        info!("Loaded {} .FNT bitmap fonts", world_res.fonts.len());
    }

    info!("Dual-VM STARTUP_{world_name} populated {spawned_npcs} NPCs into Bevy ECS");
}

#[allow(clippy::too_many_arguments)]
fn spawn_world_item_from_vm(
    world_res: &mut WorldResources<'_>,
    mat_ctx: &mut MaterialLoaderCtx<'_, '_, '_>,
    meshes: &mut Assets<Mesh>,
    item_visual_cache: &mut ItemVisualCache,
    version: GameVersion,
    instance: InstanceId,
    transform: Transform,
    count: u32,
) -> Option<Entity> {
    let vm = world_res.vm_registry.0.get(ScriptSlot::Gothic)?;
    let entity = spawn_world_item(
        mat_ctx,
        meshes,
        &mut item_visual_cache.visuals,
        vm,
        instance,
        transform,
        count,
        version,
        Some(&world_res.collision_world),
    );
    world_res.instance_map.register(instance, entity);
    Some(entity)
}
/// Toggles kinematic simulation for distant NPCs while keeping near/mid-band NPCs fully active.
pub(super) fn sync_npc_lod(
    mut commands: Commands,
    heroes: Query<&Transform, With<Hero>>,
    mut npcs: Query<
        (
            Entity,
            &Transform,
            Option<&LogicalTransform>,
            Option<&KinematicBody>,
            Option<&NpcSkinnedRig>,
            &mut NpcRig,
        ),
        (With<DaedalusRef>, Without<Hero>),
    >,
) {
    let hero_pos = heroes.single().map_or(Vec3::ZERO, |tf| tf.translation);
    for (entity, tf, logical, body, skinned, mut rig) in &mut npcs {
        let logical_tf = logical.map_or(*tf, |lt| lt.0);
        let dist_sq = logical_tf.translation.distance_squared(hero_pos);
        // Keep kinematic and skeletal LOD bands identical.
        // Never move an NPC kinematically while its skeletal rig is stripped.
        let within_kinematic_band = if body.is_some() {
            dist_sq <= NPC_LOD_EXIT_METERS * NPC_LOD_EXIT_METERS
        } else {
            dist_sq <= NPC_LOD_ENTER_METERS * NPC_LOD_ENTER_METERS
        };
        let want_kinematic = within_kinematic_band && skinned.is_some();
        if want_kinematic && body.is_none() {
            let (yaw, _, _) = logical_tf.rotation.to_euler(EulerRot::YXZ);
            let mut new_body = rig.body;
            new_body.facing_yaw = yaw;
            new_body.velocity = Vec3::ZERO;
            rig.body = new_body;
            commands.entity(entity).insert((
                new_body,
                MotorTuning::default(),
                ActorIntent::default(),
            ));
        } else if !want_kinematic && body.is_some() {
            let mut stored = rig.body;
            if let Some(body) = body {
                stored = *body;
                stored.velocity = Vec3::ZERO;
            }
            rig.body = stored;
            commands
                .entity(entity)
                .remove::<KinematicBody>()
                .insert(ActorIntent::default());
        }
    }
}

/// Spawns the skeletal joint hierarchy and skinned `.MDM`/`.MMB` meshes for one near-band NPC.
#[allow(clippy::too_many_arguments)]
fn spawn_npc_skinned_rig(
    cache: &mut NpcSkinnedAssetCache,
    mat_ctx: &mut MaterialLoaderCtx<'_, '_, '_>,
    meshes: &mut Assets<Mesh>,
    inverse_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
    npc_entity: Entity,
    spec: &NpcRigSpec,
    skeleton_handle: &Handle<SkeletonAsset>,
    skeleton: &SkeletonAsset,
) -> Option<Vec<Entity>> {
    let key = NpcSkinnedKey {
        skeleton: skeleton_handle.id(),
        body_stem: spec.body_stem.as_deref().map(CompactString::from),
        body_tex: spec.body_tex,
        body_color: spec.body_color,
        head_stem: spec.head_stem.as_deref().map(CompactString::from),
        head_tex: spec.head_tex,
        teeth_tex: spec.teeth_tex,
    };
    let template = if let Some(entry) = cache.templates.get(&key) {
        entry.clone()
    } else {
        let built = build_npc_skinned_template(mat_ctx, meshes, inverse_bindposes, spec, skeleton);
        cache.templates.insert(key, built.clone());
        built
    }?;

    let mut entities = Vec::new();
    let mut joint_entities: Vec<Entity> = Vec::with_capacity(skeleton.bones.len());
    for bone in &skeleton.bones {
        let (_, rot, trans) = bone.local_bind.to_scale_rotation_translation();
        let joint = mat_ctx
            .commands
            .spawn((
                WorldScoped,
                Transform::from_translation(trans).with_rotation(rot),
                Visibility::default(),
            ))
            .id();
        joint_entities.push(joint);
    }
    for (idx, bone) in skeleton.bones.iter().enumerate() {
        let parent = match bone.parent {
            Some(p) if (p.0 as usize) < joint_entities.len() => joint_entities[p.0 as usize],
            _ => npc_entity,
        };
        mat_ctx
            .commands
            .entity(joint_entities[idx])
            .insert(ChildOf(parent));
    }
    entities.extend(joint_entities.iter().copied());

    for (mesh_handle, material) in &template.body_parts {
        let skinned = SkinnedMesh {
            inverse_bindposes: template.inverse_bindposes.clone(),
            joints: joint_entities.clone(),
        };
        let entity = spawn_cached_part(
            mat_ctx.commands,
            mesh_handle.clone(),
            material,
            Transform::IDENTITY,
        )
        .insert((
            WorldScoped,
            skinned,
            bevy::camera::visibility::DynamicSkinnedMeshBounds,
            ChildOf(npc_entity),
        ))
        .id();
        entities.push(entity);
    }

    if !template.head_parts.is_empty()
        && let Some(head_slot) = skeleton
            .find_bone("BIP01 HEAD")
            .and_then(|idx| joint_entities.get(idx.0 as usize).copied())
    {
        let head_root = mat_ctx
            .commands
            .spawn((
                WorldScoped,
                Transform::IDENTITY,
                Visibility::default(),
                ChildOf(head_slot),
            ))
            .id();
        entities.push(head_root);
        for (mesh_handle, material) in &template.head_parts {
            let entity = spawn_cached_part(
                mat_ctx.commands,
                mesh_handle.clone(),
                material,
                Transform::IDENTITY,
            )
            .insert((WorldScoped, ChildOf(head_root)))
            .id();
            entities.push(entity);
        }
    }

    mat_ctx.commands.entity(npc_entity).insert(SkeletonJoints {
        entities: joint_entities,
    });
    Some(entities)
}

fn build_npc_skinned_template(
    mat_ctx: &mut MaterialLoaderCtx<'_, '_, '_>,
    meshes: &mut Assets<Mesh>,
    inverse_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
    spec: &NpcRigSpec,
    skeleton: &SkeletonAsset,
) -> Option<NpcSkinnedTemplate> {
    let body_stem = spec.body_stem.as_ref()?;
    let bytes = mat_ctx
        .vfs
        .read_by_basename(&format!("{body_stem}.MDM"))
        .ok()?;
    let model = decode_mdm(&bytes, Some(skeleton)).ok()?;
    let inverse_bindposes_handle = inverse_bindposes.add(skeleton_inverse_bindposes(skeleton));

    let mut body_parts = Vec::with_capacity(model.submeshes.len());
    for (sub, influences) in model.submeshes.iter().zip(&model.skin_influences) {
        let mesh = meshes.add(submesh_to_skinned_bevy_mesh(sub, influences));
        let material =
            mat_ctx.create_npc_material(&sub.material, spec.body_tex, 0, spec.body_color);
        body_parts.push((mesh, material));
    }

    let mut head_parts = Vec::new();
    if let Some(head_stem) = &spec.head_stem
        && let Ok(bytes) = mat_ctx.vfs.read_by_basename(&format!("{head_stem}.MMB"))
        && let Ok(morph) = decode_mmb(&bytes)
    {
        head_parts.reserve(morph.base_mesh.submeshes.len());
        for sub in &morph.base_mesh.submeshes {
            let mesh = meshes.add(submesh_to_bevy_mesh(sub));
            let material = mat_ctx.create_npc_material(
                &sub.material,
                spec.head_tex,
                spec.teeth_tex,
                spec.body_color,
            );
            head_parts.push((mesh, material));
        }
    }

    Some(NpcSkinnedTemplate {
        inverse_bindposes: inverse_bindposes_handle,
        body_parts,
        head_parts,
    })
}

/// Upgrades near-band (`<=35 m`) NPCs from static meshes to skinned skeletal rigs with hysteresis.
/// Runs in `Update` with a per-frame swap budget so VDF decode spikes never stall `FixedUpdate`.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(super) fn sync_npc_skinning_lod(
    mut commands: Commands,
    vfs: Res<VfsRegistry>,
    asset_server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    skeletons: Res<Assets<SkeletonAsset>>,
    mut inverse_bindposes: ResMut<Assets<SkinnedMeshInverseBindposes>>,
    mut surface_mats: ResMut<Assets<FerrumSurfaceMaterial>>,
    mut water_mats: ResMut<Assets<FerrumWaterMaterial>>,
    mut skinned_cache: ResMut<NpcSkinnedAssetCache>,
    mut material_cache: ResMut<MaterialCache>,
    mut budget: Local<u32>,
    mut candidates: Local<Vec<(Entity, f32, bool)>>,
    heroes: Query<&Transform, With<Hero>>,
    npcs: Query<
        (
            Entity,
            &Transform,
            Option<&LogicalTransform>,
            &NpcRigSpec,
            Option<&NpcSkinnedRig>,
            Option<&AnimController>,
            Has<NpcSkinnedFailed>,
        ),
        Without<Hero>,
    >,
) {
    const MAX_RIG_SWAPS_PER_FRAME: u32 = 2;
    *budget = 0;
    let hero_pos = heroes.single().map_or(Vec3::ZERO, |tf| tf.translation);
    candidates.clear();
    for (entity, tf, logical, _, skinned, _, failed) in &npcs {
        let pos = logical.map_or(tf.translation, |lt| lt.0.translation);
        let dist_sq = pos.distance_squared(hero_pos);
        let want_skinned = if skinned.is_some() {
            dist_sq <= NPC_LOD_EXIT_METERS * NPC_LOD_EXIT_METERS
        } else {
            dist_sq <= NPC_LOD_ENTER_METERS * NPC_LOD_ENTER_METERS
        };
        if want_skinned == skinned.is_some() || (want_skinned && failed) {
            continue;
        }
        candidates.push((entity, dist_sq, want_skinned));
    }
    candidates.sort_by(|a, b| a.1.total_cmp(&b.1));
    for &(entity, _, want_skinned) in &*candidates {
        if *budget >= MAX_RIG_SWAPS_PER_FRAME {
            break;
        }
        let Ok((_, _, _, spec, skinned, controller, failed)) = npcs.get(entity) else {
            continue;
        };
        if want_skinned {
            if failed || skinned.is_some() {
                continue;
            }
            let Some(controller) = controller else {
                continue;
            };
            let Some(skeleton_handle) = &controller.skeleton else {
                continue;
            };
            let Some(skeleton) = skeletons.get(skeleton_handle) else {
                continue;
            };
            let mut mat_ctx = MaterialLoaderCtx {
                vfs: &vfs,
                asset_server: &asset_server,
                commands: &mut commands,
                surface_mats: &mut surface_mats,
                water_mats: &mut water_mats,
                cache: &mut material_cache,
            };
            let Some(entities) = spawn_npc_skinned_rig(
                &mut skinned_cache,
                &mut mat_ctx,
                &mut meshes,
                &mut inverse_bindposes,
                entity,
                spec,
                skeleton_handle,
                skeleton,
            ) else {
                mat_ctx.commands.entity(entity).insert(NpcSkinnedFailed);
                continue;
            };
            for &part in &spec.static_parts {
                mat_ctx.commands.entity(part).insert(Visibility::Hidden);
            }
            mat_ctx
                .commands
                .entity(entity)
                .insert(NpcSkinnedRig { entities });
            *budget += 1;
        } else if let Some(skinned) = skinned {
            for &part_entity in &skinned.entities {
                commands.entity(part_entity).try_despawn();
            }
            for &part in &spec.static_parts {
                commands.entity(part).insert(Visibility::Inherited);
            }
            commands
                .entity(entity)
                .remove::<NpcSkinnedRig>()
                .remove::<SkeletonJoints>();
            *budget += 1;
        }
    }
}

fn is_locomotion_clip(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.starts_with("S_RUN")
        || upper.starts_with("S_WALK")
        || upper.starts_with("S_FISTRUN")
        || upper.starts_with("S_FISTWALK")
        || upper.starts_with("S_SWIM")
        || upper.starts_with("S_DIVE")
        || upper.starts_with("S_JUMP")
        || upper.starts_with("S_FALL")
        || upper.starts_with("S_LADDER")
        || upper.starts_with("T_LADDER")
}

/// Drives near-band skinned NPC/monster locomotion animations from kinematic speed & intent.
pub(super) fn drive_npc_locomotion_animation(
    library: Res<ClipLibrary>,
    time: Res<Time<Fixed>>,
    heroes: Query<&Transform, With<Hero>>,
    mut npcs: Query<
        (
            &KinematicBody,
            &ActorIntent,
            &Transform,
            Option<&LogicalTransform>,
            Option<&CombatHealth>,
            &mut AnimController,
            &mut NpcAnimState,
            &NpcRigSpec,
        ),
        (With<NpcSkinnedRig>, Without<Hero>),
    >,
) {
    let hero_pos = heroes.single().map_or(Vec3::ZERO, |tf| tf.translation);
    let dt = time.delta_secs();
    for (body, intent, transform, logical, health, mut anim, mut state, spec) in &mut npcs {
        if health.is_some_and(|health| health.hp <= 0.0 || health.unconscious) {
            continue;
        }
        let pos = logical.map_or(transform.translation, |lt| lt.0.translation);
        let dist_sq = pos.distance_squared(hero_pos);
        if dist_sq > 25.0 * 25.0 && dist_sq <= NPC_LOD_EXIT_METERS * NPC_LOD_EXIT_METERS {
            state.throttle_accum += dt;
            if state.throttle_accum < 0.05 {
                continue;
            }
            state.throttle_accum = 0.0;
        } else {
            state.throttle_accum = 0.0;
        }
        if let Some(active) = anim.active_on_layer(0)
            && !is_locomotion_clip(active)
        {
            // Keep explicit AI_PlayAni overrides playing until they finish.
            if anim.layers.iter().any(|layer| layer.layer_id == 0) {
                continue;
            }
        }
        let moving = intent.move_dir.length_squared() > 0.01
            || body.velocity.x * body.velocity.x + body.velocity.z * body.velocity.z > 0.04;
        let desired = match body.state {
            MotorState::Grounded | MotorState::Sliding | MotorState::Wading => {
                if spec.is_human {
                    if moving {
                        if intent.sneak { "S_WALKL" } else { "S_RUNL" }
                    } else if intent.sneak {
                        "S_WALK"
                    } else {
                        "S_RUN"
                    }
                } else if moving {
                    if intent.sneak {
                        "S_FISTWALKL"
                    } else {
                        "S_FISTRUNL"
                    }
                } else {
                    "S_FISTRUN"
                }
            }
            MotorState::Jumping | MotorState::InAir | MotorState::JumpUp | MotorState::ClimbUp => {
                "S_JUMP"
            }
            MotorState::Falling => "S_FALLDN",
            MotorState::Ladder => "S_LADDER_S0",
            MotorState::Swimming => {
                if moving {
                    "S_SWIMF"
                } else {
                    "S_SWIM"
                }
            }
            MotorState::Diving => "S_DIVE",
        };
        let active = anim
            .active_on_layer(0)
            .is_some_and(|name| name.eq_ignore_ascii_case(desired));
        let loaded = library
            .get(desired, Some(anim.skeleton_prefix.as_str()))
            .is_some();
        if active {
            if state.last_clip.as_deref() != Some(desired) {
                state.last_clip = Some(CompactString::from(desired));
            }
        } else if state.last_clip.as_deref() != Some(desired) {
            anim.request_play(desired, Some(0), true);
            if loaded {
                state.last_clip = Some(CompactString::from(desired));
            }
        }
    }
}

fn push_resolved_clip_names(
    scripts: &Assets<ModelScriptAsset>,
    controller: &AnimController,
    requested: &str,
    out: &mut Vec<CompactString>,
) {
    let prefix = controller.weapon_prefix.as_deref();
    let mut add = |name: &str| {
        if !name.is_empty()
            && !out
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(name))
        {
            out.push(CompactString::from(name));
        }
    };
    for candidate in locomotion_clip_candidates(requested) {
        if let Some(resolved) = controller
            .overlays
            .resolve(scripts, candidate.as_str(), prefix)
        {
            add(resolved.clip_name.as_str());
            add(resolved.descriptor.name.as_str());
            if !resolved.descriptor.next.is_empty() {
                if let Some(next) =
                    controller
                        .overlays
                        .resolve(scripts, resolved.descriptor.next.as_str(), prefix)
                {
                    add(next.clip_name.as_str());
                    add(next.descriptor.name.as_str());
                    if let Some(target) =
                        find_chained_target(scripts, controller, &next.descriptor.next, prefix)
                    {
                        add(target.as_str());
                    }
                } else {
                    add(resolved.descriptor.next.as_str());
                }
            }
        } else {
            add(candidate.as_str());
        }
    }
}

fn find_chained_target(
    scripts: &Assets<ModelScriptAsset>,
    controller: &AnimController,
    name: &str,
    prefix: Option<&str>,
) -> Option<CompactString> {
    if name.is_empty() {
        return None;
    }
    let resolved = controller.overlays.resolve(scripts, name, prefix)?;
    Some(resolved.clip_name.clone())
}

/// Lazily decodes `{PREFIX}-{CLIP}.MAN` animation clips requested by nearby actors with a
/// strict per-frame decode budget. Runs after animation drivers and before timeline advance.
#[allow(clippy::too_many_arguments)]
pub(super) fn load_on_demand_clips(
    vfs: Res<VfsRegistry>,
    scripts: Res<Assets<ModelScriptAsset>>,
    mut clip_assets: ResMut<Assets<AnimationClipAsset>>,
    mut library: ResMut<ClipLibrary>,
    mut cache: ResMut<OnDemandClipCache>,
    mut budget: Local<u32>,
    mut scratch: Local<Vec<CompactString>>,
    controllers: Query<&AnimController>,
) {
    const MAX_CLIP_LOADS_PER_FRAME: u32 = 4;
    if vfs.is_empty() {
        return;
    }
    *budget = 0;
    for controller in &controllers {
        if *budget >= MAX_CLIP_LOADS_PER_FRAME {
            break;
        }
        let prefix = controller.skeleton_prefix.as_str();
        if prefix.is_empty() {
            continue;
        }
        let prefix_upper = prefix.to_ascii_uppercase();
        scratch.clear();
        for req in &controller.pending_requests {
            push_resolved_clip_names(&scripts, controller, req.name.as_str(), &mut scratch);
        }
        for layer in &controller.layers {
            push_resolved_clip_names(&scripts, controller, layer.name.as_str(), &mut scratch);
            push_resolved_clip_names(&scripts, controller, layer.clip_name.as_str(), &mut scratch);
            if !layer.next.is_empty() {
                push_resolved_clip_names(&scripts, controller, layer.next.as_str(), &mut scratch);
            }
        }
        for name in &scratch {
            if *budget >= MAX_CLIP_LOADS_PER_FRAME {
                break;
            }
            if library.get(name, Some(prefix)).is_some() {
                continue;
            }
            let upper = name.to_ascii_uppercase();
            let cache_key = (
                CompactString::from(prefix_upper.as_str()),
                CompactString::from(upper.as_str()),
            );
            if !cache.attempted.insert(cache_key) {
                continue;
            }
            *budget += 1;
            let key = format!("{prefix_upper}-{upper}");
            let filename = format!("{key}.MAN");
            if let Ok(bytes) = vfs.read_by_basename(&filename)
                && let Ok(clip) = decode_man(&bytes)
            {
                let handle = clip_assets.add(clip);
                library.insert(key, handle);
            }
        }
    }
}

/// Drives procedural hit/death reactions on the visual roots of static NPCs.
pub(super) fn drive_npc_animation(
    mut commands: Commands,
    time: Res<Time<Fixed>>,
    mut reactions: Query<(Entity, &mut NpcReaction, &NpcRig)>,
    mut roots: Query<&mut Transform, Without<NpcRig>>,
) {
    let dt = time.delta_secs();
    for (entity, mut reaction, rig) in &mut reactions {
        reaction.elapsed += dt;
        let t = if reaction.duration > 0.0 {
            (reaction.elapsed / reaction.duration).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let Ok(mut root_tf) = roots.get_mut(rig.visual_root) else {
            continue;
        };
        match reaction.kind {
            NpcReactionKind::Hit => {
                let lean = (1.0 - t) * 0.38;
                root_tf.rotation = Quat::from_rotation_x(-lean);
                if reaction.elapsed >= reaction.duration {
                    *root_tf = Transform::IDENTITY;
                    commands.entity(entity).remove::<NpcReaction>();
                }
            }
            NpcReactionKind::Dead => {
                let eased = 1.0 - (1.0 - t) * (1.0 - t);
                root_tf.translation = Vec3::new(0.0, 0.12 * eased, 0.25 * eased);
                root_tf.rotation = Quat::from_rotation_x(-FRAC_PI_2 * eased);
            }
        }
    }
}
