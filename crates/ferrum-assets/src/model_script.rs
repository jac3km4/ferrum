//! `.MSB` (binary) and `.MDS` (text) model script descriptors and all 22 event tag kinds.

use bevy_asset::Asset;
use bevy_reflect::TypePath;
use compact_str::CompactString;

use crate::cursor::ByteCursor;
use crate::error::AssetError;

const MSB_CHUNK_MESH_AND_TREE: u16 = 0xF300;
const MSB_CHUNK_REGISTER_MESH: u16 = 0xF400;
const MSB_CHUNK_ANIMATION: u16 = 0xF520;
const MSB_CHUNK_ANIMATION_ALIAS: u16 = 0xF530;
const MSB_CHUNK_ANIMATION_BLEND: u16 = 0xF540;
const MSB_CHUNK_ANIMATION_COMBINE: u16 = 0xF570;
const MSB_CHUNK_ANIMATION_DISABLE: u16 = 0xF580;
const MSB_CHUNK_MODEL_TAG: u16 = 0xF590;
const MSB_CHUNK_EVENT_SFX: u16 = 0xF5A1;
const MSB_CHUNK_EVENT_SFX_GROUND: u16 = 0xF5A2;
const MSB_CHUNK_EVENT_TAG: u16 = 0xF5A3;
const MSB_CHUNK_EVENT_PFX: u16 = 0xF5A4;
const MSB_CHUNK_EVENT_PFX_STOP: u16 = 0xF5A5;
const MSB_CHUNK_EVENT_MM_ANI: u16 = 0xF5A9;
const MSB_CHUNK_END: u16 = 0xFFFF;

/// All 22 model-script event tag types defined by `ZenGin` `.MDS`/`.MSB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MdsEventType {
    Unknown,
    CreateItem,
    InsertItem,
    RemoveItem,
    DestroyItem,
    PlaceItem,
    ExchangeItem,
    SetFightMode,
    PlaceMunition,
    RemoveMunition,
    DrawSound,
    UndrawSound,
    SwapMesh,
    DrawTorch,
    InventoryTorch,
    DropTorch,
    HitLimb,
    HitDirection,
    DamageMultiplier,
    ParryFrame,
    OptimalFrame,
    HitEnd,
    ComboWindow,
}

/// Fight-mode payload attached to [`MdsEventType::SetFightMode`] tags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MdsFightMode {
    #[default]
    None,
    Fist,
    SingleHanded,
    DualHanded,
    Bow,
    Crossbow,
    Magic,
}

/// Frame-synchronized tag attached to an animation sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimEventTag {
    pub frame: i32,
    pub kind: MdsEventType,
    pub slot_a: CompactString,
    pub slot_b: CompactString,
    pub item: CompactString,
    pub fight_mode: Option<MdsFightMode>,
    pub frames: Vec<i32>,
    pub attached: bool,
}

/// Sound effect triggered at a specific animation frame.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimSfxEvent {
    pub frame: i32,
    pub name: CompactString,
    pub range: f32,
    pub empty_slot: bool,
    pub ground_material: bool,
}

/// Particle effect start event triggered at a specific animation frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimPfxEvent {
    pub frame: i32,
    pub index: i32,
    pub name: CompactString,
    pub position: CompactString,
    pub attached: bool,
}

/// Particle effect stop event triggered at a specific animation frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnimPfxStopEvent {
    pub frame: i32,
    pub index: i32,
}

/// Morph mesh animation start event triggered at a specific animation frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimMorphEvent {
    pub frame: i32,
    pub animation: CompactString,
    pub node: CompactString,
}

/// Blend-only transition descriptor (`aniBlend`).
#[derive(Clone, Debug, PartialEq)]
pub struct AnimBlendDescriptor {
    pub name: CompactString,
    pub next: CompactString,
    pub blend_in: f32,
    pub blend_out: f32,
}

/// Directional `Comb` blend-tree animation descriptor (`aniComb`).
#[derive(Clone, Debug, PartialEq)]
pub struct AnimCombineDescriptor {
    pub name: CompactString,
    pub layer: u32,
    pub next: CompactString,
    pub blend_in: f32,
    pub blend_out: f32,
    pub flags: CompactString,
    pub model: CompactString,
    pub last_frame: i32,
}

/// Descriptor for a single animation sequence or alias in a model script.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimDescriptor {
    pub name: CompactString,
    pub layer: u32,
    pub next: CompactString,
    pub blend_in: f32,
    pub blend_out: f32,
    pub flags: CompactString,
    pub model: CompactString,
    pub reverse: bool,
    pub alias_of: Option<CompactString>,
    pub first_frame: i32,
    pub last_frame: i32,
    pub fps: f32,
    pub speed: f32,
    pub collision_volume_scale: f32,
    pub tags: Vec<AnimEventTag>,
    pub sfx: Vec<AnimSfxEvent>,
    pub pfx: Vec<AnimPfxEvent>,
    pub pfx_stop: Vec<AnimPfxStopEvent>,
    pub morph: Vec<AnimMorphEvent>,
}

