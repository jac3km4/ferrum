use super::{
    ActiveWorld, Actor, AdaptiveMusicPlayer, AnimationClipAsset, AppState, AtmosphereState,
    AudioZone, BitmapFontRegistry, BspIndex, CachedSubMesh, CachedVobVisual, CameraPresetTable,
    ClipLibrary, CollisionMask, CollisionMeshData, CollisionWorld, CombatFxAssets, CombatHealth,
    CompactString, Container, CutsceneLibraryResource, DaedalusRef, DaedalusRegistryResource,
    DaedalusVm, DialogInfoCatalogResource, DistanceShadowCull, FerrumSkyMaterial,
    FerrumSurfaceMaterial, FerrumWaterMaterial, FlickeringLight, FogZone, FreeFlyCamera,
    FreePointRegistry, GameLaunchConfig, GameVersion, GlobalClusterSettings, HashMap, Hero,
    InstanceEntityMap, InstanceId, InteractiveObject, KinematicBody, Lockable, LogicalTransform,
    MainSceneCamera, MaterialCache, MaterialGroup, MaterialLoaderCtx, MobsiBounds, MobsiCollider,
    ModelScriptAsset, MorphMeshAsset, MotorTuning, MoverState, MusicTable, NullDispatcher,
    ObjectFlags, OrbitCamera, PendingTriggerVobs, PendingWorldLoad, Persistent, PrevTransform,
    ScriptConfig, ScriptSlot, SectorEntities, SectorTable, SfxTable, SkeletonAsset,
    SkinnedMeshInverseBindposes, SkyControllerData, SkyDome, SunLight, SystemParam,
    TriggerBehavior, TriggerState, TriggerVolume, VfsRegistry, VisibilityRange, VobData,
    VobMobsiData, VobTriggerData, VobTriggerKind, VobZoneKind, WayNet, WeatherRainField, WorldAabb,
    WorldAssetCache, WorldClock, WorldItem, WorldItemMetadata, WorldObject, WorldScoped,
    build_precipitation_mesh, build_sky_material, chunk_static_mesh, collision_from_visual_parts,
    compute_orbit_camera_transform, create_luau_runtime, decode_zen, initialize_vm_registry,
    is_warm_light_color, load_camera_presets, load_music_table, load_vob_visual,
    run_world_startup_and_spawn_npcs, spawn_animated_hero, spawn_cached_part,
    spawn_sector_entities, submesh_to_bevy_mesh, sun_light_rotation,
};
use bevy::prelude::*;
#[cfg(feature = "audio")]
use ferrum_audio::DirectMusicBackend;
use ferrum_scripting::GameplayConfig;

pub(super) const SKY_FOG_COLOR: Color = Color::srgb(0.55, 0.62, 0.72);

/// Minimum GPU light-cluster Z-slice list capacity to accommodate `WORLD.ZEN`'s ~1,077 point lights
/// without triggering Bevy's runtime buffer-resize warning.
pub(super) const MIN_GPU_CLUSTER_Z_SLICE_CAPACITY: usize = 4096;

#[derive(SystemParam)]
pub(super) struct WorldResources<'w> {
    pub(super) sector_table: ResMut<'w, SectorTable>,
    pub(super) sector_entities: ResMut<'w, SectorEntities>,
    pub(super) bsp_index: ResMut<'w, BspIndex>,
    pub(super) waynet: ResMut<'w, WayNet>,
    pub(super) free_points: ResMut<'w, FreePointRegistry>,
    pub(super) collision_world: ResMut<'w, CollisionWorld>,
    pub(super) vm_registry: ResMut<'w, DaedalusRegistryResource>,
    pub(super) dialog_infos: ResMut<'w, DialogInfoCatalogResource>,
    pub(super) instance_map: ResMut<'w, InstanceEntityMap>,
    pub(super) cutscenes: ResMut<'w, CutsceneLibraryResource>,
    pub(super) fonts: ResMut<'w, BitmapFontRegistry>,
    pub(super) clock: Res<'w, WorldClock>,
    pub(super) pending_triggers: ResMut<'w, PendingTriggerVobs>,
    pub(super) asset_cache: ResMut<'w, WorldAssetCache>,
}

#[derive(SystemParam)]
pub(super) struct SceneSharedResources<'w> {
    pub(super) camera_presets: ResMut<'w, CameraPresetTable>,
    pub(super) music_table: ResMut<'w, MusicTable>,
    pub(super) sfx_table: ResMut<'w, SfxTable>,
    pub(super) music_player: ResMut<'w, AdaptiveMusicPlayer>,
    pub(super) cluster_settings: Option<ResMut<'w, GlobalClusterSettings>>,
}

