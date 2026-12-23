#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Parser resilience matrix: malformed/empty/truncated payloads must return `Err`, never panic.

use ferrum_assets::{
    decode_cutscene_lib, decode_fnt, decode_man, decode_mdh, decode_mdl, decode_mdm, decode_mds,
    decode_mmb, decode_mrm, decode_msb, decode_msh, decode_tex, decode_zen,
};
use ferrum_core::GameVersion;
use ferrum_testkit::push_chunk;

fn assert_err_no_panic<T: std::fmt::Debug>(
    label: &str,
    result: Result<T, ferrum_assets::AssetError>,
) {
    assert!(result.is_err(), "{label} should reject malformed input");
}

#[test]
fn empty_and_truncated_payloads_are_rejected_without_panicking() {
    let empty: &[u8] = &[];
    let one: &[u8] = &[0x42];
    for (name, bytes) in [("empty", empty), ("one-byte", one)] {
        assert_err_no_panic(&format!("tex {name}"), decode_tex(bytes));
        assert_err_no_panic(&format!("fnt {name}"), decode_fnt(bytes));
        assert_err_no_panic(
            &format!("zen {name}"),
            decode_zen(bytes, GameVersion::Gothic1),
        );
        assert_err_no_panic(
            &format!("msh {name}"),
            decode_msh(bytes, GameVersion::Gothic1),
        );
        assert_err_no_panic(&format!("mrm {name}"), decode_mrm(bytes));
        assert_err_no_panic(&format!("mdm {name}"), decode_mdm(bytes, None));
        assert_err_no_panic(&format!("mdl {name}"), decode_mdl(bytes));
        assert_err_no_panic(&format!("mdh {name}"), decode_mdh(bytes));
        assert_err_no_panic(&format!("mmb {name}"), decode_mmb(bytes));
        assert_err_no_panic(&format!("man {name}"), decode_man(bytes));
        // Text model scripts may legitimately be empty; they must simply not panic.
        let _ = decode_msb(bytes);
        let _ = decode_mds(&String::from_utf8_lossy(bytes));
        assert_err_no_panic(&format!("cutscene {name}"), decode_cutscene_lib(bytes));
    }
}

#[test]
fn allocation_bomb_counts_are_rejected_before_reserving() {
    // Plausible magic/version headers with absurd counts must fail fast rather than allocate.
    let mut ztex = vec![0u8; 16];
    ztex[0..4].copy_from_slice(b"ZTEX");
    ztex[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_err_no_panic("ztex huge dimensions", decode_tex(&ztex));
}

fn cutscene_fixture(encoding: ferrum_assets::ArchiveEncoding) -> Vec<u8> {
    use ferrum_testkit::ArchiveBuilder;
    ArchiveBuilder::new(encoding)
        .named_object("root", "zCCSLib", 12289, |o| {
            o.i32("NumOfItems", 1)
                .child("block", "zCCSBlock", 12289, |b| {
                    b.string("blockName", "DIA_TEST_1")
                        .i32("numOfBlocks", 1)
                        .f32("subBlock0", 0.0)
                        .child("atomic", "zCCSAtomicBlock", 12289, |a| {
                            a.child("msg", "oCMsgConversation", 12289, |m| {
                                m.enum_val("subType", 0)
                                    .string("text", "Hello.")
                                    .string("name", "DIA_TEST_1.WAV");
                            });
                        });
                });
        })
        .build()
}

#[test]
fn cutscene_library_decodes_all_three_encodings_and_rejects_truncation() {
    use ferrum_assets::ArchiveEncoding;
    for encoding in [
        ArchiveEncoding::Ascii,
        ArchiveEncoding::Binary,
        ArchiveEncoding::BinSafe,
    ] {
        let bytes = cutscene_fixture(encoding);
        let lib = decode_cutscene_lib(&bytes)
            .unwrap_or_else(|err| panic!("cutscene {encoding:?} failed: {err}"));
        assert_eq!(lib.len(), 1);
        let line = lib.get("dia_test_1").expect("cutscene line");
        assert_eq!(line.text, "Hello.");
        assert_eq!(line.wav_name.as_str(), "DIA_TEST_1.WAV");
        for len in ferrum_testkit::truncation_lengths(bytes.len().saturating_sub(1)) {
            assert!(
                decode_cutscene_lib(&bytes[..len]).is_err(),
                "truncated {encoding:?} cutscene at {len}/{} must fail",
                bytes.len()
            );
        }
    }
}

#[test]
fn font_parser_accepts_golden_and_rejects_truncation_and_bombs() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"1\nFONT_OLD_10_WHITE.TGA\n");
    bytes.extend_from_slice(&14u32.to_le_bytes());
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&[6u8, 8]);
    for (u, v) in [(0.0f32, 0.0f32), (0.1, 0.0)] {
        bytes.extend_from_slice(&u.to_le_bytes());
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    for (u, v) in [(0.1f32, 0.25f32), (0.2, 0.25)] {
        bytes.extend_from_slice(&u.to_le_bytes());
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    let font = decode_fnt(&bytes).unwrap();
    assert_eq!(font.glyphs.len(), 2);
    for len in ferrum_testkit::truncation_lengths(bytes.len()) {
        assert!(
            decode_fnt(&bytes[..len]).is_err(),
            "truncated FNT at {len}/{} must fail",
            bytes.len()
        );
    }
}

#[test]
fn mdm_and_mdl_accept_synthetic_goldens_and_reject_truncation() {
    let mdm = {
        let mut out = Vec::new();
        push_chunk(&mut out, 0xD040, &[]);
        out
    };
    assert!(ferrum_assets::decode_mdm(&mdm, None).is_ok());
    for len in ferrum_testkit::truncation_lengths(mdm.len()) {
        assert!(ferrum_assets::decode_mdm(&mdm[..len], None).is_err());
    }

    let mut hierarchy = Vec::new();
    hierarchy.extend_from_slice(&0u32.to_le_bytes()); // version
    hierarchy.extend_from_slice(&0u16.to_le_bytes()); // node_count
    for _ in 0..15 {
        hierarchy.extend_from_slice(&0.0f32.to_le_bytes());
    }
    hierarchy.extend_from_slice(&0u32.to_le_bytes()); // checksum
    let mut mdl = Vec::new();
    push_chunk(&mut mdl, 0xD100, &hierarchy);
    push_chunk(&mut mdl, 0xD120, &[]);
    push_chunk(&mut mdl, 0xD040, &[]);
    let model = ferrum_assets::decode_mdl(&mdl).unwrap();
    assert!(model.skeleton.is_some());
    for len in ferrum_testkit::truncation_lengths(mdl.len()) {
        assert!(ferrum_assets::decode_mdl(&mdl[..len]).is_err());
    }
}

#[test]
fn mmb_empty_and_truncated_payloads_never_panic() {
    for len in ferrum_testkit::truncation_lengths(64) {
        let bytes: Vec<u8> = (0..len).map(|i| (i as u8).wrapping_mul(37)).collect();
        let _ = decode_mmb(&bytes);
    }
}
