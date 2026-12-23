#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bevy_asset::io::{AssetReader, AssetReaderError, Reader};
use ferrum_core::GameVersion;
use ferrum_testkit::{TempDirGuard, VdfBuilder};
use ferrum_vfs::{
    DosTimestamp, OverwritePolicy, VDF_FLAG_NORMAL, VDF_FLAG_ZIPPED, VDF_HEADER_SIZE, VdfSignature,
    VfsAssetReader, VfsError, VfsRegistry, decompress_zipped_stream, parse_vdf_header,
    parse_vdf_index,
};

#[test]
fn dos_timestamp_roundtrip_preserves_even_seconds() {
    let ts = DosTimestamp::from_ymd_hms(2002, 11, 29, 14, 35, 42);
    assert_eq!(ts.to_ymd_hms(), (2002, 11, 29, 14, 35, 42));

    let earlier = DosTimestamp::from_ymd_hms(2001, 3, 15, 10, 0, 0);
    assert!(earlier < ts);
}

#[test]
fn vdf_header_and_index_decode_all_signature_variants() {
    for (version, sig) in [
        (GameVersion::Gothic1, VdfSignature::Gothic1),
        (GameVersion::Gothic2, VdfSignature::Gothic2),
        (GameVersion::Gothic1, VdfSignature::Tool),
    ] {
        let bytes = VdfBuilder::new(version)
            .signature(sig)
            .comment("Colony archive")
            .timestamp(2001, 3, 15, 12, 30, 10)
            .file("_WORK/DATA/TEXTURES/STONE_01-C.TEX", b"tex-payload")
            .file("_WORK/DATA/WORLDS/WORLD.ZEN", b"zen-payload-12345")
            .build();

        let header = parse_vdf_header(&bytes).unwrap();
        assert_eq!(header.comment, "Colony archive");
        assert_eq!(header.signature, sig);
        assert_eq!(header.file_count, 2);
        assert_eq!(header.volume_flags, VDF_FLAG_NORMAL);
        assert_eq!(header.timestamp.to_ymd_hms(), (2001, 3, 15, 12, 30, 10));

        let index = parse_vdf_index(&bytes).unwrap();
        assert_eq!(index.files.len(), 2);
    }
}

#[test]
fn vdf_registry_respects_overwrite_precedence_and_host_overlay() {
    let base_vdf = VdfBuilder::new(GameVersion::Gothic1)
        .timestamp(2001, 3, 15, 10, 0, 0)
        .file("_WORK/DATA/TEXTURES/STONE_01-C.TEX", b"old-stone")
        .file("_WORK/DATA/TEXTURES/WOOD_01-C.TEX", b"base-wood")
        .build();

    let patch_vdf = VdfBuilder::new(GameVersion::Gothic1)
        .timestamp(2001, 6, 20, 10, 0, 0)
        .file("_WORK/DATA/TEXTURES/STONE_01-C.TEX", b"patched-stone")
        .build();

    let older_vdf = VdfBuilder::new(GameVersion::Gothic1)
        .timestamp(2000, 1, 1, 0, 0, 0)
        .file("_WORK/DATA/TEXTURES/STONE_01-C.TEX", b"ancient-stone")
        .build();

    let mut vfs = VfsRegistry::new();
    vfs.mount_vdf_bytes(Arc::from(base_vdf), OverwritePolicy::Older)
        .unwrap();
    vfs.mount_vdf_bytes(Arc::from(patch_vdf), OverwritePolicy::Older)
        .unwrap();
    vfs.mount_vdf_bytes(Arc::from(older_vdf), OverwritePolicy::Older)
        .unwrap();

    assert_eq!(
        vfs.read_bytes("_work\\data\\textures\\STONE_01-C.TEX")
            .unwrap(),
        b"patched-stone"
    );
    assert_eq!(
        vfs.read_by_basename("stone_01-c.tex").unwrap(),
        b"patched-stone"
    );
    assert_eq!(vfs.read_bytes("WOOD_01-C.TEX").unwrap(), b"base-wood");

    // Host overlay mounted with OverwritePolicy::All wins over all VDFs.
    let temp = TempDirGuard::new("overlay");
    let tex_dir = temp.path().join("DATA").join("Textures");
    fs::create_dir_all(&tex_dir).unwrap();
    fs::write(tex_dir.join("STONE_01-C.TEX"), b"host-stone").unwrap();

    vfs.mount_host_dir_at(temp.path(), "_work", OverwritePolicy::All)
        .unwrap();
    assert_eq!(
        vfs.read_by_basename("STONE_01-C.TEX").unwrap(),
        b"host-stone"
    );
    assert_eq!(
        vfs.read_bytes("_work/data/textures/stone_01-c.tex")
            .unwrap(),
        b"host-stone"
    );
}

