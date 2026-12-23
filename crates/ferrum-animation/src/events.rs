//! Frame-crossing event scanner covering all 22 `MdsEventType` tags plus SFX/GroundSFX/PFX/Morph
//! events.

use compact_str::CompactString;
use ferrum_assets::{AnimDescriptor, MdsEventType, MdsFightMode};

/// Typed payload for any animation event fired at a specific frame.
#[derive(Clone, Debug, PartialEq)]
pub enum AnimEventKind {
    Tag {
        kind: MdsEventType,
        slot_a: CompactString,
        slot_b: CompactString,
        item: CompactString,
        fight_mode: Option<MdsFightMode>,
        frames: Vec<i32>,
        attached: bool,
    },
    Sfx {
        name: CompactString,
        range: f32,
        empty_slot: bool,
        ground_material: bool,
    },
    PfxStart {
        index: i32,
        name: CompactString,
        position: CompactString,
        attached: bool,
    },
    PfxStop {
        index: i32,
    },
    MorphStart {
        animation: CompactString,
        node: CompactString,
    },
}

/// Single event emitted when an animation timeline crosses its trigger frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FiredAnimEvent {
    pub frame: u32,
    pub tag_name: CompactString,
    pub kind: AnimEventKind,
}

/// Canonical string name for an [`MdsEventType`] (used in `ferrum_core::AnimTagReached::tag`).
pub fn event_type_tag_name(kind: MdsEventType) -> &'static str {
    match kind {
        MdsEventType::Unknown => "UNKNOWN",
        MdsEventType::CreateItem => "DEF_CREATE_ITEM",
        MdsEventType::InsertItem => "DEF_INSERT_ITEM",
        MdsEventType::RemoveItem => "DEF_REMOVE_ITEM",
        MdsEventType::DestroyItem => "DEF_DESTROY_ITEM",
        MdsEventType::PlaceItem => "DEF_PLACE_ITEM",
        MdsEventType::ExchangeItem => "DEF_EXCHANGE_ITEM",
        MdsEventType::SetFightMode => "DEF_FIGHTMODE",
        MdsEventType::PlaceMunition => "DEF_PLACE_MUNITION",
        MdsEventType::RemoveMunition => "DEF_REMOVE_MUNITION",
        MdsEventType::DrawSound => "DEF_DRAWSOUND",
        MdsEventType::UndrawSound => "DEF_UNDRAWSOUND",
        MdsEventType::SwapMesh => "DEF_SWAPMESH",
        MdsEventType::DrawTorch => "DEF_DRAWTORCH",
        MdsEventType::InventoryTorch => "DEF_INV_TORCH",
        MdsEventType::DropTorch => "DEF_DROP_TORCH",
        MdsEventType::HitLimb => "DEF_HIT_LIMB",
        MdsEventType::HitDirection => "DEF_HIT_DIR",
        MdsEventType::DamageMultiplier => "DEF_DAM_MULTIPLY",
        MdsEventType::ParryFrame => "DEF_PAR_FRAME",
        MdsEventType::OptimalFrame => "DEF_OPT_FRAME",
        MdsEventType::HitEnd => "DEF_HIT_END",
        MdsEventType::ComboWindow => "DEF_WINDOW",
    }
}

/// Scans `desc` for all events whose trigger frame was crossed in `(prev_frame, curr_frame]`
/// (or across the loop wrap boundary when `wrapped` is `true`).
///
/// Pass `prev_frame < 0.0` on the initial tick of a newly started clip so frame `0` events fire.
pub fn scan_crossed_events(
    desc: &AnimDescriptor,
    prev_frame: f32,
    curr_frame: f32,
    total_frames: u32,
    wrapped: bool,
) -> Vec<FiredAnimEvent> {
    scan_crossed_events_mode(desc, prev_frame, curr_frame, total_frames, wrapped, false)
}

