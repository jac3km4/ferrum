//! Camera thumbnail downsampling helpers for save archives.

use crate::format::{THUMBNAIL_HEIGHT, THUMBNAIL_WIDTH};

/// Downsamples an RGBA8 camera capture to the canonical 256x144 thumbnail size using
/// nearest-neighbor sampling. Invalid or empty captures produce an opaque black image.
#[must_use]
pub fn downsample_rgba_to_thumbnail(src: &[u8], src_w: u32, src_h: u32) -> Vec<u8> {
    let tw = THUMBNAIL_WIDTH;
    let th = THUMBNAIL_HEIGHT;
    let pixel_count = (tw * th) as usize;
    let mut out = vec![0u8; pixel_count * 4];
    for px in out.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    if src_w == 0 || src_h == 0 {
        return out;
    }
    let src_pixels = src.len() / 4;
    if src_pixels == 0 {
        return out;
    }
    let max_x = src_w.saturating_sub(1);
    let max_y = src_h.saturating_sub(1);
    for ty in 0..th {
        let sy =
            ((u64::from(ty) * u64::from(max_y)) / u64::from(th.saturating_sub(1).max(1))) as usize;
        for tx in 0..tw {
            let sx = ((u64::from(tx) * u64::from(max_x)) / u64::from(tw.saturating_sub(1).max(1)))
                as usize;
            let src_idx = sy * src_w as usize + sx;
            let dst_idx = (ty * tw + tx) as usize * 4;
            if src_idx < src_pixels {
                let s = &src[src_idx * 4..src_idx * 4 + 4];
                out[dst_idx..dst_idx + 4].copy_from_slice(s);
            }
        }
    }
    out
}

/// Builds a solid opaque RGBA thumbnail (useful as a deterministic fallback).
#[must_use]
pub fn solid_thumbnail(rgb: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity((THUMBNAIL_WIDTH * THUMBNAIL_HEIGHT * 4) as usize);
    for _ in 0..THUMBNAIL_WIDTH * THUMBNAIL_HEIGHT {
        out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    out
}
