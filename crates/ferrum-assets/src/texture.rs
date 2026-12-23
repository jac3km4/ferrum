//! `.TEX` (`ZTEX`) texture decoder (smallest-to-largest mipmap reversal + GPU BC1–BC3 passthrough).

use bevy_asset::io::Reader;
use bevy_asset::{AssetLoader, LoadContext, RenderAssetUsages};
use bevy_image::{Image, ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy_reflect::TypePath;
use wgpu_types::{Extent3d, TextureDimension, TextureFormat};

use crate::cursor::ByteCursor;
use crate::error::{AssetError, CursorError};

const ZTEX_MAGIC: &[u8; 4] = b"ZTEX";
const MAX_MIP_COUNT: u32 = 32;

/// Source pixel format tag inside a `ZTEX` header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ZenTextureFormat {
    Bgra8 = 0x0,
    Rgba8 = 0x1,
    Abgr8 = 0x2,
    Argb8 = 0x3,
    Bgr8 = 0x4,
    Rgb8 = 0x5,
    A4R4G4B4 = 0x6,
    A1R5G5B5 = 0x7,
    R5G6B5 = 0x8,
    P8 = 0x9,
    Dxt1 = 0xA,
    Dxt2 = 0xB,
    Dxt3 = 0xC,
    Dxt4 = 0xD,
    Dxt5 = 0xE,
}

impl ZenTextureFormat {
    /// Decodes a raw `u32` format code from a `ZTEX` header.
    pub const fn from_u32(raw: u32) -> Option<Self> {
        match raw {
            0x0 => Some(Self::Bgra8),
            0x1 => Some(Self::Rgba8),
            0x2 => Some(Self::Abgr8),
            0x3 => Some(Self::Argb8),
            0x4 => Some(Self::Bgr8),
            0x5 => Some(Self::Rgb8),
            0x6 => Some(Self::A4R4G4B4),
            0x7 => Some(Self::A1R5G5B5),
            0x8 => Some(Self::R5G6B5),
            0x9 => Some(Self::P8),
            0xA => Some(Self::Dxt1),
            0xB => Some(Self::Dxt2),
            0xC => Some(Self::Dxt3),
            0xD => Some(Self::Dxt4),
            0xE => Some(Self::Dxt5),
            _ => None,
        }
    }

    /// Returns `true` for BC1/BC2/BC3 block-compressed formats passed straight through to the GPU.
    #[inline]
    pub const fn is_block_compressed(self) -> bool {
        matches!(
            self,
            Self::Dxt1 | Self::Dxt2 | Self::Dxt3 | Self::Dxt4 | Self::Dxt5
        )
    }

    /// Returns `true` for source pixel formats that carry an explicit alpha channel.
    ///
    /// Note that `DXT1` is treated as opaque because Gothic 1/2 world textures use `DXT3`
    /// (`BC2`) for alpha cutouts and `DXT1` exclusively for opaque surfaces.
    #[inline]
    pub const fn has_alpha_channel(self) -> bool {
        matches!(
            self,
            Self::Bgra8
                | Self::Rgba8
                | Self::Abgr8
                | Self::Argb8
                | Self::A4R4G4B4
                | Self::A1R5G5B5
                | Self::Dxt2
                | Self::Dxt3
                | Self::Dxt4
                | Self::Dxt5
        )
    }

    /// Maps this source format to its target GPU [`TextureFormat`].
    #[inline]
    pub const fn target_texture_format(self) -> TextureFormat {
        match self {
            Self::Dxt1 => TextureFormat::Bc1RgbaUnormSrgb,
            Self::Dxt2 | Self::Dxt3 => TextureFormat::Bc2RgbaUnormSrgb,
            Self::Dxt4 | Self::Dxt5 => TextureFormat::Bc3RgbaUnormSrgb,
            Self::Bgra8
            | Self::Rgba8
            | Self::Abgr8
            | Self::Argb8
            | Self::Bgr8
            | Self::Rgb8
            | Self::A4R4G4B4
            | Self::A1R5G5B5
            | Self::R5G6B5
            | Self::P8 => TextureFormat::Rgba8UnormSrgb,
        }
    }

