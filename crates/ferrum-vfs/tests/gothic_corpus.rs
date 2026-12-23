#![allow(clippy::unwrap_used, clippy::expect_used)]

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_mount_gothic_game_dir_and_verify_core_files() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();

    assert!(
        vfs.volume_count() > 0,
        "expected at least one mounted volume"
    );
    assert!(
        vfs.len() > 1000,
        "expected thousands of Gothic assets, found {}",
        vfs.len()
    );

    // Core Gothic 1 files must be resolvable by basename and readable.
    for required in ["WORLD.ZEN", "GOTHIC.DAT", "OU.BIN"] {
        assert!(
            vfs.exists(required),
            "expected core file '{required}' to exist in mounted VFS"
        );
        let bytes = vfs.read_by_basename(required).unwrap();
        assert!(
            !bytes.is_empty(),
            "expected non-empty bytes for core file '{required}'"
        );
    }

    let zens: Vec<_> = vfs.iter_by_ext("zen").collect();
    assert!(!zens.is_empty(), "expected at least one .ZEN file");
}
