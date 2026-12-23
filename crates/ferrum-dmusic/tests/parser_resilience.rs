#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use ferrum_dmusic::error::DmusicError;
use ferrum_dmusic::format::band::Band;
use ferrum_dmusic::format::dls::DlsCollection;
use ferrum_dmusic::format::segment::Segment;
use ferrum_dmusic::format::style::Style;
use ferrum_dmusic::riff::{ByteCursor, RiffReader};

#[test]
fn synthetic_dls_band_style_and_segment_parse() {
    let dls = DlsCollection::parse(&support::build_dls()).unwrap();
    assert_eq!(dls.instruments.len(), 1);
    assert_eq!(dls.waves.len(), 1);
    let mut diag = ferrum_dmusic::DiagnosticLog::default();
    let bank = ferrum_dmusic::synth::bank::compile_dls(&dls, &mut diag);
    assert_eq!(bank.instruments.len(), 1);
    assert_eq!(bank.instruments[0].regions.len(), 1);
    assert!(!bank.samples.is_empty());

    let parsed_band =
        Band::parse(&support::build_dmbd_with_reference("Band", 0, "test.dls")).unwrap();
    assert_eq!(parsed_band.instruments.len(), 1);
    assert_eq!(
        parsed_band.effective_dls_file(&parsed_band.instruments[0]),
        Some("test.dls")
    );

    let style = Style::parse(&support::build_style()).unwrap();
    assert_eq!(style.parts.len(), 1);
    assert_eq!(style.patterns.len(), 1);
    assert_eq!(style.parts[0].notes.len(), 1);
    assert_eq!(style.tempo, 120.0);

    let segment = Segment::parse(&support::build_segment()).unwrap();
    assert!(!segment.events.is_empty());
    assert_eq!(segment.repeats, 0);
    assert_eq!(segment.length, 6144);
}

#[test]
fn every_byte_truncation_fails_gracefully() {
    let samples = [
        support::build_dls(),
        support::build_dmbd_with_reference("Band", 0, "test.dls"),
        support::build_style(),
        support::build_segment(),
    ];
    for bytes in samples {
        for len in ferrum_testkit::truncation_lengths(bytes.len()) {
            let slice = &bytes[..len];
            let parsed = DlsCollection::parse(slice)
                .map(|_| ())
                .or_else(|_| Band::parse(slice).map(|_| ()))
                .or_else(|_| Style::parse(slice).map(|_| ()))
                .or_else(|_| Segment::parse(slice).map(|_| ()));
            assert!(parsed.is_err(), "truncated input at {len} bytes must error");
        }
    }
}

#[test]
fn allocation_bombs_and_malformed_counts_are_rejected() {
    // Huge RIFF child size must fail without allocating.
    let mut bogus = Vec::new();
    bogus.extend_from_slice(b"RIFF");
    bogus.extend_from_slice(&12u32.to_le_bytes());
    bogus.extend_from_slice(b"DLS ");
    let mut bad_chunk = b"LIST".to_vec();
    bad_chunk.extend_from_slice(&u32::MAX.to_le_bytes());
    bad_chunk.extend_from_slice(b"wave");
    let mut huge = bogus.clone();
    huge.extend_from_slice(&bad_chunk);
    let reader = RiffReader::parse(&huge).unwrap();
    let error = reader
        .chunks()
        .next()
        .expect("one malformed chunk")
        .expect_err("oversized LIST must fail");
    assert!(matches!(
        error,
        DmusicError::UnexpectedEof { .. } | DmusicError::InvalidChunkSize { .. }
    ));

    // DLS wave pool chunk with bogus wave payload should not panic.
    let mut bomb_dls = Vec::new();
    bomb_dls.extend_from_slice(b"RIFF");
    let payload = {
        let mut p = Vec::new();
        p.extend_from_slice(b"DLS ");
        let mut ptbl = 4u32.to_le_bytes().to_vec();
        ptbl.extend_from_slice(&u32::MAX.to_le_bytes());
        p.extend_from_slice(&support::chunk(b"ptbl", &ptbl));
        p
    };
    bomb_dls.extend_from_slice(&((payload.len()) as u32).to_le_bytes());
    bomb_dls.extend_from_slice(&payload);
    let err = DlsCollection::parse(&bomb_dls).expect_err("huge pool count must fail");
    assert!(matches!(err, DmusicError::InvalidAllocationCount { .. }));

    // Style note with item_size == 0 must fail rather than divide by zero.
    let style = {
        let mut prth = vec![4, 4];
        prth.extend_from_slice(&2u16.to_le_bytes());
        prth.extend_from_slice(&[0u8; 128 + 16 + 2 + 4]);
        let mut notechunk = 0u32.to_le_bytes().to_vec();
        notechunk.extend_from_slice(&[0u8; 24]);
        let part_payload = {
            let mut p = support::chunk(b"prth", &prth);
            p.extend_from_slice(&support::chunk(b"note", &notechunk));
            p
        };
        let mut sty = Vec::new();
        sty.extend_from_slice(&support::list(b"part", &part_payload));
        support::riff(b"DMST", &sty)
    };
    let error = Style::parse(&style).expect_err("zero item_size must fail");
    assert!(matches!(error, DmusicError::InvalidData { .. }));
}

#[test]
fn utf16_reader_replaces_invalid_surrogates_without_unsafe() {
    let bytes = [0x00, 0xD8, 0x41, 0x00, 0x00, 0x00];
    let mut cursor = ByteCursor::new(&bytes, 0);
    let text = cursor.read_utf16le_zstr().unwrap();
    assert_eq!(text.as_str(), "\u{FFFD}A");
}