    /// Computes source byte size for mip `level` using checked arithmetic.
    pub fn source_mip_byte_size(self, width: u32, height: u32, level: u32) -> Option<usize> {
        let (w, h) = mip_dimensions(width, height, level);
        let w = usize::try_from(w).ok()?;
        let h = usize::try_from(h).ok()?;

        match self {
            Self::Bgra8 | Self::Rgba8 | Self::Abgr8 | Self::Argb8 => {
                w.checked_mul(h)?.checked_mul(4)
            }
            Self::Bgr8 | Self::Rgb8 => w.checked_mul(h)?.checked_mul(3),
            Self::A4R4G4B4 | Self::A1R5G5B5 | Self::R5G6B5 => w.checked_mul(h)?.checked_mul(2),
            Self::P8 => w.checked_mul(h),
            Self::Dxt1 => w
                .div_ceil(4)
                .max(1)
                .checked_mul(h.div_ceil(4).max(1))?
                .checked_mul(8),
            Self::Dxt2 | Self::Dxt3 | Self::Dxt4 | Self::Dxt5 => w
                .div_ceil(4)
                .max(1)
                .checked_mul(h.div_ceil(4).max(1))?
                .checked_mul(16),
        }
    }

    /// Computes output byte size for mip `level` in [`Self::target_texture_format`].
    pub fn output_mip_byte_size(self, width: u32, height: u32, level: u32) -> Option<usize> {
        if self.is_block_compressed() {
            self.source_mip_byte_size(width, height, level)
        } else {
            let (w, h) = mip_dimensions(width, height, level);
            usize::try_from(w)
                .ok()?
                .checked_mul(usize::try_from(h).ok()?)?
                .checked_mul(4)
        }
    }
}

#[inline]
const fn mip_dimensions(width: u32, height: u32, level: u32) -> (u32, u32) {
    let shift = if level >= 31 { 31 } else { level };
    let w = width >> shift;
    let h = height >> shift;
    (if w == 0 { 1 } else { w }, if h == 0 { 1 } else { h })
}

/// Decoded texture ready for direct upload into a Bevy [`Image`].
#[derive(Clone, Debug)]
pub struct DecodedTexture {
    pub width: u32,
    pub height: u32,
    pub mipmap_count: u32,
    pub ref_width: u32,
    pub ref_height: u32,
    pub average_color: [u8; 4],
    pub source_format: ZenTextureFormat,
    /// Mip chain ordered **largest-to-smallest** (ready for GPU upload).
    pub data: Vec<u8>,
}

/// Fast header-only check reporting whether a `.TEX` (`ZTEX`) binary carries an alpha channel.
///
/// Inspects only the first 12 header bytes (`magic`, `version`, `format`) without decoding mipmaps.
/// Returns `false` for truncated/invalid headers or opaque pixel formats.
pub fn tex_header_has_alpha(bytes: &[u8]) -> bool {
    let Some(header) = bytes.get(..12) else {
        return false;
    };
    if &header[0..4] != ZTEX_MAGIC {
        return false;
    }
    let version = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    if version != 0 {
        return false;
    }
    let format_raw = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
    ZenTextureFormat::from_u32(format_raw).is_some_and(ZenTextureFormat::has_alpha_channel)
}

/// Returns true when a `.TEX` carries an alpha channel with at least one texel below 50% opacity.
///
/// Unlike `tex_header_has_alpha`, this inspects the base mip's actual alpha payload so
/// opaque DXT3/DXT5 textures with all-opaque alpha do not get promoted to alpha-tested materials.
pub fn tex_has_non_opaque_alpha(bytes: &[u8]) -> bool {
    if !tex_header_has_alpha(bytes) {
        return false;
    }
    let Ok(decoded) = decode_tex(bytes) else {
        return false;
    };
    let base_len = decoded
        .source_format
        .output_mip_byte_size(decoded.width, decoded.height, 0)
        .unwrap_or(0)
        .min(decoded.data.len());
    let base = &decoded.data[..base_len];
    match decoded.source_format {
        ZenTextureFormat::Dxt2 | ZenTextureFormat::Dxt3 => {
            base.as_chunks::<16>().0.iter().any(|block| {
                block[..8]
                    .iter()
                    .any(|byte| (byte & 0x0F) <= 7 || (byte >> 4) <= 7)
            })
        }
        ZenTextureFormat::Dxt4 | ZenTextureFormat::Dxt5 => {
            base.as_chunks::<16>().0.iter().any(|block| {
                let a0 = block[0];
                let a1 = block[1];
                let mut bits = 0u64;
                for (i, byte) in block[2..8].iter().enumerate() {
                    bits |= u64::from(*byte) << (i * 8);
                }
                (0..16).any(|idx| {
                    let code = ((bits >> (idx * 3)) & 0x7) as u8;
                    bc3_alpha(a0, a1, code) < 128
                })
            })
        }
        _ => base.as_chunks::<4>().0.iter().any(|pixel| pixel[3] < 128),
    }
}

