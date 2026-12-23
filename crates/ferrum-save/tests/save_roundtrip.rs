#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_ecs::prelude::{Component, Entity, World};
use bevy_ecs::relationship::RelationshipTarget;
use bevy_transform::components::Transform;
use ferrum_core::{
    EquipSlot, Equipment, EquippedBy, GameVersion, Inventory, InventoryOf, LogicalTransform,
    Persistent, WorldItem, WorldObject,
};
use ferrum_save::{
    FSAV_MAGIC, FSAV_SCHEMA_VERSION, SaveArchive, SaveMetadata, SavePlugin, THUMBNAIL_HEIGHT,
    THUMBNAIL_WIDTH, VisitedWorldCache, capture_world_for_travel, decode_save_archive,
    deserialize_world_snapshot, downsample_rgba_to_thumbnail, encode_save_archive, read_save_file,
    restore_cached_world, restore_persistent_world, snapshot_persistent_world,
    snapshot_world_bytes, write_save_file,
};
use ferrum_scripting::DaedalusRef;
use ferrum_testkit::{DatBuilder, TestApp};
use ferrum_vm::{
    DaedalusVm, DataType, ExecutionMode, Instruction, NullDispatcher, SymbolValue, parse_dat,
};
use ferrum_world::{
    Container, InteractiveObject, Lockable, MobsiCollider, MobsiId, MoverState, TriggerState,
};

#[derive(Component)]
struct TransientMarker;

fn build_vm() -> DaedalusVm {
    let mut b = DatBuilder::new();
    let cls = b.add_class("C_NPC");
    let _m_id = b.add_member(cls, "id", DataType::Int, 1);
    let _m_name = b.add_member(cls, "name", DataType::String, 1);
    let _ = b.add_instance_var("SELF", cls);
    let _ = b.add_int("SCORE", vec![0], false);
    let _ = b.add_string("TITLE", vec![String::new()], false);
    let _ = b.add_instance_def("VLK_100_TEST", cls, &[Instruction::Rsr]);
    let mut vm = DaedalusVm::new(parse_dat(&b.build()).unwrap(), ExecutionMode::Lenient);
    let mut disp = NullDispatcher;
    let inst = vm.instantiate("VLK_100_TEST", &mut disp).unwrap();
    assert!(vm.set_global_int("SCORE", 0, 777));
    assert!(vm.set_member_int(inst, "id", 0, 100));
    vm
}

#[test]
fn vm_snapshot_preserves_hero_and_self_global_instances() {
    let mut b = DatBuilder::new();
    let cls = b.add_class("C_NPC");
    let _ = b.add_instance_var("HERO", cls);
    let _ = b.add_instance_var("SELF", cls);
    let _ = b.add_instance_var("OTHER", cls);
    let _ = b.add_instance_def("VLK_100_TEST", cls, &[Instruction::Rsr]);
    let mut vm = DaedalusVm::new(parse_dat(&b.build()).unwrap(), ExecutionMode::Lenient);
    let mut disp = NullDispatcher;
    let inst = vm.instantiate("VLK_100_TEST", &mut disp).unwrap();
    assert!(vm.set_global_instance("HERO", Some(inst)));
    assert!(vm.set_global_instance("SELF", Some(inst)));

    let snapshot = vm.snapshot();
    let mut fresh = DaedalusVm::new(vm.script().clone(), ExecutionMode::Lenient);
    fresh.restore(&snapshot).unwrap();
    assert_eq!(fresh.get_global_instance("HERO"), Some(inst));
    assert_eq!(fresh.get_global_instance("SELF"), Some(inst));
    assert_eq!(fresh.get_global_instance("OTHER"), None);
}