#[test]
fn vdf_registry_supports_none_and_newer_policies() {
    let v1 = VdfBuilder::new(GameVersion::Gothic1)
        .timestamp(2002, 5, 1, 12, 0, 0)
        .file("data/a.txt", b"v2002")
        .build();
    let v2 = VdfBuilder::new(GameVersion::Gothic1)
        .timestamp(2001, 5, 1, 12, 0, 0)
        .file("data/a.txt", b"v2001")
        .build();

    let mut vfs_none = VfsRegistry::new();
    vfs_none
        .mount_vdf_bytes(Arc::from(v1.clone()), OverwritePolicy::None)
        .unwrap();
    vfs_none
        .mount_vdf_bytes(Arc::from(v2.clone()), OverwritePolicy::None)
        .unwrap();
    assert_eq!(vfs_none.read_bytes("data/a.txt").unwrap(), b"v2002");

    let mut vfs_newer = VfsRegistry::new();
    vfs_newer
        .mount_vdf_bytes(Arc::from(v1), OverwritePolicy::Newer)
        .unwrap();
    vfs_newer
        .mount_vdf_bytes(Arc::from(v2), OverwritePolicy::Newer)
        .unwrap();
    assert_eq!(vfs_newer.read_bytes("data/a.txt").unwrap(), b"v2001");
}

#[test]
fn vdf_zipped_stream_roundtrip_multiblock_and_raw_wav_fallback() {
    // 25 KB repeating + varied payload spanning 4 x 8192-byte blocks.
    let large_payload: Vec<u8> = (0..25_000u32)
        .map(|i| ((i.wrapping_mul(31) ^ (i >> 3)) & 0xFF) as u8)
        .collect();
    let wav_payload = b"RIFF\x24\x00\x00\x00WAVEfmt mock-wav-bytes".to_vec();

    let zipped_vdf = VdfBuilder::new(GameVersion::Gothic2)
        .zipped(true)
        .file("_WORK/DATA/WORLDS/BIG.ZEN", &large_payload)
        .file("_WORK/DATA/SOUND/SWORD.WAV", &wav_payload)
        .build();

    let header = parse_vdf_header(&zipped_vdf).unwrap();
    assert_eq!(header.volume_flags, VDF_FLAG_ZIPPED);
    assert!(header.is_zipped());

    // 1. In-memory mount.
    let mut mem_vfs = VfsRegistry::new();
    mem_vfs
        .mount_vdf_bytes(Arc::from(zipped_vdf.clone()), OverwritePolicy::All)
        .unwrap();
    assert_eq!(mem_vfs.read_by_basename("BIG.ZEN").unwrap(), large_payload);
    assert_eq!(mem_vfs.read_by_basename("SWORD.WAV").unwrap(), wav_payload);

    // 2. Disk-backed mount (streams compressed blocks directly from disk).
    let temp = TempDirGuard::new("zipped_disk");
    let vdf_path = temp.path().join("zipped.vdf");
    fs::write(&vdf_path, &zipped_vdf).unwrap();

    let mut disk_vfs = VfsRegistry::new();
    disk_vfs.mount_vdf(&vdf_path, OverwritePolicy::All).unwrap();
    assert_eq!(disk_vfs.read_by_basename("BIG.ZEN").unwrap(), large_payload);
    assert_eq!(disk_vfs.read_by_basename("SWORD.WAV").unwrap(), wav_payload);
}

#[test]
fn vdf_mount_game_dir_discovers_vdfs_and_work_overlay() {
    let temp = TempDirGuard::new("game_dir");
    let data_dir = temp.path().join("Data");
    let work_dir = temp.path().join("_work").join("DATA").join("Scripts");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&work_dir).unwrap();

    let vdf_base = VdfBuilder::new(GameVersion::Gothic1)
        .timestamp(2001, 3, 15, 0, 0, 0)
        .file("_WORK/DATA/SCRIPTS/GOTHIC.DAT", b"vdf-dat")
        .file("_WORK/DATA/WORLDS/WORLD.ZEN", b"vdf-zen")
        .build();
    fs::write(data_dir.join("worlds.VDF"), &vdf_base).unwrap();
    fs::write(work_dir.join("GOTHIC.DAT"), b"loose-dat").unwrap();

    let vfs = VfsRegistry::mount_game_dir(temp.path()).unwrap();
    assert_eq!(vfs.len(), 2);
    assert_eq!(vfs.read_by_basename("GOTHIC.DAT").unwrap(), b"loose-dat");
    assert_eq!(vfs.read_by_basename("WORLD.ZEN").unwrap(), b"vdf-zen");

    let zens: Vec<_> = vfs.iter_by_ext("ZEN").collect();
    assert_eq!(zens.len(), 1);
    assert_eq!(zens[0].path.as_str(), "_work/data/worlds/world.zen");

    assert!(vfs.is_dir(""));
    assert!(vfs.is_dir("_work"));
    assert!(vfs.is_dir("_work/data"));
    assert!(!vfs.is_dir("_work/data/worlds/world.zen"));
    assert_eq!(
        vfs.list_dir("_work/data"),
        vec![
            PathBuf::from("_work/data/scripts"),
            PathBuf::from("_work/data/worlds"),
        ]
    );
}

