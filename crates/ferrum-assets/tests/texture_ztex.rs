#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_assets::{
    AssetError, ZenTextureFormat, decode_tex, tex_header_has_alpha, to_bevy_image,
};
use wgpu_types::TextureFormat;

fn build_synthetic_ztex(
    format: ZenTextureFormat,
    width: u32,
    height: u32,
    mipmap_count: u32,
    palette_bgra: Option<&[[u8; 4]; 256]>,
    mips_smallest_to_largest: &[&[u8]],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"ZTEX");
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(format as u32).to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&mipmap_count.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&[0x33, 0x22, 0x11, 0xFF]); // average color BGRA
    if let Some(pal) = palette_bgra {
        for entry in pal {
            out.extend_from_slice(entry);
        }
    }
    for mip in mips_smallest_to_largest {
        out.extend_from_slice(mip);
    }
    out
}

#[test]
fn ztex_reverses_mipmap_chain_and_swizzles_bgra_to_rgba() {
    // 4x4 (level 0), 2x2 (level 1), 1x1 (level 2) stored SMALLEST-TO-LARGEST.
    let mip2_1x1 = [0x10u8, 0x20, 0x30, 0xFF]; // BGRA -> RGBA [0x30, 0x20, 0x10, 0xFF]
    let mip1_2x2 = [0x01u8, 0x02, 0x03, 0x80].repeat(4);
    let mip0_4x4 = [0xAAu8, 0xBB, 0xCC, 0xDD].repeat(16);

    let raw = build_synthetic_ztex(
        ZenTextureFormat::Bgra8,
        4,
        4,
        3,
        None,
        &[&mip2_1x1, &mip1_2x2, &mip0_4x4],
    );

    let decoded = decode_tex(&raw).unwrap();
    assert_eq!(decoded.width, 4);
    assert_eq!(decoded.height, 4);
    assert_eq!(decoded.mipmap_count, 3);
    assert_eq!(decoded.average_color, [0x11, 0x22, 0x33, 0xFF]);
    assert_eq!(decoded.data.len(), (16 + 4 + 1) * 4);

    // Output must be LARGEST-TO-SMALLEST: mip0 first, then mip1, then mip2.
    assert_eq!(&decoded.data[0..4], &[0xCC, 0xBB, 0xAA, 0xDD]);
    assert_eq!(&decoded.data[64..68], &[0x03, 0x02, 0x01, 0x80]);
    assert_eq!(&decoded.data[80..84], &[0x30, 0x20, 0x10, 0xFF]);

    let img = to_bevy_image(decoded).unwrap();
    assert_eq!(img.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb);
    assert_eq!(img.texture_descriptor.mip_level_count, 3);
    assert_eq!(img.data.as_ref().unwrap().len(), 84);
}

#[test]
fn ztex_dxt1_and_dxt5_passthrough_preserves_compressed_blocks_in_reversed_order() {
    // DXT1 8x8 -> mip0 = 4 blocks * 8B = 32B, mip1 (4x4) = 1 block * 8B = 8B.
    let mip1 = [0x11u8; 8];
    let mip0 = [0x22u8; 32];
    let raw_dxt1 = build_synthetic_ztex(ZenTextureFormat::Dxt1, 8, 8, 2, None, &[&mip1, &mip0]);
    let decoded1 = decode_tex(&raw_dxt1).unwrap();
    assert_eq!(&decoded1.data[0..32], &mip0);
    assert_eq!(&decoded1.data[32..40], &mip1);
    let img1 = to_bevy_image(decoded1).unwrap();
    assert_eq!(
        img1.texture_descriptor.format,
        TextureFormat::Bc1RgbaUnormSrgb
    );
    assert_eq!(img1.texture_descriptor.mip_level_count, 2);

    // DXT5 4x4 -> mip0 = 1 block * 16B = 16B.
    let block5 = [0x5Au8; 16];
    let raw_dxt5 = build_synthetic_ztex(ZenTextureFormat::Dxt5, 4, 4, 1, None, &[&block5]);
    let img5 = to_bevy_image(decode_tex(&raw_dxt5).unwrap()).unwrap();
    assert_eq!(
        img5.texture_descriptor.format,
        TextureFormat::Bc3RgbaUnormSrgb
    );
    assert_eq!(img5.data.as_ref().unwrap().as_slice(), &block5);
}

