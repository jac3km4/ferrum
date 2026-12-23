#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_assets::{
    ArchiveReader, decode_cutscene_lib, decode_fnt, decode_man, decode_mdh, decode_mdl, decode_mdm,
    decode_mds, decode_mmb, decode_mrm, decode_msb, decode_msh, decode_tex, decode_zen,
    open_archive, to_bevy_image,
};
use ferrum_core::GameVersion;

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
#[allow(clippy::items_after_statements)]
fn corpus_world_zen_decodes_ocitem_vobs() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();
    let bytes = vfs.read_by_basename("WORLD.ZEN").unwrap();
    let world = decode_zen(&bytes, GameVersion::Gothic1).unwrap();

    fn walk(vobs: &[ferrum_assets::VobData], out: &mut Vec<String>, chests: &mut Vec<String>) {
        for vob in vobs {
            if let Some(item) = &vob.item_instance
                && !item.is_empty()
            {
                out.push(item.to_string());
            }
            if let Some(mobsi) = &vob.mobsi
                && !mobsi.contents.trim().is_empty()
            {
                chests.push(mobsi.contents.to_string());
            }
            walk(&vob.children, out, chests);
        }
    }
    let mut items = Vec::new();
    let mut chests = Vec::new();
    walk(&world.root_vobs, &mut items, &mut chests);
    assert!(
        items.len() > 10,
        "expected decoded oCItem VOBs in WORLD.ZEN, got {}",
        items.len()
    );
    let distinct: std::collections::HashSet<&str> = items.iter().map(String::as_str).collect();
    assert!(
        distinct.len() > 3,
        "expected varied item templates, got {distinct:?}"
    );
    assert!(
        !chests.is_empty(),
        "expected at least one container with non-empty contents"
    );
    eprintln!(
        "WORLD.ZEN oCItem count={} sample={:?} chests={}",
        items.len(),
        &items[..items.len().min(10)],
        chests.len()
    );
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_parse_world_zen_and_ou_bin_archive_headers() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();

    // 1. WORLD.ZEN archive header + root object.
    let world_bytes = vfs.read_by_basename("WORLD.ZEN").unwrap();
    let mut world_ar = open_archive(&world_bytes).unwrap();
    assert_eq!(world_ar.header().version, 1);
    assert!(world_ar.header().object_count > 0);
    let world_root = world_ar.read_object_begin().unwrap().unwrap();
    assert_eq!(world_root.class_name, "oCWorld:zCWorld");

    // 2. OU.BIN cutscene library archive header + root object.
    let ou_bytes = vfs.read_by_basename("OU.BIN").unwrap();
    let mut ou_ar = open_archive(&ou_bytes).unwrap();
    assert_eq!(ou_ar.header().version, 1);
    assert!(ou_ar.header().object_count > 0);
    let ou_root = ou_ar.read_object_begin().unwrap().unwrap();
    assert_eq!(ou_root.class_name, "zCCSLib");
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_decode_all_tex_textures() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();

    let tex_entries: Vec<_> = vfs.iter_by_ext("tex").collect();
    assert!(
        tex_entries.len() > 100,
        "expected hundreds of .TEX files, found {}",
        tex_entries.len()
    );

    let mut decoded_count = 0usize;
    for entry in tex_entries {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        let decoded = decode_tex(&bytes).expect("texture decode should succeed");
        let image = to_bevy_image(decoded).expect("Bevy Image conversion should succeed");
        assert!(image.width() > 0 && image.height() > 0);
        assert!(image.data.as_ref().is_some_and(|d| !d.is_empty()));
        decoded_count += 1;
    }

    assert!(decoded_count > 100);
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_decode_all_msh_and_mrm_meshes() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();

    let msh_entries: Vec<_> = vfs.iter_by_ext("msh").collect();
    let mrm_entries: Vec<_> = vfs.iter_by_ext("mrm").collect();
    assert!(
        !mrm_entries.is_empty(),
        "expected .MRM files in Gothic corpus"
    );

    let mut msh_aligned = 0usize;
    let mut msh_opposed = 0usize;
    for entry in &msh_entries {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        let mesh = decode_msh(&bytes, GameVersion::Gothic1).expect("MSH decode should succeed");
        let (pos, neg) = count_winding_normal_alignment(&mesh.submeshes);
        msh_aligned += pos;
        msh_opposed += neg;
    }
    if msh_aligned + msh_opposed > 0 {
        assert!(
            msh_aligned * 100 > (msh_aligned + msh_opposed) * 99,
            "standalone MSH winding should align with vertex normals: aligned={msh_aligned}, opposed={msh_opposed}"
        );
    }

    let mut total_mrm_tris = 0usize;
    let mut mrm_aligned = 0usize;
    let mut mrm_opposed = 0usize;
    for entry in &mrm_entries {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        let mesh = decode_mrm(&bytes).expect("MRM decode should succeed");
        for sub in &mesh.submeshes {
            assert_eq!(sub.indices.len() % 3, 0);
            total_mrm_tris += sub.indices.len() / 3;
        }
        let (pos, neg) = count_winding_normal_alignment(&mesh.submeshes);
        mrm_aligned += pos;
        mrm_opposed += neg;
    }
    assert!(total_mrm_tris > 1000, "expected thousands of MRM triangles");
    assert!(
        mrm_aligned * 100 > (mrm_aligned + mrm_opposed) * 99,
        "MRM winding should align with wedge normals: aligned={mrm_aligned}, opposed={mrm_opposed}"
    );
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_decode_all_zen_worlds() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();

    let zen_entries: Vec<_> = vfs
        .iter_by_ext("zen")
        .filter(|e| e.path.as_str().contains("/worlds/"))
        .collect();
    assert!(
        !zen_entries.is_empty(),
        "expected world .ZEN files in Gothic corpus"
    );

    let mut saw_world_zen = false;
    let mut compiled_world_count = 0usize;
    for entry in &zen_entries {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        let res = decode_zen(&bytes, GameVersion::Gothic1);
        assert!(
            res.is_ok(),
            "ZEN world decode failed for {}: {:?}",
            entry.path,
            res.err()
        );
        let world = res.unwrap();
        assert!(
            !world.mesh.submeshes.is_empty() || !world.root_vobs.is_empty(),
            "expected either mesh submeshes or VOBs in {}",
            entry.path
        );
        if !world.mesh.submeshes.is_empty() {
            compiled_world_count += 1;
            assert!(
                !world.bsp_nodes.is_empty(),
                "expected non-empty BSP tree in {}",
                entry.path
            );
        }
        if entry.path.basename() == "world.zen" {
            saw_world_zen = true;
            assert!(
                world.mesh.submeshes.len() > 100,
                "expected >100 submeshes in WORLD.ZEN"
            );
            assert!(
                world.waypoints.len() > 1000,
                "expected >1000 waypoints in WORLD.ZEN"
            );
            assert!(
                world.way_edges.len() > 1000,
                "expected >1000 way edges in WORLD.ZEN"
            );
            assert!(
                !world.sectors.is_empty(),
                "expected BSP sectors in WORLD.ZEN"
            );

            let (total_vobs, total_lights) = count_vobs_and_lights(&world.root_vobs);
            let (total_triggers, total_interactive, total_movers) =
                count_vob_gameplay_metadata(&world.root_vobs);
            assert!(
                total_vobs > 5000,
                "expected >5000 VOBs in WORLD.ZEN, got {total_vobs}"
            );
            assert!(
                total_lights > 100,
                "expected >100 zCVobLights in WORLD.ZEN, got {total_lights}"
            );
            assert!(
                total_triggers > 0,
                "expected decoded trigger VOBs in WORLD.ZEN"
            );
            assert!(
                total_interactive > 0,
                "expected decoded interactive Mobsi VOBs in WORLD.ZEN"
            );
            assert!(total_movers > 0, "expected decoded mover VOBs in WORLD.ZEN");
            let (music_zones, fog_zones) = count_vob_zones(&world.root_vobs);
            assert!(
                music_zones > 0,
                "expected decoded VcZoneMusic VOBs in WORLD.ZEN"
            );
            assert!(
                fog_zones > 0,
                "expected decoded zCZoneZFog VOBs in WORLD.ZEN"
            );
            eprintln!("WORLD.ZEN zones: music={music_zones}, fog={fog_zones}");
            let mut zone_names = Vec::new();
            collect_zone_names(&world.root_vobs, &mut zone_names);
            eprintln!("first zones: {:?}", &zone_names[..zone_names.len().min(8)]);

            let (aligned, opposed) = count_winding_normal_alignment(&world.mesh.submeshes);
            assert!(
                aligned * 100 > (aligned + opposed) * 99,
                "WORLD.ZEN triangle winding must match vertex normals: aligned={aligned}, opposed={opposed}"
            );
        }
    }
    assert!(saw_world_zen, "expected WORLD.ZEN in corpus");
    assert!(
        compiled_world_count >= 5,
        "expected at least 5 compiled levels, found {compiled_world_count}"
    );
}