#[test]
fn save_archive_roundtrip_preserves_metadata_vm_luau_thumbnail_and_worlds() {
    let vm = build_vm();
    let vm_snapshot = vm.snapshot();
    assert!(vm_snapshot.mutable_globals.iter().any(|(id, value)| {
        vm.script().symbol(*id).map(|s| s.name.as_str()) == Some("SCORE")
            && matches!(value, SymbolValue::Ints(v) if v.first() == Some(&777))
    }));

    let mut worlds = std::collections::HashMap::new();
    worlds.insert("WORLD.ZEN".into(), b"world-1".to_vec());
    worlds.insert("OLDMINE.ZEN".into(), b"world-2".to_vec());
    let archive = SaveArchive {
        metadata: SaveMetadata {
            title: "Colony Pilgrim".into(),
            world_name: "WORLD.ZEN".into(),
            game_version: GameVersion::Gothic1,
            in_game_day: 3,
            in_game_hour: 12,
            in_game_minute: 34,
            play_time_secs: 9_000,
            seconds_of_day: 45_240.0,
            time_scale: 14.4,
            saved_at_unix_secs: 1_700_000_000,
            hero_position: [1.5, 2.0, -3.5],
            hero_yaw: 0.75,
        },
        thumbnail_rgba: vec![17, 34, 51, 255, 68, 85, 102, 255],
        vm_snapshot,
        luau_state: br"return { quests = { 'Q1' }, day = 3 }".to_vec(),
        worlds,
    };

    let encoded = encode_save_archive(&archive).unwrap();
    assert_eq!(&encoded[..4], FSAV_MAGIC);
    assert_eq!(
        u32::from_le_bytes(encoded[4..8].try_into().unwrap()),
        FSAV_SCHEMA_VERSION
    );
    assert!(
        encoded.len() < 4096,
        "small archive should compress tightly"
    );

    let decoded = decode_save_archive(&encoded).unwrap();
    assert_eq!(decoded.metadata.title, "Colony Pilgrim");
    assert_eq!(decoded.metadata.world_name, "WORLD.ZEN");
    assert_eq!(decoded.metadata.game_version, GameVersion::Gothic1);
    assert_eq!(decoded.metadata.in_game_day, 3);
    assert_eq!(decoded.metadata.in_game_hour, 12);
    assert_eq!(decoded.metadata.in_game_minute, 34);
    assert_eq!(decoded.metadata.play_time_secs, 9_000);
    assert!((decoded.metadata.seconds_of_day - 45_240.0).abs() < 1e-4);
    assert_eq!(decoded.metadata.hero_position, [1.5, 2.0, -3.5]);
    assert_eq!(decoded.metadata.hero_yaw, 0.75);
    assert_eq!(decoded.thumbnail_rgba, archive.thumbnail_rgba);
    assert_eq!(decoded.luau_state, archive.luau_state);
    assert_eq!(decoded.worlds, archive.worlds);

    // Restoring the decoded VM snapshot recreates the same mutable globals and instances.
    let mut fresh = DaedalusVm::new(vm.script().clone(), ExecutionMode::Lenient);
    fresh.restore(&decoded.vm_snapshot).unwrap();
    assert_eq!(fresh.get_global_int("SCORE", 0), Some(777));
    let original_live = vm.arena().live_ids().next().expect("original instance");
    let restored_live = fresh.arena().live_ids().next().expect("restored instance");
    let restored_inst = fresh.arena().get(restored_live).unwrap();
    let original_inst = vm.arena().get(original_live).unwrap();
    assert_eq!(restored_inst.symbol, original_inst.symbol);
    assert_eq!(restored_inst.ints, original_inst.ints);
    assert_eq!(
        fresh.get_global_instance("VLK_100_TEST"),
        vm.get_global_instance("VLK_100_TEST"),
        "instance globals must survive VM snapshot restore"
    );
}