/// Unified decoded model script produced identically by `.MSB` and `.MDS` decoders.
#[derive(Asset, TypePath, Clone, Debug, Default)]
pub struct ModelScriptAsset {
    pub skeleton_name: CompactString,
    pub disable_mesh: bool,
    pub registered_meshes: Vec<CompactString>,
    pub animations: Vec<AnimDescriptor>,
    pub blends: Vec<AnimBlendDescriptor>,
    pub combinations: Vec<AnimCombineDescriptor>,
    pub disabled_animations: Vec<CompactString>,
    pub model_tags: Vec<CompactString>,
}

impl ModelScriptAsset {
    /// Finds an animation or alias descriptor by ASCII case-insensitive name.
    pub fn find_anim(&self, name: &str) -> Option<&AnimDescriptor> {
        self.animations
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
    }

    /// Finds an `aniBlend` descriptor by ASCII case-insensitive name.
    pub fn find_blend(&self, name: &str) -> Option<&AnimBlendDescriptor> {
        self.blends
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case(name))
    }

    /// Finds an `aniComb` descriptor by ASCII case-insensitive name.
    pub fn find_comb(&self, name: &str) -> Option<&AnimCombineDescriptor> {
        self.combinations
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Returns `true` if `name` is explicitly disabled in this script/overlay.
    pub fn is_disabled(&self, name: &str) -> bool {
        self.disabled_animations
            .iter()
            .any(|d| d.eq_ignore_ascii_case(name))
    }
}

