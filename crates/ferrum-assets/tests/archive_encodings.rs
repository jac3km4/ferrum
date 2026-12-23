#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_assets::{
    ArchiveEncoding, ArchiveError, ArchiveReader, ByteCursor, CursorError, open_archive,
};
use ferrum_core::{SourceAabb, SourceMat3, SourcePoint};
use ferrum_testkit::ArchiveBuilder;

#[derive(Debug, PartialEq)]
struct DecodedFixture {
    root_class: String,
    root_version: u16,
    root_index: u32,
    title: String,
    count: i32,
    byte_val: u8,
    word_val: u16,
    ratio: f32,
    enabled: bool,
    mode: u32,
    tint_rgba: [u8; 4],
    pos: SourcePoint,
    bounds: SourceAabb,
    rot: SourceMat3,
    blob: Vec<u8>,
    child_name: String,
    child_class: String,
    child_index: u32,
    child_tag: String,
    ref_is_reference: bool,
    ref_target_index: u32,
    null_is_null: bool,
}

fn build_fixture(encoding: ArchiveEncoding) -> Vec<u8> {
    ArchiveBuilder::new(encoding)
        .named_object("RootVob", "zCVob", 12289, |o| {
            o.string("vobName", "OLD_CAMP_GATE")
                .i32("count", -42)
                .u8("byteVal", 200)
                .u16("wordVal", 65000)
                .f32("ratio", 1.25)
                .bool("enabled", true)
                .enum_val("mode", 3)
                .color("tint", [0x11, 0x22, 0x33, 0xFF])
                .vec3("pos", [100.5, -25.0, 300.25])
                .aabb("bounds", [-10.0, -20.0, -30.0], [40.0, 50.0, 60.0])
                .mat3_row_major("rot", [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0])
                .raw("blob", &[0xDE, 0xAD, 0xBE, 0xEF])
                .child("childA", "zCMaterial", 17408, |c| {
                    c.string("tag", "stone");
                })
                .child("skipped", "zCUnknown", 1, |s| {
                    s.i32("ignoredInt", 999)
                        .string("ignoredStr", "skip me")
                        .child("nestedSkip", "zCInner", 2, |n| {
                            n.bool("flag", false);
                        });
                })
                .reference("matRef", 1)
                .null_object("emptySlot");
        })
        .build()
}

fn decode_fixture(reader: &mut impl ArchiveReader) -> Result<DecodedFixture, ArchiveError> {
    let root = reader
        .read_object_begin()?
        .ok_or_else(|| ArchiveError::MalformedField {
            offset: 0,
            message: "missing root object".into(),
        })?;

    let title = reader.read_string()?;
    let count = reader.read_i32()?;
    let byte_val = reader.read_u8()?;
    let word_val = reader.read_u16()?;
    let ratio = reader.read_f32()?;
    let enabled = reader.read_bool()?;
    let mode = reader.read_enum()?;
    let tint_rgba = reader.read_color()?;
    let pos = reader.read_source_vec3()?;
    let bounds = reader.read_source_aabb()?;
    let rotation = reader.read_source_mat3()?;
    let blob = reader.read_raw(4)?;

    let child = reader
        .read_object_begin()?
        .ok_or_else(|| ArchiveError::MalformedField {
            offset: 0,
            message: "missing childA".into(),
        })?;
    let child_tag = reader.read_string()?;
    reader.read_object_end()?;

    // Open and skip the unknown nested child cleanly.
    let skipped = reader
        .read_object_begin()?
        .ok_or_else(|| ArchiveError::MalformedField {
            offset: 0,
            message: "missing skipped child".into(),
        })?;
    assert_eq!(skipped.class_name, "zCUnknown");
    reader.skip_object()?;

    // Read `§` reference chunk.
    let ref_hdr = reader
        .read_object_begin()?
        .ok_or_else(|| ArchiveError::MalformedField {
            offset: 0,
            message: "missing reference chunk".into(),
        })?;
    reader.read_object_end()?;

    // Read `%` null placeholder chunk.
    let null_hdr = reader
        .read_object_begin()?
        .ok_or_else(|| ArchiveError::MalformedField {
            offset: 0,
            message: "missing null chunk".into(),
        })?;
    reader.read_object_end()?;

    reader.read_object_end()?;

    Ok(DecodedFixture {
        root_class: root.class_name,
        root_version: root.version,
        root_index: root.index,
        title,
        count,
        byte_val,
        word_val,
        ratio,
        enabled,
        mode,
        tint_rgba,
        pos,
        bounds,
        rot: rotation,
        blob,
        child_name: child.name,
        child_class: child.class_name,
        child_index: child.index,
        child_tag,
        ref_is_reference: ref_hdr.is_reference(),
        ref_target_index: ref_hdr.index,
        null_is_null: null_hdr.is_null(),
    })
}

#[test]
fn byte_cursor_reads_cstr_lines_and_guards_capacity() {
    let mut cur = ByteCursor::new(b"hello\0world\r\nline2\nlast");
    assert_eq!(cur.read_cstr().unwrap(), b"hello");
    assert_eq!(cur.read_line().unwrap(), b"world");
    assert_eq!(cur.read_line().unwrap(), b"line2");
    assert_eq!(cur.read_line().unwrap(), b"last");
    assert!(matches!(
        cur.read_line(),
        Err(CursorError::UnexpectedEof { .. })
    ));

    let mut unterminated = ByteCursor::new(b"no-null-here");
    assert!(matches!(
        unterminated.read_cstr(),
        Err(CursorError::UnexpectedEof { .. })
    ));

    let bomb = ByteCursor::new(&[0u8; 16]);
    assert!(matches!(
        bomb.guarded_capacity(usize::MAX, 4),
        Err(CursorError::InvalidCount { .. })
    ));
    assert!(matches!(
        bomb.guarded_capacity(5, 4),
        Err(CursorError::InvalidCount { .. })
    ));
    assert_eq!(bomb.guarded_capacity(4, 4).unwrap(), 4);
}