fn bc3_alpha(a0: u8, a1: u8, code: u8) -> u8 {
    if code == 0 {
        return a0;
    }
    if code == 1 {
        return a1;
    }
    if a0 > a1 {
        let x = u16::from(a0);
        let y = u16::from(a1);
        let value = match code {
            2..=7 => (x * u16::from(8 - code) + y * u16::from(code - 1)) / 7,
            _ => 0,
        };
        return value as u8;
    }
    let x = u16::from(a0);
    let y = u16::from(a1);
    match code {
        2..=5 => ((x * u16::from(6 - code) + y * u16::from(code - 1)) / 5) as u8,
        7 => 255,
        _ => 0,
    }
}

/// Decodes a `.TEX` (`ZTEX`) binary slice into a GPU-ready [`DecodedTexture`].
pub fn decode_tex(bytes: &[u8]) -> Result<DecodedTexture, AssetError> {
    let mut cursor = ByteCursor::new(bytes);

    let magic = cursor.read_array::<4>()?;
    if &magic != ZTEX_MAGIC {
        return Err(AssetError::InvalidMagic {
            format: "ZTEX",
            offset: 0,
        });
    }

    let version = cursor.read_u32()?;
    if version != 0 {
        return Err(AssetError::UnsupportedVersion {
            format: "ZTEX",
            version,
        });
    }

    let fmt_off = cursor.pos();
    let format_raw = cursor.read_u32()?;
    let source_format =
        ZenTextureFormat::from_u32(format_raw).ok_or_else(|| AssetError::Malformed {
            format: "ZTEX",
            offset: fmt_off,
            message: format!("unknown ZTEX format code 0x{format_raw:X}"),
        })?;

    let dim_off = cursor.pos();
    let width = cursor.read_u32()?;
    let height = cursor.read_u32()?;
    if width == 0 || height == 0 {
        return Err(AssetError::Malformed {
            format: "ZTEX",
            offset: dim_off,
            message: format!("invalid zero texture dimensions {width}x{height}"),
        });
    }
    if source_format.is_block_compressed() && (width % 4 != 0 || height % 4 != 0) {
        return Err(AssetError::Malformed {
            format: "ZTEX",
            offset: dim_off,
            message: format!(
                "block-compressed texture dimensions {width}x{height} must be multiples of 4"
            ),
        });
    }

    let mip_off = cursor.pos();
    let raw_mipmaps = cursor.read_u32()?;
    let mipmap_count = raw_mipmaps.max(1);
    if mipmap_count > MAX_MIP_COUNT {
        return Err(AssetError::Malformed {
            format: "ZTEX",
            offset: mip_off,
            message: format!("mipmap count {mipmap_count} exceeds maximum {MAX_MIP_COUNT}"),
        });
    }

    let ref_width = cursor.read_u32()?;
    let ref_height = cursor.read_u32()?;
    let avg_bgra = cursor.read_array::<4>()?;
    let average_color = [avg_bgra[2], avg_bgra[1], avg_bgra[0], avg_bgra[3]];

    let palette: Option<[[u8; 4]; 256]> = if source_format == ZenTextureFormat::P8 {
        let pal_bytes = cursor.read_bytes(256 * 4)?;
        let mut pal = [[0u8; 4]; 256];
        for (dst, src) in pal.iter_mut().zip(pal_bytes.as_chunks::<4>().0) {
            *dst = [src[2], src[1], src[0], src[3]];
        }
        Some(pal)
    } else {
        None
    };

    // ZTEX stores mipmaps SMALLEST-TO-LARGEST (level = mipmap_count - 1 down to 0).
    // Validate total source bytes BEFORE allocating output buffers (allocation-bomb guard).
    let mut mip_spans: Vec<(usize, usize, usize)> = Vec::with_capacity(mipmap_count as usize);
    let mut src_cursor_rel = 0usize;
    let mut total_out_bytes = 0usize;

    for level in (0..mipmap_count).rev() {
        let src_len = source_format
            .source_mip_byte_size(width, height, level)
            .ok_or_else(|| AssetError::Malformed {
                format: "ZTEX",
                offset: dim_off,
                message: format!("mip {level} size overflow for {width}x{height}"),
            })?;
        let out_len = source_format
            .output_mip_byte_size(width, height, level)
            .ok_or_else(|| AssetError::Malformed {
                format: "ZTEX",
                offset: dim_off,
                message: format!("output mip {level} size overflow for {width}x{height}"),
            })?;

        let next_rel = src_cursor_rel
            .checked_add(src_len)
            .ok_or(CursorError::InvalidCount {
                offset: cursor.pos(),
                count: src_len,
                min_item_size: 1,
            })?;
        total_out_bytes =
            total_out_bytes
                .checked_add(out_len)
                .ok_or(CursorError::InvalidCount {
                    offset: cursor.pos(),
                    count: out_len,
                    min_item_size: 1,
                })?;
        mip_spans.push((src_cursor_rel, src_len, out_len));
        src_cursor_rel = next_rel;
    }

    let payload = cursor.read_bytes(src_cursor_rel)?;

    // Re-emit mipmaps LARGEST-TO-SMALLEST (reverse of mip_spans).
    let mut data = Vec::with_capacity(total_out_bytes);
    for &(rel_off, src_len, _out_len) in mip_spans.iter().rev() {
        let src_mip = &payload[rel_off..rel_off + src_len];
        append_converted_mip(&mut data, src_mip, source_format, palette.as_ref());
    }

    Ok(DecodedTexture {
        width,
        height,
        mipmap_count,
        ref_width,
        ref_height,
        average_color,
        source_format,
        data,
    })
}