#[test]
fn ztex_unpacks_16bit_rgb_and_palettized_p8_formats() {
    // R5G6B5: pure red = 0xF800, pure green = 0x07E0, pure blue = 0x001F, white = 0xFFFF.
    let mut r5g6b5 = Vec::new();
    for px in [0xF800u16, 0x07E0, 0x001F, 0xFFFF] {
        r5g6b5.extend_from_slice(&px.to_le_bytes());
    }
    let raw_565 = build_synthetic_ztex(ZenTextureFormat::R5G6B5, 2, 2, 1, None, &[&r5g6b5]);
    let dec_565 = decode_tex(&raw_565).unwrap();
    assert_eq!(
        dec_565.data,
        vec![
            255, 0, 0, 255, // red
            0, 255, 0, 255, // green
            0, 0, 255, 255, // blue
            255, 255, 255, 255, // white
        ]
    );

    // A4R4G4B4: 0xF123 => a=0xF(255), r=0x1(17), g=0x2(34), b=0x3(51)
    let raw_4444 = build_synthetic_ztex(
        ZenTextureFormat::A4R4G4B4,
        1,
        1,
        1,
        None,
        &[&0xF123u16.to_le_bytes()],
    );
    let dec_4444 = decode_tex(&raw_4444).unwrap();
    assert_eq!(dec_4444.data, vec![17, 34, 51, 255]);

    // A1R5G5B5: transparent red (0x7C00) and opaque blue (0x801F).
    let mut a1555 = Vec::new();
    a1555.extend_from_slice(&0x7C00u16.to_le_bytes());
    a1555.extend_from_slice(&0x801Fu16.to_le_bytes());
    let raw_1555 = build_synthetic_ztex(ZenTextureFormat::A1R5G5B5, 2, 1, 1, None, &[&a1555]);
    let dec_1555 = decode_tex(&raw_1555).unwrap();
    assert_eq!(dec_1555.data, vec![255, 0, 0, 0, 0, 0, 255, 255]);

    // P8 palettized (BGRA palette -> RGBA pixels).
    let mut pal = [[0u8; 4]; 256];
    pal[7] = [0x30, 0x20, 0x10, 0xFE];
    let raw_p8 = build_synthetic_ztex(ZenTextureFormat::P8, 1, 1, 1, Some(&pal), &[&[7u8]]);
    let dec_p8 = decode_tex(&raw_p8).unwrap();
    assert_eq!(dec_p8.data, vec![0x10, 0x20, 0x30, 0xFE]);
}

#[test]
fn ztex_truncation_fuzz_and_allocation_bomb_guards() {
    let mip1 = [0x11u8; 8];
    let mip0 = [0x22u8; 32];
    let valid = build_synthetic_ztex(ZenTextureFormat::Dxt1, 8, 8, 2, None, &[&mip1, &mip0]);
    assert!(decode_tex(&valid).is_ok());

    for len in ferrum_testkit::truncation_lengths(valid.len()) {
        assert!(
            decode_tex(&valid[..len]).is_err(),
            "expected error on truncated ZTEX prefix {len}/{}",
            valid.len()
        );
    }

    // Allocation bomb: width = u32::MAX, height = u32::MAX.
    let mut bomb = valid.clone();
    bomb[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    bomb[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_tex(&bomb).is_err());

    // Allocation bomb: mipmap_count = u32::MAX.
    let mut mip_bomb = valid.clone();
    mip_bomb[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_tex(&mip_bomb).is_err());

    // Invalid magic.
    let mut bad_magic = valid;
    bad_magic[0..4].copy_from_slice(b"NOPE");
    assert!(matches!(
        decode_tex(&bad_magic),
        Err(AssetError::InvalidMagic { format: "ZTEX", .. })
    ));
}

#[test]
fn ztex_alpha_channel_classification_and_header_probe() {
    let alpha_formats = [
        ZenTextureFormat::Bgra8,
        ZenTextureFormat::Rgba8,
        ZenTextureFormat::Abgr8,
        ZenTextureFormat::Argb8,
        ZenTextureFormat::A4R4G4B4,
        ZenTextureFormat::A1R5G5B5,
        ZenTextureFormat::Dxt2,
        ZenTextureFormat::Dxt3,
        ZenTextureFormat::Dxt4,
        ZenTextureFormat::Dxt5,
    ];
    let opaque_formats = [
        ZenTextureFormat::Bgr8,
        ZenTextureFormat::Rgb8,
        ZenTextureFormat::R5G6B5,
        ZenTextureFormat::P8,
        ZenTextureFormat::Dxt1,
    ];

    for fmt in alpha_formats {
        assert!(fmt.has_alpha_channel(), "{fmt:?} should report alpha");
        let raw = build_synthetic_ztex(fmt, 4, 4, 1, None, &[]);
        assert!(
            tex_header_has_alpha(&raw),
            "{fmt:?} header probe should be true"
        );
    }
    for fmt in opaque_formats {
        assert!(!fmt.has_alpha_channel(), "{fmt:?} should be opaque");
        let raw = build_synthetic_ztex(fmt, 4, 4, 1, None, &[]);
        assert!(
            !tex_header_has_alpha(&raw),
            "{fmt:?} header probe should be false"
        );
    }

    // Truncated, bad magic, bad version, and unknown format code all safely return false.
    let dxt3 = build_synthetic_ztex(ZenTextureFormat::Dxt3, 4, 4, 1, None, &[]);
    assert!(!tex_header_has_alpha(&dxt3[..11]));
    let mut bad_magic = dxt3.clone();
    bad_magic[0..4].copy_from_slice(b"NOPE");
    assert!(!tex_header_has_alpha(&bad_magic));
    let mut bad_ver = dxt3.clone();
    bad_ver[4..8].copy_from_slice(&1u32.to_le_bytes());
    assert!(!tex_header_has_alpha(&bad_ver));
    let mut bad_fmt = dxt3;
    bad_fmt[8..12].copy_from_slice(&0xFFu32.to_le_bytes());
    assert!(!tex_header_has_alpha(&bad_fmt));
}