#[test]
fn persistent_world_snapshot_roundtrip_preserves_relationships_and_components() {
    let mut app = TestApp::headless();
    app.app.add_plugins(SavePlugin);
    app.app.init_resource::<VisitedWorldCache>();

    let world = app.app.world_mut();
    let owner = world
        .spawn((
            Persistent,
            Transform::from_xyz(10.0, 2.0, -4.0),
            WorldObject {
                name: "HERO".into(),
                ..WorldObject::default()
            },
            DaedalusRef {
                index: 7,
                generation: 2,
            },
        ))
        .id();
    let _carried = world
        .spawn((
            Persistent,
            Transform::from_xyz(10.5, 2.0, -4.0),
            WorldObject {
                name: "ITMI_GOLD".into(),
                ..WorldObject::default()
            },
            WorldItem { stack_count: 42 },
            InventoryOf(owner),
        ))
        .id();
    let _equipped = world
        .spawn((
            Persistent,
            Transform::from_xyz(10.0, 2.2, -4.0),
            WorldObject {
                name: "ITMW_SWORD".into(),
                ..WorldObject::default()
            },
            EquippedBy {
                wearer: owner,
                slot: EquipSlot::MeleeWeapon,
            },
        ))
        .id();
    let chest = world
        .spawn((
            Persistent,
            Transform::from_xyz(12.0, 0.0, -1.0),
            WorldObject {
                name: "CHEST_01".into(),
                flags: ferrum_core::ObjectFlags::SHOW_VISUAL
                    | ferrum_core::ObjectFlags::COLLIDE_DYNAMIC,
            },
            InteractiveObject {
                scheme: "CHEST".into(),
                focus_name: String::new(),
                state_count: 4,
                state: 2,
                trigger_target: "CHEST_01_TRIG".into(),
                use_with_item: "ITKEY_CHEST".into(),
            },
            Lockable {
                locked: true,
                key_instance: "ITKEY_CHEST".into(),
                pick_sequence: "LRRL".into(),
            },
            Container,
            MobsiId(77),
            bevy_camera::visibility::Visibility::Hidden,
        ))
        .id();
    world.entity_mut(chest).insert(MobsiCollider(chest));
    let _trigger = world
        .spawn((
            Persistent,
            Transform::IDENTITY,
            WorldObject {
                name: "TRIGGER_01".into(),
                ..WorldObject::default()
            },
            TriggerState {
                active: true,
                fire_count: 3,
                cooldown_remaining: 0.5,
                enabled: true,
                code_slaves: vec![true, false],
                code_count: 2,
            },
            MoverState {
                current_keyframe: 2,
                progress: 0.75,
                open: true,
                stay_remaining: 1.25,
            },
        ))
        .id();
    let _transient = world.spawn((Transform::IDENTITY, TransientMarker)).id();

    let snapshot = snapshot_persistent_world(world).unwrap();
    assert_eq!(
        snapshot.entities.len(),
        5,
        "transient entity must be excluded"
    );
    let bytes = snapshot_world_bytes(world).unwrap();

    // Restore into a fresh world of the same shape.
    let mut target = TestApp::headless();
    target.app.add_plugins(SavePlugin);
    let decoded = deserialize_world_snapshot(target.app.world(), &bytes).unwrap();
    restore_persistent_world(target.app.world_mut(), &decoded).unwrap();

    let find_named = |world: &World, name: &str| -> Entity {
        world
            .iter_entities()
            .find(|e| e.get::<WorldObject>().is_some_and(|obj| obj.name == name))
            .map(|e| e.id())
            .unwrap()
    };
    let world = target.app.world_mut();
    assert_eq!(
        world
            .iter_entities()
            .filter(bevy_ecs::world::EntityRef::contains::<Persistent>)
            .count(),
        5
    );
    let restored_owner = find_named(world, "HERO");
    let restored_carried = find_named(world, "ITMI_GOLD");
    let restored_equipped = find_named(world, "ITMW_SWORD");
    let restored_chest = find_named(world, "CHEST_01");
    let restored_trigger = find_named(world, "TRIGGER_01");
    for restored in [
        restored_owner,
        restored_carried,
        restored_equipped,
        restored_chest,
    ] {
        assert!(world.entities().contains(restored));
    }

    let owner_ref = world.entity(restored_owner);
    assert_eq!(
        owner_ref.get::<Transform>().unwrap().translation.to_array(),
        [10.0, 2.0, -4.0]
    );
    assert_eq!(
        owner_ref.get::<DaedalusRef>(),
        Some(&DaedalusRef {
            index: 7,
            generation: 2
        })
    );

    let carried_ref = world.entity(restored_carried);
    assert_eq!(carried_ref.get::<WorldItem>().unwrap().stack_count, 42);
    assert_eq!(
        carried_ref.get::<InventoryOf>().unwrap().0,
        restored_owner,
        "InventoryOf must be remapped to the restored owner entity"
    );
    assert!(
        owner_ref
            .get::<Inventory>()
            .unwrap()
            .iter()
            .any(|e| e == restored_carried)
    );

    let equipped_ref = world.entity(restored_equipped);
    assert_eq!(
        equipped_ref.get::<EquippedBy>().unwrap().wearer,
        restored_owner
    );
    assert_eq!(
        equipped_ref.get::<EquippedBy>().unwrap().slot,
        EquipSlot::MeleeWeapon
    );
    assert!(
        owner_ref
            .get::<Equipment>()
            .unwrap()
            .iter()
            .any(|e| e == restored_equipped)
    );

    let chest_ref = world.entity(restored_chest);
    assert_eq!(
        chest_ref.get::<WorldObject>().unwrap().flags,
        ferrum_core::ObjectFlags::SHOW_VISUAL | ferrum_core::ObjectFlags::COLLIDE_DYNAMIC
    );
    let io = chest_ref.get::<InteractiveObject>().unwrap();
    assert_eq!(io.scheme, "CHEST");
    assert!(chest_ref.contains::<Container>());
    assert_eq!(chest_ref.get::<MobsiId>(), Some(&MobsiId(77)));
    assert_eq!(
        chest_ref.get::<MobsiCollider>(),
        Some(&MobsiCollider(restored_chest))
    );
    assert_eq!(
        *chest_ref
            .get::<bevy_camera::visibility::Visibility>()
            .unwrap(),
        bevy_camera::visibility::Visibility::Hidden
    );
    assert_eq!(io.state_count, 4);
    assert_eq!(io.state, 2);
    assert_eq!(io.trigger_target, "CHEST_01_TRIG");
    assert_eq!(io.use_with_item, "ITKEY_CHEST");
    let lock = chest_ref.get::<Lockable>().unwrap();
    assert!(lock.locked);
    assert_eq!(lock.key_instance, "ITKEY_CHEST");
    assert_eq!(lock.pick_sequence, "LRRL");

    let trig_ref = world.entity(restored_trigger);
    let state = trig_ref.get::<TriggerState>().unwrap();
    assert!(state.active);
    assert_eq!(state.fire_count, 3);
    assert_eq!(state.cooldown_remaining, 0.5);
    assert_eq!(state.code_slaves, vec![true, false]);
    let mover = trig_ref.get::<MoverState>().unwrap();
    assert_eq!(mover.current_keyframe, 2);
    assert_eq!(mover.progress, 0.75);
    assert!(mover.open);
}