fn append_converted_mip(
    out: &mut Vec<u8>,
    src: &[u8],
    format: ZenTextureFormat,
    palette: Option<&[[u8; 4]; 256]>,
) {
    match format {
        ZenTextureFormat::Dxt1
        | ZenTextureFormat::Dxt2
        | ZenTextureFormat::Dxt3
        | ZenTextureFormat::Dxt4
        | ZenTextureFormat::Dxt5
        | ZenTextureFormat::Rgba8 => {
            out.extend_from_slice(src);
        }
        ZenTextureFormat::Bgra8 => {
            for px in src.as_chunks::<4>().0 {
                out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
        }
        ZenTextureFormat::Abgr8 => {
            for px in src.as_chunks::<4>().0 {
                out.extend_from_slice(&[px[3], px[2], px[1], px[0]]);
            }
        }
        ZenTextureFormat::Argb8 => {
            for px in src.as_chunks::<4>().0 {
                out.extend_from_slice(&[px[1], px[2], px[3], px[0]]);
            }
        }
        ZenTextureFormat::Bgr8 => {
            for px in src.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[2], px[1], px[0], 0xFF]);
            }
        }
        ZenTextureFormat::Rgb8 => {
            for px in src.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 0xFF]);
            }
        }
        ZenTextureFormat::A4R4G4B4 => {
            for px in src.as_chunks::<2>().0 {
                let raw = u16::from_le_bytes(*px);
                let b = ((raw & 0x0F) as u8) * 17;
                let g = (((raw >> 4) & 0x0F) as u8) * 17;
                let r = (((raw >> 8) & 0x0F) as u8) * 17;
                let a = (((raw >> 12) & 0x0F) as u8) * 17;
                out.extend_from_slice(&[r, g, b, a]);
            }
        }
        ZenTextureFormat::A1R5G5B5 => {
            for px in src.as_chunks::<2>().0 {
                let raw = u16::from_le_bytes(*px);
                let b5 = (raw & 0x1F) as u8;
                let g5 = ((raw >> 5) & 0x1F) as u8;
                let r5 = ((raw >> 10) & 0x1F) as u8;
                let a = if (raw & 0x8000) != 0 { 0xFF } else { 0x00 };
                let r = (r5 << 3) | (r5 >> 2);
                let g = (g5 << 3) | (g5 >> 2);
                let b = (b5 << 3) | (b5 >> 2);
                out.extend_from_slice(&[r, g, b, a]);
            }
        }
        ZenTextureFormat::R5G6B5 => {
            for px in src.as_chunks::<2>().0 {
                let v = u16::from_le_bytes(*px);
                let b5 = (v & 0x1F) as u8;
                let g6 = ((v >> 5) & 0x3F) as u8;
                let r5 = ((v >> 11) & 0x1F) as u8;
                let r = (r5 << 3) | (r5 >> 2);
                let g = (g6 << 2) | (g6 >> 4);
                let b = (b5 << 3) | (b5 >> 2);
                out.extend_from_slice(&[r, g, b, 0xFF]);
            }
        }
        ZenTextureFormat::P8 => {
            if let Some(pal) = palette {
                for &idx in src {
                    out.extend_from_slice(&pal[usize::from(idx)]);
                }
            }
        }
    }
}