/// Decodes a compiled binary `.MSB` model script.
pub fn decode_msb(bytes: &[u8]) -> Result<ModelScriptAsset, AssetError> {
    let mut c = ByteCursor::new(bytes);
    let mut script = ModelScriptAsset::default();
    let mut current_ani_idx: Option<usize> = None;
    let mut saw_end = false;

    if bytes.len() < 6 {
        return Err(AssetError::Malformed {
            format: "MSB",
            offset: 0,
            message: "missing chunk header".into(),
        });
    }
    while c.remaining() >= 6 {
        let chunk_type = c.read_u16()?;
        let chunk_size = c.read_u32()? as usize;
        let payload_start = c.pos();
        let chunk_end =
            payload_start
                .checked_add(chunk_size)
                .ok_or_else(|| AssetError::Malformed {
                    format: "MSB",
                    offset: payload_start,
                    message: "chunk size overflow".into(),
                })?;
        if chunk_end > c.len() {
            return Err(AssetError::Malformed {
                format: "MSB",
                offset: payload_start,
                message: format!(
                    "chunk 0x{chunk_type:04X} size {chunk_size} exceeds file length {}",
                    c.len()
                ),
            });
        }

        match chunk_type {
            MSB_CHUNK_MESH_AND_TREE => {
                script.disable_mesh = c.read_u32()? != 0;
                script.skeleton_name = read_line(&mut c, false)?;
            }
            MSB_CHUNK_REGISTER_MESH => {
                script.registered_meshes.push(read_line(&mut c, true)?);
            }
            MSB_CHUNK_ANIMATION => {
                let name = read_line(&mut c, false)?;
                let layer = c.read_u32()?;
                let next = read_line(&mut c, false)?;
                let blend_in = c.read_f32()?;
                let blend_out = c.read_f32()?;
                let flags = read_line(&mut c, false)?;
                let model = read_line(&mut c, false)?;
                let dir = read_line(&mut c, false)?;
                let reverse = dir.starts_with('R') || dir.starts_with('r');
                let first_frame = c.read_i32()?;
                let last_frame = c.read_i32()?;
                let fps = c.read_f32()?;
                let speed = c.read_f32()?;
                let collision_volume_scale = c.read_f32()?;

                let idx = script.animations.len();
                script.animations.push(AnimDescriptor {
                    name,
                    layer,
                    next,
                    blend_in,
                    blend_out,
                    flags,
                    model,
                    reverse,
                    alias_of: None,
                    first_frame,
                    last_frame,
                    fps,
                    speed,
                    collision_volume_scale,
                    tags: Vec::new(),
                    sfx: Vec::new(),
                    pfx: Vec::new(),
                    pfx_stop: Vec::new(),
                    morph: Vec::new(),
                });
                current_ani_idx = Some(idx);
            }
            MSB_CHUNK_ANIMATION_ALIAS => {
                current_ani_idx = None;
                let name = read_line(&mut c, false)?;
                let layer = c.read_u32()?;
                let next = read_line(&mut c, false)?;
                let blend_in = c.read_f32()?;
                let blend_out = c.read_f32()?;
                let flags = read_line(&mut c, false)?;
                let alias = read_line(&mut c, false)?;
                let dir = read_line(&mut c, false)?;
                let reverse = dir.starts_with('R') || dir.starts_with('r');

                script.animations.push(AnimDescriptor {
                    name,
                    layer,
                    next,
                    blend_in,
                    blend_out,
                    flags,
                    model: CompactString::default(),
                    reverse,
                    alias_of: Some(alias),
                    first_frame: 0,
                    last_frame: 0,
                    fps: 25.0,
                    speed: 0.0,
                    collision_volume_scale: 1.0,
                    tags: Vec::new(),
                    sfx: Vec::new(),
                    pfx: Vec::new(),
                    pfx_stop: Vec::new(),
                    morph: Vec::new(),
                });
            }
            MSB_CHUNK_ANIMATION_BLEND => {
                let name = read_line(&mut c, false)?;
                let next = read_line(&mut c, false)?;
                let blend_in = c.read_f32()?;
                let blend_out = c.read_f32()?;
                script.blends.push(AnimBlendDescriptor {
                    name,
                    next,
                    blend_in,
                    blend_out,
                });
            }
            MSB_CHUNK_ANIMATION_COMBINE => {
                let name = read_line(&mut c, false)?;
                let layer = c.read_u32()?;
                let next = read_line(&mut c, false)?;
                let blend_in = c.read_f32()?;
                let blend_out = c.read_f32()?;
                let flags = read_line(&mut c, false)?;
                let model = read_line(&mut c, false)?;
                let last_frame = c.read_i32()?;
                script.combinations.push(AnimCombineDescriptor {
                    name,
                    layer,
                    next,
                    blend_in,
                    blend_out,
                    flags,
                    model,
                    last_frame,
                });
            }
            MSB_CHUNK_ANIMATION_DISABLE => {
                script.disabled_animations.push(read_line(&mut c, false)?);
            }
            MSB_CHUNK_MODEL_TAG => {
                let _unused = c.read_i32()?;
                let _event_type = read_line(&mut c, false)?;
                let bone = read_line(&mut c, true)?;
                script.model_tags.push(bone);
            }
            MSB_CHUNK_EVENT_SFX => {
                let frame = c.read_i32()?;
                let name = read_line(&mut c, false)?;
                let range = c.read_f32()?;
                let empty_slot = c.read_u32()? != 0;
                if let Some(idx) = current_ani_idx {
                    script.animations[idx].sfx.push(AnimSfxEvent {
                        frame,
                        name,
                        range,
                        empty_slot,
                        ground_material: false,
                    });
                }
            }
            MSB_CHUNK_EVENT_SFX_GROUND => {
                let frame = c.read_i32()?;
                let name = read_line(&mut c, false)?;
                let range = c.read_f32()?;
                let empty_slot = c.read_u32()? != 0;
                if let Some(idx) = current_ani_idx {
                    script.animations[idx].sfx.push(AnimSfxEvent {
                        frame,
                        name,
                        range,
                        empty_slot,
                        ground_material: true,
                    });
                }
            }
            MSB_CHUNK_EVENT_TAG => {
                let frame = c.read_i32()?;
                let event_type_str = read_line(&mut c, false)?;
                let kind = parse_event_type(&event_type_str);
                let (a, b) = match kind {
                    MdsEventType::CreateItem
                    | MdsEventType::ExchangeItem
                    | MdsEventType::SwapMesh => {
                        let a = read_line(&mut c, true)?;
                        let b = read_line(&mut c, true)?;
                        (Some(a), Some(b))
                    }
                    MdsEventType::InsertItem
                    | MdsEventType::PlaceMunition
                    | MdsEventType::SetFightMode
                    | MdsEventType::HitLimb
                    | MdsEventType::HitDirection
                    | MdsEventType::DrawSound
                    | MdsEventType::UndrawSound
                    | MdsEventType::RemoveMunition
                    | MdsEventType::DestroyItem
                    | MdsEventType::InventoryTorch
                    | MdsEventType::RemoveItem
                    | MdsEventType::DamageMultiplier
                    | MdsEventType::ParryFrame
                    | MdsEventType::OptimalFrame
                    | MdsEventType::HitEnd
                    | MdsEventType::ComboWindow => {
                        let a = if c.pos() < chunk_end {
                            Some(read_line(&mut c, true)?)
                        } else {
                            None
                        };
                        (a, None)
                    }
                    _ => (None, None),
                };
                let tag = make_event_tag(frame, kind, a, b, false);
                if let Some(idx) = current_ani_idx {
                    script.animations[idx].tags.push(tag);
                }
            }
            MSB_CHUNK_EVENT_PFX => {
                let frame = c.read_i32()?;
                let index = c.read_i32()?;
                let name = read_line(&mut c, false)?;
                let position = read_line(&mut c, false)?;
                let attached = c.read_u32()? != 0;
                if let Some(idx) = current_ani_idx {
                    script.animations[idx].pfx.push(AnimPfxEvent {
                        frame,
                        index,
                        name,
                        position,
                        attached,
                    });
                }
            }
            MSB_CHUNK_EVENT_PFX_STOP => {
                let frame = c.read_i32()?;
                let index = c.read_i32()?;
                if let Some(idx) = current_ani_idx {
                    script.animations[idx]
                        .pfx_stop
                        .push(AnimPfxStopEvent { frame, index });
                }
            }
            MSB_CHUNK_EVENT_MM_ANI => {
                let frame = c.read_i32()?;
                let animation = read_line(&mut c, false)?;
                let node = read_line(&mut c, false)?;
                let _unused1 = c.read_f32()?;
                let _unused2 = c.read_f32()?;
                if let Some(idx) = current_ani_idx {
                    script.animations[idx].morph.push(AnimMorphEvent {
                        frame,
                        animation,
                        node,
                    });
                }
            }
            MSB_CHUNK_END => {
                saw_end = true;
                c.seek(chunk_end)?;
                break;
            }
            _ => {}
        }

        c.seek(chunk_end)?;
    }
    if !saw_end {
        return Err(AssetError::Malformed {
            format: "MSB",
            offset: c.pos(),
            message: "missing MSB end chunk".into(),
        });
    }

    Ok(script)
}

