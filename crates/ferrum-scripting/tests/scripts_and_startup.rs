#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_core::GameVersion;
use ferrum_scripting::{
    ENGINE_ABI_SIGNATURES, LuauRuntime, ScriptConfig, emit_definitions, emit_state_definitions,
    emit_state_module,
};
use ferrum_testkit::workspace_scripts_dir;

#[test]
fn engine_d_luau_matches_typegen_with_zero_drift() {
    let expected = emit_definitions(ENGINE_ABI_SIGNATURES);
    let path = workspace_scripts_dir().join("types").join("engine.d.luau");
    let on_disk = std::fs::read_to_string(&path).expect("scripts/types/engine.d.luau must exist");
    assert_eq!(
        on_disk, expected,
        "scripts/types/engine.d.luau drifted from ENGINE_ABI_SIGNATURES"
    );
}

#[test]
fn state_d_luau_matches_typegen_with_zero_drift() {
    let expected = emit_state_definitions();
    let path = workspace_scripts_dir().join("types").join("state.d.luau");
    let on_disk = std::fs::read_to_string(&path).expect("scripts/types/state.d.luau must exist");
    assert_eq!(
        on_disk, expected,
        "scripts/types/state.d.luau drifted from state codegen"
    );
}

#[test]
fn state_luau_matches_typegen_with_zero_drift() {
    let expected = emit_state_module();
    let path = workspace_scripts_dir().join("types").join("state.luau");
    let on_disk = std::fs::read_to_string(&path).expect("scripts/types/state.luau must exist");
    assert_eq!(
        on_disk, expected,
        "scripts/types/state.luau drifted from state codegen"
    );
}

#[test]
fn module_loader_rejects_paths_outside_scripts_dir() {
    let temp = ferrum_testkit::TempDirGuard::new("module-loader");
    let outside = temp.path().join("escape");
    std::fs::write(outside.with_extension("luau"), "return 42").unwrap();
    let runtime = LuauRuntime::new(ScriptConfig {
        scripts_dir: workspace_scripts_dir(),
        game_version: GameVersion::Gothic1,
        hot_reload: false,
        mod_dirs: Vec::new(),
        step_budget: Some(1_000_000),
    })
    .unwrap();
    let module_name = outside.to_string_lossy();
    let error = runtime
        .lua()
        .load(format!("return require('{module_name}')"))
        .eval::<i64>()
        .expect_err("module outside scripts_dir must be rejected");
    assert!(
        error.to_string().contains("outside scripts directory"),
        "unexpected error: {error}"
    );
}