#[test]
fn save_archive_rejects_bad_magic_schema_and_truncated_payloads() {
    assert!(matches!(
        decode_save_archive(b"NOPE"),
        Err(ferrum_save::SaveError::InvalidMagic)
    ));
    let mut bad_schema = Vec::from(*FSAV_MAGIC);
    bad_schema.extend_from_slice(&99u32.to_le_bytes());
    bad_schema.extend_from_slice(&0u32.to_le_bytes());
    assert!(matches!(
        decode_save_archive(&bad_schema),
        Err(ferrum_save::SaveError::UnsupportedSchema { found: 99, .. })
    ));

    let archive = SaveArchive::default();
    let encoded = encode_save_archive(&archive).unwrap();
    assert!(decode_save_archive(&encoded[..encoded.len() - 1]).is_err());
}

#[test]
fn save_file_write_and_read_roundtrip() {
    let temp = ferrum_testkit::TempDirGuard::new("save-test");
    let path = temp.path().join("save_001.fsav");
    let archive = SaveArchive {
        metadata: SaveMetadata {
            title: "Test Save".into(),
            world_name: "WORLD.ZEN".into(),
            ..SaveMetadata::default()
        },
        thumbnail_rgba: vec![1, 2, 3, 4],
        ..SaveArchive::default()
    };
    write_save_file(&path, &archive).unwrap();
    assert!(path.is_file());
    let read = read_save_file(&path).unwrap();
    assert_eq!(read.metadata.title, "Test Save");
    assert_eq!(read.thumbnail_rgba, vec![1, 2, 3, 4]);
}