fn count_winding_normal_alignment(submeshes: &[ferrum_assets::SubMeshData]) -> (usize, usize) {
    let mut aligned = 0usize;
    let mut opposed = 0usize;
    for sub in submeshes {
        for tri in sub.indices.as_chunks::<3>().0 {
            let i0 = tri[0] as usize;
            let i1 = tri[1] as usize;
            let i2 = tri[2] as usize;
            let geo = (sub.positions[i1] - sub.positions[i0])
                .cross(sub.positions[i2] - sub.positions[i0]);
            if geo.length_squared() < 1e-10 {
                continue;
            }
            let avg_normal = sub.normals[i0] + sub.normals[i1] + sub.normals[i2];
            if avg_normal.length_squared() < 1e-10 {
                continue;
            }
            let dot = geo.dot(avg_normal);
            if dot > 0.0 {
                aligned += 1;
            } else if dot < 0.0 {
                opposed += 1;
            }
        }
    }
    (aligned, opposed)
}

fn count_vob_gameplay_metadata(vobs: &[ferrum_assets::VobData]) -> (usize, usize, usize) {
    let mut triggers = 0;
    let mut mobs = 0;
    let mut movers = 0;
    for v in vobs {
        if let Some(trigger) = &v.trigger {
            triggers += 1;
            if trigger.kind == ferrum_assets::VobTriggerKind::Mover {
                movers += 1;
            }
        }
        if v.mobsi.is_some() {
            mobs += 1;
        }
        let (ct, cm, cmv) = count_vob_gameplay_metadata(&v.children);
        triggers += ct;
        mobs += cm;
        movers += cmv;
    }
    (triggers, mobs, movers)
}

