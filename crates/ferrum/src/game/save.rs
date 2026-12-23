use super::{
    ActiveWorld, Actor, ActorIdentity, ActorIntent, ActorVisual, AtmosphereState, BspSectorTag,
    CachedNpcPart, CollisionMask, CollisionWorld, CombatHealth, DaedalusRef,
    DaedalusRegistryResource, DaedalusVm, EquippedBy, FerrumSurfaceMaterial, FerrumWaterMaterial,
    GameLaunchConfig, GameVersion, HashMap, Hero, InstanceEntityMap, InstanceId, InteractiveObject,
    InventoryOf, ItemVisualCache, KinematicBody, LandingImpact, LoadRequest, LockpickActive,
    LogicalTransform, LuauRuntime, MaterialCache, MaterialLoaderCtx, ModelScriptAsset, MotorTuning,
    NpcAnimState, NpcRig, NpcRigSpec, PathBuf, PendingDamage, PendingTriggerVobs, PendingWorldLoad,
    Persistent, PrevTransform, SaveArchive, SaveMetadata, SaveRequest, SaveThumbnail, Screenshot,
    ScreenshotCaptured, ScriptSlot, SectorChanged, SectorTable, SkeletonAsset, SystemParam,
    SystemTime, TriggerState, TriggerVobSpec, TriggerVolume, UNIX_EPOCH, VfsRegistry,
    VisitedWorldCache, WorldAssetCache, WorldClock, WorldItem, WorldObject, WorldResources,
    WorldScoped, WorldTravelIntent, cached_model_script_handle, cached_skeleton_handle,
    capture_world_for_travel, downsample_rgba_to_thumbnail, insert_npc_anim_controller,
    load_cached_vob_visual, load_npc_body_parts, load_npc_head_parts, load_world_geometry,
    read_save_file, restore_cached_world, run_world_startup_and_spawn_npcs, spawn_cached_part,
    spawn_npc_parts, write_save_file,
};
use bevy::prelude::*;
use ferrum_kinematics::Projectile;
use ferrum_scripting::{ScriptEvent, ScriptEventQueue};

pub(super) const QUICK_SAVE_PATH: &str = "saves/quick.fsav";

pub(super) fn normalize_world_name(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "WORLD.ZEN".to_string();
    }
    if trimmed.to_ascii_uppercase().ends_with(".ZEN") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.ZEN")
    }
}

pub(super) fn capture_save_thumbnail(
    trigger: On<ScreenshotCaptured>,
    mut thumbnail: ResMut<SaveThumbnail>,
) {
    let image = &trigger.image;
    let width = image.width();
    let height = image.height();
    let Some(data) = image.data.as_deref() else {
        return;
    };
    thumbnail.rgba = downsample_rgba_to_thumbnail(data, width, height);
    thumbnail.ready = true;
}

pub(super) fn handle_save_load_keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
    thumbnail: Res<SaveThumbnail>,
    active_world: Res<ActiveWorld>,
) {
    if keys.just_pressed(KeyCode::F5) && thumbnail.pending.is_none() {
        let title = format!("Quicksave - {}", active_world.name);
        commands.trigger(SaveRequest {
            path: PathBuf::from(QUICK_SAVE_PATH),
            title,
        });
        info!("Save requested -> {QUICK_SAVE_PATH}");
    }
    if keys.just_pressed(KeyCode::F9) {
        commands.trigger(LoadRequest {
            path: PathBuf::from(QUICK_SAVE_PATH),
        });
    }
}

pub(super) fn on_save_request(
    trigger: On<SaveRequest>,
    mut thumbnail: ResMut<SaveThumbnail>,
    mut commands: Commands,
) {
    thumbnail.pending = Some(trigger.event().clone());
    thumbnail.ready = false;
    thumbnail.pending_since = Some(std::time::Instant::now());
    commands
        .spawn(Screenshot::primary_window())
        .observe(capture_save_thumbnail);
}

pub(super) fn on_load_request(
    trigger: On<LoadRequest>,
    mut travel_intent: ResMut<WorldTravelIntent>,
) {
    let path = trigger.event().path.clone();
    match read_save_file(&path) {
        Ok(archive) => {
            travel_intent.destination = Some(archive.metadata.world_name.to_string());
            travel_intent.start_vob = None;
            travel_intent.archive = Some(archive);
            info!("Loading save from {}", path.display());
        }
        Err(err) => warn!("Save load from {} failed: {err}", path.display()),
    }
}

