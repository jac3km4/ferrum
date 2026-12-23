#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_core::GameVersion;
use ferrum_testkit::ScriptHarness;

fn runtime_ruleset(version: GameVersion) -> String {
    let mut harness = ScriptHarness::boot(version).unwrap();
    for _ in 0..120 {
        harness.tick(&[]).unwrap();
    }
    harness
        .eval("return require('@core/actors').active_rules().version")
        .unwrap()
}

#[test]
fn g1_and_g2_runtime_select_expected_rulesets() {
    assert_eq!(runtime_ruleset(GameVersion::Gothic1), "g1");
    assert_eq!(runtime_ruleset(GameVersion::Gothic2), "g2");
}