fn collect_zone_names(vobs: &[ferrum_assets::VobData], out: &mut Vec<String>) {
    for v in vobs {
        if let Some(zone) = &v.zone {
            out.push(format!("{:?}:{}", zone.kind, v.name));
        }
        collect_zone_names(&v.children, out);
    }
}

fn count_vob_zones(vobs: &[ferrum_assets::VobData]) -> (usize, usize) {
    let mut music = 0;
    let mut fog = 0;
    for v in vobs {
        if let Some(zone) = &v.zone {
            match zone.kind {
                ferrum_assets::VobZoneKind::Music | ferrum_assets::VobZoneKind::MusicDefault => {
                    music += 1;
                }
                ferrum_assets::VobZoneKind::Fog | ferrum_assets::VobZoneKind::FogDefault => {
                    fog += 1;
                }
            }
        }
        let (cm, cf) = count_vob_zones(&v.children);
        music += cm;
        fog += cf;
    }
    (music, fog)
}

fn count_vobs_and_lights(vobs: &[ferrum_assets::VobData]) -> (usize, usize) {
    let mut total = 0;
    let mut lights = 0;
    for v in vobs {
        total += 1;
        if v.light.is_some() {
            lights += 1;
        }
        let (c_tot, c_lgt) = count_vobs_and_lights(&v.children);
        total += c_tot;
        lights += c_lgt;
    }
    (total, lights)
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_decode_ou_bin_and_all_fnt_files() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();

    // 1. Decode OU.BIN
    let ou_bytes = vfs.read_by_basename("OU.BIN").unwrap();
    let lib = decode_cutscene_lib(&ou_bytes).unwrap();
    eprintln!("OU.BIN decoded {} dialogue lines", lib.len());
    assert!(
        lib.len() > 5_000,
        "expected >5000 Gothic 1 dialogue lines in OU.BIN, got {}",
        lib.len()
    );

    // Check Diego's iconic opening line exists with a WAV name
    let diego_line = lib
        .lines
        .iter()
        .find(|(k, v)| k.contains("DIEGO") && !v.text.is_empty() && !v.wav_name.is_empty());
    assert!(
        diego_line.is_some(),
        "expected Diego dialogue lines in OU.BIN"
    );

    // 2. Decode every .FNT file in VFS
    let fnt_paths: Vec<String> = vfs
        .iter_by_ext("FNT")
        .map(|entry| entry.path.as_str().to_owned())
        .collect();
    assert!(
        !fnt_paths.is_empty(),
        "expected .FNT files in target/Gothic"
    );

    for path in &fnt_paths {
        let bytes = vfs.read_bytes(path).unwrap();
        let font = decode_fnt(&bytes).expect("failed decoding .FNT font");
        assert!(font.height > 0, "font {path} has 0 height");
        assert!(
            font.glyphs.len() == 256,
            "font {path} expected 256 glyphs, got {}",
            font.glyphs.len()
        );
    }
    eprintln!("Decoded all {} .FNT bitmap fonts cleanly", fnt_paths.len());
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_decode_all_mmb_msb_and_mds() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();

    // 1. Decode every .MMB morph mesh.
    let morph_mesh_entries: Vec<_> = vfs.iter_by_ext("mmb").collect();
    assert!(
        !morph_mesh_entries.is_empty(),
        "expected .MMB files in corpus"
    );
    let mut total_morph_anims = 0usize;
    for entry in &morph_mesh_entries {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        let morph = decode_mmb(&bytes).expect("MMB decode should succeed");
        assert!(
            !morph.morph_positions.is_empty(),
            "empty morph positions in {}",
            entry.path
        );
        total_morph_anims += morph.animations.len();
    }

    // 2. Decode every .MSB binary model script (G2) and .MDS text model script (G1/mods).
    let binary_script_entries: Vec<_> = vfs.iter_by_ext("msb").collect();
    let text_script_entries: Vec<_> = vfs.iter_by_ext("mds").collect();
    assert!(
        !binary_script_entries.is_empty() || !text_script_entries.is_empty(),
        "expected .MSB or .MDS model scripts in corpus"
    );
    let mut total_anims = 0usize;
    for entry in &binary_script_entries {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        let script = decode_msb(&bytes).expect("MSB decode should succeed");
        total_anims += script.animations.len();
    }
    for entry in &text_script_entries {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        let script = decode_mds(&text).expect("MDS decode should succeed");
        total_anims += script.animations.len();
    }

    // Verify HUMANS.MSB / HUMANS.MDS specifically has core locomotion animations.
    let humans = if let Ok(bytes) = vfs.read_by_basename("HUMANS.MSB") {
        decode_msb(&bytes).unwrap()
    } else {
        let bytes = vfs.read_by_basename("HUMANS.MDS").unwrap();
        decode_mds(&String::from_utf8_lossy(&bytes)).unwrap()
    };
    assert!(humans.find_anim("S_RUN").is_some());
    assert!(humans.find_anim("S_RUNL").is_some());

    eprintln!(
        "Decoded {} MMB ({} morph anims), {} MSB, {} MDS ({} total anims) with zero errors!",
        morph_mesh_entries.len(),
        total_morph_anims,
        binary_script_entries.len(),
        text_script_entries.len(),
        total_anims
    );
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_decode_all_mdh_mdm_mdl_and_man() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();

    // 1. Decode every .MDH skeleton.
    let skeleton_entries: Vec<_> = vfs.iter_by_ext("mdh").collect();
    assert!(
        !skeleton_entries.is_empty(),
        "expected .MDH files in corpus"
    );
    let mut skeletons_by_checksum = std::collections::HashMap::new();
    for entry in &skeleton_entries {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        let skel = decode_mdh(&bytes).expect("MDH decode should succeed");
        assert!(!skel.bones.is_empty(), "empty skeleton in {}", entry.path);
        skeletons_by_checksum.insert(skel.checksum, skel);
    }

    // 2. Decode every .MDM soft-skin mesh (matched with its skeleton by checksum when available).
    let soft_skin_entries: Vec<_> = vfs.iter_by_ext("mdm").collect();
    assert!(
        !soft_skin_entries.is_empty(),
        "expected .MDM files in corpus"
    );
    let mut worst_deviation = 0.0f32;
    let mut matched_mdm_count = 0usize;
    for entry in &soft_skin_entries {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        let probe = decode_mdm(&bytes, None).expect("MDM decode should succeed");
        let skel = skeletons_by_checksum.get(&probe.checksum);
        let model = if let Some(s) = skel {
            matched_mdm_count += 1;
            decode_mdm(&bytes, Some(s)).expect("MDM decode with skeleton should succeed")
        } else {
            probe
        };
        assert_eq!(model.submeshes.len(), model.skin_influences.len());
        if model.max_bind_pose_deviation > worst_deviation {
            worst_deviation = model.max_bind_pose_deviation;
        }
    }
    assert!(
        matched_mdm_count > 0,
        "expected .MDM files to match .MDH checksums"
    );
    eprintln!(
        "Decoded {} MDH, {} MDM ({} skeleton-matched, max bind-pose deviation = {:.6} m)",
        skeleton_entries.len(),
        soft_skin_entries.len(),
        matched_mdm_count,
        worst_deviation
    );

    // 3. Decode every .MDL combined hierarchy+mesh.
    let combined_model_entries: Vec<_> = vfs.iter_by_ext("mdl").collect();
    for entry in &combined_model_entries {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        let model = decode_mdl(&bytes).expect("MDL decode should succeed");
        assert!(model.skeleton.is_some());
        if model.max_bind_pose_deviation > worst_deviation {
            worst_deviation = model.max_bind_pose_deviation;
        }
    }

    // 4. Decode every .MAN animation clip.
    let animation_clip_entries: Vec<_> = vfs.iter_by_ext("man").collect();
    assert!(
        animation_clip_entries.len() > 100,
        "expected hundreds of .MAN files, found {}",
        animation_clip_entries.len()
    );
    for entry in &animation_clip_entries {
        let bytes = vfs.read_bytes(entry.path.as_str()).unwrap();
        let clip = decode_man(&bytes).expect("MAN decode should succeed");
        assert_eq!(
            clip.samples.len(),
            clip.frame_count as usize * clip.node_count as usize
        );
    }
    eprintln!(
        "Decoded {} MDL and {} MAN files with zero errors!",
        combined_model_entries.len(),
        animation_clip_entries.len()
    );
}