pub(super) fn begin_world_transition(world: &mut World) {
    let request = {
        let mut intent = world.resource_mut::<WorldTravelIntent>();
        let Some(destination) = intent.destination.take() else {
            return;
        };
        (
            normalize_world_name(&destination),
            intent.start_vob.take(),
            intent.archive.take(),
        )
    };
    let (destination, start_vob, archive) = request;
    let hero = find_hero(world);
    let active = world.resource::<ActiveWorld>().clone();
    if !active.name.is_empty()
        && !active.name.eq_ignore_ascii_case(&destination)
        && let Some(hero) = hero
    {
        let active_name = active.name.clone();
        let result = world.resource_scope::<VisitedWorldCache, _>(|world, mut cache| {
            capture_world_for_travel(world, active_name.as_str(), hero, &mut cache)
        });
        if let Err(err) = result {
            warn!("failed to snapshot departing world {}: {err}", active.name);
        }
    }
    let cached_bytes = if archive.is_none() {
        world
            .resource::<VisitedWorldCache>()
            .get(&destination)
            .map(<[u8]>::to_vec)
    } else {
        None
    };
    world.insert_resource(PendingWorldLoad {
        destination,
        start_vob,
        cached_bytes,
        archive,
        skip_reload: false,
    });
}

#[derive(SystemParam)]
pub(super) struct WorldLoadAssets<'w> {
    pub(super) vfs: Res<'w, VfsRegistry>,
    pub(super) asset_server: Res<'w, AssetServer>,
    pub(super) meshes: ResMut<'w, Assets<Mesh>>,
    pub(super) surface_mats: ResMut<'w, Assets<FerrumSurfaceMaterial>>,
    pub(super) water_mats: ResMut<'w, Assets<FerrumWaterMaterial>>,
    pub(super) skeletons: ResMut<'w, Assets<SkeletonAsset>>,
    pub(super) scripts: ResMut<'w, Assets<ModelScriptAsset>>,
    pub(super) material_cache: ResMut<'w, MaterialCache>,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn process_world_load(
    mut commands: Commands,
    mut pending: ResMut<PendingWorldLoad>,
    mut load: WorldLoadAssets,
    mut world_res: WorldResources,
    mut atmosphere: ResMut<AtmosphereState>,
    launch: Res<GameLaunchConfig>,
    mut runtime: Option<ResMut<LuauRuntime>>,
    mut item_visual_cache: ResMut<ItemVisualCache>,
    old_world: Query<
        (Entity, Option<&InventoryOf>, Option<&EquippedBy>),
        (
            Or<(With<WorldScoped>, With<Persistent>, With<BspSectorTag>)>,
            Without<Hero>,
        ),
    >,
    heroes: Query<Entity, With<Hero>>,
) {
    let load_req = std::mem::take(&mut *pending);
    if load_req.destination.is_empty() {
        return;
    }
    let destination = normalize_world_name(&load_req.destination);
    let mut trigger_specs = Vec::new();
    let mut item_specs = Vec::new();
    let mut mob_specs = Vec::new();
    let mut hero_spawn = Transform::from_xyz(0.0, 2.0, 0.0);

    let gameplay = runtime
        .as_deref()
        .map(|runtime| runtime.gameplay_config().clone())
        .unwrap_or_default();
    let hero_entity = heroes.single().ok();
    if !load_req.skip_reload {
        for (entity, inventory, equipped) in &old_world {
            let carried = inventory.is_some_and(|inv| Some(inv.0) == hero_entity);
            let equipped_by_hero = equipped.is_some_and(|eq| Some(eq.wearer) == hero_entity);
            if carried || equipped_by_hero {
                continue;
            }
            commands.entity(entity).despawn();
        }
        *world_res.collision_world = CollisionWorld::default();
        let restore_cached = load_req.cached_bytes.is_some() || load_req.archive.is_some();
        let geometry = load_world_geometry(
            &load.vfs,
            launch.version,
            &destination,
            &load.asset_server,
            &mut commands,
            &mut load.meshes,
            &mut load.surface_mats,
            &mut load.water_mats,
            &mut load.material_cache,
            &mut world_res,
            &mut atmosphere,
            !restore_cached,
            &gameplay,
        );
        if let Some(geometry) = geometry {
            hero_spawn = geometry.hero_spawn;
            trigger_specs = geometry.triggers;
            item_specs = geometry.items;
            mob_specs = geometry.mobs;
        }
        if load_req.cached_bytes.is_none() && load_req.archive.is_none() {
            if let Some(runtime) = runtime.as_deref_mut() {
                let mut mat_ctx = MaterialLoaderCtx {
                    vfs: &load.vfs,
                    asset_server: &load.asset_server,
                    commands: &mut commands,
                    surface_mats: &mut load.surface_mats,
                    water_mats: &mut load.water_mats,
                    cache: &mut load.material_cache,
                };
                if let Ok(hero_entity) = heroes.single() {
                    run_world_startup_and_spawn_npcs(
                        &launch,
                        &destination,
                        hero_entity,
                        &mut mat_ctx,
                        &mut load.meshes,
                        &mut world_res,
                        runtime,
                        &mut load.skeletons,
                        &mut load.scripts,
                        &mut item_visual_cache,
                        &item_specs,
                        &mob_specs,
                        &gameplay,
                    );
                }
            }
            if let Some(start_vob) = load_req.start_vob.as_deref()
                && let Some(node) = world_res
                    .waynet
                    .find_by_name(start_vob)
                    .and_then(|id| world_res.waynet.node(id))
            {
                hero_spawn =
                    Transform::from_translation(node.position).looking_to(node.direction, Vec3::Y);
                if let Some(ground) = world_res.collision_world.raycast(
                    hero_spawn.translation + Vec3::Y * 4.0,
                    Vec3::NEG_Y,
                    25.0,
                    CollisionMask::LANDSCAPE,
                ) {
                    hero_spawn.translation.y = ground.point.y;
                }
            }
        }
    }

    commands.insert_resource(gameplay.clone());
    let restore_bytes = if let Some(archive) = &load_req.archive {
        archive
            .worlds
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(&destination))
            .map(|(_, bytes)| bytes.clone())
    } else {
        load_req.cached_bytes.clone()
    };
    let archive = load_req.archive.clone();
    let start_vob = load_req.start_vob.clone();
    let hero_pose = (
        hero_spawn.translation.to_array(),
        hero_spawn.rotation.to_euler(EulerRot::YXZ).0,
    );

    commands.queue(move |world: &mut World| {
        if let Some(archive) = archive {
            if let Some(mut cache) = world.get_resource_mut::<VisitedWorldCache>() {
                for (name, bytes) in &archive.worlds {
                    if !name.eq_ignore_ascii_case(&destination) {
                        cache.store(name.clone(), bytes.clone());
                    }
                }
            }
            if let Some(bytes) = restore_bytes.as_deref() {
                restore_world_snapshot_into(world, &destination, bytes, &trigger_specs);
            }
            if let Some(mut registry) = world.get_resource_mut::<DaedalusRegistryResource>()
                && let Some(vm) = registry.0.get_mut(ScriptSlot::Gothic)
                && let Err(err) = vm.restore(&archive.vm_snapshot)
            {
                warn!("failed to restore VM snapshot: {err}");
            }
            if let Some(mut runtime) = world.get_resource_mut::<LuauRuntime>()
                && let Err(err) = runtime.restore_state(&archive.luau_state)
            {
                warn!("failed to restore Luau state: {err}");
            }
            if let Some(mut clock) = world.get_resource_mut::<WorldClock>() {
                let meta = &archive.metadata;
                let seconds = if meta.seconds_of_day > 0.0 {
                    meta.seconds_of_day
                } else {
                    meta.in_game_hour as f32 * 3600.0 + meta.in_game_minute as f32 * 60.0
                };
                clock.day = meta.in_game_day;
                clock.seconds_of_day = seconds.rem_euclid(WorldClock::SECONDS_PER_DAY);
                if meta.time_scale > 0.0 {
                    clock.time_scale = meta.time_scale;
                }
            }
            if let Some(hero) = find_hero(world) {
                apply_hero_pose(
                    world,
                    hero,
                    archive.metadata.hero_position,
                    archive.metadata.hero_yaw,
                );
                sync_loaded_hero_state(world, hero);
            }
        } else if let Some(bytes) = restore_bytes.as_deref() {
            restore_world_snapshot_into(world, &destination, bytes, &trigger_specs);
            if let Some(hero) = find_hero(world) {
                apply_hero_pose(world, hero, hero_pose.0, hero_pose.1);
                sync_loaded_hero_state(world, hero);
            }
        } else if let Some(hero) = find_hero(world) {
            apply_hero_pose(world, hero, hero_pose.0, hero_pose.1);
        }
        if let Some(mut lockpick) = world.get_resource_mut::<LockpickActive>() {
            lockpick.0 = false;
        }
        if let Some(mut pending_damage) = world.get_resource_mut::<PendingDamage>() {
            pending_damage.0.clear();
        }
        if let Some(mut pending_triggers) = world.get_resource_mut::<PendingTriggerVobs>() {
            pending_triggers.0.clear();
        }
        if let Some(mut active) = world.get_resource_mut::<ActiveWorld>() {
            active.name = destination.clone().into();
            active.start_vob = start_vob.clone().map(Into::into);
        }
    });
}