#[test]
fn archive_readers_produce_identical_values_across_all_three_encodings() {
    let expected = DecodedFixture {
        root_class: "zCVob".to_string(),
        root_version: 12289,
        root_index: 0,
        title: "OLD_CAMP_GATE".to_string(),
        count: -42,
        byte_val: 200,
        word_val: 65000,
        ratio: 1.25,
        enabled: true,
        mode: 3,
        tint_rgba: [0x11, 0x22, 0x33, 0xFF],
        pos: SourcePoint([100.5, -25.0, 300.25]),
        bounds: SourceAabb {
            min: SourcePoint([-10.0, -20.0, -30.0]),
            max: SourcePoint([40.0, 50.0, 60.0]),
        },
        rot: SourceMat3::from_row_major([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]),
        blob: vec![0xDE, 0xAD, 0xBE, 0xEF],
        child_name: "childA".to_string(),
        child_class: "zCMaterial".to_string(),
        child_index: 1,
        child_tag: "stone".to_string(),
        ref_is_reference: true,
        ref_target_index: 1,
        null_is_null: true,
    };

    for encoding in [
        ArchiveEncoding::Ascii,
        ArchiveEncoding::Binary,
        ArchiveEncoding::BinSafe,
    ] {
        let bytes = build_fixture(encoding);
        let mut reader = open_archive(&bytes).unwrap();
        assert_eq!(reader.header().encoding, encoding);
        assert_eq!(reader.header().version, 1);
        assert_eq!(reader.header().object_count, 4);

        let decoded = decode_fixture(&mut reader).unwrap();
        assert_eq!(
            decoded, expected,
            "decoded fixture mismatch for encoding {encoding:?}"
        );
        assert!(reader.read_object_begin().unwrap().is_none());
    }
}

#[test]
fn archive_readers_truncation_fuzz_rejects_every_prefix_in_all_three_encodings() {
    for encoding in [
        ArchiveEncoding::Ascii,
        ArchiveEncoding::Binary,
        ArchiveEncoding::BinSafe,
    ] {
        let bytes = build_fixture(encoding);
        // Full buffer succeeds.
        {
            let mut reader = open_archive(&bytes).unwrap();
            let _ = decode_fixture(&mut reader).unwrap();
        }

        // For ASCII, a trailing '\n' after the final `[]` is optional; test up to last non-newline byte.
        let strict_len = match encoding {
            ArchiveEncoding::Ascii => bytes
                .iter()
                .rposition(|&b| !b.is_ascii_whitespace())
                .map_or(bytes.len(), |i| i + 1),
            ArchiveEncoding::Binary | ArchiveEncoding::BinSafe => bytes.len(),
        };

        for len in ferrum_testkit::truncation_lengths(strict_len) {
            let res = open_archive(&bytes[..len]).and_then(|mut r| decode_fixture(&mut r));
            assert!(
                res.is_err(),
                "expected error on truncated {encoding:?} archive prefix {len}/{strict_len}"
            );
        }
    }
}

#[test]
fn archive_readers_reject_allocation_bombs_and_corrupt_headers() {
    // 1. BIN_SAFE with u32::MAX hash table size.
    let mut binsafe_bomb =
        b"ZenGin Archive\nver 1\nzCArchiverBinSafe\nBIN_SAFE\nsaveGame 0\nEND\n".to_vec();
    binsafe_bomb.extend_from_slice(&2u32.to_le_bytes()); // bs_version
    binsafe_bomb.extend_from_slice(&1u32.to_le_bytes()); // object_count
    let hash_off = (binsafe_bomb.len() + 4) as u32;
    binsafe_bomb.extend_from_slice(&hash_off.to_le_bytes());
    binsafe_bomb.extend_from_slice(&u32::MAX.to_le_bytes()); // hash_table_size bomb!
    assert!(open_archive(&binsafe_bomb).is_err());

    // 2. BIN_SAFE with out-of-bounds hash_table_offset.
    let mut binsafe_oob =
        b"ZenGin Archive\nver 1\nzCArchiverBinSafe\nBIN_SAFE\nsaveGame 0\nEND\n".to_vec();
    binsafe_oob.extend_from_slice(&2u32.to_le_bytes());
    binsafe_oob.extend_from_slice(&1u32.to_le_bytes());
    binsafe_oob.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    assert!(open_archive(&binsafe_oob).is_err());

    // 3. BINARY with u32::MAX chunk_size.
    let mut binary_bomb =
        b"ZenGin Archive\nver 1\nzCArchiverGeneric\nBINARY\nsaveGame 0\nEND\nobjects 1\nEND\n\n"
            .to_vec();
    binary_bomb.extend_from_slice(&u32::MAX.to_le_bytes());
    binary_bomb.extend_from_slice(&[0u8; 16]);
    let mut reader = open_archive(&binary_bomb).unwrap();
    assert!(reader.read_object_begin().is_err());

    // 4. Unsupported encoding rejected.
    let bad_enc = b"ZenGin Archive\nver 1\nzCArchiverGeneric\nXML\nsaveGame 0\nEND\n";
    assert!(matches!(
        open_archive(bad_enc),
        Err(ArchiveError::UnsupportedEncoding(_))
    ));
}
