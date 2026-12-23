#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_assets::{DialogueLine, decode_cutscene_lib, decode_fnt};
use glam::Vec2;

#[test]
fn decode_synthetic_cutscene_csl_ascii() {
    let ascii = concat!(
        "ZenGin Archive\n",
        "ver 1\n",
        "zCArchiverGeneric\n",
        "ASCII\n",
        "saveGame 0\n",
        "END\n",
        "objects 7\n",
        "END\n",
        "\n",
        "[% zCCSLib 0 0]\n",
        "\tNumOfItems=int:2\n",
        "\t[% zCCSBlock 0 1]\n",
        "\t\tblockName=string:DIA_Diego_Hello_11_00\n",
        "\t\tnumOfBlocks=int:1\n",
        "\t\tsubBlock0=float:0\n",
        "\t\t[% zCCSAtomicBlock 0 2]\n",
        "\t\t\t[% oCMsgConversation 0 3]\n",
        "\t\t\t\tsubType=enum:0\n",
        "\t\t\t\ttext=string:I'm Diego.\n",
        "\t\t\t\tname=string:DIA_DIEGO_HELLO_11_00.WAV\n",
        "\t\t\t[]\n",
        "\t\t[]\n",
        "\t[]\n",
        "\t[% zCCSBlock 0 4]\n",
        "\t\tblockName=string:DIA_Hero_Reply_15_01\n",
        "\t\tnumOfBlocks=int:1\n",
        "\t\tsubBlock0=float:0\n",
        "\t\t[% zCCSAtomicBlock 0 5]\n",
        "\t\t\t[% oCMsgConversation 0 6]\n",
        "\t\t\t\tsubType=enum:0\n",
        "\t\t\t\ttext=string:I'm not interested in who you are.\n",
        "\t\t\t\tname=string:DIA_HERO_REPLY_15_01.WAV\n",
        "\t\t\t[]\n",
        "\t\t[]\n",
        "\t[]\n",
        "[]\n",
    );

    let lib = decode_cutscene_lib(ascii.as_bytes()).unwrap();
    assert_eq!(lib.len(), 2);
    assert_eq!(
        lib.get("dia_diego_hello_11_00"),
        Some(&DialogueLine {
            text: "I'm Diego.".into(),
            wav_name: "DIA_DIEGO_HELLO_11_00.WAV".into(),
        })
    );
    assert_eq!(
        lib.get("DIA_HERO_REPLY_15_01").unwrap().wav_name.as_str(),
        "DIA_HERO_REPLY_15_01.WAV"
    );
}

#[test]
fn decode_synthetic_fnt_and_reject_malformed() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"1\nFONT_OLD_10_WHITE.TGA\n");
    bytes.extend_from_slice(&14u32.to_le_bytes()); // height
    bytes.extend_from_slice(&3u32.to_le_bytes()); // glyph count
    bytes.extend_from_slice(&[6u8, 8, 10]); // widths
    // uv_min
    for (u, v) in [(0.0f32, 0.0f32), (0.1, 0.0), (0.2, 0.0)] {
        bytes.extend_from_slice(&u.to_le_bytes());
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    // uv_max
    for (u, v) in [(0.1f32, 0.25f32), (0.2, 0.25), (0.3, 0.25)] {
        bytes.extend_from_slice(&u.to_le_bytes());
        bytes.extend_from_slice(&v.to_le_bytes());
    }

    let font = decode_fnt(&bytes).unwrap();
    assert_eq!(font.texture_name.as_str(), "FONT_OLD_10_WHITE.TGA");
    assert_eq!(font.height, 14);
    assert_eq!(font.glyphs.len(), 3);
    assert_eq!(font.glyph(1).unwrap().width, 8);
    assert_eq!(font.glyph(2).unwrap().uv_min, Vec2::new(0.2, 0.0));
    assert_eq!(font.glyph(2).unwrap().uv_max, Vec2::new(0.3, 0.25));

    // Reject bad version
    assert!(decode_fnt(b"2\nBAD.TGA\n").is_err());

    // Reject allocation bomb glyph count
    let mut bomb = Vec::new();
    bomb.extend_from_slice(b"1\nBOMB.TGA\n");
    bomb.extend_from_slice(&16u32.to_le_bytes());
    bomb.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_fnt(&bomb).is_err());
}