pub(super) fn restore_world_snapshot_into(
    world: &mut World,
    destination: &str,
    bytes: &[u8],
    triggers: &[TriggerVobSpec],
) {
    let mut cache = VisitedWorldCache::default();
    cache.store(destination.into(), bytes.to_vec());
    if let Err(err) = restore_cached_world(world, destination, &cache, None, None) {
        warn!("failed to restore world snapshot: {err}");
        return;
    }
    if let Some(mut flag) = world.get_resource_mut::<WorldNeedsRehydration>() {
        flag.0 = true;
    }
    let trigger_entities: HashMap<String, Entity> = {
        let mut query = world.query_filtered::<(Entity, &WorldObject), With<TriggerState>>();
        query
            .iter(world)
            .map(|(entity, obj)| (obj.name.to_ascii_lowercase(), entity))
            .collect()
    };
    for spec in triggers {
        let Some(&entity) = trigger_entities.get(&spec.name.to_ascii_lowercase()) else {
            continue;
        };
        let mut entity = world.entity_mut(entity);
        entity.insert(spec.behavior.clone());
        if spec.bounds.max.x > spec.bounds.min.x
            && spec.bounds.max.y > spec.bounds.min.y
            && spec.bounds.max.z > spec.bounds.min.z
        {
            entity.insert(TriggerVolume {
                bounds: spec.bounds,
            });
        }
    }
}