/// Decodes a text `.MDS` model script.
pub fn decode_mds(source: &str) -> Result<ModelScriptAsset, AssetError> {
    let mut parser = MdsParser::new(source);
    parser.parse_script()
}

fn parse_event_type(raw: &str) -> MdsEventType {
    match raw.trim().to_ascii_uppercase().as_str() {
        "DEF_CREATE_ITEM" => MdsEventType::CreateItem,
        "DEF_INSERT_ITEM" => MdsEventType::InsertItem,
        "DEF_REMOVE_ITEM" => MdsEventType::RemoveItem,
        "DEF_DESTROY_ITEM" => MdsEventType::DestroyItem,
        "DEF_PLACE_ITEM" => MdsEventType::PlaceItem,
        "DEF_EXCHANGE_ITEM" => MdsEventType::ExchangeItem,
        "DEF_FIGHTMODE" => MdsEventType::SetFightMode,
        "DEF_PLACE_MUNITION" => MdsEventType::PlaceMunition,
        "DEF_REMOVE_MUNITION" => MdsEventType::RemoveMunition,
        "DEF_DRAWSOUND" => MdsEventType::DrawSound,
        "DEF_UNDRAWSOUND" => MdsEventType::UndrawSound,
        "DEF_SWAPMESH" => MdsEventType::SwapMesh,
        "DEF_DRAWTORCH" => MdsEventType::DrawTorch,
        "DEF_INV_TORCH" => MdsEventType::InventoryTorch,
        "DEF_DROP_TORCH" => MdsEventType::DropTorch,
        "DEF_HIT_LIMB" | "HIT_LIMB" => MdsEventType::HitLimb,
        "DEF_HIT_DIR" | "DEF_DIR" => MdsEventType::HitDirection,
        "DEF_DAM_MULTIPLY" => MdsEventType::DamageMultiplier,
        "DEF_PAR_FRAME" => MdsEventType::ParryFrame,
        "DEF_OPT_FRAME" => MdsEventType::OptimalFrame,
        "DEF_HIT_END" => MdsEventType::HitEnd,
        "DEF_WINDOW" => MdsEventType::ComboWindow,
        _ => MdsEventType::Unknown,
    }
}

fn parse_fight_mode(raw: &str) -> MdsFightMode {
    match raw.trim().to_ascii_uppercase().as_str() {
        "FIST" => MdsFightMode::Fist,
        "1H" => MdsFightMode::SingleHanded,
        "2H" => MdsFightMode::DualHanded,
        "BOW" => MdsFightMode::Bow,
        "CBOW" => MdsFightMode::Crossbow,
        "MAG" => MdsFightMode::Magic,
        _ => MdsFightMode::None,
    }
}

