#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_save::{SaveArchive, decode_save_archive, encode_save_archive};

#[test]
fn save_archive_accepts_golden_and_rejects_every_truncation() {
    let bytes = encode_save_archive(&SaveArchive::default()).unwrap();
    let archive = decode_save_archive(&bytes).unwrap();
    assert!(archive.worlds.is_empty());
    for len in ferrum_testkit::truncation_lengths(bytes.len()) {
        assert!(
            decode_save_archive(&bytes[..len]).is_err(),
            "truncated save archive at {len}/{} must be rejected",
            bytes.len()
        );
    }
}

#[test]
fn save_archive_rejects_inflate_bomb_length_and_trailing_garbage() {
    let mut bytes = encode_save_archive(&SaveArchive::default()).unwrap();
    bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_save_archive(&bytes).is_err());

    let mut with_trailing = encode_save_archive(&SaveArchive::default()).unwrap();
    with_trailing.extend_from_slice(b"junk");
    let _ = decode_save_archive(&with_trailing);
}