/// Mirrors the restored Daedalus hero health into the ECS `CombatHealth` component.
fn sync_loaded_hero_state(world: &mut World, hero: Entity) {
    let Some(instance) = world.get::<DaedalusRef>(hero).map(|r| InstanceId::from(*r)) else {
        return;
    };
    let Some(health_attr) = world
        .get_resource::<DaedalusRegistryResource>()
        .and_then(|registry| registry.0.get(ScriptSlot::Gothic))
        .and_then(|vm| vm.get_member_int(instance, "attribute", 0))
    else {
        return;
    };
    if let Some(mut health) = world.get_mut::<CombatHealth>(hero) {
        health.hp = (health_attr as f32).max(0.0);
    }
}

pub(super) fn find_hero(world: &mut World) -> Option<Entity> {
    world
        .query_filtered::<Entity, With<Hero>>()
        .iter(world)
        .next()
}

pub(super) fn apply_hero_pose(world: &mut World, hero: Entity, position: [f32; 3], yaw: f32) {
    let transform = Transform::from_translation(Vec3::from_array(position))
        .with_rotation(Quat::from_rotation_y(yaw));
    if let Some(mut current) = world.get_mut::<Transform>(hero) {
        *current = transform;
    }
    if let Some(mut prev) = world.get_mut::<PrevTransform>(hero) {
        prev.0 = transform;
    }
    if let Some(mut logical) = world.get_mut::<LogicalTransform>(hero) {
        logical.0 = transform;
    }
    if let Some(mut body) = world.get_mut::<KinematicBody>(hero) {
        body.facing_yaw = yaw;
    }
}

