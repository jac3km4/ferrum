use super::{
    AlphaFunc, AnimatedSurfaceTexture, CollisionMeshData, CompactString, FerrumSurfaceMaterial,
    FerrumWaterMaterial, GameVersion, HashMap, InstanceId, MaterialDesc, MaterialGroup,
    ModelScriptAsset, SkeletonAsset, StaticMeshAsset, UvScrollMaterial, VfsRegistry, WorldScoped,
    build_surface_material, build_water_material, decode_mdh, decode_mdl, decode_mdm, decode_mds,
    decode_mmb, decode_mrm, decode_msb, decode_msh, discover_animated_tex_frames,
    resolve_compiled_tex_name, submesh_to_bevy_mesh, tex_has_non_opaque_alpha,
};
use bevy::prelude::*;

pub(super) struct CachedVobVisual {
    pub(super) parts: Vec<CachedSubMesh>,
    pub(super) collision: CollisionMeshData,
    pub(super) primary_material: MaterialGroup,
    /// Bounding radius around the VOB local origin for shadow/visibility budgeting.
    pub(super) bounding_radius: f32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum CachedMatHandle {
    Surface(Handle<FerrumSurfaceMaterial>),
    Water(Handle<FerrumWaterMaterial>),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct MaterialCacheKey {
    pub(super) name: CompactString,
    pub(super) raw_texture: CompactString,
    pub(super) primary_name: Option<String>,
    pub(super) alpha_func: AlphaFunc,
    pub(super) group: MaterialGroup,
    pub(super) color: [u8; 4],
    pub(super) uv_scroll_bits: [u32; 2],
    pub(super) anim_fps_bits: u32,
    pub(super) actor: bool,
}

pub(super) struct CachedSubMesh {
    pub(super) mesh: Handle<Mesh>,
    pub(super) material: CachedMatHandle,
    pub(super) transform: Transform,
}

/// One cached static NPC visual piece (body, armor, or head) with its local model transform.
pub(super) struct CachedNpcPart {
    pub(super) mesh: Handle<Mesh>,
    pub(super) material: CachedMatHandle,
    pub(super) transform: Transform,
}

/// Persistent deduplication caches shared by every material-loading site in the game.
///
/// Texture handles, decoded material assets, and depth-biased clones survive world transitions
/// and rehydration so repeated spawns never leak duplicate GPU materials or updater entities.
#[derive(Resource, Default, Debug)]
pub(super) struct MaterialCache {
    pub(super) tex: HashMap<String, Handle<Image>>,
    pub(super) tex_alpha: HashMap<String, bool>,
    pub(super) materials: HashMap<MaterialCacheKey, CachedMatHandle>,
    pub(super) biased: HashMap<(CachedMatHandle, u32), CachedMatHandle>,
}

pub(super) struct MaterialLoaderCtx<'a, 'w, 's> {
    pub(super) vfs: &'a VfsRegistry,
    pub(super) asset_server: &'a AssetServer,
    pub(super) commands: &'a mut Commands<'w, 's>,
    pub(super) surface_mats: &'a mut Assets<FerrumSurfaceMaterial>,
    pub(super) water_mats: &'a mut Assets<FerrumWaterMaterial>,
    pub(super) cache: &'a mut MaterialCache,
}

impl MaterialLoaderCtx<'_, '_, '_> {
    pub(super) fn load_tex(&mut self, compiled_name: &str) -> Handle<Image> {
        if let Some(handle) = self.cache.tex.get(compiled_name) {
            return handle.clone();
        }
        let handle: Handle<Image> = self.asset_server.load(format!("vfs://{compiled_name}"));
        self.cache
            .tex
            .insert(compiled_name.to_string(), handle.clone());
        handle
    }

    pub(super) fn tex_has_alpha(&mut self, compiled_name: &str) -> bool {
        if let Some(&has_alpha) = self.cache.tex_alpha.get(compiled_name) {
            return has_alpha;
        }
        let has_alpha = self
            .vfs
            .read_by_basename(compiled_name)
            .is_ok_and(|bytes| tex_has_non_opaque_alpha(&bytes));
        self.cache
            .tex_alpha
            .insert(compiled_name.to_string(), has_alpha);
        has_alpha
    }