fn make_event_tag(
    frame: i32,
    kind: MdsEventType,
    a: Option<CompactString>,
    b: Option<CompactString>,
    attached: bool,
) -> AnimEventTag {
    let mut tag = AnimEventTag {
        frame,
        kind,
        slot_a: CompactString::default(),
        slot_b: CompactString::default(),
        item: CompactString::default(),
        fight_mode: None,
        frames: Vec::new(),
        attached,
    };

    match kind {
        MdsEventType::CreateItem | MdsEventType::ExchangeItem => {
            tag.slot_a = a.unwrap_or_default();
            tag.item = b.unwrap_or_default();
        }
        MdsEventType::SwapMesh => {
            tag.slot_a = a.unwrap_or_default();
            tag.slot_b = b.unwrap_or_default();
        }
        MdsEventType::SetFightMode => {
            tag.fight_mode = Some(parse_fight_mode(a.as_deref().unwrap_or("")));
        }
        MdsEventType::DamageMultiplier
        | MdsEventType::ParryFrame
        | MdsEventType::OptimalFrame
        | MdsEventType::HitEnd
        | MdsEventType::ComboWindow => {
            if let Some(list) = a {
                for tok in list.split_whitespace() {
                    if let Ok(v) = tok.parse::<i32>() {
                        tag.frames.push(v);
                    }
                }
            }
        }
        _ => {
            tag.slot_a = a.unwrap_or_default();
        }
    }

    tag
}

fn read_line(c: &mut ByteCursor<'_>, skip_ws: bool) -> Result<CompactString, AssetError> {
    let raw = c.read_zen_line(skip_ws)?;
    Ok(CompactString::from(String::from_utf8_lossy(raw).as_ref()))
}

// ============================= .MDS Text Parser ============================= //

#[derive(Clone, Debug, PartialEq)]
enum MdsTok {
    Keyword(CompactString),
    String(CompactString),
    Int(i32),
    Float(f32),
    LBrace,
    RBrace,
    Colon,
    Eof,
}

struct MdsParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    peeked: Option<MdsTok>,
}

