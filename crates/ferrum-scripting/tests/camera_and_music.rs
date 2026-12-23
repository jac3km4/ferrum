#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_scripting::{load_camera_presets, load_music_table};

#[test]
fn camera_and_music_loaders_reject_invalid_data() {
    assert!(load_camera_presets(b"not-a-dat").is_err());
    assert!(load_music_table(b"not-a-dat").is_err());
}

#[test]
fn synthetic_camera_and_music_dat_parse_into_lookup_tables() {
    use ferrum_testkit::DatBuilder;
    use ferrum_vm::{DataType, Instruction};

    let mut b = DatBuilder::new();
    let cls = b.add_class("CCAMSYS");
    b.add_member(cls, "BESTRANGE", DataType::Float, 1);
    b.add_member(cls, "COLLISION", DataType::Int, 1);
    b.add_instance_def("CAMMODTEST", cls, &[Instruction::Rsr]);
    let camera = load_camera_presets(&b.build()).unwrap();
    assert!(camera.get("CAMMODTEST").is_some());

    let mut b = DatBuilder::new();
    let cls = b.add_class("C_MUSICTHEME");
    b.add_member(cls, "FILE", DataType::String, 1);
    b.add_member(cls, "VOL", DataType::Float, 1);
    b.add_member(cls, "TRANSTYPE", DataType::Int, 1);
    b.add_member(cls, "TRANSSUBTYPE", DataType::Int, 1);
    b.add_instance_def("TEST_THEME", cls, &[Instruction::Rsr]);
    let music = load_music_table(&b.build()).unwrap();
    let theme = music.get("TEST_THEME").expect("synthetic theme");
    assert_eq!(theme.volume, 0.8);
    assert!(theme.file.is_empty());
}

#[test]
fn synthetic_sfx_dat_parses_into_variant_table() {
    use ferrum_scripting::load_sfx_table;
    use ferrum_testkit::DatBuilder;
    use ferrum_vm::{DataType, Instruction};

    let mut b = DatBuilder::new();
    let cls = b.add_class("C_SFX");
    let m_file = b.add_member(cls, "FILE", DataType::String, 1);
    b.add_member(cls, "VOL", DataType::Int, 1);
    b.add_member(cls, "LOOP", DataType::Int, 1);
    let s_file = b.add_string("SFX_FILE", vec!["Levelup.WAV".to_string()], true);
    b.add_instance_def(
        "LEVELUP",
        cls,
        &[
            Instruction::PushV(s_file),
            Instruction::PushV(m_file),
            Instruction::MovS,
            Instruction::Rsr,
        ],
    );
    let table = load_sfx_table(&b.build()).unwrap();
    let picked = table.pick_variant("levelup", 7).expect("sfx variant");
    assert_eq!(picked.file.as_str(), "levelup.wav");
}