    /// Clones and caches a depth-biased material when a VOB requests nonzero `zbias`,
    /// preserving cache sharing for unbiased materials and repeated biased spawns.
    pub(super) fn with_depth_bias(
        &mut self,
        cached: &CachedMatHandle,
        bias: f32,
    ) -> CachedMatHandle {
        if bias == 0.0 {
            return cached.clone();
        }
        let key = (cached.clone(), bias.to_bits());
        if let Some(hit) = self.cache.biased.get(&key) {
            return hit.clone();
        }
        let biased = match cached {
            CachedMatHandle::Surface(handle) => {
                let Some(mut material) = self.surface_mats.get(handle).cloned() else {
                    return cached.clone();
                };
                material.base.depth_bias += bias;
                CachedMatHandle::Surface(self.surface_mats.add(material))
            }
            CachedMatHandle::Water(handle) => {
                let Some(mut material) = self.water_mats.get(handle).cloned() else {
                    return cached.clone();
                };
                material.base.depth_bias += bias;
                CachedMatHandle::Water(self.water_mats.add(material))
            }
        };
        self.cache.biased.insert(key, biased.clone());
        biased
    }

    pub(super) fn create_material(&mut self, desc: &MaterialDesc) -> CachedMatHandle {
        self.create_material_impl(desc, false)
    }

    fn create_material_impl(&mut self, desc: &MaterialDesc, actor: bool) -> CachedMatHandle {
        let frames =
            discover_animated_tex_frames(desc.texture.as_str(), |name| self.vfs.exists(name));
        let primary_name = if let Some(first) = frames.first() {
            Some(first.clone())
        } else {
            resolve_compiled_tex_name(desc.texture.as_str()).filter(|name| self.vfs.exists(name))
        };

        // Gothic 1 `zCMaterial` chunks have no on-disk `alphaFunc` field, so alpha-cutout
        // foliage, grates, and chains arrive as `AlphaFunc::Solid` paired with a DXT3/RGBA `.TEX`.
        let promoted_alpha = desc.alpha_func == AlphaFunc::Solid
            && primary_name
                .as_deref()
                .is_some_and(|name| self.tex_has_alpha(name));
        let effective_alpha = if promoted_alpha {
            AlphaFunc::AlphaTest
        } else {
            desc.alpha_func
        };
        let key = MaterialCacheKey {
            name: desc.name.clone(),
            raw_texture: desc.texture.clone(),
            primary_name: primary_name.clone(),
            alpha_func: effective_alpha,
            group: desc.group,
            color: desc.color,
            uv_scroll_bits: [desc.uv_scroll.x.to_bits(), desc.uv_scroll.y.to_bits()],
            anim_fps_bits: desc.texture_anim_fps.to_bits(),
            actor,
        };
        if let Some(cached) = self.cache.materials.get(&key) {
            return cached.clone();
        }

        let primary_tex = primary_name.as_deref().map(|name| self.load_tex(name));

        if desc.group == MaterialGroup::Water {
            let handle = self.water_mats.add(build_water_material(desc, primary_tex));
            let result = CachedMatHandle::Water(handle);
            self.cache.materials.insert(key, result.clone());
            return result;
        }

        let promoted;
        let effective_desc = if promoted_alpha {
            promoted = MaterialDesc {
                alpha_func: AlphaFunc::AlphaTest,
                ..desc.clone()
            };
            &promoted
        } else {
            desc
        };

        let mut material = build_surface_material(effective_desc, primary_tex);
        if actor {
            ferrum_render::tune_actor_surface_material(&mut material, desc.texture.as_str());
        }
        let handle = self.surface_mats.add(material);

        if desc.uv_scroll.length_squared() > 1e-6 {
            self.commands.spawn((
                WorldScoped,
                UvScrollMaterial {
                    handle: handle.clone(),
                    velocity: desc.uv_scroll,
                },
            ));
        }
        if frames.len() > 1 {
            let frame_handles: Vec<Handle<Image>> =
                frames.iter().map(|f| self.load_tex(f)).collect();
            let fps = if desc.texture_anim_fps > 0.0 {
                desc.texture_anim_fps
            } else {
                8.0
            };
            self.commands.spawn((
                WorldScoped,
                AnimatedSurfaceTexture {
                    handle: handle.clone(),
                    frames: frame_handles,
                    fps,
                    current_frame: None,
                },
            ));
        }

        let result = CachedMatHandle::Surface(handle);
        self.cache.materials.insert(key, result.clone());
        result
    }

