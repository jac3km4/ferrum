use super::{
    ActiveCameraMode, Actor, ActorIntent, AnimController, AnimTagReached, CameraMode, CombatHealth,
    CompactString, ConsoleState, DaedalusRef, Hero, HeroAnimAssets, HeroInputLatch, HeroRigState,
    InstanceId, KinematicBody, LedgeTier, LockpickActive, LogicalTransform, MaterialLoaderCtx,
    MorphAnchor, MorphController, MorphMeshTarget, MotorState, MotorTuning, Occupying, OrbitCamera,
    OverlayStack, PrevTransform, ScriptEvent, ScriptEventQueue, SfxPlayRequest, SfxTable,
    SkeletonJoints, SkinnedMesh, SpatialAudioQueue, UiViewModel, decode_man, decode_mdh,
    decode_mdm, decode_mds, decode_mmb, decode_mrm, decode_msb, gameplay_input_blocked,
    skeleton_inverse_bindposes, spawn_cached_part, submesh_to_bevy_mesh,
    submesh_to_skinned_bevy_mesh, visual_stem,
};
use bevy::prelude::*;
use ferrum_scripting::{HeroAction, HeroSpawnConfig};

#[allow(clippy::too_many_arguments)]
pub(super) fn capture_hero_input_edges(
    keys: Res<ButtonInput<KeyCode>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    ui_vm: Res<UiViewModel>,
    console: Option<Res<ConsoleState>>,
    lockpick_active: Option<Res<LockpickActive>>,
    mut latch: ResMut<HeroInputLatch>,
    mut events: ResMut<ScriptEventQueue>,
    heroes: Query<(&DaedalusRef, Option<&KinematicBody>, Option<&CombatHealth>), With<Hero>>,
) {
    let hero = heroes.single().ok();
    let actor = hero.map(|(reference, _, _)| InstanceId::from(*reference));
    if hero
        .and_then(|(_, _, health)| health)
        .is_some_and(|health| health.hp <= 0.0 || health.unconscious)
    {
        latch.jump = false;
        return;
    }
    let lockpicking = lockpick_active.as_deref().is_some_and(|state| state.0);
    if lockpicking {
        latch.jump = false;
        let action = if keys.just_pressed(KeyCode::Escape) {
            Some(HeroAction::LockpickCancel)
        } else if keys.just_pressed(KeyCode::KeyA) {
            Some(HeroAction::LockpickLeft)
        } else if keys.just_pressed(KeyCode::KeyD) {
            Some(HeroAction::LockpickRight)
        } else if keys.just_pressed(KeyCode::KeyW) {
            Some(HeroAction::LockpickUp)
        } else {
            None
        };
        if let Some(action) = action {
            events.push(ScriptEvent::InputAction { action, actor });
        }
        return;
    }
    if gameplay_input_blocked(&ui_vm, console.as_deref(), false) {
        latch.jump = false;
        return;
    }
    if keys.just_pressed(KeyCode::Space) {
        latch.jump = true;
    }
    if keys.just_pressed(KeyCode::Digit1) || keys.just_pressed(KeyCode::KeyR) {
        events.push(ScriptEvent::InputAction {
            action: HeroAction::ToggleWeapon,
            actor,
        });
    }
    if mouse_buttons.just_pressed(MouseButton::Left) || keys.just_pressed(KeyCode::KeyX) {
        events.push(ScriptEvent::InputAction {
            action: HeroAction::Attack,
            actor,
        });
    }
    let swimming = hero.is_some_and(|(_, body, _)| {
        body.is_some_and(|body| matches!(body.state, MotorState::Swimming | MotorState::Diving))
    });
    if keys.just_pressed(KeyCode::KeyF) || (!swimming && keys.just_pressed(KeyCode::KeyE)) {
        events.push(ScriptEvent::InputAction {
            action: HeroAction::Interact,
            actor,
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn drive_hero_input(
    active_camera: Res<ActiveCameraMode>,
    keys: Res<ButtonInput<KeyCode>>,
    ui_vm: Res<UiViewModel>,
    console: Option<Res<ConsoleState>>,
    lockpick_active: Option<Res<LockpickActive>>,
    mut input_latch: ResMut<HeroInputLatch>,
    camera: Query<&OrbitCamera>,
    mut heroes: Query<
        (
            &mut ActorIntent,
            Option<&KinematicBody>,
            Option<&CombatHealth>,
        ),
        With<Hero>,
    >,
) {
    let Ok((mut intent, body, health)) = heroes.single_mut() else {
        return;
    };
    let modal = gameplay_input_blocked(
        &ui_vm,
        console.as_deref(),
        lockpick_active.as_deref().is_some_and(|state| state.0),
    );
    let dead = health.is_some_and(|health| health.hp <= 0.0 || health.unconscious);
    if dead || matches!(active_camera.0, CameraMode::FreeFly | CameraMode::Death) || modal {
        input_latch.jump = false;
        *intent = ActorIntent::default();
        return;
    }

    let Some(cam) = camera.iter().next() else {
        return;
    };

    let mut move_dir = Vec3::ZERO;
    let mut climb_input = 0.0;
    if keys.pressed(KeyCode::KeyW) {
        move_dir += cam.forward_xz();
        climb_input += 1.0;
    }
    if keys.pressed(KeyCode::KeyS) {
        move_dir -= cam.forward_xz();
        climb_input -= 1.0;
    }
    if keys.pressed(KeyCode::KeyD) {
        move_dir += cam.right_xz();
    }
    if keys.pressed(KeyCode::KeyA) {
        move_dir -= cam.right_xz();
    }

    let mut dive_delta = 0.0;
    if body.is_some_and(|body| matches!(body.state, MotorState::Swimming | MotorState::Diving)) {
        if keys.pressed(KeyCode::KeyC) {
            dive_delta -= 1.0;
        }
        if keys.pressed(KeyCode::KeyE) {
            dive_delta += 1.0;
        }
    }

    *intent = ActorIntent {
        move_dir: move_dir.normalize_or_zero(),
        turn_rate: 0.0,
        desired_yaw: None,
        jump: std::mem::take(&mut input_latch.jump),
        sprint: keys.pressed(KeyCode::ShiftLeft),
        sneak: keys.pressed(KeyCode::ControlLeft),
        dive_delta,
        climb_input: Some(climb_input),
        speed: None,
    };
}

pub(super) fn spawn_animated_hero(
    hero_spawn: Transform,
    hero_body: KinematicBody,
    mat_ctx: &mut MaterialLoaderCtx<'_, '_, '_>,
    meshes: &mut Assets<Mesh>,
    hero_assets: &mut HeroAnimAssets<'_>,
    config: &HeroSpawnConfig,
) -> Option<Entity> {
    if config.skeleton.is_empty() || config.body.is_empty() {
        return None;
    }
    let Ok(skel_bytes) = mat_ctx.vfs.read_by_basename(config.skeleton.as_str()) else {
        return None;
    };
    let Ok(skeleton) = decode_mdh(&skel_bytes) else {
        return None;
    };
    let Ok(body_bytes) = mat_ctx.vfs.read_by_basename(config.body.as_str()) else {
        return None;
    };
    let Ok(body_model) = decode_mdm(&body_bytes, Some(&skeleton)) else {
        return None;
    };

    let script = config.scripts.iter().find_map(|name| {
        let bytes = mat_ctx.vfs.read_by_basename(name.as_str()).ok()?;
        if name.to_ascii_uppercase().ends_with(".MSB") {
            decode_msb(&bytes).ok()
        } else {
            decode_mds(&String::from_utf8_lossy(&bytes)).ok()
        }
    })?;

    let skeleton_prefix = visual_stem(config.skeleton.as_str());
    // Preload core animation clips for the configured skeleton prefix.
    let mut loaded_clips = 0usize;
    for clip_name in &config.core_clips {
        let filename = format!("{skeleton_prefix}-{clip_name}.MAN");
        if let Ok(bytes) = mat_ctx.vfs.read_by_basename(&filename)
            && let Ok(clip) = decode_man(&bytes)
        {
            let handle = hero_assets.clips.add(clip);
            hero_assets
                .clip_library
                .insert(format!("{skeleton_prefix}-{clip_name}"), handle);
            loaded_clips += 1;
        }
    }

    let inv_bind_handle = hero_assets
        .inverse_bindposes
        .add(skeleton_inverse_bindposes(&skeleton));
    let skel_handle = hero_assets.skeletons.add(skeleton.clone());
    let script_handle = hero_assets.scripts.add(script);

    // Spawn Hero root entity.
    let hero_entity = mat_ctx
        .commands
        .spawn((
            Hero,
            Actor,
            hero_body,
            MotorTuning::default(),
            hero_spawn,
            PrevTransform(hero_spawn),
            LogicalTransform(hero_spawn),
            Visibility::default(),
        ))
        .id();

    // Spawn Bevy joint entity hierarchy matching `.MDH` bone parent links.
    let mut joint_entities = Vec::with_capacity(skeleton.bones.len());
    for bone in &skeleton.bones {
        let (_, rot, trans) = bone.local_bind.to_scale_rotation_translation();
        let joint = mat_ctx
            .commands
            .spawn((
                Transform::from_translation(trans).with_rotation(rot),
                Visibility::default(),
            ))
            .id();
        joint_entities.push(joint);
    }
    for (idx, bone) in skeleton.bones.iter().enumerate() {
        let parent_entity = match bone.parent {
            Some(p) if (p.0 as usize) < joint_entities.len() => joint_entities[p.0 as usize],
            _ => hero_entity,
        };
        mat_ctx
            .commands
            .entity(joint_entities[idx])
            .insert(ChildOf(parent_entity));
    }

    // Spawn GPU-skinned body submeshes bound to the joint hierarchy.
    for (sub, influences) in body_model.submeshes.iter().zip(&body_model.skin_influences) {
        let mesh_handle = meshes.add(submesh_to_skinned_bevy_mesh(sub, influences));
        let skinned = SkinnedMesh {
            inverse_bindposes: inv_bind_handle.clone(),
            joints: joint_entities.clone(),
        };
        let material = mat_ctx.create_actor_material(&sub.material);
        spawn_cached_part(
            mat_ctx.commands,
            mesh_handle,
            &material,
            Transform::IDENTITY,
        )
        .insert((
            skinned,
            bevy::camera::visibility::DynamicSkinnedMeshBounds,
            ChildOf(hero_entity),
        ));
    }

    let joints_comp = SkeletonJoints {
        entities: joint_entities,
    };

    // Attach `.MMB` morphable head mesh to `BIP01 HEAD` bone via `ChildOf`.
    let mut head_entity = None;
    if let Some(head_slot) = joints_comp.find_slot(&skeleton, "BIP01 HEAD") {
        let head_bytes = config
            .heads
            .iter()
            .find_map(|name| mat_ctx.vfs.read_by_basename(name.as_str()).ok());
        if let Some(bytes) = head_bytes
            && let Ok(morph_asset) = decode_mmb(&bytes)
        {
            let mut submesh_handles = Vec::with_capacity(morph_asset.base_mesh.submeshes.len());
            let head_root = mat_ctx
                .commands
                .spawn((
                    Transform::IDENTITY,
                    Visibility::default(),
                    ChildOf(head_slot),
                ))
                .id();

            for sub in &morph_asset.base_mesh.submeshes {
                let mesh_handle = meshes.add(submesh_to_bevy_mesh(sub));
                submesh_handles.push(mesh_handle.clone());
                let material = mat_ctx.create_actor_material(&sub.material);
                spawn_cached_part(
                    mat_ctx.commands,
                    mesh_handle,
                    &material,
                    Transform::IDENTITY,
                )
                .insert(ChildOf(head_root));
            }

            let morph_handle = hero_assets.morphs.add(morph_asset);
            mat_ctx.commands.entity(head_root).insert((
                MorphController {
                    asset: Some(morph_handle),
                    ..Default::default()
                },
                MorphMeshTarget { submesh_handles },
            ));
            head_entity = Some(head_root);
        }
    }

    // Attach a 1H sword to `ZS_SWORD` (sheathed) via `ChildOf`, toggleable to `ZS_RIGHTHAND`.
    let sheath_slot = joints_comp.find_slot(&skeleton, config.sheath_bone.as_str());
    let hand_slot = joints_comp.find_slot(&skeleton, config.hand_bone.as_str());
    let mut weapon_entity = None;
    if let Some(slot) = sheath_slot {
        let sword_bytes = config
            .weapons
            .iter()
            .find_map(|name| mat_ctx.vfs.read_by_basename(name.as_str()).ok());
        if let Some(bytes) = sword_bytes
            && let Ok(sword_mesh) = decode_mrm(&bytes)
        {
            let sword_root = mat_ctx
                .commands
                .spawn((Transform::IDENTITY, Visibility::default(), ChildOf(slot)))
                .id();
            for sub in &sword_mesh.submeshes {
                let mesh_handle = meshes.add(submesh_to_bevy_mesh(sub));
                let material = mat_ctx.create_material(&sub.material);
                spawn_cached_part(
                    mat_ctx.commands,
                    mesh_handle,
                    &material,
                    Transform::IDENTITY,
                )
                .insert(ChildOf(sword_root));
            }
            weapon_entity = Some(sword_root);
        }
    }

    let mut controller = AnimController {
        skeleton: Some(skel_handle),
        skeleton_prefix: CompactString::from(skeleton_prefix.as_str()),
        overlays: OverlayStack {
            base: Some(script_handle),
            ..Default::default()
        },
        ..Default::default()
    };
    controller.request_play("S_RUN", Some(1), true);

    mat_ctx.commands.entity(hero_entity).insert((
        controller,
        joints_comp,
        CombatHealth::new(100.0),
        HeroRigState {
            weapon_entity,
            sheath_slot,
            hand_slot,
            head_entity,
            weapon_drawn: false,
            weapon_applied: false,
            weapon_mode: CompactString::from(config.weapon_mode.as_str()),
            weapon_swap_timer: 0.0,
            blink_timer: 2.0,
            prev_motor_state: MotorState::Grounded,
            prev_climb_tier: None,
            last_requested_clip: None,
            last_weapon_prefix: None,
            ladder_top_y: None,
            climb_finish_lock: false,
        },
        MorphAnchor(head_entity),
    ));

    info!(
        "Spawned animated Nameless Hero ({} bones, {} clips loaded, head={}, weapon={})",
        skeleton.bones.len(),
        loaded_clips,
        head_entity.is_some(),
        weapon_entity.is_some()
    );
    Some(hero_entity)
}

/// Chooses the Gothic `HUMANS` transition clip for a climb state transition.
///
/// Stand transition entries are used because the run-entry variants skip the climb loop
/// and are not all shipped as `.MAN` clips. High climbs always pass through `JumpUp`
/// before hanging, so `T_JUMPUP_2_HANG` (an `aniBlend` into `S_HANG`) is used.
#[must_use]
pub fn climb_transition_clip(
    prev_state: MotorState,
    next_state: MotorState,
    tier: Option<LedgeTier>,
    _was_moving: bool,
) -> Option<&'static str> {
    match (prev_state, next_state, tier) {
        // Grabbing a ledge from the air or while swimming plays the dedicated grab clip.
        (MotorState::InAir | MotorState::Falling | MotorState::Jumping, MotorState::ClimbUp, _) => {
            Some("T_JUMP_2_HANG")
        }
        (MotorState::Swimming | MotorState::Diving, MotorState::ClimbUp, _) => {
            Some("T_SWIM_2_HANG")
        }
        (prev, MotorState::JumpUp, Some(LedgeTier::High))
            if prev != MotorState::JumpUp && prev != MotorState::ClimbUp =>
        {
            Some("T_STAND_2_JUMPUP")
        }
        (prev, MotorState::ClimbUp, Some(LedgeTier::Low)) if prev != MotorState::ClimbUp => {
            Some("T_STAND_2_JUMPUPLOW")
        }
        (prev, MotorState::ClimbUp, Some(LedgeTier::Mid)) if prev != MotorState::ClimbUp => {
            Some("T_STAND_2_JUMPUPMID")
        }
        (prev, MotorState::ClimbUp, Some(LedgeTier::High)) if prev != MotorState::ClimbUp => {
            Some("T_JUMPUP_2_HANG")
        }
        (MotorState::ClimbUp, MotorState::Grounded, Some(LedgeTier::Low)) => {
            Some("T_JUMPUPLOW_2_STAND")
        }
        (MotorState::ClimbUp, MotorState::Grounded, Some(LedgeTier::Mid)) => {
            Some("T_JUMPUPMID_2_STAND")
        }
        (MotorState::ClimbUp, MotorState::Grounded, Some(LedgeTier::High)) => {
            Some("T_HANG_2_STAND")
        }
        (prev, MotorState::Ladder, _) if prev != MotorState::Ladder => Some("T_LADDER_STAND_2_S0"),
        (MotorState::Ladder, MotorState::Grounded, _) => Some("T_LADDER_S0_2_STAND"),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn drive_hero_animation(
    mut commands: Commands,
    time: Res<Time<Fixed>>,
    mut input_latch: ResMut<HeroInputLatch>,
    ui_vm: Res<UiViewModel>,
    console: Option<Res<ConsoleState>>,
    mut active_camera: Option<ResMut<ActiveCameraMode>>,
    mut heroes: Query<
        (
            Entity,
            &KinematicBody,
            &LogicalTransform,
            &ActorIntent,
            &mut AnimController,
            &mut HeroRigState,
            Option<&Occupying>,
            Option<&CombatHealth>,
        ),
        With<Hero>,
    >,
    mut morphs: Query<&mut MorphController>,
) {
    let Ok((hero_entity, body, logical, intent, mut anim, mut rig, occupying, health)) =
        heroes.single_mut()
    else {
        return;
    };

    let dead = health.is_some_and(|health| health.hp <= 0.0 || health.unconscious);
    if dead {
        input_latch.jump = false;
        if let Some(camera) = active_camera.as_deref_mut()
            && camera.0 != CameraMode::Death
        {
            camera.0 = CameraMode::Death;
        }
        return;
    }

    let modal = gameplay_input_blocked(&ui_vm, console.as_deref(), false);
    if modal {
        input_latch.jump = false;
    }

    if rig.weapon_drawn != rig.weapon_applied {
        rig.weapon_swap_timer += time.delta_secs();
        if rig.weapon_swap_timer >= 0.75 {
            apply_weapon_attachment(&mut commands, &mut rig, &mut anim);
        }
    }
    if rig.last_weapon_prefix != anim.weapon_prefix {
        rig.last_weapon_prefix = anim.weapon_prefix.clone();
        rig.last_requested_clip = None;
    }

    let moving = intent.move_dir.length_squared() > 0.01;
    let prev_state = rig.prev_motor_state;
    let prev_tier = rig.prev_climb_tier;
    let motor_state = body.state;
    let motor_tier = body.climb_tier;
    if prev_state == MotorState::Ladder && motor_state != MotorState::Ladder && occupying.is_some()
    {
        commands.entity(hero_entity).remove::<Occupying>();
    }

    let transitioned = prev_state != motor_state || prev_tier != motor_tier;
    if motor_state == MotorState::Ladder {
        rig.ladder_top_y = body.ladder.map(|ladder| ladder.top_y);
    }
    let ladder_top_dismount = prev_state == MotorState::Ladder
        && motor_state == MotorState::Grounded
        && rig
            .ladder_top_y
            .is_some_and(|top| logical.0.translation.y >= top - 0.45);
    let transition_clip = if prev_state == MotorState::Ladder && motor_state == MotorState::Grounded
    {
        Some(if ladder_top_dismount {
            "T_LADDER_S1_2_STAND"
        } else {
            "T_LADDER_S0_2_STAND"
        })
    } else {
        climb_transition_clip(prev_state, motor_state, motor_tier.or(prev_tier), moving)
    };
    let mut just_transitioned = false;
    if transitioned && let Some(clip) = transition_clip {
        anim.request_play(clip, Some(1), true);
        rig.last_requested_clip = Some(CompactString::from(clip));
        rig.climb_finish_lock = false;
        just_transitioned = true;
    }
    if motor_state != MotorState::Ladder {
        rig.ladder_top_y = None;
    }
    if (prev_state == MotorState::ClimbUp || prev_state == MotorState::Ladder)
        && motor_state == MotorState::Grounded
    {
        // Let the pull-up / ladder step-off clip finish before locomotion takes over the base layer.
        rig.climb_finish_lock = true;
        rig.last_requested_clip = None;
    }

    let active_climb_finish = rig.climb_finish_lock && anim.active_on_layer(1).is_some();
    if rig.climb_finish_lock && !active_climb_finish {
        rig.climb_finish_lock = false;
    }
    let active_transition = anim
        .active_on_layer(1)
        .is_some_and(|name| name.to_ascii_uppercase().starts_with("T_"));

    let desired = match motor_state {
        MotorState::Grounded | MotorState::Sliding | MotorState::Wading => {
            if active_climb_finish {
                None
            } else if moving {
                Some(if intent.sneak { "S_WALKL" } else { "S_RUNL" })
            } else if intent.sneak {
                Some("S_WALK")
            } else {
                Some("S_RUN")
            }
        }
        MotorState::Jumping | MotorState::InAir => Some("S_JUMP"),
        MotorState::Falling => Some("S_FALLDN"),
        MotorState::JumpUp | MotorState::ClimbUp => None,
        MotorState::Ladder => {
            let climb = intent.climb_input.unwrap_or(0.0);
            if climb > 0.15 {
                Some("T_LADDER_S0_2_S1")
            } else if climb < -0.15 {
                Some("T_LADDER_S1_2_S0")
            } else {
                Some("S_LADDER_S0")
            }
        }
        MotorState::Swimming => Some(if moving { "S_SWIMF" } else { "S_SWIM" }),
        MotorState::Diving => Some("S_DIVE"),
    };

    anim.strip_root_y = matches!(
        motor_state,
        MotorState::Jumping
            | MotorState::JumpUp
            | MotorState::ClimbUp
            | MotorState::Ladder
            | MotorState::Wading
            | MotorState::Swimming
            | MotorState::Diving
    ) || active_climb_finish;

    if let Some(desired) = desired
        && !active_transition
        && !just_transitioned
        && rig.last_requested_clip.as_deref() != Some(desired)
    {
        anim.request_play(desired, Some(1), false);
        rig.last_requested_clip = Some(CompactString::from(desired));
    }

    rig.prev_motor_state = motor_state;
    rig.prev_climb_tier = motor_tier;

    // Periodic eye-blink morph animation on the Hero's head.
    rig.blink_timer -= time.delta_secs();
    if rig.blink_timer <= 0.0 {
        rig.blink_timer = 3.5;
        if let Some(head) = rig.head_entity
            && let Ok(mut morph) = morphs.get_mut(head)
        {
            morph.start("R_EYESBLINK".into(), 1, Some(0.25));
        }
    }
}

fn apply_weapon_attachment(
    commands: &mut Commands,
    rig: &mut HeroRigState,
    anim: &mut AnimController,
) {
    if rig.weapon_applied == rig.weapon_drawn {
        return;
    }
    rig.weapon_applied = rig.weapon_drawn;
    rig.weapon_swap_timer = 0.0;
    rig.last_requested_clip = None;
    if let Some(weapon) = rig.weapon_entity {
        let slot = if rig.weapon_drawn {
            rig.hand_slot
        } else {
            rig.sheath_slot
        };
        if let Some(slot) = slot {
            commands.entity(weapon).insert(ChildOf(slot));
        }
    }
    anim.weapon_prefix = rig.weapon_drawn.then(|| rig.weapon_mode.clone());
}

pub(super) fn log_anim_tag_reached(
    trigger: On<AnimTagReached>,
    mut commands: Commands,
    refs: Query<&DaedalusRef>,
    mut heroes: Query<(&mut HeroRigState, &mut AnimController), With<Hero>>,
    sfx_table: Option<Res<SfxTable>>,
    mut audio_queue: ResMut<SpatialAudioQueue>,
    mut events: ResMut<ScriptEventQueue>,
) {
    debug!(
        "AnimTagReached: entity={:?} tag='{}' frame={}",
        trigger.entity, trigger.tag, trigger.frame
    );
    let tag = trigger.tag.to_ascii_uppercase();
    match tag.as_str() {
        "DEF_FIGHTMODE" => {
            if let Ok((mut rig, mut anim)) = heroes.get_mut(trigger.entity) {
                apply_weapon_attachment(&mut commands, &mut rig, &mut anim);
            }
        }
        "DEF_DRAWSOUND" | "DEF_UNDRAWSOUND" => {
            let name = if tag == "DEF_DRAWSOUND" {
                "DRAW_WEAPON"
            } else {
                "UNDRAW_WEAPON"
            };
            if let Some(table) = sfx_table.as_deref()
                && let Some(sel) = table.pick_variant(name, u64::from(trigger.frame))
            {
                audio_queue.play_sfx(SfxPlayRequest {
                    file: sel.file,
                    position: None,
                    range: sel.range,
                    volume: sel.volume,
                    pitch: sel.pitch,
                    looping: sel.looping,
                    duration_secs: 0.6,
                });
            }
        }
        _ => {}
    }
    if let Ok(reference) = refs.get(trigger.entity) {
        events.push(ScriptEvent::AnimTag {
            actor: InstanceId::from(*reference),
            kind: trigger.tag.clone(),
            frame: trigger.frame,
        });
    }
}