pub(super) fn perform_pending_save(world: &mut World) {
    let Some(request) = world
        .get_resource::<SaveThumbnail>()
        .and_then(|thumbnail| thumbnail.pending.clone())
    else {
        return;
    };
    let (ready, timed_out) = world
        .get_resource::<SaveThumbnail>()
        .map_or((false, false), |t| {
            (
                t.ready,
                t.pending_since
                    .is_some_and(|since| since.elapsed() >= std::time::Duration::from_millis(250)),
            )
        });
    if !ready && !timed_out {
        return;
    }
    let path = request.path;
    let title = request.title;
    let thumbnail_rgba = {
        let mut thumbnail = world.resource_mut::<SaveThumbnail>();
        let rgba = thumbnail.rgba.clone();
        thumbnail.pending = None;
        thumbnail.ready = false;
        thumbnail.pending_since = None;
        rgba
    };

    let hero = find_hero(world);
    let active_world = world.resource::<ActiveWorld>().clone();
    let worlds: HashMap<compact_str::CompactString, Vec<u8>> = if let Some(hero) = hero {
        let active_name = active_world.name.clone();
        let outcome = world.resource_scope::<VisitedWorldCache, _>(|world, mut cache| {
            if !active_name.is_empty() {
                let _ = capture_world_for_travel(world, active_name.as_str(), hero, &mut cache)?;
            }
            let mut worlds: HashMap<compact_str::CompactString, Vec<u8>> = cache
                .iter()
                .map(|(name, bytes)| (name.clone(), bytes.clone()))
                .collect();
            if !active_name.is_empty()
                && let Some(bytes) = cache.get(active_name.as_str())
            {
                worlds.insert(active_name.clone(), bytes.to_vec());
            }
            Ok::<_, ferrum_save::SaveError>(worlds)
        });
        match outcome {
            Ok(worlds) => worlds,
            Err(err) => {
                warn!("Save failed: world snapshot error: {err}");
                return;
            }
        }
    } else {
        warn!("Save failed: no Hero entity to anchor world snapshot exclusion");
        return;
    };

    let clock = world
        .get_resource::<WorldClock>()
        .copied()
        .unwrap_or_default();
    let version = world
        .get_resource::<GameLaunchConfig>()
        .map_or(GameVersion::Gothic1, |launch| launch.version);
    let play_time_secs = world
        .get_resource::<Time>()
        .map_or(0, |time| time.elapsed_secs() as u64);
    let (hero_position, hero_yaw) =
        hero.and_then(|hero| world.get::<Transform>(hero))
            .map_or(([0.0; 3], 0.0), |transform| {
                let (yaw, _, _) = transform.rotation.to_euler(EulerRot::YXZ);
                (transform.translation.to_array(), yaw)
            });
    let vm_snapshot = world
        .get_resource::<DaedalusRegistryResource>()
        .and_then(|registry| registry.0.get(ScriptSlot::Gothic))
        .map(DaedalusVm::snapshot)
        .unwrap_or_default();
    let luau_state = if let Some(runtime) = world.get_resource::<LuauRuntime>() {
        match runtime.snapshot_state() {
            Ok(state) => state,
            Err(err) => {
                warn!("Save failed: Luau state snapshot error: {err}");
                return;
            }
        }
    } else {
        Vec::new()
    };

    let archive = SaveArchive {
        metadata: SaveMetadata {
            title,
            world_name: active_world.name.clone(),
            game_version: version,
            in_game_day: clock.day,
            in_game_hour: clock.hour(),
            in_game_minute: clock.minute(),
            play_time_secs,
            seconds_of_day: clock.seconds_of_day,
            time_scale: clock.time_scale,
            saved_at_unix_secs: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_secs()),
            hero_position,
            hero_yaw,
        },
        thumbnail_rgba,
        vm_snapshot,
        luau_state,
        worlds,
    };
    match write_save_file(&path, &archive) {
        Ok(()) => info!("Saved {} ({} worlds)", path.display(), archive.worlds.len()),
        Err(err) => warn!("Save failed for {}: {err}", path.display()),
    }
}

pub(super) fn log_sector_changed(
    trigger: On<SectorChanged>,
    sectors: Res<SectorTable>,
    refs: Query<&DaedalusRef>,
    mut events: ResMut<ScriptEventQueue>,
) {
    let from = trigger
        .from
        .and_then(|id| sectors.name_of(id))
        .unwrap_or("<outdoors>");
    let to = trigger
        .to
        .and_then(|id| sectors.name_of(id))
        .unwrap_or("<outdoors>");
    info!("Sector transition: {from} -> {to}");
    if let Ok(reference) = refs.get(trigger.entity) {
        events.push(ScriptEvent::SectorChanged {
            actor: InstanceId::from(*reference),
            from: trigger.from,
            to: trigger.to,
        });
    }
}

pub(super) fn log_landing_impact(
    trigger: On<LandingImpact>,
    refs: Query<&DaedalusRef>,
    mut events: ResMut<ScriptEventQueue>,
) {
    info!(
        "Actor landed: fall={:.2}m on {:?}",
        trigger.fall_height, trigger.material
    );
    if let Ok(reference) = refs.get(trigger.entity) {
        events.push(ScriptEvent::LandingImpact {
            actor: InstanceId::from(*reference),
            fall_height: trigger.fall_height,
            material: trigger.material,
        });
    }
}