    /// Builds an actor body/head material with organic shading overrides (no micro-relief,
    /// softer skin response) applied to the cached GPU material.
    pub(super) fn create_actor_material(&mut self, desc: &MaterialDesc) -> CachedMatHandle {
        self.create_material_impl(desc, true)
    }

    /// Builds an NPC body/head/armor material resolved with Daedalus `V`/`C` texture
    /// variant indices (e.g. `HUM_BODY_NAKED_V1_C2.TGA`) when that variant exists.
    pub(super) fn create_npc_material(
        &mut self,
        desc: &MaterialDesc,
        tex_var: u16,
        teeth_tex: u16,
        body_color: u16,
    ) -> CachedMatHandle {
        let upper = desc.texture.to_ascii_uppercase();
        let mut variant = desc.clone();
        if !upper.is_empty() {
            let v = if upper.contains("HUM_TEETH") || upper.contains("HUM_MOUTH") {
                teeth_tex
            } else {
                tex_var
            };
            let mut tex = upper.clone();
            if let Some(pos) = tex.find("_V0") {
                tex.replace_range(pos..pos + 3, &format!("_V{v}"));
            }
            if let Some(pos) = tex.find("_C0") {
                tex.replace_range(pos..pos + 3, &format!("_C{body_color}"));
            }
            if tex != upper
                && resolve_compiled_tex_name(&tex).is_some_and(|name| self.vfs.exists(&name))
            {
                variant.texture = tex;
            }
        }
        self.create_actor_material(&variant)
    }
}

/// Shared sky clear color and distance-fog horizon color so far terrain blends cleanly.
/// One locally transformed renderable part of a VOB visual.
pub(super) struct VobVisualPart {
    pub(super) transform: Transform,
    pub(super) submesh: ferrum_assets::SubMeshData,
}

/// Decoded VOB visual combining static meshes, skinned models, rigid bone attachments, and morph bases.
pub(super) struct VobVisualAsset {
    pub(super) parts: Vec<VobVisualPart>,
}

pub(super) fn load_vob_visual(
    vfs: &VfsRegistry,
    visual_upper: &str,
    version: GameVersion,
) -> Option<VobVisualAsset> {
    let stem = visual_upper
        .rsplit_once('.')
        .map_or(visual_upper, |(base, _)| base);
    load_vob_visual_stem(vfs, stem, version, 0)
}

