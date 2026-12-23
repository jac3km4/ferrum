#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferrum_core::GameVersion;
use ferrum_scripting::{LuauRuntime, ScriptConfig};
use ferrum_testkit::workspace_scripts_dir;

fn unit_runtime() -> LuauRuntime {
    LuauRuntime::new(ScriptConfig {
        scripts_dir: workspace_scripts_dir(),
        game_version: GameVersion::Gothic1,
        hot_reload: false,
        mod_dirs: Vec::new(),
        step_budget: Some(5_000_000),
    })
    .unwrap()
}

fn run_luau_unit_file(file: &str) {
    let path = workspace_scripts_dir().join("tests").join(file);
    let runtime = unit_runtime();
    let source = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
    let suite = runtime
        .lua()
        .load(&source)
        .set_name(path.to_string_lossy().as_ref())
        .eval::<mlua::Table>()
        .unwrap_or_else(|err| panic!("failed to load {}: {err}", path.display()));
    let run = suite
        .get::<mlua::Function>("run")
        .unwrap_or_else(|err| panic!("{} must export run(): {err}", path.display()));
    run.call::<()>(())
        .unwrap_or_else(|err| panic!("pure Luau unit test {file} failed: {err}"));
}

macro_rules! luau_unit_tests {
    ($($name:ident => $file:literal),* $(,)?) => {
        $(
            #[test]
            fn $name() {
                run_luau_unit_file($file);
            }
        )*
    };
}

luau_unit_tests! {
    ai_unit_tests => "ai_test.luau",
    combat_unit_tests => "combat_test.luau",
    dialog_unit_tests => "dialog_test.luau",
    focus_unit_tests => "focus_test.luau",
    inventory_unit_tests => "inventory_test.luau",
    rules_unit_tests => "rules_test.luau",
}

#[test]
fn deterministic_step_budget_aborts_runaway_luau_without_wall_clock() {
    let mut runtime = LuauRuntime::new(ScriptConfig {
        scripts_dir: workspace_scripts_dir(),
        game_version: GameVersion::Gothic1,
        hot_reload: false,
        mod_dirs: Vec::new(),
        step_budget: Some(2_000),
    })
    .unwrap();
    runtime.load_entrypoint().unwrap();
    let err = runtime
        .lua()
        .load("while true do end")
        .exec()
        .expect_err("infinite loop must be stopped by step budget");
    assert!(
        err.to_string().contains("step budget"),
        "unexpected error: {err}"
    );
}
