#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_core::GameVersion;
use ferrum_scripting::EngineCommand;
use ferrum_testkit::ScriptHarness;

#[test]
fn ranged_magic_mobsi_and_commands_emit_correct_engine_commands() {
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    let (vel_nil, launched, cast_ok, cast_mana, mana_after, dispatch_ok) = harness
        .run_scenario::<(bool, bool, bool, i32, i32, bool)>("combat/ranged_magic_commands")
        .unwrap();
    assert!(!vel_nil);
    assert!(launched);
    assert!(cast_ok);
    assert_eq!((cast_mana, mana_after), (15, 15));
    assert!(dispatch_ok);
    assert!(harness.recorder.any(|c| matches!(
        c,
        EngineCommand::LaunchProjectile {
            kind: ferrum_kinematics::ProjectileKind::Arrow,
            ..
        }
    )));
    assert!(harness.recorder.any(|c| matches!(
        c,
        EngineCommand::LaunchProjectile {
            kind: ferrum_kinematics::ProjectileKind::Spell,
            ..
        }
    )));
    assert!(harness.recorder.any(|c| matches!(
        c,
        EngineCommand::SpawnVfx { name, .. } if name == "FX_SPELL_FIREBOLT"
    )));
    assert!(harness.recorder.any(|c| matches!(
        c,
        EngineCommand::SpawnPfx { name, .. } if name == "FX_SPELL_FIREBOLT_FLY"
    )));
    assert!(harness.recorder.any(|c| matches!(
        c,
        EngineCommand::SetFocus { target, .. } if target.is_some()
    )));
}

#[test]
fn combat_and_spell_histories_stay_bounded() {
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    let (hits, casts) = harness
        .run_scenario::<(i32, i32)>("combat/history_caps")
        .unwrap();
    assert_eq!((hits, casts), (256, 256));
}

#[test]
fn combat_module_applies_damage_and_unconsciousness() {
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    let (dmg1, hp1, unconscious, dead, monster_dead, monster_unconscious, hits) = harness
        .run_scenario::<(i32, i32, bool, bool, bool, bool, i32)>("combat/damage_unconsciousness")
        .unwrap();
    assert_eq!(dmg1, 40);
    assert_eq!(hp1, 0);
    assert!(unconscious && !dead);
    assert!(monster_dead && !monster_unconscious);
    assert_eq!(hits, 2);
    assert!(harness.recorder.any(|c| matches!(
        c,
        EngineCommand::SetHealthBar { hp, .. } if *hp <= 0.0
    )));
}