pub(super) fn load_vob_visual_stem(
    vfs: &VfsRegistry,
    stem: &str,
    version: GameVersion,
    depth: u8,
) -> Option<VobVisualAsset> {
    if depth > 3 || stem.is_empty() {
        return None;
    }

    if let Ok(bytes) = vfs.read_by_basename(&format!("{stem}.MRM"))
        && let Ok(mesh) = decode_mrm(&bytes)
    {
        return Some(static_mesh_to_visual(mesh));
    }
    if let Ok(bytes) = vfs.read_by_basename(&format!("{stem}.MSH"))
        && let Ok(mesh) = decode_msh(&bytes, version)
    {
        return Some(static_mesh_to_visual(mesh));
    }
    if let Ok(bytes) = vfs.read_by_basename(&format!("{stem}.MDL"))
        && let Ok(model) = decode_mdl(&bytes)
    {
        let visual = skinned_model_to_visual(model);
        if !visual.parts.is_empty() {
            return Some(visual);
        }
    }
    if let Ok(mdh_bytes) = vfs.read_by_basename(&format!("{stem}.MDH"))
        && let Ok(skeleton) = decode_mdh(&mdh_bytes)
        && let Ok(mdm_bytes) = vfs.read_by_basename(&format!("{stem}.MDM"))
        && let Ok(mut model) = decode_mdm(&mdm_bytes, Some(&skeleton))
    {
        model.skeleton = Some(skeleton);
        let visual = skinned_model_to_visual(model);
        if !visual.parts.is_empty() {
            return Some(visual);
        }
    }
    if let Ok(bytes) = vfs.read_by_basename(&format!("{stem}.MMB"))
        && let Ok(morph) = decode_mmb(&bytes)
    {
        let visual = static_mesh_to_visual(morph.base_mesh);
        if !visual.parts.is_empty() {
            return Some(visual);
        }
    }

    // `.MDS` / `.MSB` model scripts point at their registered mesh files.
    let script = if let Ok(bytes) = vfs.read_by_basename(&format!("{stem}.MSB")) {
        decode_msb(&bytes).ok()
    } else if let Ok(bytes) = vfs.read_by_basename(&format!("{stem}.MDS")) {
        decode_mds(&String::from_utf8_lossy(&bytes)).ok()
    } else {
        None
    };
    if let Some(script) = script {
        let mut mesh_stems: Vec<String> = script
            .registered_meshes
            .iter()
            .chain(std::iter::once(&script.skeleton_name))
            .map(|raw| raw.trim())
            .filter(|raw| !raw.is_empty())
            .map(|raw| raw.rsplit_once('.').map_or(raw, |(base, _)| base))
            .map(str::to_ascii_uppercase)
            .filter(|candidate| candidate != stem)
            .collect();
        mesh_stems.sort();
        mesh_stems.dedup();
        for mesh_stem in mesh_stems {
            if let Some(visual) = load_vob_visual_stem(vfs, &mesh_stem, version, depth + 1) {
                return Some(visual);
            }
        }
    }
    None
}

pub(super) fn static_mesh_to_visual(mesh: StaticMeshAsset) -> VobVisualAsset {
    VobVisualAsset {
        parts: mesh
            .submeshes
            .into_iter()
            .map(|submesh| VobVisualPart {
                transform: Transform::IDENTITY,
                submesh,
            })
            .collect(),
    }
}

pub(super) fn skinned_model_to_visual(model: ferrum_assets::SkinnedModelAsset) -> VobVisualAsset {
    let world_bind = model
        .skeleton
        .as_ref()
        .map(SkeletonAsset::compute_world_bind_poses);
    let mut parts = Vec::with_capacity(model.submeshes.len() + model.attachments.len());
    for submesh in model.submeshes {
        parts.push(VobVisualPart {
            transform: Transform::IDENTITY,
            submesh,
        });
    }
    for (bone_name, submesh) in model.attachments {
        let transform = model
            .skeleton
            .as_ref()
            .and_then(|skeleton| skeleton.find_bone(&bone_name))
            .and_then(|bone| world_bind.as_ref().and_then(|wb| wb.get(bone.0 as usize)))
            .map_or(Transform::IDENTITY, |matrix| {
                Transform::from_matrix(*matrix)
            });
        parts.push(VobVisualPart { transform, submesh });
    }
    VobVisualAsset { parts }
}

pub(super) fn collision_from_visual_parts(parts: &[VobVisualPart]) -> CollisionMeshData {
    let mut collision = CollisionMeshData::default();
    for part in parts {
        let base = collision.landscape_vertices.len() as u32;
        let sub = &part.submesh;
        // Honor ZenGin material collision flags and never collide against water surface sheets.
        if sub.material.disable_collision || sub.material.group == MaterialGroup::Water {
            continue;
        }
        collision.landscape_vertices.extend(
            sub.positions
                .iter()
                .map(|&p| part.transform.transform_point(p)),
        );
        let meta_template = ferrum_assets::CollisionTriangleMeta {
            material: sub.material.group,
            sector: None,
        };
        let (tris, _) = sub.indices.as_chunks::<3>();
        for tri in tris {
            collision
                .landscape_indices
                .push([base + tri[0], base + tri[1], base + tri[2]]);
            collision.landscape_meta.push(meta_template);
        }
    }
    collision
}
#[derive(Default, Debug)]
pub(super) struct PendingNpcVisual {
    pub(super) mds: Option<String>,
    pub(super) body: Option<String>,
    pub(super) head: Option<String>,
    pub(super) scale: Vec3,
    pub(super) body_tex: u16,
    pub(super) body_color: u16,
    pub(super) head_tex: u16,
    pub(super) teeth_tex: u16,
}

