#![allow(clippy::unwrap_used, clippy::expect_used, clippy::similar_names)]

use ferrum_assets::{MdsEventType, MdsFightMode, decode_mds, decode_msb};
use ferrum_testkit::push_chunk;

#[test]
fn decode_mds_and_msb_produce_equivalent_model_script() {
    let mds_src = r#"
        // Synthetic humanoid model script
        Model ("Humans") {
            meshAndTree ("Hum_Body_Naked0.ASC" DONT_USE_MESH)
            registerMesh ("Hum_Body_Naked0.ASC")

            aniEnum {
                modelTag ("DEF_HIT_LIMB" "BIP01 R HAND")

                ani ("T_RUN_2_RUNL" 1 "S_RUNL" 0.1 0.2 M. "Hum_Run.ASC" F 1 12 FPS:25) {
                    *eventTag (4 "DEF_OPT_FRAME" "4 8")
                    *eventTag (6 "DEF_FIGHTMODE" "1H")
                    *eventTag (7 "DEF_SWAPMESH" "ZS_SWORD" "ZS_RIGHTHAND")
                    *eventSFX (5 "RUN_STEP" R:500 EMPTY_SLOT)
                    *eventSFXGrnd (10 "Run")
                    *eventPFX (3 1 "MFX_SPARK" "BIP01 R HAND" ATTACH)
                    *eventPFXStop (9 1)
                    *eventMMStartAni (2 "S_EYESBLINK" "BIP01 HEAD")
                }

                aniAlias ("T_RUN_ALIAS" 1 "S_RUNL" 0.1 0.2 M. "T_RUN_2_RUNL" R)
                aniBlend ("T_STAND_2_RUN" "S_RUNL" 0.2 0.2)
                aniComb ("T_BOW_AIM" 1 "S_BOW_AIM" 0.1 0.1 M. "Hum_Bow.ASC" 9)
                aniDisable ("S_OLD_IDLE")
            }
        }
    "#;

    let from_mds = decode_mds(mds_src).unwrap();
    assert_eq!(from_mds.skeleton_name, "Hum_Body_Naked0.ASC");
    assert!(from_mds.disable_mesh);
    assert_eq!(from_mds.registered_meshes, vec!["Hum_Body_Naked0.ASC"]);
    assert_eq!(from_mds.model_tags, vec!["BIP01 R HAND"]);
    assert_eq!(from_mds.disabled_animations, vec!["S_OLD_IDLE"]);
    assert_eq!(from_mds.blends.len(), 1);
    assert_eq!(from_mds.combinations.len(), 1);
    assert_eq!(from_mds.animations.len(), 2);

    let ani = from_mds.find_anim("t_run_2_runl").unwrap();
    assert_eq!(ani.layer, 1);
    assert_eq!(ani.next, "S_RUNL");
    assert!((ani.fps - 25.0).abs() < 1e-5);
    assert_eq!(ani.tags.len(), 3);
    assert_eq!(ani.tags[0].kind, MdsEventType::OptimalFrame);
    assert_eq!(ani.tags[0].frames, vec![4, 8]);
    assert_eq!(ani.tags[1].kind, MdsEventType::SetFightMode);
    assert_eq!(ani.tags[1].fight_mode, Some(MdsFightMode::SingleHanded));
    assert_eq!(ani.tags[2].kind, MdsEventType::SwapMesh);
    assert_eq!(ani.tags[2].slot_a, "ZS_SWORD");
    assert_eq!(ani.tags[2].slot_b, "ZS_RIGHTHAND");
    assert_eq!(ani.sfx.len(), 2);
    assert!(!ani.sfx[0].ground_material);
    assert!(ani.sfx[0].empty_slot);
    assert!(ani.sfx[1].ground_material);
    assert_eq!(ani.pfx.len(), 1);
    assert!(ani.pfx[0].attached);
    assert_eq!(ani.pfx_stop.len(), 1);
    assert_eq!(ani.morph.len(), 1);

    let alias = from_mds.find_anim("T_RUN_ALIAS").unwrap();
    assert_eq!(alias.alias_of.as_deref(), Some("T_RUN_2_RUNL"));
    assert!(alias.reverse);

    // Now assemble the exact same script in binary .MSB chunk format and verify parity.
    let mut msb = Vec::new();
    let mut mat = Vec::new();
    mat.extend_from_slice(&1u32.to_le_bytes());
    mat.extend_from_slice(b"Hum_Body_Naked0.ASC\n");
    push_chunk(&mut msb, 0xF300, &mat);
    push_chunk(&mut msb, 0xF400, b"Hum_Body_Naked0.ASC\n");

    let mut ani_buf = Vec::new();
    ani_buf.extend_from_slice(b"T_RUN_2_RUNL\n");
    ani_buf.extend_from_slice(&1u32.to_le_bytes());
    ani_buf.extend_from_slice(b"S_RUNL\n");
    ani_buf.extend_from_slice(&0.1f32.to_le_bytes());
    ani_buf.extend_from_slice(&0.2f32.to_le_bytes());
    ani_buf.extend_from_slice(b"M.\n");
    ani_buf.extend_from_slice(b"Hum_Run.ASC\n");
    ani_buf.extend_from_slice(b"F\n");
    ani_buf.extend_from_slice(&1i32.to_le_bytes());
    ani_buf.extend_from_slice(&12i32.to_le_bytes());
    ani_buf.extend_from_slice(&25.0f32.to_le_bytes());
    ani_buf.extend_from_slice(&0.0f32.to_le_bytes());
    ani_buf.extend_from_slice(&1.0f32.to_le_bytes());
    push_chunk(&mut msb, 0xF520, &ani_buf);

    let mut tag_buf = Vec::new();
    tag_buf.extend_from_slice(&4i32.to_le_bytes());
    tag_buf.extend_from_slice(b"DEF_OPT_FRAME\n");
    tag_buf.extend_from_slice(b"4 8\n");
    push_chunk(&mut msb, 0xF5A3, &tag_buf);

    push_chunk(&mut msb, 0xFFFF, &[]);

    let from_msb = decode_msb(&msb).unwrap();
    for len in ferrum_testkit::truncation_lengths(msb.len()) {
        assert!(
            decode_msb(&msb[..len]).is_err(),
            "truncated MSB {len} must fail"
        );
    }
    assert_eq!(from_msb.skeleton_name, from_mds.skeleton_name);
    assert_eq!(from_msb.disable_mesh, from_mds.disable_mesh);
    assert_eq!(from_msb.registered_meshes, from_mds.registered_meshes);
    let msb_ani = from_msb.find_anim("T_RUN_2_RUNL").unwrap();
    assert_eq!(msb_ani.tags[0], ani.tags[0]);
}
