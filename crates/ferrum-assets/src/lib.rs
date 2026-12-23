//! Asset format decoders, zero-copy cursor, archive pull-parser,
//! and Bevy `AssetLoader` registrations.

pub mod archive;
pub mod cursor;
pub mod cutscene;
pub mod error;
pub mod font;
pub mod mesh;
pub mod model_script;
pub mod morph;
pub mod skeleton;
pub mod texture;
pub mod world;

use bevy_app::{App, Plugin};
use bevy_asset::AssetApp;

pub use archive::{
    AnyArchiveReader, ArchiveEncoding, ArchiveHeader, ArchiveReader, AsciiArchiveReader,
    BinSafeArchiveReader, BinaryArchiveReader, ObjectHeader, open_archive,
};
pub use cursor::ByteCursor;
pub use cutscene::{CutsceneLibraryAsset, DialogueLine, decode_cutscene_lib};
pub use error::{ArchiveError, AssetError, CursorError};
pub use font::{BitmapFontAsset, GlyphMetrics, decode_fnt};
pub use mesh::{
    AlphaFunc, CollisionMeshData, CollisionTriangleMeta, MaterialDesc, StaticMeshAsset,
    StaticMeshChunk, SubMeshData, chunk_static_mesh, decode_material, decode_mrm, decode_msh,
    parse_sector_name,
};
pub use model_script::{
    AnimBlendDescriptor, AnimCombineDescriptor, AnimDescriptor, AnimEventTag, AnimMorphEvent,
    AnimPfxEvent, AnimPfxStopEvent, AnimSfxEvent, MdsEventType, MdsFightMode, ModelScriptAsset,
    decode_mds, decode_msb,
};
pub use morph::{MorphAnimation, MorphMeshAsset, decode_mmb};
pub use skeleton::{
    AnimationClipAsset, AnimationSample, BoneData, SkeletonAsset, SkinInfluence, SkinnedModelAsset,
    decode_man, decode_mdh, decode_mdl, decode_mdm,
};
pub use texture::{
    DecodedTexture, TextureAssetLoader, ZenTextureFormat, decode_tex, tex_has_non_opaque_alpha,
    tex_header_has_alpha, to_bevy_image, to_bevy_image_clamped,
};
pub use world::{
    BspNode, BspSector, SkyControllerData, VobData, VobLightData, VobMobsiData, VobTriggerData,
    VobTriggerKind, VobZoneData, VobZoneKind, WayEdgeData, WayNodeData, WorldAsset, decode_zen,
    is_interactive_mobsi_class,
};

/// Registers all Ferrum custom asset types and Bevy `AssetLoader`s.
#[derive(Debug, Default, Clone, Copy)]
pub struct AssetsPlugin;

impl Plugin for AssetsPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<StaticMeshAsset>()
            .init_asset::<WorldAsset>()
            .init_asset::<SkeletonAsset>()
            .init_asset::<SkinnedModelAsset>()
            .init_asset::<AnimationClipAsset>()
            .init_asset::<MorphMeshAsset>()
            .init_asset::<ModelScriptAsset>()
            .init_asset::<BitmapFontAsset>()
            .init_asset::<CutsceneLibraryAsset>()
            .init_asset_loader::<TextureAssetLoader>();
    }
}