/// Same as [`scan_crossed_events`] for clips played in reverse (`layer.reverse`).
pub fn scan_crossed_events_reverse(
    desc: &AnimDescriptor,
    prev_frame: f32,
    curr_frame: f32,
    total_frames: u32,
    wrapped: bool,
) -> Vec<FiredAnimEvent> {
    scan_crossed_events_mode(desc, prev_frame, curr_frame, total_frames, wrapped, true)
}

fn scan_crossed_events_mode(
    desc: &AnimDescriptor,
    prev_frame: f32,
    curr_frame: f32,
    total_frames: u32,
    wrapped: bool,
    reverse: bool,
) -> Vec<FiredAnimEvent> {
    let mut out = Vec::new();
    let max_f = total_frames.saturating_sub(1) as f32;

    let frame_crossed = |raw_frame: i32| -> bool {
        let f = raw_frame.max(0) as f32;
        let pos = if reverse { (max_f - f).max(0.0) } else { f };
        if wrapped {
            (pos > prev_frame && pos <= max_f) || (pos >= 0.0 && pos <= curr_frame)
        } else {
            pos > prev_frame && pos <= curr_frame
        }
    };

    let combat_frames = |kind: MdsEventType| {
        matches!(
            kind,
            MdsEventType::ParryFrame
                | MdsEventType::OptimalFrame
                | MdsEventType::HitEnd
                | MdsEventType::ComboWindow
        )
    };

    let push_tag =
        |frame: i32, tag: &ferrum_assets::AnimEventTag, out: &mut Vec<FiredAnimEvent>| {
            out.push(FiredAnimEvent {
                frame: frame.max(0) as u32,
                tag_name: CompactString::from(event_type_tag_name(tag.kind)),
                kind: AnimEventKind::Tag {
                    kind: tag.kind,
                    slot_a: tag.slot_a.clone(),
                    slot_b: tag.slot_b.clone(),
                    item: tag.item.clone(),
                    fight_mode: tag.fight_mode,
                    frames: tag.frames.clone(),
                    attached: tag.attached,
                },
            });
        };

    for tag in &desc.tags {
        if combat_frames(tag.kind) && !tag.frames.is_empty() {
            for &f in &tag.frames {
                if frame_crossed(f) {
                    push_tag(f, tag, &mut out);
                }
            }
        } else if frame_crossed(tag.frame) {
            push_tag(tag.frame, tag, &mut out);
        }
    }

    for sfx in &desc.sfx {
        if frame_crossed(sfx.frame) {
            out.push(FiredAnimEvent {
                frame: sfx.frame.max(0) as u32,
                tag_name: CompactString::from(if sfx.ground_material {
                    "SFX_GROUND"
                } else {
                    "SFX"
                }),
                kind: AnimEventKind::Sfx {
                    name: sfx.name.clone(),
                    range: sfx.range,
                    empty_slot: sfx.empty_slot,
                    ground_material: sfx.ground_material,
                },
            });
        }
    }

    for pfx in &desc.pfx {
        if frame_crossed(pfx.frame) {
            out.push(FiredAnimEvent {
                frame: pfx.frame.max(0) as u32,
                tag_name: CompactString::from("PFX_START"),
                kind: AnimEventKind::PfxStart {
                    index: pfx.index,
                    name: pfx.name.clone(),
                    position: pfx.position.clone(),
                    attached: pfx.attached,
                },
            });
        }
    }

    for stop in &desc.pfx_stop {
        if frame_crossed(stop.frame) {
            out.push(FiredAnimEvent {
                frame: stop.frame.max(0) as u32,
                tag_name: CompactString::from("PFX_STOP"),
                kind: AnimEventKind::PfxStop { index: stop.index },
            });
        }
    }

    for morph in &desc.morph {
        if frame_crossed(morph.frame) {
            out.push(FiredAnimEvent {
                frame: morph.frame.max(0) as u32,
                tag_name: CompactString::from("MORPH_START"),
                kind: AnimEventKind::MorphStart {
                    animation: morph.animation.clone(),
                    node: morph.node.clone(),
                },
            });
        }
    }

    out.sort_by_key(|e| e.frame);
    out
}