impl<'a> MdsParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            pos: 0,
            peeked: None,
        }
    }

    fn peek(&mut self) -> MdsTok {
        if let Some(tok) = &self.peeked {
            return tok.clone();
        }
        let tok = self.lex_next();
        self.peeked = Some(tok.clone());
        tok
    }

    fn next_tok(&mut self) -> MdsTok {
        if let Some(tok) = self.peeked.take() {
            return tok;
        }
        self.lex_next()
    }

    fn lex_next(&mut self) -> MdsTok {
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;

            // Parens and semicolons are insignificant in ZenGin MDS files.
            if b.is_ascii_whitespace() || matches!(b, b'(' | b')' | b';') {
                continue;
            }

            // Line comments `// ...`
            if b == b'/' && self.bytes.get(self.pos) == Some(&b'/') {
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
                continue;
            }

            if b == b'{' {
                return MdsTok::LBrace;
            }
            if b == b'}' {
                return MdsTok::RBrace;
            }
            if b == b':' {
                return MdsTok::Colon;
            }

            // Quoted string
            if b == b'"' {
                let start = self.pos;
                while self.pos < self.bytes.len()
                    && self.bytes[self.pos] != b'"'
                    && self.bytes[self.pos] != b'\n'
                {
                    self.pos += 1;
                }
                let mut s = String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned();
                if self.pos < self.bytes.len() && self.bytes[self.pos] == b'"' {
                    self.pos += 1;
                } else if s.trim_end().ends_with(')') {
                    let trimmed_len = s.trim_end().len();
                    s.truncate(trimmed_len - 1);
                }
                return MdsTok::String(CompactString::from(s));
            }

            // Number (int or float)
            if b.is_ascii_digit()
                || (b == b'-' && self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit))
            {
                let start = self.pos - 1;
                let mut is_float = false;
                while self.pos < self.bytes.len() {
                    let nb = self.bytes[self.pos];
                    if nb.is_ascii_digit() {
                        self.pos += 1;
                    } else if nb == b'.' && !is_float {
                        is_float = true;
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                let text = std::str::from_utf8(&self.bytes[start..self.pos]).unwrap_or("0");
                if is_float {
                    return MdsTok::Float(text.parse::<f32>().unwrap_or(0.0));
                }
                return MdsTok::Int(text.parse::<i32>().unwrap_or(0));
            }

            // Keyword / identifier / flags (e.g. `M.`, `FPS`, `ani`, `*`)
            if b.is_ascii_alphabetic() || matches!(b, b'*' | b'_' | b'.') {
                let start = self.pos - 1;
                while self.pos < self.bytes.len() {
                    let nb = self.bytes[self.pos];
                    if nb.is_ascii_alphanumeric() || matches!(nb, b'_' | b'-' | b'.') {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&self.bytes[start..self.pos]);
                return MdsTok::Keyword(CompactString::from(text.as_ref()));
            }
        }
        MdsTok::Eof
    }

    fn err(&self, msg: impl Into<String>) -> AssetError {
        AssetError::Malformed {
            format: "MDS",
            offset: self.pos,
            message: msg.into(),
        }
    }

    fn expect_string(&mut self) -> Result<CompactString, AssetError> {
        match self.next_tok() {
            MdsTok::String(s) | MdsTok::Keyword(s) => Ok(s),
            other => Err(self.err(format!("expected string, got {other:?}"))),
        }
    }

    fn maybe_string(&mut self) -> Option<CompactString> {
        if matches!(self.peek(), MdsTok::String(_))
            && let MdsTok::String(s) = self.next_tok()
        {
            return Some(s);
        }
        None
    }

    fn expect_int(&mut self) -> Result<i32, AssetError> {
        match self.next_tok() {
            MdsTok::Int(v) => Ok(v),
            MdsTok::Float(v) => Ok(v as i32),
            other => Err(self.err(format!("expected integer, got {other:?}"))),
        }
    }

    fn maybe_int(&mut self) -> Option<i32> {
        if matches!(self.peek(), MdsTok::Int(_))
            && let MdsTok::Int(v) = self.next_tok()
        {
            return Some(v);
        }
        None
    }

    fn expect_number(&mut self) -> Result<f32, AssetError> {
        match self.next_tok() {
            MdsTok::Float(v) => Ok(v),
            MdsTok::Int(v) => Ok(v as f32),
            other => Err(self.err(format!("expected number, got {other:?}"))),
        }
    }

    fn maybe_number(&mut self) -> Option<f32> {
        match self.peek() {
            MdsTok::Float(_) | MdsTok::Int(_) => self.expect_number().ok(),
            _ => None,
        }
    }

    fn maybe_keyword_eq(&mut self, expected: &str) -> bool {
        if let MdsTok::Keyword(kw) = self.peek()
            && kw.eq_ignore_ascii_case(expected)
        {
            let _ = self.next_tok();
            return true;
        }
        false
    }

    fn maybe_named_number(&mut self, label: &str) -> Option<f32> {
        if let MdsTok::Keyword(kw) = self.peek()
            && kw.eq_ignore_ascii_case(label)
        {
            let _ = self.next_tok();
            if matches!(self.peek(), MdsTok::Colon) {
                let _ = self.next_tok();
            }
            return self.maybe_number();
        }
        None
    }

    fn expect_flags(&mut self) -> Result<CompactString, AssetError> {
        let flags = match self.next_tok() {
            MdsTok::Keyword(s) | MdsTok::String(s) => s,
            other => return Err(self.err(format!("expected flags, got {other:?}"))),
        };
        // Vanilla Gothic 1 `.MDS` quirk: `:` sometimes appears instead of `.` in flags (e.g. `M:`).
        if matches!(self.peek(), MdsTok::Colon) {
            let _ = self.next_tok();
        }
        Ok(flags)
    }

    fn skip_braced_block(&mut self) {
        if !matches!(self.peek(), MdsTok::LBrace) {
            return;
        }
        let _ = self.next_tok();
        let mut depth = 1usize;
        while depth > 0 {
            match self.next_tok() {
                MdsTok::LBrace => depth += 1,
                MdsTok::RBrace => depth -= 1,
                MdsTok::Eof => break,
                _ => {}
            }
        }
    }

    fn parse_script(&mut self) -> Result<ModelScriptAsset, AssetError> {
        let mut script = ModelScriptAsset::default();
        while self.peek() != MdsTok::Eof {
            let tok = self.next_tok();
            if let MdsTok::Keyword(kw) = tok {
                if kw.eq_ignore_ascii_case("Model") {
                    let _model_name = self.maybe_string();
                    if matches!(self.peek(), MdsTok::LBrace) {
                        let _ = self.next_tok();
                    }
                    self.parse_model_body(&mut script)?;
                } else if kw.eq_ignore_ascii_case("meshAndTree") {
                    script.skeleton_name = self.expect_string()?;
                    script.disable_mesh = self.maybe_keyword_eq("DONT_USE_MESH");
                } else if kw.eq_ignore_ascii_case("registerMesh") {
                    script.registered_meshes.push(self.expect_string()?);
                } else if kw.eq_ignore_ascii_case("aniEnum") {
                    self.parse_ani_enum(&mut script)?;
                }
            }
        }
        Ok(script)
    }

    fn parse_model_body(&mut self, script: &mut ModelScriptAsset) -> Result<(), AssetError> {
        loop {
            match self.peek() {
                MdsTok::RBrace => {
                    let _ = self.next_tok();
                    return Ok(());
                }
                MdsTok::Eof => return Ok(()),
                MdsTok::Keyword(kw) => {
                    let _ = self.next_tok();
                    if kw.eq_ignore_ascii_case("meshAndTree") {
                        script.skeleton_name = self.expect_string()?;
                        script.disable_mesh = self.maybe_keyword_eq("DONT_USE_MESH");
                    } else if kw.eq_ignore_ascii_case("registerMesh") {
                        script.registered_meshes.push(self.expect_string()?);
                    } else if kw.eq_ignore_ascii_case("aniEnum") {
                        self.parse_ani_enum(script)?;
                    }
                }
                _ => {
                    let _ = self.next_tok();
                }
            }
        }
    }

    fn parse_ani_enum(&mut self, script: &mut ModelScriptAsset) -> Result<(), AssetError> {
        if matches!(self.peek(), MdsTok::LBrace) {
            let _ = self.next_tok();
        }
        loop {
            match self.peek() {
                MdsTok::RBrace => {
                    let _ = self.next_tok();
                    return Ok(());
                }
                MdsTok::Eof => return Ok(()),
                MdsTok::Keyword(kw) => {
                    let _ = self.next_tok();
                    if kw.eq_ignore_ascii_case("ani") {
                        let ani = self.parse_ani()?;
                        script.animations.push(ani);
                    } else if kw.eq_ignore_ascii_case("aniAlias") {
                        let alias = self.parse_ani_alias()?;
                        script.animations.push(alias);
                    } else if kw.eq_ignore_ascii_case("aniBlend") {
                        let blend = self.parse_ani_blend()?;
                        script.blends.push(blend);
                    } else if kw.eq_ignore_ascii_case("aniComb") {
                        let comb = self.parse_ani_comb()?;
                        script.combinations.push(comb);
                    } else if kw.eq_ignore_ascii_case("aniDisable") {
                        script.disabled_animations.push(self.expect_string()?);
                    } else if kw.eq_ignore_ascii_case("modelTag") {
                        let _tag_kind = self.expect_string()?;
                        let bone = self.expect_string()?;
                        script.model_tags.push(bone);
                    } else if kw.eq_ignore_ascii_case("aniMaxFPS") {
                        let _ = self.maybe_number();
                    }
                }
                _ => {
                    let _ = self.next_tok();
                }
            }
        }
    }

    fn parse_ani(&mut self) -> Result<AnimDescriptor, AssetError> {
        let name = self.expect_string()?;
        let layer = self.expect_int()? as u32;
        let next = self.expect_string()?;
        let blend_in = self.expect_number()?;
        let blend_out = self.expect_number()?;
        let flags = self.expect_flags()?;
        let model = self.expect_string()?;
        let dir = self.expect_flags()?;
        let reverse = dir.eq_ignore_ascii_case("R");
        let first_frame = self.expect_int()?;
        let last_frame = self.expect_int()?;

        let mut fps = 25.0f32;
        let mut cvs = 1.0f32;
        loop {
            if let Some(v) = self.maybe_named_number("FPS") {
                fps = v;
            } else if let Some(v) = self.maybe_named_number("CVS") {
                cvs = v;
            } else {
                break;
            }
        }

        let mut ani = AnimDescriptor {
            name,
            layer,
            next,
            blend_in,
            blend_out,
            flags,
            model,
            reverse,
            alias_of: None,
            first_frame,
            last_frame,
            fps,
            speed: 0.0,
            collision_volume_scale: cvs,
            tags: Vec::new(),
            sfx: Vec::new(),
            pfx: Vec::new(),
            pfx_stop: Vec::new(),
            morph: Vec::new(),
        };

        let braced = matches!(self.peek(), MdsTok::LBrace);
        if braced {
            let _ = self.next_tok();
        }
        self.parse_events(&mut ani, braced)?;
        Ok(ani)
    }

    fn parse_events(&mut self, ani: &mut AnimDescriptor, braced: bool) -> Result<(), AssetError> {
        loop {
            match self.peek() {
                MdsTok::RBrace if braced => {
                    let _ = self.next_tok();
                    return Ok(());
                }
                MdsTok::Keyword(kw) if kw.starts_with('*') => {
                    let _ = self.next_tok();
                    if kw.eq_ignore_ascii_case("*eventTag") {
                        let frame = self.maybe_int().unwrap_or(0);
                        let kind_str = self.expect_string()?;
                        let a = self.maybe_string();
                        let b = self.maybe_string();
                        let attached = self.maybe_keyword_eq("ATTACH");
                        ani.tags.push(make_event_tag(
                            frame,
                            parse_event_type(&kind_str),
                            a,
                            b,
                            attached,
                        ));
                    } else if kw.eq_ignore_ascii_case("*eventSFX") {
                        let frame = self.expect_int()?;
                        let name = self.expect_string()?;
                        let range = self.maybe_named_number("R").unwrap_or(1000.0);
                        let empty_slot = self.maybe_keyword_eq("EMPTY_SLOT")
                            || self.maybe_keyword_eq("EMTPY_SLOT");
                        ani.sfx.push(AnimSfxEvent {
                            frame,
                            name,
                            range,
                            empty_slot,
                            ground_material: false,
                        });
                    } else if kw.eq_ignore_ascii_case("*eventSFXGrnd") {
                        let frame = self.expect_int()?;
                        let name = self.expect_string()?;
                        let _ = self.maybe_keyword_eq("EMPTY_SLOT");
                        ani.sfx.push(AnimSfxEvent {
                            frame,
                            name,
                            range: 1000.0,
                            empty_slot: false,
                            ground_material: true,
                        });
                    } else if kw.eq_ignore_ascii_case("*eventPFX") {
                        let frame = self.expect_int()?;
                        let index = self.maybe_int().unwrap_or(0);
                        let name = self.expect_string()?;
                        let position = self.expect_string()?;
                        let attached =
                            self.maybe_keyword_eq("ATTACH") || self.maybe_string().is_some();
                        ani.pfx.push(AnimPfxEvent {
                            frame,
                            index,
                            name,
                            position,
                            attached,
                        });
                    } else if kw.eq_ignore_ascii_case("*eventPFXStop") {
                        let frame = self.expect_int()?;
                        let index = self.expect_int()?;
                        ani.pfx_stop.push(AnimPfxStopEvent { frame, index });
                    } else if kw.eq_ignore_ascii_case("*eventMMStartAni") {
                        let frame = self.expect_int()?;
                        let animation = self.expect_string()?;
                        let node = self.maybe_string().unwrap_or_default();
                        ani.morph.push(AnimMorphEvent {
                            frame,
                            animation,
                            node,
                        });
                    } else if kw.eq_ignore_ascii_case("*eventCamTremor") {
                        let _ = self.expect_int()?;
                        let _ = self.expect_int()?;
                        let _ = self.expect_int()?;
                        let _ = self.expect_int()?;
                        let _ = self.expect_int()?;
                    }
                }
                _ => {
                    if braced {
                        if self.peek() == MdsTok::Eof {
                            return Ok(());
                        }
                        let _ = self.next_tok();
                    } else {
                        return Ok(());
                    }
                }
            }
        }
    }

    fn parse_ani_alias(&mut self) -> Result<AnimDescriptor, AssetError> {
        let name = self.expect_string()?;
        let layer = self.expect_int()? as u32;
        let next = self.expect_string()?;
        let blend_in = self.expect_number()?;
        let blend_out = self.expect_number()?;
        let flags = self.expect_flags()?;
        let alias = self.expect_string()?;
        let reverse = if self.maybe_keyword_eq("R") {
            true
        } else {
            let _ = self.maybe_keyword_eq("F");
            false
        };
        Ok(AnimDescriptor {
            name,
            layer,
            next,
            blend_in,
            blend_out,
            flags,
            model: CompactString::default(),
            reverse,
            alias_of: Some(alias),
            first_frame: 0,
            last_frame: 0,
            fps: 25.0,
            speed: 0.0,
            collision_volume_scale: 1.0,
            tags: Vec::new(),
            sfx: Vec::new(),
            pfx: Vec::new(),
            pfx_stop: Vec::new(),
            morph: Vec::new(),
        })
    }

    fn parse_ani_blend(&mut self) -> Result<AnimBlendDescriptor, AssetError> {
        let name = self.expect_string()?;
        let _layer = self.maybe_int();
        let next = self.expect_string()?;
        let blend_in = self.maybe_number().unwrap_or(0.0);
        let blend_out = self.maybe_number().unwrap_or(0.0);
        if let MdsTok::Keyword(kw) = self.peek()
            && !kw.eq_ignore_ascii_case("ani")
            && !kw.eq_ignore_ascii_case("aniAlias")
            && !kw.eq_ignore_ascii_case("aniBlend")
            && !kw.eq_ignore_ascii_case("aniComb")
            && !kw.eq_ignore_ascii_case("aniDisable")
            && !kw.eq_ignore_ascii_case("modelTag")
        {
            let _ = self.next_tok();
        }
        self.skip_braced_block();
        Ok(AnimBlendDescriptor {
            name,
            next,
            blend_in,
            blend_out,
        })
    }

    fn parse_ani_comb(&mut self) -> Result<AnimCombineDescriptor, AssetError> {
        let name = self.expect_string()?;
        let layer = self.expect_int()? as u32;
        let next = self.expect_string()?;
        let blend_in = self.expect_number()?;
        let blend_out = self.expect_number()?;
        let flags = self.expect_flags()?;
        let model = self.expect_string()?;
        let last_frame = self.expect_int()?;
        self.skip_braced_block();
        Ok(AnimCombineDescriptor {
            name,
            layer,
            next,
            blend_in,
            blend_out,
            flags,
            model,
            last_frame,
        })
    }
}