#[test]
fn vdf_parser_truncation_fuzz_rejects_every_prefix() {
    let valid = VdfBuilder::new(GameVersion::Gothic1)
        .file("_WORK/DATA/A.BIN", b"hello-world")
        .file("_WORK/DATA/SUB/B.BIN", b"ferrum-engine")
        .build();

    assert!(parse_vdf_index(&valid).is_ok());
    for len in ferrum_testkit::truncation_lengths(valid.len()) {
        assert!(
            parse_vdf_index(&valid[..len]).is_err(),
            "expected error on truncated VDF prefix of length {len}/{}",
            valid.len()
        );
    }
}

#[test]
fn zipped_stream_truncation_fuzz_rejects_every_prefix() {
    let payload: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
    let vdf = VdfBuilder::new(GameVersion::Gothic2)
        .zipped(true)
        .file("DATA/TEST.BIN", &payload)
        .build();
    let index = parse_vdf_index(&vdf).unwrap();
    let file_offset = index.files[0].offset as usize;
    let zipped_slice = &vdf[file_offset..];

    assert_eq!(
        decompress_zipped_stream(zipped_slice, payload.len()).unwrap(),
        payload
    );
    for len in ferrum_testkit::truncation_lengths(zipped_slice.len()) {
        assert!(
            decompress_zipped_stream(&zipped_slice[..len], payload.len()).is_err(),
            "expected error on truncated compressed VDF stream prefix of length {len}/{}",
            zipped_slice.len()
        );
    }
}

#[test]
fn vdf_parser_rejects_allocation_bombs_and_directory_cycles() {
    // 1. Huge entry_count = u32::MAX in small header-only buffer.
    let mut bomb = VdfBuilder::new(GameVersion::Gothic1).build();
    bomb[272..276].copy_from_slice(&u32::MAX.to_le_bytes());
    bomb[276..280].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        parse_vdf_index(&bomb),
        Err(VfsError::InvalidCount { .. })
    ));

    // 2. Directory entry whose child offset points to itself (cycle).
    let mut cyclic = VdfBuilder::new(GameVersion::Gothic1)
        .file("DIR/FILE.TXT", b"x")
        .build();
    // First catalog entry is "DIR" at offset VDF_HEADER_SIZE; overwrite its offset field (+64) to 0.
    cyclic[VDF_HEADER_SIZE + 64..VDF_HEADER_SIZE + 68].copy_from_slice(&0u32.to_le_bytes());
    assert!(parse_vdf_index(&cyclic).is_err());

    // 3. compressed VDF stream allocation bomb with blocks_count = u32::MAX.
    let mut zip_bomb = Vec::new();
    zip_bomb.extend_from_slice(&u32::MAX.to_le_bytes());
    zip_bomb.extend_from_slice(&1u32.to_le_bytes());
    zip_bomb.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(decompress_zipped_stream(&zip_bomb, 0).is_err());

    // 4. Invalid signature rejected.
    let mut bad_sig = VdfBuilder::new(GameVersion::Gothic1).build();
    bad_sig[256..272].copy_from_slice(b"NOT_A_VDF_HEADER");
    assert!(matches!(
        parse_vdf_header(&bad_sig),
        Err(VfsError::InvalidSignature { offset: 256 })
    ));
}

#[test]
fn vfs_asset_reader_serves_bytes_and_directories() {
    let bytes = VdfBuilder::new(GameVersion::Gothic1)
        .file("_WORK/DATA/TEXTURES/SKY.TEX", b"sky-bytes")
        .build();
    let mut vfs = VfsRegistry::new();
    vfs.mount_vdf_bytes(Arc::from(bytes), OverwritePolicy::All)
        .unwrap();

    let reader = VfsAssetReader::new(vfs);
    futures_lite::future::block_on(async {
        let mut r = reader.read(Path::new("SKY.TEX")).await.unwrap();
        let mut out = Vec::new();
        r.read_to_end(&mut out).await.unwrap();
        assert_eq!(out, b"sky-bytes");

        let missing = reader.read(Path::new("NO_SUCH_FILE.TEX")).await;
        assert!(matches!(missing, Err(AssetReaderError::NotFound(_))));

        assert!(reader.is_directory(Path::new("_work/data")).await.unwrap());
        assert!(
            !reader
                .is_directory(Path::new("_work/data/textures/sky.tex"))
                .await
                .unwrap()
        );
    });
}