#[test]
fn save_metadata_and_thumbnail_work_for_gothic1_and_gothic2() {
    for version in [GameVersion::Gothic1, GameVersion::Gothic2] {
        let archive = SaveArchive {
            metadata: SaveMetadata {
                title: format!("{version:?} save"),
                world_name: "WORLD.ZEN".into(),
                game_version: version,
                ..SaveMetadata::default()
            },
            thumbnail_rgba: {
                let mut pixels = Vec::with_capacity(4 * 64 * 36);
                for _ in 0..64 * 36 {
                    pixels.extend_from_slice(&[200, 210, 220, 255]);
                }
                downsample_rgba_to_thumbnail(&pixels, 64, 36)
            },
            ..SaveArchive::default()
        };
        assert_eq!(
            archive.thumbnail_rgba.len() as u32,
            THUMBNAIL_WIDTH * THUMBNAIL_HEIGHT * 4
        );
        let bytes = encode_save_archive(&archive).unwrap();
        let decoded = decode_save_archive(&bytes).unwrap();
        assert_eq!(decoded.metadata.game_version, version);
        assert_eq!(decoded.metadata.title, archive.metadata.title);
        assert_eq!(decoded.thumbnail_rgba.len(), archive.thumbnail_rgba.len());
        assert!(
            decoded
                .thumbnail_rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[3] == 255)
        );
    }
}

#[test]
fn visited_world_cache_stores_retrieves_and_removes_snapshots() {
    let mut cache = VisitedWorldCache::default();
    assert!(cache.is_empty());
    cache.store("WORLD.ZEN".into(), vec![1, 2, 3]);
    cache.store("OLDMINE.ZEN".into(), vec![4]);
    assert_eq!(cache.len(), 2);
    assert!(cache.contains("WORLD.ZEN"));
    assert_eq!(cache.get("WORLD.ZEN"), Some(&[1, 2, 3][..]));
    assert_eq!(cache.remove("WORLD.ZEN"), Some(vec![1, 2, 3]));
    assert!(!cache.contains("WORLD.ZEN"));
    cache.clear();
    assert!(cache.is_empty());
}

#[test]
fn snapshot_ignores_entities_without_persistent_marker() {
    let mut app = TestApp::headless();
    app.app.add_plugins(SavePlugin);
    let world = app.app.world_mut();
    world.spawn((Transform::IDENTITY, Persistent));
    world.spawn(Transform::IDENTITY);
    let with_persistent = world
        .iter_entities()
        .filter(bevy_ecs::world::EntityRef::contains::<Persistent>)
        .count();
    assert_eq!(with_persistent, 1);
    let snapshot = snapshot_persistent_world(world).unwrap();
    assert_eq!(snapshot.entities.len(), 1);
}

fn despawn_persistent_except(world: &mut World, keep: Entity) {
    let victims: Vec<Entity> = world
        .iter_entities()
        .filter(|e| {
            let carried = e.get::<InventoryOf>().is_some_and(|rel| rel.0 == keep);
            let equipped = e.get::<EquippedBy>().is_some_and(|rel| rel.wearer == keep);
            e.contains::<Persistent>() && e.id() != keep && !carried && !equipped
        })
        .map(|e| e.id())
        .collect();
    for entity in victims {
        world.despawn(entity);
    }
}

fn find_named_entity(world: &World, name: &str) -> Option<Entity> {
    world
        .iter_entities()
        .find(|e| e.get::<WorldObject>().is_some_and(|obj| obj.name == name))
        .map(|e| e.id())
}