/// Visual metadata emitted by runtime scripts before `SpawnActor` creates the ECS entity.
#[derive(Resource, Default, Debug)]
pub(super) struct PendingActorVisuals(pub HashMap<InstanceId, PendingNpcVisual>);

/// Instance-keyed gameplay commands that arrived before their target entity was spawned.
#[derive(Resource, Default, Debug)]
pub(super) struct PendingInstanceCommands {
    pub give_items: Vec<(InstanceId, u32, u32)>,
    pub equip_items: Vec<(InstanceId, u32)>,
    pub overlays: Vec<(InstanceId, CompactString, Option<u32>)>,
}

/// Persistent decoded skeleton and model-script asset handles indexed by normalized stem,
/// preventing repeated decoding and duplicate GPU assets on spawn/quickload.
#[derive(Resource, Default, Debug)]
pub(super) struct WorldAssetCache {
    pub(super) skeletons: HashMap<String, Option<Handle<SkeletonAsset>>>,
    pub(super) scripts: HashMap<String, Option<Handle<ModelScriptAsset>>>,
}

fn cached_asset_handle<T: Asset>(
    cache: &mut HashMap<String, Option<Handle<T>>>,
    key: &str,
    assets: &mut Assets<T>,
    load: impl FnOnce() -> Option<T>,
) -> Option<Handle<T>> {
    if let Some(handle) = cache.get(key) {
        return handle.clone();
    }
    let handle = load().map(|asset| assets.add(asset));
    cache.insert(key.to_string(), handle.clone());
    handle
}

pub(super) fn cached_skeleton_handle(
    cache: &mut HashMap<String, Option<Handle<SkeletonAsset>>>,
    vfs: &VfsRegistry,
    skeletons: &mut Assets<SkeletonAsset>,
    stem: &str,
) -> Option<Handle<SkeletonAsset>> {
    let key = stem.to_ascii_uppercase();
    cached_asset_handle(cache, key.as_str(), skeletons, || {
        vfs.read_by_basename(&format!("{key}.MDH"))
            .ok()
            .and_then(|bytes| decode_mdh(&bytes).ok())
    })
}

pub(super) fn cached_model_script_handle(
    cache: &mut HashMap<String, Option<Handle<ModelScriptAsset>>>,
    vfs: &VfsRegistry,
    scripts: &mut Assets<ModelScriptAsset>,
    mds: &str,
) -> Option<Handle<ModelScriptAsset>> {
    let stem = visual_stem(mds);
    cached_asset_handle(cache, stem.as_str(), scripts, || {
        if let Ok(bytes) = vfs.read_by_basename(&format!("{stem}.MSB")) {
            decode_msb(&bytes).ok()
        } else {
            vfs.read_by_basename(&format!("{stem}.MDS"))
                .ok()
                .and_then(|bytes| decode_mds(&String::from_utf8_lossy(&bytes)).ok())
        }
    })
}