pub(super) fn log_projectile_hit(
    trigger: On<ferrum_core::CollisionImpact>,
    projectiles: Query<&Projectile>,
    refs: Query<&DaedalusRef>,
    mut events: ResMut<ScriptEventQueue>,
) {
    let owner = projectiles
        .get(trigger.entity)
        .ok()
        .and_then(|projectile| refs.get(projectile.owner).ok())
        .map(|reference| InstanceId::from(*reference));
    let target = trigger
        .hit_entity
        .and_then(|entity| refs.get(entity).ok())
        .map(|reference| InstanceId::from(*reference));
    events.push(ScriptEvent::ProjectileHit {
        owner,
        target,
        pos: trigger.point,
        normal: trigger.normal,
        material: trigger.material,
    });
}

/// Flag set when a persistent world snapshot is restored and visuals need rehydration.
#[derive(Resource, Default, Debug)]
pub(super) struct WorldNeedsRehydration(pub bool);

#[derive(SystemParam)]
pub(super) struct RehydrateResources<'w> {
    pub(super) vfs: Res<'w, VfsRegistry>,
    pub(super) asset_server: Res<'w, AssetServer>,
    pub(super) meshes: ResMut<'w, Assets<Mesh>>,
    pub(super) surface_mats: ResMut<'w, Assets<FerrumSurfaceMaterial>>,
    pub(super) water_mats: ResMut<'w, Assets<FerrumWaterMaterial>>,
    pub(super) skeletons: ResMut<'w, Assets<SkeletonAsset>>,
    pub(super) scripts: ResMut<'w, Assets<ModelScriptAsset>>,
    pub(super) asset_cache: ResMut<'w, WorldAssetCache>,
    pub(super) material_cache: ResMut<'w, MaterialCache>,
    pub(super) vm_registry: Option<Res<'w, DaedalusRegistryResource>>,
    pub(super) instance_map: ResMut<'w, InstanceEntityMap>,
    pub(super) item_visual_cache: ResMut<'w, ItemVisualCache>,
    pub(super) launch: Option<Res<'w, GameLaunchConfig>>,
}