#[test]
fn multi_world_travel_preserves_visited_world_deltas_and_transfers_hero() {
    let mut app = TestApp::headless();
    app.app.add_plugins(SavePlugin);
    let mut cache = VisitedWorldCache::default();
    let world = app.app.world_mut();

    let hero_spawn = Transform::from_xyz(1.0, 0.0, 2.0);
    let hero = world
        .spawn((
            Persistent,
            hero_spawn,
            LogicalTransform(hero_spawn),
            WorldObject {
                name: "HERO".into(),
                ..WorldObject::default()
            },
        ))
        .id();
    let owner = world
        .spawn((
            Persistent,
            Transform::from_xyz(3.0, 1.0, -2.0),
            WorldObject {
                name: "OLD_CAMP_TRADER".into(),
                ..WorldObject::default()
            },
        ))
        .id();
    let carried = world
        .spawn((
            Persistent,
            Transform::from_xyz(3.5, 1.0, -2.0),
            WorldObject {
                name: "ITMI_OLD_CAMP_KEY".into(),
                ..WorldObject::default()
            },
            InventoryOf(owner),
        ))
        .id();
    let hero_carried = world
        .spawn((
            Persistent,
            Transform::from_xyz(1.2, 0.0, 2.0),
            WorldObject {
                name: "ITMI_HERO_SCROLL".into(),
                ..WorldObject::default()
            },
            InventoryOf(hero),
        ))
        .id();
    let hero_equipped = world
        .spawn((
            Persistent,
            Transform::from_xyz(1.2, 0.2, 2.0),
            WorldObject {
                name: "ITMW_HERO_SWORD".into(),
                ..WorldObject::default()
            },
            EquippedBy {
                wearer: hero,
                slot: EquipSlot::MeleeWeapon,
            },
        ))
        .id();
    world.spawn((
        Persistent,
        Transform::from_xyz(4.0, 0.5, -1.0),
        WorldObject {
            name: "CHEST_OLD_CAMP".into(),
            ..WorldObject::default()
        },
        InteractiveObject {
            scheme: "CHEST".into(),
            focus_name: String::new(),
            state_count: 2,
            state: 1,
            trigger_target: "T".into(),
            use_with_item: String::new(),
        },
    ));

    // Leave WORLD for OLDMINE; hero is excluded and remains active.
    let saved_colony = capture_world_for_travel(world, "WORLD.ZEN", hero, &mut cache).unwrap();
    assert_ne!(saved_colony, Vec::<u8>::new());
    assert!(cache.contains("WORLD.ZEN"));
    let decoded_colony =
        deserialize_world_snapshot(world, cache.get("WORLD.ZEN").unwrap()).unwrap();
    assert!(
        decoded_colony.entities.iter().all(|e| e.entity != hero),
        "hero must not be duplicated in the departing world snapshot"
    );
    assert!(
        decoded_colony
            .entities
            .iter()
            .all(|e| e.entity != hero_carried && e.entity != hero_equipped),
        "hero inventory and equipped items must travel with the hero"
    );
    assert_eq!(
        world.entity(hero_carried).get::<InventoryOf>().unwrap().0,
        hero
    );
    assert_eq!(
        world
            .entity(hero_equipped)
            .get::<EquippedBy>()
            .unwrap()
            .wearer,
        hero
    );

    // Unload departing persistent entities and visit OLDMINE for the first time.
    despawn_persistent_except(world, hero);
    let destination = Transform::from_xyz(-20.0, 5.0, 12.0);
    let first_visit =
        restore_cached_world(world, "OLDMINE.ZEN", &cache, Some(hero), Some(destination)).unwrap();
    assert!(!first_visit.restored_from_cache);
    assert_eq!(first_visit.restored_entities, 0);
    assert_eq!(
        world
            .entity(hero)
            .get::<Transform>()
            .unwrap()
            .translation
            .to_array(),
        [-20.0, 5.0, 12.0]
    );
    assert_eq!(
        world
            .entity(hero)
            .get::<LogicalTransform>()
            .unwrap()
            .0
            .translation
            .to_array(),
        [-20.0, 5.0, 12.0]
    );

    // Spawn/modify Old Mine state, then leave it for the Colony.
    let mine_chest = world
        .spawn((
            Persistent,
            Transform::from_xyz(-18.0, 5.0, 11.0),
            WorldObject {
                name: "CHEST_OLDMINE".into(),
                ..WorldObject::default()
            },
            TriggerState {
                active: true,
                fire_count: 9,
                ..TriggerState::default()
            },
        ))
        .id();
    assert_eq!(
        mine_chest,
        find_named_entity(world, "CHEST_OLDMINE").unwrap()
    );
    capture_world_for_travel(world, "OLDMINE.ZEN", hero, &mut cache).unwrap();
    assert!(cache.contains("OLDMINE.ZEN"));
    assert_eq!(cache.len(), 2);

    // Return to Colony: cached deltas and relationships must restore identically.
    despawn_persistent_except(world, hero);
    let colony_return = Transform::from_xyz(0.0, 0.0, 0.0);
    let outcome =
        restore_cached_world(world, "WORLD.ZEN", &cache, Some(hero), Some(colony_return)).unwrap();
    assert!(outcome.restored_from_cache);
    assert!(outcome.restored_entities >= 3);
    let restored_owner = find_named_entity(world, "OLD_CAMP_TRADER").unwrap();
    let restored_key = find_named_entity(world, "ITMI_OLD_CAMP_KEY").unwrap();
    let restored_chest = find_named_entity(world, "CHEST_OLD_CAMP").unwrap();
    assert_ne!(restored_key, carried);
    assert_eq!(
        world.entity(restored_key).get::<InventoryOf>().unwrap().0,
        restored_owner
    );
    assert!(
        world
            .entity(restored_owner)
            .get::<Inventory>()
            .unwrap()
            .iter()
            .any(|e| e == restored_key)
    );
    assert_eq!(
        world
            .entity(restored_chest)
            .get::<InteractiveObject>()
            .unwrap()
            .state,
        1
    );
    assert!(
        world
            .entity(hero_carried)
            .get::<InventoryOf>()
            .is_some_and(|rel| rel.0 == hero),
        "hero inventory must survive world travel"
    );
    assert!(
        world
            .entity(hero_equipped)
            .get::<EquippedBy>()
            .is_some_and(|rel| rel.wearer == hero),
        "hero equipment must survive world travel"
    );

    // Visit Old Mine again: its modified trigger state is preserved from the cache.
    despawn_persistent_except(world, hero);
    let mine_return =
        restore_cached_world(world, "OLDMINE.ZEN", &cache, Some(hero), Some(destination)).unwrap();
    assert!(mine_return.restored_from_cache);
    let restored_mine_chest = find_named_entity(world, "CHEST_OLDMINE").unwrap();
    assert_eq!(
        world
            .entity(restored_mine_chest)
            .get::<TriggerState>()
            .unwrap()
            .fire_count,
        9
    );
}