#[derive(SystemParam)]
pub(super) struct HeroAnimAssets<'w> {
    pub(super) skeletons: ResMut<'w, Assets<SkeletonAsset>>,
    pub(super) scripts: ResMut<'w, Assets<ModelScriptAsset>>,
    pub(super) clips: ResMut<'w, Assets<AnimationClipAsset>>,
    pub(super) morphs: ResMut<'w, Assets<MorphMeshAsset>>,
    pub(super) inverse_bindposes: ResMut<'w, Assets<SkinnedMeshInverseBindposes>>,
    pub(super) clip_library: ResMut<'w, ClipLibrary>,
    pub(super) item_visual_cache: ResMut<'w, ItemVisualCache>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_world_scene(
    mut commands: Commands,
    vfs: Res<VfsRegistry>,
    launch: Res<GameLaunchConfig>,
    mut atmosphere: ResMut<AtmosphereState>,
    asset_server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut std_mats: ResMut<Assets<StandardMaterial>>,
    mut surface_mats: ResMut<Assets<FerrumSurfaceMaterial>>,
    mut water_mats: ResMut<Assets<FerrumWaterMaterial>>,
    mut material_cache: ResMut<MaterialCache>,
    mut sky_mats: ResMut<Assets<FerrumSkyMaterial>>,
    mut shared: SceneSharedResources,
    mut world_res: WorldResources,
    mut hero_assets: HeroAnimAssets,
    script_config: Option<Res<ferrum_scripting::ScriptConfig>>,
) {
    if let Some(mut settings) = shared.cluster_settings
        && let Some(ref mut gpu) = settings.gpu_clustering
    {
        gpu.initial_z_slice_list_capacity = gpu
            .initial_z_slice_list_capacity
            .max(MIN_GPU_CLUSTER_Z_SLICE_CAPACITY);
    }

    commands.insert_resource(ClearColor(SKY_FOG_COLOR));
    commands.insert_resource(NextState::Pending(AppState::InGame));
    info!(
        "Controls: WASD move | Shift sprint | Ctrl sneak | Space jump/climb | C/E dive | F or E interact | LMB/X attack | 1/R draw/sheath weapon | RMB look | Wheel zoom | F4 free-fly | F6 camera mode | F7 gfx preset | F8 modern/classic toggle | F5 save | F9 load | F1/F10/F3 debug"
    );

    // Load `CAMERA.DAT` presets and `MUSIC.DAT` themes from the mounted VFS.
    if let Ok(bytes) = vfs.read_by_basename("CAMERA.DAT")
        && let Ok(table) = load_camera_presets(&bytes)
    {
        *shared.camera_presets = table;
    }
    if let Ok(bytes) = vfs.read_by_basename("MUSIC.DAT")
        && let Ok(table) = load_music_table(&bytes)
    {
        *shared.music_table = table;
    }
    if let Ok(bytes) = vfs.read_by_basename("SFX.DAT")
        && let Ok(table) = ferrum_scripting::load_sfx_table(&bytes)
    {
        *shared.sfx_table = table;
    }
    #[cfg(not(feature = "audio"))]
    let _ = &mut shared.music_player;
    #[cfg(feature = "audio")]
    match DirectMusicBackend::from_vfs(vfs.clone()) {
        Ok(backend) => shared.music_player.set_backend(backend),
        Err(err) => warn!("DirectMusic backend unavailable: {err}"),
    }

    let projectile_mesh = meshes.add(Sphere::new(0.08));
    let pfx_mesh = meshes.add(Sphere::new(0.18));
    let projectile_mat = std_mats.add(StandardMaterial {
        base_color: Color::srgb(0.85, 0.72, 0.42),
        ..default()
    });
    let spell_mat = std_mats.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.42, 0.12),
        ..default()
    });
    commands.insert_resource(CombatFxAssets {
        projectile_mesh,
        pfx_mesh,
        projectile_mat,
        spell_mat,
    });

    // Dynamic CSM sunlight driven by the 24-hour atmosphere cycle.
    commands.spawn((
        SunLight,
        DirectionalLight {
            illuminance: 14_000.0,
            shadow_maps_enabled: true,
            color: Color::srgb(1.0, 0.96, 0.88),
            ..default()
        },
        Transform::from_rotation(sun_light_rotation(atmosphere.sun_direction)),
    ));

    commands.insert_resource(GlobalAmbientLight {
        color: Color::srgb(0.62, 0.68, 0.80),
        brightness: 450.0,
        ..default()
    });

    // Procedural day/night sky dome following the camera.
    let sky_mesh = meshes.add(Sphere::new(1400.0));
    let sky_material = sky_mats.add(build_sky_material());
    commands.spawn((
        SkyDome,
        Mesh3d(sky_mesh),
        MeshMaterial3d(sky_material),
        Transform::default(),
        bevy::light::NotShadowCaster,
    ));

    // Rain/snow precipitation field toggled and scrolled by the weather system.
    let precip_mesh = meshes.add(build_precipitation_mesh());
    let precip_mat = std_mats.add(StandardMaterial {
        base_color: Color::srgba(0.72, 0.82, 0.95, 0.55),
        unlit: true,
        alpha_mode: bevy::material::AlphaMode::Blend,
        ..default()
    });
    commands.spawn((
        WeatherRainField::default(),
        Mesh3d(precip_mesh),
        MeshMaterial3d(precip_mat),
        Transform::default(),
        Visibility::Hidden,
        bevy::light::NotShadowCaster,
    ));

    let runtime_config = {
        let mut config = script_config
            .as_deref()
            .cloned()
            .unwrap_or_else(|| ScriptConfig {
                scripts_dir: launch.scripts_dir.clone(),
                game_version: launch.version,
                ..ScriptConfig::default()
            });
        config.scripts_dir.clone_from(&launch.scripts_dir);
        config.game_version = launch.version;
        config
    };
    let luau_runtime = create_luau_runtime(&runtime_config);
    let gameplay_config = luau_runtime
        .as_ref()
        .map(|runtime| runtime.gameplay_config().clone())
        .unwrap_or_default();
    commands.insert_resource(gameplay_config.clone());

    let geometry = load_world_geometry(
        &vfs,
        launch.version,
        &launch.world_name,
        &asset_server,
        &mut commands,
        &mut meshes,
        &mut surface_mats,
        &mut water_mats,
        &mut material_cache,
        &mut world_res,
        atmosphere.as_mut(),
        launch.initial_archive.is_none(),
        &gameplay_config,
    );
    let hero_spawn = geometry.as_ref().map_or_else(
        || Transform::from_xyz(0.0, 2.0, 0.0),
        |loaded| loaded.hero_spawn,
    );
    let (item_specs, mob_specs) = geometry.map_or_else(
        || (Vec::new(), Vec::new()),
        |loaded| (loaded.items, loaded.mobs),
    );

    // Spawn animated Nameless Hero (falling back to a capsule if HUMANS.MDH is absent).
    let (hero_yaw, _, _) = hero_spawn.rotation.to_euler(EulerRot::YXZ);
    let mut hero_body = KinematicBody::humanoid();
    hero_body.facing_yaw = hero_yaw;
    let mut hero_mat_ctx = MaterialLoaderCtx {
        vfs: &vfs,
        asset_server: &asset_server,
        commands: &mut commands,
        surface_mats: &mut surface_mats,
        water_mats: &mut water_mats,
        cache: &mut material_cache,
    };

    let hero_entity = if let Some(entity) = spawn_animated_hero(
        hero_spawn,
        hero_body,
        &mut hero_mat_ctx,
        &mut meshes,
        &mut hero_assets,
        &gameplay_config.hero,
    ) {
        entity
    } else {
        let hero_mesh = meshes.add(Capsule3d::new(0.35, 1.10));
        let hero_mat = std_mats.add(StandardMaterial {
            base_color: Color::srgb(0.82, 0.56, 0.34),
            perceptual_roughness: 0.65,
            ..default()
        });
        hero_mat_ctx
            .commands
            .spawn((
                Hero,
                Actor,
                CombatHealth::new(100.0),
                hero_body,
                MotorTuning::default(),
                hero_spawn,
                PrevTransform(hero_spawn),
                LogicalTransform(hero_spawn),
                Visibility::default(),
            ))
            .with_children(|parent| {
                parent.spawn((
                    Mesh3d(hero_mesh),
                    MeshMaterial3d(hero_mat),
                    Transform::from_xyz(0.0, 0.90, 0.0),
                ));
            })
            .id()
    };

    // Boot Dual-VM (`GOTHIC.DAT` + `scripts/main.luau`) and run `STARTUP_<WORLD>` to
    // populate the world with authentic NPCs at their real waypoints.
    initialize_vm_registry(&vfs, &mut world_res);
    if let Some(mut runtime) = luau_runtime {
        if launch.initial_archive.is_none() {
            run_world_startup_and_spawn_npcs(
                &launch,
                &launch.world_name,
                hero_entity,
                &mut hero_mat_ctx,
                &mut meshes,
                &mut world_res,
                &mut runtime,
                &mut hero_assets.skeletons,
                &mut hero_assets.scripts,
                &mut hero_assets.item_visual_cache,
                &item_specs,
                &mob_specs,
                &gameplay_config,
            );
        }
        commands.insert_resource(runtime);
    }
    // Initialize hero health from the authoritative HERO Daedalus attributes (loaded by
    // WORLD startup) instead of a hardcoded 100 HP.
    if let Some(vm) = world_res.vm_registry.0.get(ScriptSlot::Gothic)
        && let Some(hero_inst) = vm.get_global_instance("HERO")
    {
        let hp = vm
            .get_member_int(hero_inst, "attribute", 0)
            .filter(|&v| v > 0)
            .map_or(100.0, |v| v as f32);
        let max_hp = vm
            .get_member_int(hero_inst, "attribute", 1)
            .filter(|&v| v > 0)
            .map_or(hp, |v| (v as f32).max(hp));
        commands.entity(hero_entity).insert(CombatHealth {
            hp,
            max_hp,
            unconscious: false,
        });
    }
    commands.insert_resource(ActiveWorld {
        name: launch.world_name.clone().into(),
        start_vob: None,
    });
    if let Some(archive) = launch.initial_archive.clone() {
        commands.insert_resource(PendingWorldLoad {
            destination: launch.world_name.clone(),
            start_vob: None,
            cached_bytes: None,
            archive: Some(archive),
            skip_reload: true,
        });
    }

    let mut orbit = OrbitCamera {
        yaw: hero_yaw,
        ..OrbitCamera::default()
    };
    let cam_transform =
        compute_orbit_camera_transform(hero_spawn.translation, &mut orbit, None, 0.0);

    let camera_entity = commands
        .spawn((
            MainSceneCamera,
            Camera3d::default(),
            Projection::Perspective(PerspectiveProjection {
                far: 3000.0,
                ..default()
            }),
            cam_transform,
            orbit,
            FreeFlyCamera::default(),
            DistanceFog {
                color: SKY_FOG_COLOR,
                falloff: FogFalloff::Linear {
                    start: atmosphere.fog_start,
                    end: atmosphere.fog_end,
                },
                ..default()
            },
        ))
        .id();
    #[cfg(feature = "audio")]
    commands
        .entity(camera_entity)
        .insert(bevy::audio::SpatialListener::new(2.0));
    #[cfg(not(feature = "audio"))]
    let _ = camera_entity;
}