/// Maps Gothic `C_ITEM.mainflag` / `flags` bits onto a ferrum ECS [`EquipSlot`].
/// Category bits come from `@config/gothic` and follow shield/melee/ranged/rune/armor/
/// belt/amulet/ring precedence.
#[must_use]
pub(super) fn equip_slot_from_item_flags(
    main_flag: i32,
    flags: i32,
    categories: &ferrum_scripting::ItemCategories,
) -> ferrum_core::EquipSlot {
    if categories.shield != 0 && flags & categories.shield != 0 {
        ferrum_core::EquipSlot::Shield
    } else if categories.melee != 0 && main_flag & categories.melee != 0 {
        ferrum_core::EquipSlot::MeleeWeapon
    } else if categories.ranged != 0 && main_flag & categories.ranged != 0 {
        ferrum_core::EquipSlot::RangedWeapon
    } else if categories.rune != 0 && main_flag & categories.rune != 0 {
        ferrum_core::EquipSlot::Spell(0)
    } else if categories.armor != 0 && main_flag & categories.armor != 0 {
        ferrum_core::EquipSlot::Armor
    } else if categories.belt != 0 && flags & categories.belt != 0 {
        ferrum_core::EquipSlot::Belt
    } else if categories.amulet != 0 && flags & categories.amulet != 0 {
        ferrum_core::EquipSlot::Amulet
    } else if categories.ring != 0 && flags & categories.ring != 0 {
        ferrum_core::EquipSlot::RingLeft
    } else {
        ferrum_core::EquipSlot::Armor
    }
}

pub(super) fn visual_stem(raw: &str) -> String {
    raw.rsplit_once('.')
        .map_or(raw, |(stem, _)| stem)
        .to_ascii_uppercase()
}

pub(super) fn load_npc_body_parts(
    vfs: &VfsRegistry,
    meshes: &mut Assets<Mesh>,
    mat_ctx: &mut MaterialLoaderCtx<'_, '_, '_>,
    skeleton: Option<&SkeletonAsset>,
    stem: &str,
    body_tex: u16,
    body_color: u16,
) -> Option<Vec<CachedNpcPart>> {
    let bytes = vfs.read_by_basename(&format!("{stem}.MDM")).ok()?;
    let model = decode_mdm(&bytes, skeleton).ok()?;
    if model.submeshes.is_empty() {
        return None;
    }
    Some(
        model
            .submeshes
            .iter()
            .map(|sub| CachedNpcPart {
                mesh: meshes.add(submesh_to_bevy_mesh(sub)),
                material: mat_ctx.create_npc_material(&sub.material, body_tex, 0, body_color),
                transform: Transform::IDENTITY,
            })
            .collect(),
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn load_npc_head_parts(
    vfs: &VfsRegistry,
    meshes: &mut Assets<Mesh>,
    mat_ctx: &mut MaterialLoaderCtx<'_, '_, '_>,
    skeleton: Option<&SkeletonAsset>,
    head_stem: &str,
    head_tex: u16,
    teeth_tex: u16,
    body_color: u16,
) -> Option<Vec<CachedNpcPart>> {
    let skeleton = skeleton?;
    let bytes = vfs.read_by_basename(&format!("{head_stem}.MMB")).ok()?;
    let morph = decode_mmb(&bytes).ok()?;
    let head_bind = skeleton
        .find_bone("BIP01 HEAD")
        .and_then(|idx| {
            skeleton
                .compute_world_bind_poses()
                .get(idx.0 as usize)
                .copied()
        })
        .map_or_else(Transform::default, Transform::from_matrix);
    Some(
        morph
            .base_mesh
            .submeshes
            .iter()
            .map(|sub| CachedNpcPart {
                mesh: meshes.add(submesh_to_bevy_mesh(sub)),
                material: mat_ctx.create_npc_material(
                    &sub.material,
                    head_tex,
                    teeth_tex,
                    body_color,
                ),
                transform: head_bind,
            })
            .collect(),
    )
}

/// Spawns a mesh entity for a cached surface or water material without duplicating the
/// two-way material match at every call site.
pub(super) fn spawn_cached_part<'a>(
    commands: &'a mut Commands<'_, '_>,
    mesh: Handle<Mesh>,
    material: &CachedMatHandle,
    transform: Transform,
) -> EntityCommands<'a> {
    match material {
        CachedMatHandle::Surface(mat) => {
            commands.spawn((Mesh3d(mesh), MeshMaterial3d(mat.clone()), transform))
        }
        CachedMatHandle::Water(mat) => {
            commands.spawn((Mesh3d(mesh), MeshMaterial3d(mat.clone()), transform))
        }
    }
}