#[test]
fn property_save_metadata_roundtrip_holds_for_sampled_inputs() {
    let mut rng = 0x1234_5678_9ABC_DEF0u64;
    for index in 0..64u32 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let day = (rng % 10_000) as u32;
        let hour = (rng % 24) as u32;
        let minute = (rng % 60) as u32;
        let seconds = ((rng >> 16) % 86_400) as f32;
        let archive = SaveArchive {
            metadata: SaveMetadata {
                title: format!("save-{index}"),
                world_name: if index % 2 == 0 {
                    "WORLD.ZEN"
                } else {
                    "OLDMINE.ZEN"
                }
                .into(),
                game_version: if index % 3 == 0 {
                    GameVersion::Gothic2
                } else {
                    GameVersion::Gothic1
                },
                in_game_day: day,
                in_game_hour: hour,
                in_game_minute: minute,
                seconds_of_day: seconds,
                play_time_secs: rng & 0xFFFF,
                hero_position: [
                    ((rng >> 40) % 1000) as f32 * 0.1,
                    ((rng >> 50) % 1000) as f32 * 0.1,
                    -(((rng >> 60) % 1000) as f32 * 0.1),
                ],
                ..SaveMetadata::default()
            },
            ..SaveArchive::default()
        };
        let encoded = encode_save_archive(&archive).unwrap();
        let decoded = decode_save_archive(&encoded).unwrap();
        assert_eq!(decoded.metadata.title, archive.metadata.title);
        assert_eq!(decoded.metadata.world_name, archive.metadata.world_name);
        assert_eq!(decoded.metadata.game_version, archive.metadata.game_version);
        assert_eq!(decoded.metadata.in_game_day, archive.metadata.in_game_day);
        assert_eq!(decoded.metadata.in_game_hour, archive.metadata.in_game_hour);
        assert_eq!(
            decoded.metadata.in_game_minute,
            archive.metadata.in_game_minute
        );
        assert_eq!(
            decoded.metadata.seconds_of_day,
            archive.metadata.seconds_of_day
        );
        assert_eq!(
            decoded.metadata.play_time_secs,
            archive.metadata.play_time_secs
        );
        for (a, b) in decoded
            .metadata
            .hero_position
            .iter()
            .zip(archive.metadata.hero_position.iter())
        {
            assert!((a - b).abs() < 1e-4);
        }
    }
}