pub(super) fn find_startpoint_transform(vobs: &[VobData]) -> Option<Transform> {
    for vob in vobs {
        if vob.class_name.as_str() == "zCVobStartpoint:zCVob" {
            return Some(vob.transform);
        }
        if let Some(found) = find_startpoint_transform(&vob.children) {
            return Some(found);
        }
    }
    None
}

#[derive(Clone)]
pub(super) struct TriggerVobSpec {
    pub(super) name: String,
    pub(super) behavior: TriggerBehavior,
    pub(super) bounds: WorldAabb,
}

/// GPU mesh/material cache for item visuals shared across `.ZEN`, startup, and runtime spawns.
#[derive(Resource, Default)]
pub(super) struct ItemVisualCache {
    pub(super) visuals: HashMap<String, CachedVobVisual>,
}

/// Decoded `.ZEN` `oCItem` spawn request resolved against `GOTHIC.DAT` after VM startup.
#[derive(Clone)]
pub(super) struct ItemVobSpec {
    pub(super) item_instance: CompactString,
    pub(super) transform: Transform,
}

/// Startup metadata for a spawned interactive `.ZEN` object (id seed + chest contents).
#[derive(Clone)]
pub(super) struct MobVobSpec {
    pub(super) entity: Entity,
    pub(super) transform: Transform,
    pub(super) contents: CompactString,
}