pub(super) fn spawn_npc_parts(
    commands: &mut Commands,
    parent: Entity,
    parts: &[CachedNpcPart],
) -> Vec<Entity> {
    let mut spawned = Vec::with_capacity(parts.len());
    for part in parts {
        let entity = spawn_cached_part(commands, part.mesh.clone(), &part.material, part.transform)
            .insert((WorldScoped, ChildOf(parent)))
            .id();
        spawned.push(entity);
    }
    spawned
}
#[cfg(test)]
mod vob_visual_corpus_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use ferrum_assets::{VobData, decode_zen};

    #[test]
    #[ignore = "requires local Gothic data in target/Gothic"]
    fn corpus_humans_climb_chains_resolve_clips_and_man_files() {
        let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();
        let humans = if let Ok(bytes) = vfs.read_by_basename("HUMANS.MSB") {
            decode_msb(&bytes).unwrap()
        } else {
            let bytes = vfs.read_by_basename("HUMANS.MDS").unwrap();
            decode_mds(&String::from_utf8_lossy(&bytes)).unwrap()
        };
        let climb_clips = [
            "T_STAND_2_JUMPUPLOW",
            "S_JUMPUPLOW",
            "T_JUMPUPLOW_2_STAND",
            "T_STAND_2_JUMPUPMID",
            "S_JUMPUPMID",
            "T_JUMPUPMID_2_STAND",
            "T_STAND_2_JUMPUP",
            "S_JUMPUP",
            "T_JUMP_2_HANG",
            "S_HANG",
            "T_HANG_2_STAND",
            "T_SWIM_2_HANG",
        ];
        for clip in climb_clips {
            assert!(
                humans.find_anim(clip).is_some(),
                "HUMANS script missing climb clip {clip}"
            );
            let man = format!("HUMANS-{clip}.MAN");
            assert!(
                vfs.read_by_basename(&man).is_ok(),
                "missing climb animation asset {man}"
            );
        }
        let blend = humans
            .find_blend("T_JUMPUP_2_HANG")
            .expect("aniBlend T_JumpUp_2_Hang must exist");
        assert_eq!(blend.next.to_ascii_uppercase(), "S_HANG");
    }

    #[test]
    #[ignore = "requires local Gothic data in target/Gothic"]
    fn corpus_world_mobsi_vobs_load_visuals_and_focus_names() {
        fn walk(
            vobs: &[VobData],
            vfs: &VfsRegistry,
            checked: &mut usize,
            resolved: &mut usize,
            missing: &mut Vec<String>,
            named: &mut usize,
        ) {
            for vob in vobs {
                if let Some(mobsi) = &vob.mobsi {
                    *checked += 1;
                    if !mobsi.focus_name.is_empty() {
                        *named += 1;
                    }
                    if !vob.visual.is_empty() {
                        if load_vob_visual(
                            vfs,
                            &vob.visual.to_ascii_uppercase(),
                            GameVersion::Gothic1,
                        )
                        .is_some()
                        {
                            *resolved += 1;
                        } else {
                            missing.push(format!("{} -> {}", vob.class_name, vob.visual));
                        }
                    }
                }
                walk(&vob.children, vfs, checked, resolved, missing, named);
            }
        }

        let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();
        let bytes = vfs.read_by_basename("WORLD.ZEN").unwrap();
        let world = decode_zen(&bytes, GameVersion::Gothic1).unwrap();

        let (mut checked, mut resolved, mut named) = (0, 0, 0);
        let mut missing = Vec::new();
        walk(
            &world.root_vobs,
            vfs,
            &mut checked,
            &mut resolved,
            &mut missing,
            &mut named,
        );
        eprintln!(
            "Mobsi VOBs: checked={checked}, resolved_visuals={resolved}, named={named}, missing={} {:?}",
            missing.len(),
            &missing[..missing.len().min(20)]
        );
        assert!(checked > 50);
        assert!(resolved > 50);
        assert!(named > 50);
        assert!(
            missing.iter().all(|name| name.ends_with("WASH_SLOT.ASC")),
            "unresolved mobsi visuals: {missing:?}"
        );
    }
}