/// Rebuilds `InstanceEntityMap`, kinematic components, skeletal rigs, and item visuals for
/// entities restored from a save snapshot (`F9` quickload).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn rehydrate_restored_world(
    mut commands: Commands,
    mut flag: ResMut<WorldNeedsRehydration>,
    mut res: RehydrateResources,
    actors: Query<
        (
            Entity,
            &Transform,
            &DaedalusRef,
            Option<&ActorVisual>,
            Option<&NpcRig>,
            Option<&CombatHealth>,
        ),
        (With<Actor>, Without<Hero>),
    >,
    items: Query<
        (Entity, &Transform, &DaedalusRef, Option<&InventoryOf>),
        (With<WorldItem>, Without<Hero>),
    >,
    interactives: Query<(Entity, &Transform), (With<InteractiveObject>, Without<Hero>)>,
    heroes: Query<(Entity, Option<&DaedalusRef>), With<Hero>>,
) {
    if !flag.0 {
        return;
    }
    flag.0 = false;

    let mut new_map = InstanceEntityMap::default();
    let mut mat_ctx = MaterialLoaderCtx {
        vfs: &res.vfs,
        asset_server: &res.asset_server,
        commands: &mut commands,
        surface_mats: &mut res.surface_mats,
        water_mats: &mut res.water_mats,
        cache: &mut res.material_cache,
    };
    let version = res
        .launch
        .as_ref()
        .map_or(GameVersion::Gothic1, |launch| launch.version);
    let mut body_cache: HashMap<(String, u16, u16), Vec<CachedNpcPart>> = HashMap::new();
    let mut head_cache: HashMap<(String, u16, u16, u16), Vec<CachedNpcPart>> = HashMap::new();

    for (entity, transform, reference, visual, existing_rig, existing_health) in &actors {
        let instance = InstanceId::from(*reference);
        new_map.register(instance, entity);
        let tf = *transform;
        let (yaw, _, _) = tf.rotation.to_euler(EulerRot::YXZ);
        let mut body = KinematicBody::humanoid();
        body.facing_yaw = yaw;
        let hp = res
            .vm_registry
            .as_deref()
            .and_then(|reg| reg.0.get(ScriptSlot::Gothic))
            .and_then(|vm| vm.get_member_int(instance, "attribute", 0))
            .filter(|&v| v > 0)
            .map_or(100.0, |v| v as f32);
        let health = existing_health
            .copied()
            .unwrap_or_else(|| CombatHealth::new(hp));
        mat_ctx.commands.entity(entity).insert((
            PrevTransform(tf),
            LogicalTransform(tf),
            Visibility::default(),
            body,
            MotorTuning::default(),
            ActorIntent::default(),
            health,
        ));
        if let Some(visual) = visual {
            let guild = res
                .vm_registry
                .as_deref()
                .and_then(|reg| reg.0.get(ScriptSlot::Gothic))
                .and_then(|vm| vm.get_member_int(instance, "guild", 0))
                .unwrap_or(0);
            mat_ctx.commands.entity(entity).insert(ActorIdentity {
                guild,
                is_human: visual.is_human,
            });
            let skel_stem = if visual.skeleton_prefix.is_empty() {
                "HUMANS".to_string()
            } else {
                visual.skeleton_prefix.to_ascii_uppercase()
            };
            let skeleton_handle = cached_skeleton_handle(
                &mut res.asset_cache.skeletons,
                &res.vfs,
                &mut res.skeletons,
                &skel_stem,
            );
            let script_handle = cached_model_script_handle(
                &mut res.asset_cache.scripts,
                &res.vfs,
                &mut res.scripts,
                &skel_stem,
            );
            if existing_rig.is_none() {
                let skeleton_opt = skeleton_handle
                    .as_ref()
                    .and_then(|handle| res.skeletons.get(handle))
                    .cloned();
                let visual_root = mat_ctx
                    .commands
                    .spawn((
                        WorldScoped,
                        Transform::IDENTITY,
                        Visibility::default(),
                        ChildOf(entity),
                    ))
                    .id();
                mat_ctx
                    .commands
                    .entity(entity)
                    .insert(NpcRig { body, visual_root });
                let mut static_parts = Vec::new();
                if !visual.body_stem.is_empty() {
                    let key = (visual.body_stem.clone(), visual.body_tex, visual.body_color);
                    if !body_cache.contains_key(&key) {
                        let parts = load_npc_body_parts(
                            mat_ctx.vfs,
                            &mut res.meshes,
                            &mut mat_ctx,
                            skeleton_opt.as_ref(),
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
                if !visual.head_stem.is_empty() {
                    let key = (
                        visual.head_stem.clone(),
                        visual.head_tex,
                        visual.teeth_tex,
                        visual.body_color,
                    );
                    if !head_cache.contains_key(&key) {
                        let parts = load_npc_head_parts(
                            mat_ctx.vfs,
                            &mut res.meshes,
                            &mut mat_ctx,
                            skeleton_opt.as_ref(),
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
                if skeleton_handle.is_some() || script_handle.is_some() {
                    mat_ctx.commands.entity(entity).insert(NpcRigSpec {
                        is_human: visual.is_human,
                        body_stem: (!visual.body_stem.is_empty()).then(|| visual.body_stem.clone()),
                        body_tex: visual.body_tex,
                        body_color: visual.body_color,
                        head_stem: (!visual.head_stem.is_empty()).then(|| visual.head_stem.clone()),
                        head_tex: visual.head_tex,
                        teeth_tex: visual.teeth_tex,
                        static_parts,
                    });
                }
            }
            let has_controller = skeleton_handle.is_some() || script_handle.is_some();
            insert_npc_anim_controller(
                mat_ctx.commands,
                entity,
                skeleton_handle,
                script_handle,
                skel_stem.as_str(),
            );
            if has_controller {
                mat_ctx
                    .commands
                    .entity(entity)
                    .insert(NpcAnimState::default());
            }
        }
    }

    for (entity, reference) in &heroes {
        if let Some(reference) = reference {
            new_map.register(InstanceId::from(*reference), entity);
        }
    }

    for (entity, transform, reference, owner) in &items {
        let instance = InstanceId::from(*reference);
        new_map.register(instance, entity);
        let tf = *transform;
        let hidden = owner.is_some();
        mat_ctx.commands.entity(entity).insert((
            PrevTransform(tf),
            LogicalTransform(tf),
            if hidden {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            },
        ));
        let visual = res
            .vm_registry
            .as_deref()
            .and_then(|reg| reg.0.get(ScriptSlot::Gothic))
            .and_then(|vm| vm.get_member_string(instance, "visual", 0))
            .or_else(|| {
                res.vm_registry
                    .as_deref()
                    .and_then(|reg| reg.0.get(ScriptSlot::Gothic))
                    .and_then(|vm| vm.get_member_string(instance, "visual_change", 0))
            })
            .unwrap_or("")
            .to_string();
        if !visual.is_empty() {
            let key = visual.to_ascii_uppercase();
            if !res.item_visual_cache.visuals.contains_key(key.as_str()) {
                let vfs = mat_ctx.vfs;
                let loaded =
                    load_cached_vob_visual(vfs, &key, version, &mut res.meshes, &mut mat_ctx);
                res.item_visual_cache.visuals.insert(key.clone(), loaded);
            }
            if let Some(cached) = res.item_visual_cache.visuals.get(key.as_str()) {
                for part in &cached.parts {
                    spawn_cached_part(
                        mat_ctx.commands,
                        part.mesh.clone(),
                        &part.material,
                        part.transform,
                    )
                    .insert((WorldScoped, ChildOf(entity)));
                }
            }
        }
    }

    for (entity, transform) in &interactives {
        let tf = *transform;
        commands
            .entity(entity)
            .insert((PrevTransform(tf), LogicalTransform(tf)));
    }
    *res.instance_map = new_map;
}

#[cfg(test)]
mod rehydrate_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn quickload_rehydrates_npc_and_item_visuals_and_instance_map() {
        let test = ferrum_testkit::TestApp::headless();
        let mut app = test.app;
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.insert_resource(Assets::<Mesh>::default())
            .insert_resource(Assets::<FerrumSurfaceMaterial>::default())
            .insert_resource(Assets::<FerrumWaterMaterial>::default())
            .insert_resource(Assets::<SkeletonAsset>::default())
            .insert_resource(Assets::<ModelScriptAsset>::default())
            .insert_resource(VfsRegistry::new())
            .insert_resource(InstanceEntityMap::default())
            .insert_resource(ItemVisualCache::default())
            .insert_resource(WorldAssetCache::default())
            .insert_resource(MaterialCache::default())
            .insert_resource(WorldNeedsRehydration(true))
            .add_systems(Update, rehydrate_restored_world);

        let hero_instance = InstanceId {
            index: 3,
            generation: 1,
        };
        let hero = app
            .world_mut()
            .spawn((
                Hero,
                DaedalusRef::from(hero_instance),
                Transform::from_xyz(0.0, 0.0, 0.0),
            ))
            .id();
        let actor_instance = InstanceId {
            index: 5,
            generation: 1,
        };
        let item_instance = InstanceId {
            index: 9,
            generation: 1,
        };
        let actor = app
            .world_mut()
            .spawn((
                Actor,
                DaedalusRef::from(actor_instance),
                ActorVisual {
                    skeleton_prefix: "HUMANS".into(),
                    is_human: true,
                    ..Default::default()
                },
                Transform::from_xyz(1.0, 2.0, 3.0),
                WorldObject::default(),
            ))
            .id();
        let item = app
            .world_mut()
            .spawn((
                WorldItem { stack_count: 2 },
                DaedalusRef::from(item_instance),
                Transform::from_xyz(4.0, 5.0, 6.0),
                WorldObject::default(),
            ))
            .id();
        app.update();

        let actor_ref = app.world().entity(actor);
        assert!(actor_ref.contains::<LogicalTransform>());
        assert!(actor_ref.contains::<PrevTransform>());
        assert!(actor_ref.contains::<KinematicBody>());
        assert!(actor_ref.contains::<CombatHealth>());
        let item_ref = app.world().entity(item);
        assert!(item_ref.contains::<LogicalTransform>());
        assert!(item_ref.contains::<PrevTransform>());
        assert_eq!(
            *item_ref.get::<Visibility>().unwrap(),
            Visibility::Inherited
        );
        let map = app.world().resource::<InstanceEntityMap>();
        assert_eq!(map.entity_for(hero_instance), Some(hero));
        assert_eq!(map.entity_for(actor_instance), Some(actor));
        assert_eq!(map.entity_for(item_instance), Some(item));
        assert!(!app.world().resource::<WorldNeedsRehydration>().0);
    }
}