pub(super) struct WorldGeometryLoad {
    pub(super) hero_spawn: Transform,
    pub(super) triggers: Vec<TriggerVobSpec>,
    pub(super) items: Vec<ItemVobSpec>,
    pub(super) mobs: Vec<MobVobSpec>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn load_world_geometry(
    vfs: &VfsRegistry,
    version: GameVersion,
    world_name: &str,
    asset_server: &AssetServer,
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    surface_mats: &mut Assets<FerrumSurfaceMaterial>,
    water_mats: &mut Assets<FerrumWaterMaterial>,
    material_cache: &mut MaterialCache,
    world_res: &mut WorldResources<'_>,
    atmosphere: &mut AtmosphereState,
    spawn_static_metadata: bool,
    gameplay: &GameplayConfig,
) -> Option<WorldGeometryLoad> {
    if vfs.is_empty() {
        return None;
    }
    let world_bytes = match vfs.read_by_basename(world_name) {
        Ok(bytes) => bytes,
        Err(err) => {
            warn!("failed to read world '{world_name}': {err}");
            return None;
        }
    };
    let mut world = match decode_zen(&world_bytes, version) {
        Ok(world) => world,
        Err(err) => {
            warn!("failed to decode world '{world_name}': {err}");
            return None;
        }
    };

    apply_sky_controller(atmosphere, world.sky_controller.as_ref());
    *world_res.sector_table = SectorTable::from_bsp_sectors(&world.sectors);
    spawn_sector_entities(
        commands,
        &world_res.sector_table,
        &mut world_res.sector_entities,
    );
    *world_res.bsp_index = BspIndex::from_world(world.bsp_nodes, &world.sectors);
    *world_res.waynet = WayNet::from_world_data(&world.waypoints, &world.way_edges);
    *world_res.free_points = FreePointRegistry::from_world_vobs(&world.root_vobs);

    let mut hero_spawn = Transform::from_xyz(0.0, 2.0, 0.0);
    if let Some(start) = find_startpoint_transform(&world.root_vobs) {
        hero_spawn = start;
    } else if let Some(wp) = world_res
        .waynet
        .find_by_name("WP_INTRO_FALL")
        .and_then(|id| world_res.waynet.node(id))
    {
        hero_spawn = Transform::from_translation(wp.position).looking_to(wp.direction, Vec3::Y);
    }

    let mut mat_ctx = MaterialLoaderCtx {
        vfs,
        asset_server,
        commands,
        surface_mats,
        water_mats,
        cache: material_cache,
    };

    for chunk in chunk_static_mesh(&world.mesh, 64.0) {
        let mesh_handle = meshes.add(submesh_to_bevy_mesh(&chunk.submesh));
        let transform = Transform::from_translation(chunk.center);
        let material = mat_ctx.create_material(&chunk.submesh.material);
        spawn_cached_part(mat_ctx.commands, mesh_handle, &material, transform)
            .insert((WorldScoped, VisibilityRange::abrupt(0.0, 260.0)));
    }

    let mut merged_collision = std::mem::take(&mut world.mesh.collision);
    let mut visual_cache: HashMap<String, CachedVobVisual> = HashMap::new();
    let mut mobs = Vec::new();
    spawn_vobs_recursive(
        &world.root_vobs,
        world.version,
        &mut mat_ctx,
        meshes,
        &mut world_res.collision_world,
        &mut merged_collision,
        &mut visual_cache,
        spawn_static_metadata,
        &mut mobs,
        gameplay,
    );
    world_res.collision_world.load_mesh_data(&merged_collision);

    if let Some(ground) = world_res.collision_world.raycast(
        hero_spawn.translation + Vec3::Y * 4.0,
        Vec3::NEG_Y,
        25.0,
        CollisionMask::LANDSCAPE,
    ) {
        hero_spawn.translation.y = ground.point.y;
    }

    let mut triggers = Vec::new();
    collect_trigger_specs(&world.root_vobs, &mut triggers);
    let mut items = Vec::new();
    collect_item_specs(&world.root_vobs, &mut items);
    Some(WorldGeometryLoad {
        hero_spawn,
        triggers,
        items,
        mobs,
    })
}

fn collect_item_specs(vobs: &[VobData], out: &mut Vec<ItemVobSpec>) {
    for vob in vobs {
        if let Some(item_instance) = &vob.item_instance
            && !item_instance.is_empty()
        {
            out.push(ItemVobSpec {
                item_instance: item_instance.clone(),
                transform: vob.transform,
            });
        }
        collect_item_specs(&vob.children, out);
    }
}

/// Loads (and caches) the renderable submeshes for a VOB/item visual template.
pub(super) fn load_cached_vob_visual(
    vfs: &VfsRegistry,
    key: &str,
    version: GameVersion,
    meshes: &mut Assets<Mesh>,
    mat_ctx: &mut MaterialLoaderCtx<'_, '_, '_>,
) -> CachedVobVisual {
    load_vob_visual(vfs, key, version).map_or_else(
        || CachedVobVisual {
            parts: Vec::new(),
            collision: CollisionMeshData::default(),
            primary_material: MaterialGroup::Undefined,
            bounding_radius: 0.0,
        },
        |asset| {
            let primary_material = asset
                .parts
                .first()
                .map_or(MaterialGroup::Undefined, |p| p.submesh.material.group);
            let parts = asset
                .parts
                .iter()
                .map(|part| CachedSubMesh {
                    mesh: meshes.add(submesh_to_bevy_mesh(&part.submesh)),
                    material: mat_ctx.create_material(&part.submesh.material),
                    transform: part.transform,
                })
                .collect::<Vec<_>>();
            let collision = collision_from_visual_parts(&asset.parts);
            let mut bounding_radius = 0.0f32;
            for part in &asset.parts {
                for &pos in &part.submesh.positions {
                    bounding_radius =
                        bounding_radius.max(part.transform.transform_point(pos).length());
                }
            }
            CachedVobVisual {
                parts,
                collision,
                primary_material,
                bounding_radius,
            }
        },
    )
}

/// Resolves a Daedalus item template name (e.g. `ITMI_GOLD`) and instantiates it in `Gothic`.
pub(super) fn resolve_item_instance(vm: &mut DaedalusVm, symbol_name: &str) -> Option<InstanceId> {
    let sym_id = vm.script().find_symbol(symbol_name)?;
    let mut null = NullDispatcher;
    vm.instantiate_by_id(sym_id, &mut null).ok()
}

/// Spawns a persistent world item entity with its real `.MRM`/`.3DS` visual attached.
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_world_item(
    mat_ctx: &mut MaterialLoaderCtx<'_, '_, '_>,
    meshes: &mut Assets<Mesh>,
    visual_cache: &mut HashMap<String, CachedVobVisual>,
    vm: &DaedalusVm,
    instance: InstanceId,
    mut transform: Transform,
    count: u32,
    version: GameVersion,
    collision_world: Option<&CollisionWorld>,
) -> Entity {
    let symbol_name = vm
        .instance_symbol(instance)
        .and_then(|symbol| vm.script().symbol(symbol))
        .map(|symbol| symbol.name.clone());
    let name = vm
        .get_member_string(instance, "name", 0)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            vm.get_member_string(instance, "description", 0)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            vm.get_member_string(instance, "nameID", 0)
                .filter(|s| !s.is_empty())
        })
        .or(symbol_name.as_deref())
        .unwrap_or("Item")
        .to_string();
    let visual = vm
        .get_member_string(instance, "visual", 0)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            vm.get_member_string(instance, "visual_change", 0)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("")
        .to_string();
    let visual_change = vm
        .get_member_string(instance, "visual_change", 0)
        .unwrap_or("")
        .to_string();
    let item_type = vm.get_member_int(instance, "type", 0).unwrap_or(0);
    let mainflag = vm.get_member_int(instance, "mainflag", 0).unwrap_or(0);
    let flags = vm.get_member_int(instance, "flags", 0).unwrap_or(0);

    if let Some(collision_world) = collision_world
        && let Some(hit) = collision_world.raycast(
            transform.translation + Vec3::Y * 0.6,
            Vec3::NEG_Y,
            3.0,
            CollisionMask::LANDSCAPE,
        )
    {
        transform.translation.y = hit.point.y;
    }

    let entity = mat_ctx
        .commands
        .spawn((
            WorldScoped,
            Persistent,
            WorldItem {
                stack_count: count.max(1),
            },
            WorldItemMetadata {
                visual: visual.clone(),
                visual_change,
                item_type,
                mainflag,
                flags,
            },
            DaedalusRef::from(instance),
            WorldObject {
                name,
                flags: ObjectFlags::SHOW_VISUAL,
            },
            transform,
            PrevTransform(transform),
            LogicalTransform(transform),
            Visibility::default(),
        ))
        .id();

    if !visual.is_empty() {
        let key = visual.to_ascii_uppercase();
        if !visual_cache.contains_key(key.as_str()) {
            let vfs = mat_ctx.vfs;
            let loaded = load_cached_vob_visual(vfs, &key, version, meshes, mat_ctx);
            visual_cache.insert(key.clone(), loaded);
        }
        if let Some(cached) = visual_cache.get(key.as_str()) {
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
    entity
}

pub(super) fn collect_trigger_specs(vobs: &[VobData], out: &mut Vec<TriggerVobSpec>) {
    for vob in vobs {
        if !vob.name.is_empty()
            && let Some(data) = &vob.trigger
        {
            out.push(TriggerVobSpec {
                name: vob.name.to_string(),
                behavior: trigger_behavior_from_data(vob, data),
                bounds: vob.bounds,
            });
        }
        collect_trigger_specs(&vob.children, out);
    }
}

pub(super) fn trigger_behavior_from_data(_vob: &VobData, data: &VobTriggerData) -> TriggerBehavior {
    let target = data.target.clone();
    match data.kind {
        VobTriggerKind::Basic => TriggerBehavior::Basic {
            target,
            delay_secs: data.delay_secs,
        },
        VobTriggerKind::Mover => TriggerBehavior::Mover {
            keyframe_count: data.mover_keyframes.max(1),
            speed: data.mover_speed.max(1.0),
            stay_open_secs: data.stay_open_secs,
        },
        VobTriggerKind::TriggerList => TriggerBehavior::TriggerList {
            targets: data.list_targets.clone(),
        },
        VobTriggerKind::CodeMaster => TriggerBehavior::CodeMaster {
            slaves: data.code_slaves.clone(),
            target,
            failure_target: data.code_failure_target.clone(),
            order_relevant: data.code_ordered,
        },
        VobTriggerKind::Script => TriggerBehavior::Script {
            function_name: data
                .script_function
                .clone()
                .unwrap_or_else(|| target.clone()),
        },
        VobTriggerKind::TouchDamage => TriggerBehavior::TouchDamage {
            damage: data.touch_damage,
            repeat_delay_secs: data.repeat_delay_secs,
        },
        VobTriggerKind::WorldStart => TriggerBehavior::WorldStart { target },
        VobTriggerKind::MessageFilter => TriggerBehavior::MessageFilter { target },
        VobTriggerKind::ChangeLevel => {
            let (level_name, start_vob) = data.change_level.clone().unwrap_or_default();
            TriggerBehavior::ChangeLevel {
                level_name,
                start_vob,
            }
        }
        VobTriggerKind::Earthquake => {
            let (radius, duration_secs) = data.earthquake.unwrap_or((15.0, 2.0));
            TriggerBehavior::Earthquake {
                radius,
                duration_secs,
            }
        }
        VobTriggerKind::Untouch => TriggerBehavior::Untouch { target },
        VobTriggerKind::MoverController => TriggerBehavior::MoverController { target },
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_vobs_recursive(
    vobs: &[VobData],
    version: GameVersion,
    mat_ctx: &mut MaterialLoaderCtx<'_, '_, '_>,
    meshes: &mut Assets<Mesh>,
    collision_world: &mut CollisionWorld,
    static_collision: &mut CollisionMeshData,
    visual_cache: &mut HashMap<String, CachedVobVisual>,
    spawn_static_metadata: bool,
    mobs: &mut Vec<MobVobSpec>,
    gameplay: &GameplayConfig,
) {
    for vob in vobs {
        if let Some(light) = vob.light
            && light.range_meters > 0.1
            && !light.is_static
        {
            let point_light = PointLight {
                color: Color::srgba_u8(light.color[0], light.color[1], light.color[2], 255),
                intensity: light.range_meters * 450.0,
                range: light.range_meters,
                shadow_maps_enabled: false,
                ..default()
            };
            let flicker = is_warm_light_color(light.color)
                .then(|| FlickeringLight::from_light(&point_light, vob.transform.translation));
            let mut spawned = mat_ctx
                .commands
                .spawn((WorldScoped, point_light, vob.transform));
            if let Some(flicker) = flicker {
                spawned.insert(flicker);
            }
        }

        let is_ladder_vob = vob
            .class_name
            .split(':')
            .next()
            .is_some_and(|class| class.eq_ignore_ascii_case("oCMobLadder"));
        let mut mobsi_metadata = None;
        if spawn_static_metadata {
            if !vob.name.is_empty()
                && let Some(trigger) = &vob.trigger
            {
                spawn_trigger_vob_metadata(mat_ctx.commands, vob, trigger);
            }
            if let Some(mobsi) = &vob.mobsi
                && mobsi.interactive
            {
                let entity = spawn_mobsi_vob_metadata(mat_ctx.commands, vob, mobsi, gameplay);
                mobsi_metadata = Some(entity);
                mobs.push(MobVobSpec {
                    entity,
                    transform: vob.transform,
                    contents: mobsi.contents.clone(),
                });
            }
        }
        if let Some(zone) = &vob.zone {
            spawn_zone_vob_metadata(mat_ctx.commands, vob, zone);
        }

        if vob.flags.contains(ObjectFlags::SHOW_VISUAL) && !vob.visual.is_empty() {
            let key = vob.visual.to_ascii_uppercase();
            if !visual_cache.contains_key(key.as_str()) {
                let vfs = mat_ctx.vfs;
                let loaded = load_cached_vob_visual(vfs, &key, version, meshes, mat_ctx);
                visual_cache.insert(key.to_string(), loaded);
            }

            if let Some(cached) = visual_cache.get(key.as_str()) {
                let mut first_entity = None;
                let radius = cached.bounding_radius;
                let (vis_start, vis_end, shadow_distance) = if radius > 0.0 && radius < 0.8 {
                    (55.0, 70.0, Some(0.0f32))
                } else if radius > 0.0 && radius < 3.0 {
                    (110.0, 135.0, Some(60.0))
                } else {
                    (240.0, 270.0, None)
                };
                for part in &cached.parts {
                    let material = mat_ctx.with_depth_bias(&part.material, vob.z_bias as f32);
                    let mut spawned = spawn_cached_part(
                        mat_ctx.commands,
                        part.mesh.clone(),
                        &material,
                        vob.transform.mul_transform(part.transform),
                    );
                    spawned.insert((
                        WorldScoped,
                        VisibilityRange {
                            start_margin: 0.0..0.0,
                            end_margin: vis_start..vis_end,
                            use_aabb: false,
                        },
                    ));
                    if let Some(max_distance) = shadow_distance {
                        if max_distance <= 0.0 {
                            spawned.insert(bevy::light::NotShadowCaster);
                        } else {
                            spawned.insert(DistanceShadowCull { max_distance });
                        }
                    }
                    if first_entity.is_none() {
                        first_entity = Some(spawned.id());
                    }
                }

                if let (Some(metadata), Some(collider)) = (mobsi_metadata, first_entity) {
                    mat_ctx
                        .commands
                        .entity(metadata)
                        .insert(MobsiCollider(collider));
                }

                // `COLLIDE_STATIC` VOBs merge into the static landscape collision mesh;
                // `COLLIDE_DYNAMIC` VOBs stay in the dynamic actor BVH. Ladder VOB meshes
                // must never collide because the actor is already attached to the ladder.
                if !is_ladder_vob
                    && vob.flags.contains(ObjectFlags::COLLIDE_DYNAMIC)
                    && let Some(entity) = first_entity
                    && !cached.collision.landscape_indices.is_empty()
                {
                    collision_world.upsert_dynamic_trimesh(
                        entity,
                        vob.transform.translation,
                        vob.transform.rotation,
                        cached.collision.landscape_vertices.clone(),
                        cached.collision.landscape_indices.clone(),
                        cached.primary_material,
                    );
                } else if !is_ladder_vob
                    && vob.flags.contains(ObjectFlags::COLLIDE_STATIC)
                    && !cached.collision.landscape_indices.is_empty()
                {
                    append_world_collision(static_collision, &cached.collision, vob.transform);
                }
            }
        }

        spawn_vobs_recursive(
            &vob.children,
            version,
            mat_ctx,
            meshes,
            collision_world,
            static_collision,
            visual_cache,
            spawn_static_metadata,
            mobs,
            gameplay,
        );
    }
}

fn append_world_collision(
    dest: &mut CollisionMeshData,
    src: &CollisionMeshData,
    transform: Transform,
) {
    let base = dest.landscape_vertices.len() as u32;
    dest.landscape_vertices.extend(
        src.landscape_vertices
            .iter()
            .map(|&vertex| transform.transform_point(vertex)),
    );
    dest.landscape_indices.extend(
        src.landscape_indices
            .iter()
            .map(|tri| [base + tri[0], base + tri[1], base + tri[2]]),
    );
    dest.landscape_meta.extend_from_slice(&src.landscape_meta);
}

pub(super) fn apply_sky_controller(
    atmosphere: &mut AtmosphereState,
    sky: Option<&SkyControllerData>,
) {
    let Some(sky) = sky else {
        return;
    };
    let weight = sky.rain_weight.clamp(0.0, 1.0);
    if sky.is_raining || weight > 0.65 {
        atmosphere.weather = ferrum_render::WeatherKind::Storm;
        atmosphere.weather_intensity = weight.max(0.7);
    } else if weight > 0.2 {
        atmosphere.weather = ferrum_render::WeatherKind::Rain;
        atmosphere.weather_intensity = weight;
    }
}

pub(super) fn spawn_trigger_vob_metadata(
    commands: &mut Commands,
    vob: &VobData,
    data: &VobTriggerData,
) {
    let behavior = trigger_behavior_from_data(vob, data);
    let entity = commands
        .spawn((
            WorldScoped,
            Persistent,
            WorldObject {
                name: vob.name.to_string(),
                flags: vob.flags,
            },
            vob.transform,
            behavior,
            TriggerState {
                enabled: data.start_enabled,
                ..TriggerState::default()
            },
            MoverState::default(),
        ))
        .id();
    if vob.bounds.max.x > vob.bounds.min.x
        && vob.bounds.max.y > vob.bounds.min.y
        && vob.bounds.max.z > vob.bounds.min.z
    {
        commands
            .entity(entity)
            .insert(TriggerVolume { bounds: vob.bounds });
    }
}

/// Maps a `.ZEN` interactive `oCMob*` VOB to its Mobsi scheme prefix, preserving
/// the authored chest size (`CHESTBIG` / `CHESTSMALL`) from the visual archetype.
pub(super) fn mobsi_scheme(vob: &VobData, config: &GameplayConfig) -> CompactString {
    let base_class = vob.class_name.split(':').next().unwrap_or("");
    if base_class == "oCMobContainer" {
        let visual = vob
            .visual
            .rsplit('/')
            .next()
            .unwrap_or(vob.visual.as_str())
            .split('.')
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        let big = config.mobsi_chest_big.to_ascii_uppercase();
        let chosen = if !big.is_empty() && visual.contains(&big) {
            config.mobsi_chest_big.as_str()
        } else {
            config.mobsi_chest_small.as_str()
        };
        return CompactString::from(chosen);
    }
    config
        .mobsi_schemes
        .get(base_class)
        .map_or_else(|| CompactString::from(base_class), CompactString::from)
}

/// Computes the world-space vertical extent of a Mobsi VOB, falling back to a 3 m default when
/// `.ZEN` bounds are degenerate or missing.
fn mobsi_vertical_bounds(vob: &VobData) -> (f32, f32) {
    // `vob.bounds` is decoded from `bbox3DWS` and already world-space in meters.
    let base_y = vob.transform.translation.y;
    let bottom_y = vob.bounds.min.y;
    let top_y = vob.bounds.max.y;
    if top_y <= bottom_y + 0.1 {
        (base_y, base_y + 3.0)
    } else {
        (bottom_y, top_y)
    }
}

pub(super) fn spawn_mobsi_vob_metadata(
    commands: &mut Commands,
    vob: &VobData,
    data: &VobMobsiData,
    config: &GameplayConfig,
) -> Entity {
    let scheme = mobsi_scheme(vob, config);
    let is_chest = scheme.starts_with("CHEST");
    let (facing_yaw, _, _) = vob.transform.rotation.to_euler(EulerRot::YXZ);
    let (bottom_y, top_y) = mobsi_vertical_bounds(vob);
    let bounds = MobsiBounds {
        bottom_y,
        top_y,
        anchor_pos: vob.transform.translation,
        facing_yaw,
    };
    let mut entity = commands.spawn((
        WorldScoped,
        Persistent,
        WorldObject {
            name: vob.name.to_string(),
            flags: vob.flags,
        },
        vob.transform,
        InteractiveObject {
            scheme: scheme.to_string(),
            focus_name: data.focus_name.to_string(),
            state_count: data.state_count.max(1),
            state: 0,
            trigger_target: data.trigger_target.to_string(),
            use_with_item: data.use_with_item.to_string(),
        },
        Lockable {
            locked: data.locked,
            key_instance: data.key_instance.to_string(),
            pick_sequence: data.pick_sequence.to_string(),
        },
        bounds,
    ));
    if is_chest {
        entity.insert(Container);
    }
    entity.id()
}

pub(super) fn spawn_zone_vob_metadata(
    commands: &mut Commands,
    vob: &VobData,
    data: &ferrum_assets::VobZoneData,
) {
    match data.kind {
        VobZoneKind::Music | VobZoneKind::MusicDefault => {
            if !data.enabled {
                return;
            }
            commands.spawn((
                WorldScoped,
                AudioZone {
                    bounds: vob.bounds,
                    priority: data.priority,
                    theme_prefix: vob.name.to_string().into(),
                    is_default: data.kind == VobZoneKind::MusicDefault,
                },
                WorldObject {
                    name: vob.name.to_string(),
                    flags: vob.flags,
                },
                vob.transform,
            ));
        }
        VobZoneKind::Fog | VobZoneKind::FogDefault => {
            let center = data.fog_range_center.max(0.0);
            let inner_percent = data.fog_inner_range_percent.abs();
            let inner = if inner_percent > 1.0 {
                center * (1.0 - inner_percent / 100.0).max(0.0)
            } else {
                center * (1.0 - inner_percent).max(0.0)
            };
            let outer = if center > 0.1 { center } else { 60.0 };
            commands.spawn((
                WorldScoped,
                FogZone {
                    bounds: vob.bounds,
                    inner_range: inner,
                    outer_range: outer.max(inner + 4.0),
                    color: data.fog_color,
                    fade_out_sky: data.fade_out_sky,
                    override_color: data.override_color,
                },
                WorldObject {
                    name: vob.name.to_string(),
                    flags: vob.flags,
                },
                vob.transform,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn ladder_vob(y: f32, top: f32) -> VobData {
        VobData {
            class_name: "oCMobLadder".into(),
            name: "LADDER".into(),
            visual: "LADDER_01.3DS".into(),
            transform: Transform::from_xyz(0.0, y, 0.0),
            bounds: WorldAabb {
                min: Vec3::new(-1.0, y, -1.0),
                max: Vec3::new(1.0, top, 1.0),
            },
            flags: ObjectFlags::default(),
            z_bias: 0,
            light: None,
            trigger: None,
            mobsi: None,
            zone: None,
            item_instance: None,
            children: Vec::new(),
        }
    }

    #[test]
    fn mobsi_vertical_bounds_do_not_double_add_world_y() {
        let vob = ladder_vob(25.0, 29.0);
        assert_eq!(mobsi_vertical_bounds(&vob), (25.0, 29.0));
    }

    #[test]
    fn mobsi_vertical_bounds_fall_back_when_bounds_are_degenerate() {
        let mut vob = ladder_vob(7.5, 7.5);
        vob.bounds.max.y = 7.5;
        assert_eq!(mobsi_vertical_bounds(&vob), (7.5, 10.5));
    }
}