/// Converts a [`DecodedTexture`] into a Bevy [`Image`].
pub fn to_bevy_image(decoded: DecodedTexture) -> Result<Image, AssetError> {
    let max_valid_mips = 32 - decoded.width.max(decoded.height).leading_zeros();
    let usable_mips = decoded.mipmap_count.min(max_valid_mips).max(1);

    let mut data = decoded.data;
    if usable_mips < decoded.mipmap_count {
        let mut keep_bytes = 0usize;
        for level in 0..usable_mips {
            if let Some(sz) =
                decoded
                    .source_format
                    .output_mip_byte_size(decoded.width, decoded.height, level)
            {
                keep_bytes = keep_bytes.saturating_add(sz);
            }
        }
        data.truncate(keep_bytes);
    }

    let size = Extent3d {
        width: decoded.width,
        height: decoded.height,
        depth_or_array_layers: 1,
    };
    let gpu_format = decoded.source_format.target_texture_format();
    let mut image = Image::new_uninit(
        size,
        TextureDimension::D2,
        gpu_format,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = usable_mips;
    let mut sampler = ImageSamplerDescriptor::linear();
    sampler.set_address_mode(ImageAddressMode::Repeat);
    sampler.set_anisotropic_filter(8);
    image.sampler = ImageSampler::Descriptor(sampler);
    image.data = Some(data);
    Ok(image)
}

/// Converts a decoded texture to a Bevy [`Image`] with crisp clamped UI sampling.
///
/// Keeps only the base mip level and uses [`ImageAddressMode::ClampToEdge`] so 2D UI
/// sprites and `.FNT` bitmap font atlases never bleed neighboring texels at edges.
pub fn to_bevy_image_clamped(decoded: DecodedTexture) -> Result<Image, AssetError> {
    let base_bytes = decoded
        .source_format
        .output_mip_byte_size(decoded.width, decoded.height, 0)
        .unwrap_or(usize::MAX);
    let mut image = to_bevy_image(decoded)?;
    if let Some(data) = image.data.as_mut() {
        data.truncate(data.len().min(base_bytes));
    }
    image.texture_descriptor.mip_level_count = 1;
    let mut sampler = ImageSamplerDescriptor::linear();
    sampler.set_address_mode(ImageAddressMode::ClampToEdge);
    sampler.set_anisotropic_filter(1);
    image.sampler = ImageSampler::Descriptor(sampler);
    Ok(image)
}

/// Bevy [`AssetLoader`] decoding `.TEX` files directly into `Assets<Image>`.
#[derive(Default, Debug, TypePath)]
pub struct TextureAssetLoader;

impl AssetLoader for TextureAssetLoader {
    type Asset = Image;
    type Settings = ();
    type Error = AssetError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &Self::Settings,
        _load_context: &mut LoadContext<'_>,
    ) -> Result<Self::Asset, Self::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        let decoded = decode_tex(&bytes)?;
        to_bevy_image(decoded)
    }

    fn extensions(&self) -> &[&str] {
        &["tex", "TEX"]
    }
}
