#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_ecs::prelude::Entity;
use ferrum_render::{
    FxAnchor, PfxEmitter, VfxDefinition, VfxInstance, VfxStage, fallback_vfx_definition,
};

#[test]
fn vfx_stage_timeline_advances_across_definition_stages_and_completes() {
    let def = VfxDefinition::new(
        "FX_SPELL_FIREBOLT",
        vec![
            (VfxStage::Open, 0.10),
            (VfxStage::Invest, 0.20),
            (VfxStage::Cast, 0.10),
            (VfxStage::Collide, 0.20),
        ],
    );
    assert_eq!(def.stage_duration(VfxStage::Invest), Some(0.20));
    assert_eq!(def.stage_duration(VfxStage::Done), None);

    let mut vfx = VfxInstance::new("FX_SPELL_FIREBOLT", Entity::from_bits(1), None);
    let transitions = vfx.advance(0.05, &def);
    assert_eq!(transitions, vec![]);
    assert_eq!(vfx.current_stage(), VfxStage::Open);

    // 0.05 + 0.07 crosses Open -> Invest by 0.02, still in Invest.
    let transitions = vfx.advance(0.07, &def);
    assert_eq!(
        transitions,
        vec![ferrum_render::VfxTransition {
            from: VfxStage::Open,
            to: VfxStage::Invest,
        }]
    );
    assert_eq!(vfx.current_stage(), VfxStage::Invest);
    assert!((vfx.stage_elapsed_secs - 0.02).abs() < 1e-5);

    // Large step crosses remaining Invest, Cast, Collide, and Done in one tick.
    let transitions = vfx.advance(1.0, &def);
    assert_eq!(transitions.last().unwrap().to, VfxStage::Done);
    assert_eq!(vfx.current_stage(), VfxStage::Done);
    assert_eq!(vfx.advance(1.0, &def), vec![]);
}

#[test]
fn vfx_definition_keys_and_fallback_and_pfx_anchor_construction() {
    assert_eq!(VfxStage::Invest.key_suffix(), Some("INVEST"));
    assert_eq!(VfxStage::Collide.key_suffix(), Some("COLLIDE"));
    assert_eq!(VfxStage::Done.key_suffix(), None);
    assert_eq!(VfxStage::from_index(VfxStage::Cast.index()), VfxStage::Cast);
    assert_eq!(VfxStage::from_index(250), VfxStage::Done);

    let fallback = fallback_vfx_definition("FX_SPELL_LIGHT");
    assert!(fallback.spell);
    assert!(fallback.stage_duration(VfxStage::Open).is_some());

    let emitter = PfxEmitter::new(
        "PFX_FIRE",
        FxAnchor::WorldPos(glam::Vec3::new(1.0, 2.0, 3.0)),
        false,
        Some(0.5),
    );
    assert_eq!(emitter.elapsed_secs, 0.0);
    assert!(!emitter.looping);
}
