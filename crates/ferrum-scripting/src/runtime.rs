//! Luau runtime host resource, custom module loader, hot-reload, state snapshotting,
//! and Bevy wrapper for `ferrum-vm`'s [`DaedalusRegistry`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use bevy_ecs::prelude::Resource;
use ferrum_core::GameVersion;
use ferrum_vm::DaedalusRegistry;
use mlua::{FromLuaMulti, Function, Lua, Table, Value};

use crate::config::{GameplayConfig, load_gameplay_config};
use crate::context::{BridgeContext, TickContext, create_engine_tables, create_scoped_dispatch};
use crate::error::ScriptError;
use crate::events::ScriptEvent;
use crate::vec_bridge::pack_instance_luau;

/// Configuration for the Luau scripting runtime.
#[derive(Clone, Debug, Resource)]
pub struct ScriptConfig {
    pub scripts_dir: PathBuf,
    pub game_version: GameVersion,
    pub hot_reload: bool,
    /// Explicit mod directories containing init.luau.
    pub mod_dirs: Vec<PathBuf>,
    /// Optional deterministic interrupt-site budget per entry into Luau (for tests).
    pub step_budget: Option<u64>,
}

impl Default for ScriptConfig {
    fn default() -> Self {
        Self {
            scripts_dir: PathBuf::from("scripts"),
            game_version: GameVersion::Gothic1,
            hot_reload: cfg!(debug_assertions),
            mod_dirs: Vec::new(),
            step_budget: None,
        }
    }
}

/// Bevy resource owning the sandboxed Luau VM instance.
#[derive(Resource, Debug)]
pub struct LuauRuntime {
    lua: Lua,
    config: ScriptConfig,
    loaded_mtimes: HashMap<PathBuf, SystemTime>,
    mod_roots: Vec<(String, PathBuf)>,
    gameplay_config: GameplayConfig,
    script_origin: Instant,
    script_deadline_ns: Arc<AtomicU64>,
    script_step_count: Arc<AtomicU64>,
}

/// Wall-clock budget for a single top-level Luau entry into script code.
const LUAU_EXECUTION_BUDGET: Duration = Duration::from_millis(50);
/// World startup runs thousands of Daedalus constructors and gets a larger one-shot budget.
const LUAU_STARTUP_BUDGET: Duration = Duration::from_secs(10);

impl LuauRuntime {
    /// Initializes a sandboxed Luau VM with strict vector/math support and custom module loader.
    pub fn new(config: ScriptConfig) -> Result<Self, ScriptError> {
        let lua = Lua::new();
        let script_origin = Instant::now();
        let script_deadline_ns = Arc::new(AtomicU64::new(
            LUAU_EXECUTION_BUDGET.as_nanos().min(u128::from(u64::MAX)) as u64,
        ));
        let interrupt_deadline = Arc::clone(&script_deadline_ns);
        let script_step_count = Arc::new(AtomicU64::new(0));
        let interrupt_steps = Arc::clone(&script_step_count);
        let step_budget = config.step_budget;
        lua.set_interrupt(move |_lua| {
            let step = interrupt_steps.fetch_add(1, Ordering::Relaxed) + 1;
            if let Some(limit) = step_budget
                && step > limit
            {
                return Err(mlua::Error::runtime(
                    "Luau script exceeded deterministic step budget",
                ));
            }
            // Sample the wall clock only every 256 VM interrupts to keep hot bytecode loops
            // free of atomic/clock syscall overhead while still enforcing the budget.
            if step & 0xFF != 0 {
                return Ok(mlua::VmState::Continue);
            }
            let now_ns = script_origin.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
            if now_ns >= interrupt_deadline.load(Ordering::Relaxed) {
                Err(mlua::Error::runtime(
                    "Luau script exceeded per-tick execution budget",
                ))
            } else {
                Ok(mlua::VmState::Continue)
            }
        });
        let mod_roots = collect_mod_roots(&config);
        lua.sandbox(true)?;
        install_module_loader(&lua, &config.scripts_dir, &mod_roots)?;
        lua.globals().set("State", lua.create_table()?)?;
        let engine_tables = create_engine_tables(&lua)?;
        lua.globals().set("engine", engine_tables)?;
        let gameplay_config = load_gameplay_config(&lua).unwrap_or_else(|err| {
            eprintln!("[ferrum] failed to load @config/gothic: {err}");
            GameplayConfig::default()
        });
        Ok(Self {
            lua,
            config,
            loaded_mtimes: HashMap::new(),
            mod_roots,
            gameplay_config,
            script_origin,
            script_deadline_ns,
            script_step_count,
        })
    }

    fn arm_execution_budget(&self) {
        self.arm_execution_budget_for(LUAU_EXECUTION_BUDGET);
    }

    fn arm_execution_budget_for(&self, budget: Duration) {
        let now_ns = self
            .script_origin
            .elapsed()
            .as_nanos()
            .min(u128::from(u64::MAX)) as u64;
        let budget_ns = budget.as_nanos().min(u128::from(u64::MAX)) as u64;
        self.script_deadline_ns
            .store(now_ns.saturating_add(budget_ns), Ordering::Relaxed);
        self.script_step_count.store(0, Ordering::Relaxed);
    }

    pub fn lua(&self) -> &Lua {
        &self.lua
    }

    pub fn config(&self) -> &ScriptConfig {
        &self.config
    }

    /// Returns the data-driven Gothic startup configuration loaded from Luau.
    pub fn gameplay_config(&self) -> &GameplayConfig {
        &self.gameplay_config
    }

    /// Loads `scripts/main.luau` and binds gameplay rules + external handlers.
    pub fn load_entrypoint(&mut self) -> Result<(), ScriptError> {
        self.arm_execution_budget();
        let main_path = self.config.scripts_dir.join("main.luau");
        let source = std::fs::read_to_string(&main_path).map_err(|source| ScriptError::Io {
            path: main_path.display().to_string(),
            source,
        })?;
        self.lua
            .load(&source)
            .set_name(main_path.to_string_lossy().as_ref())
            .exec()?;
        self.gameplay_config = load_gameplay_config(&self.lua).unwrap_or_else(|err| {
            eprintln!("[ferrum] failed to reload @config/gothic: {err}");
            std::mem::take(&mut self.gameplay_config)
        });
        self.load_mods();
        self.record_script_mtimes();
        Ok(())
    }

    fn load_mods(&mut self) {
        let roots = self.mod_roots.clone();
        if roots.is_empty() {
            return;
        }
        let globals = self.lua.globals();
        let Ok(create_api) = globals.get::<Function>("__ferrum_create_mod_api") else {
            eprintln!("[ferrum] mod hook entrypoint is unavailable");
            return;
        };
        for (mod_id, root) in roots {
            let init_path = root.join("init.luau");
            let Ok(source) = std::fs::read_to_string(&init_path) else {
                continue;
            };
            let api: Table = match create_api.call::<Table>(mod_id.as_str()) {
                Ok(api) => api,
                Err(err) => {
                    eprintln!("[ferrum] mod '{mod_id}' API setup failed: {err}");
                    continue;
                }
            };
            if let Err(err) = globals.set("mod_api", api) {
                eprintln!("[ferrum] mod '{mod_id}' API bind failed: {err}");
                continue;
            }
            if let Err(err) = self
                .lua
                .load(&source)
                .set_name(init_path.to_string_lossy().as_ref())
                .exec()
            {
                eprintln!("[ferrum] mod '{mod_id}' init failed: {err}");
            }
            let _ = globals.set("mod_api", Value::Nil);
        }
    }

    /// Checks if any `.luau` file under `scripts_dir` changed on disk; if so, clears the module
    /// cache and reloads `main.luau` while preserving `State` untouched.
    pub fn reload_if_changed(&mut self) -> Result<bool, ScriptError> {
        if !self.config.hot_reload {
            return Ok(false);
        }
        let mut changed = false;
        for (path, prev_mtime) in &self.loaded_mtimes {
            if let Ok(meta) = std::fs::metadata(path)
                && let Ok(mtime) = meta.modified()
                && mtime != *prev_mtime
            {
                changed = true;
                break;
            }
        }
        if !changed {
            return Ok(false);
        }

        let fresh_cache = self.lua.create_table()?;
        self.lua.globals().set("__ferrum_modules", fresh_cache)?;
        self.load_entrypoint()?;
        Ok(true)
    }

    /// Executes `on_world_startup(world_name)` inside a stack-borrowed [`TickContext`] scope.
    pub fn call_world_startup(
        &mut self,
        ctx: &mut TickContext<'_>,
        world_name: &str,
    ) -> Result<(), ScriptError> {
        self.arm_execution_budget_for(LUAU_STARTUP_BUDGET);
        let globals = self.lua.globals();
        let Ok(startup_fn) = globals.get::<Function>("on_world_startup") else {
            return Ok(());
        };
        let mut bridge = BridgeContext::from_tick(ctx);
        let lua = &self.lua;

        lua.scope(|scope| {
            let prev: Value = globals.get("__ferrum_dispatch")?;
            let dispatch = create_scoped_dispatch(scope, &mut bridge)?;
            globals.set("__ferrum_dispatch", dispatch)?;
            let res = startup_fn.call::<()>(world_name);
            let _ = globals.set("__ferrum_dispatch", prev);
            res
        })?;
        Ok(())
    }

    /// Executes one deterministic script tick with a stack-borrowed [`TickContext`].
    pub fn tick(
        &mut self,
        ctx: &mut TickContext<'_>,
        events: &[ScriptEvent],
    ) -> Result<(), ScriptError> {
        self.arm_execution_budget();
        let globals = self.lua.globals();
        let Ok(tick_fn) = globals.get::<Function>("on_tick") else {
            return Ok(());
        };

        let mut bridge = BridgeContext::from_tick(ctx);
        let lua = &self.lua;

        lua.scope(|scope| {
            let prev: Value = globals.get("__ferrum_dispatch")?;
            let dispatch = create_scoped_dispatch(scope, &mut bridge)?;
            globals.set("__ferrum_dispatch", dispatch)?;

            let lua_events = self.lua.create_table_with_capacity(events.len(), 0)?;
            for (i, ev) in events.iter().enumerate() {
                lua_events.set(i + 1, encode_script_event(&self.lua, ev)?)?;
            }

            let res = tick_fn.call::<()>(lua_events);
            let _ = globals.set("__ferrum_dispatch", prev);
            res
        })?;

        // Bounded incremental GC step to avoid frame-time spikes.
        let _ = self.lua.gc_step();
        Ok(())
    }

    /// Evaluates `source` inside a stack-borrowed `TickContext` scope (test/inspection helper).
    pub fn eval_in_context<T: FromLuaMulti>(
        &mut self,
        ctx: &mut TickContext<'_>,
        source: &str,
    ) -> Result<T, ScriptError> {
        self.arm_execution_budget();
        let globals = self.lua.globals();
        let mut bridge = BridgeContext::from_tick(ctx);
        let lua = &self.lua;
        let result = lua.scope(|scope| {
            let prev: Value = globals.get("__ferrum_dispatch")?;
            let dispatch = create_scoped_dispatch(scope, &mut bridge)?;
            globals.set("__ferrum_dispatch", dispatch)?;
            let res = self
                .lua
                .load(source)
                .set_name("=ferrum_eval_scoped")
                .eval::<T>();
            let _ = globals.set("__ferrum_dispatch", prev);
            res
        })?;
        Ok(result)
    }

    /// Evaluates one console REPL line in the active script context and formats its result.
    pub fn eval_console_script(
        &mut self,
        ctx: &mut TickContext<'_>,
        source: &str,
    ) -> Result<String, ScriptError> {
        let value: Value = self.eval_in_context(ctx, source)?;
        let text = match value {
            Value::String(s) => s.to_str()?.to_string(),
            Value::Integer(i) => i.to_string(),
            Value::Number(n) => n.to_string(),
            Value::Boolean(b) => b.to_string(),
            Value::Nil => "nil".to_string(),
            other => format!("{other:?}"),
        };
        Ok(text)
    }

    /// Exports the serializable Luau `State` table as bytes for `ferrum-save`.
    pub fn snapshot_state(&self) -> Result<Vec<u8>, ScriptError> {
        let state: Value = self.lua.globals().get("State")?;
        let mut out = Vec::new();
        let mut visiting = HashSet::new();
        encode_lua_value(&state, &mut out, 0, &mut visiting)?;
        Ok(out)
    }

    /// Restores the Luau `State` table from bytes saved by [`Self::snapshot_state`].
    pub fn restore_state(&mut self, bytes: &[u8]) -> Result<(), ScriptError> {
        let mut pos = 0usize;
        let val = decode_lua_value(&self.lua, bytes, &mut pos, 0)?;
        if pos != bytes.len() {
            return Err(ScriptError::Lua(mlua::Error::external(
                "Luau state snapshot has trailing bytes",
            )));
        }
        self.lua.globals().set("State", val)?;
        if let Ok(state) = self.lua.globals().get::<Table>("State") {
            bump_state_revision(&state, "actors_revision");
            bump_state_revision(&state, "perceptions_revision");
        }
        Ok(())
    }

    fn record_script_mtimes(&mut self) {
        self.loaded_mtimes.clear();
        collect_luau_mtimes(&self.config.scripts_dir, &mut self.loaded_mtimes);
        for (_, root) in &self.mod_roots {
            collect_luau_mtimes(root, &mut self.loaded_mtimes);
        }
    }
}

fn collect_mod_roots(config: &ScriptConfig) -> Vec<(String, PathBuf)> {
    let mut roots: Vec<(String, PathBuf)> = Vec::new();
    let mut add_root = |path: PathBuf| {
        let dir = if path.is_file() {
            path.parent().map(Path::to_path_buf).unwrap_or(path.clone())
        } else {
            path
        };
        if !dir.join("init.luau").is_file() {
            return;
        }
        let id = dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("mod")
            .to_string();
        if !roots.iter().any(|(existing, _)| existing == &id) {
            roots.push((id, dir));
        }
    };
    for dir in &config.mod_dirs {
        add_root(dir.clone());
    }
    if let Some(parent) = config.scripts_dir.parent() {
        let mods_dir = parent.join("mods");
        if let Ok(entries) = std::fs::read_dir(&mods_dir) {
            let mut discovered: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_dir() && path.join("init.luau").is_file())
                .collect();
            discovered.sort();
            for dir in discovered {
                add_root(dir);
            }
        }
    }
    roots
}

fn collect_luau_mtimes(dir: &Path, out: &mut HashMap<PathBuf, SystemTime>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_luau_mtimes(&path, out);
        } else if path.extension().is_some_and(|e| e == "luau")
            && let Ok(meta) = entry.metadata()
            && let Ok(mtime) = meta.modified()
        {
            out.insert(path, mtime);
        }
    }
}

/// Validates and normalizes a `require()` path into slash-separated segments.
/// Rejects absolute paths, parent-directory traversal, and empty path segments.
fn normalize_module_path(
    module_name: &str,
    raw: &str,
    scope_label: &str,
) -> Result<String, mlua::Error> {
    let trimmed = raw.trim_start_matches("./");
    if trimmed.starts_with('/') || trimmed.starts_with('\\') || Path::new(trimmed).is_absolute() {
        return Err(mlua::Error::external(format!(
            "require('{module_name}') resolves outside {scope_label}: '{trimmed}'"
        )));
    }
    let mut parts: Vec<&str> = Vec::new();
    for component in trimmed.split('/') {
        if component.is_empty() {
            continue;
        }
        if component == ".." || component == "." {
            return Err(mlua::Error::external(format!(
                "require('{module_name}') resolves outside {scope_label}: invalid component '{component}'"
            )));
        }
        for piece in component.split('.') {
            if piece.is_empty() || piece == ".." || piece == "." {
                return Err(mlua::Error::external(format!(
                    "require('{module_name}') resolves outside {scope_label}: invalid component '{component}'"
                )));
            }
            parts.push(piece);
        }
    }
    if parts.is_empty() {
        return Err(mlua::Error::external(format!(
            "require('{module_name}') has an empty module path"
        )));
    }
    Ok(parts.join("/"))
}

fn install_module_loader(
    lua: &Lua,
    scripts_dir: &Path,
    mod_roots: &[(String, PathBuf)],
) -> Result<(), ScriptError> {
    let cache = lua.create_table()?;
    lua.globals().set("__ferrum_modules", cache)?;

    let core_root = scripts_dir.to_path_buf();
    let mods: HashMap<String, PathBuf> = mod_roots
        .iter()
        .map(|(id, root)| (id.clone(), root.clone()))
        .collect();
    let require_fn = lua.create_function(move |lua, module_name: String| {
        let cache: Table = lua.globals().get("__ferrum_modules")?;
        if let Ok(existing) = cache.get::<Value>(module_name.as_str())
            && !existing.is_nil()
        {
            return Ok(existing);
        }

        let (root, relative_raw, scope_label) =
            if let Some(rest) = module_name.strip_prefix("@mod/") {
                let (id, relative) = rest.split_once('/').unwrap_or((rest, "init"));
                let Some(root) = mods.get(id) else {
                    return Err(mlua::Error::external(format!(
                        "require('{module_name}') references unknown mod '{id}'"
                    )));
                };
                (
                    root.clone(),
                    relative.to_string(),
                    format!("mod '{id}' directory"),
                )
            } else {
                (
                    core_root.clone(),
                    module_name.trim_start_matches('@').to_string(),
                    "scripts directory".to_string(),
                )
            };
        let normalized = normalize_module_path(&module_name, &relative_raw, &scope_label)?;
        let path = root.join(format!("{normalized}.luau"));
        let canonical = std::fs::canonicalize(&path).map_err(|e| {
            mlua::Error::external(format!(
                "require('{module_name}') failed reading '{}': {e}",
                path.display()
            ))
        })?;
        let canonical_root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        if !canonical.starts_with(&canonical_root) {
            return Err(mlua::Error::external(format!(
                "require('{module_name}') resolves outside {scope_label}: '{}'",
                canonical.display()
            )));
        }
        let source = std::fs::read_to_string(&canonical).map_err(|e| {
            mlua::Error::external(format!(
                "require('{module_name}') failed reading '{}': {e}",
                canonical.display()
            ))
        })?;
        let result: Value = lua
            .load(&source)
            .set_name(canonical.to_string_lossy().as_ref())
            .eval()?;
        let cached = if result.is_nil() {
            Value::Boolean(true)
        } else {
            result
        };
        cache.set(module_name, cached.clone())?;
        Ok(cached)
    })?;

    lua.globals().set("require", require_fn)?;
    Ok(())
}

fn ui_panel_name(panel: ferrum_ui::UiPanel) -> &'static str {
    match panel {
        ferrum_ui::UiPanel::None => "none",
        ferrum_ui::UiPanel::Menu => "menu",
        ferrum_ui::UiPanel::Dialog => "dialog",
        ferrum_ui::UiPanel::Inventory => "inventory",
        ferrum_ui::UiPanel::Container => "container",
        ferrum_ui::UiPanel::Trade => "trade",
        ferrum_ui::UiPanel::CharacterSheet => "character",
        ferrum_ui::UiPanel::QuestLog => "quest_log",
    }
}

fn encode_script_event(lua: &Lua, ev: &ScriptEvent) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;
    match ev {
        ScriptEvent::Ui(action) => {
            tbl.set("kind", "Ui")?;
            match action {
                ferrum_ui::UiAction::DialogChoose(index) => {
                    tbl.set("ui_kind", "DialogChoose")?;
                    tbl.set("index", *index)?;
                }
                ferrum_ui::UiAction::DialogSkip => {
                    tbl.set("ui_kind", "DialogSkip")?;
                }
                ferrum_ui::UiAction::MenuSelect(id) => {
                    tbl.set("ui_kind", "MenuSelect")?;
                    tbl.set("id", id.as_str())?;
                }
                ferrum_ui::UiAction::InventoryClick(index) => {
                    tbl.set("ui_kind", "InventoryClick")?;
                    tbl.set("index", *index)?;
                }
                ferrum_ui::UiAction::InventoryTransfer {
                    to_container,
                    index,
                } => {
                    tbl.set("ui_kind", "InventoryTransfer")?;
                    tbl.set("to_container", *to_container)?;
                    tbl.set("index", *index)?;
                }
                ferrum_ui::UiAction::DropItem(index) => {
                    tbl.set("ui_kind", "DropItem")?;
                    tbl.set("index", *index)?;
                }
                ferrum_ui::UiAction::ConsoleCommand(command) => {
                    tbl.set("ui_kind", "ConsoleCommand")?;
                    tbl.set("command", command.as_str())?;
                }
                ferrum_ui::UiAction::PanelChanged(panel) => {
                    tbl.set("ui_kind", "PanelChanged")?;
                    tbl.set("panel", ui_panel_name(*panel))?;
                }
                ferrum_ui::UiAction::TogglePanel(panel) => {
                    tbl.set("ui_kind", "TogglePanel")?;
                    tbl.set("panel", ui_panel_name(*panel))?;
                }
                ferrum_ui::UiAction::MenuBack => {
                    tbl.set("ui_kind", "MenuBack")?;
                }
                ferrum_ui::UiAction::SelectionChanged { panel, index } => {
                    tbl.set("ui_kind", "SelectionChanged")?;
                    tbl.set("panel", ui_panel_name(*panel))?;
                    if let Some(index) = index {
                        tbl.set("index", i64::try_from(*index).unwrap_or(i64::MAX))?;
                    }
                }
            }
        }
        ScriptEvent::Damage {
            victim,
            attacker,
            amount,
        } => {
            tbl.set("kind", "Damage")?;
            tbl.set("victim", pack_instance_luau(*victim))?;
            if let Some(attacker) = attacker {
                tbl.set("attacker", pack_instance_luau(*attacker))?;
            }
            tbl.set("amount", *amount)?;
        }
        ScriptEvent::InputAction { action, actor } => {
            tbl.set("kind", "InputAction")?;
            let name = match action {
                crate::events::HeroAction::Interact => "interact",
                crate::events::HeroAction::Attack => "attack",
                crate::events::HeroAction::ToggleWeapon => "toggle_weapon",
                crate::events::HeroAction::LockpickLeft => "lockpick_left",
                crate::events::HeroAction::LockpickRight => "lockpick_right",
                crate::events::HeroAction::LockpickUp => "lockpick_up",
                crate::events::HeroAction::LockpickCancel => "lockpick_cancel",
                crate::events::HeroAction::TogglePanel(_) => "toggle_panel",
            };
            tbl.set("action", name)?;
            if let Some(actor) = actor {
                tbl.set("actor", pack_instance_luau(*actor))?;
            }
            if let crate::events::HeroAction::TogglePanel(panel) = action {
                let panel = match panel {
                    ferrum_ui::UiPanel::None => "none",
                    ferrum_ui::UiPanel::Menu => "menu",
                    ferrum_ui::UiPanel::Dialog => "dialog",
                    ferrum_ui::UiPanel::Inventory => "inventory",
                    ferrum_ui::UiPanel::Container => "container",
                    ferrum_ui::UiPanel::Trade => "trade",
                    ferrum_ui::UiPanel::CharacterSheet => "character",
                    ferrum_ui::UiPanel::QuestLog => "quest_log",
                };
                tbl.set("panel", panel)?;
            }
        }
        ScriptEvent::AnimTag { actor, kind, frame } => {
            tbl.set("kind", "AnimTag")?;
            tbl.set("actor", pack_instance_luau(*actor))?;
            tbl.set("tag", kind.as_str())?;
            tbl.set("frame", *frame)?;
        }
        ScriptEvent::ProjectileHit {
            owner,
            target,
            pos,
            normal,
            material,
        } => {
            tbl.set("kind", "ProjectileHit")?;
            if let Some(owner) = owner {
                tbl.set("owner", pack_instance_luau(*owner))?;
            }
            if let Some(target) = target {
                tbl.set("target", pack_instance_luau(*target))?;
            }
            tbl.set("pos", mlua::Vector::new(pos.x, pos.y, pos.z))?;
            tbl.set("normal", mlua::Vector::new(normal.x, normal.y, normal.z))?;
            tbl.set("material", format!("{material:?}").to_ascii_lowercase())?;
        }
        ScriptEvent::SectorChanged { actor, from, to } => {
            tbl.set("kind", "SectorChanged")?;
            tbl.set("actor", pack_instance_luau(*actor))?;
            if let Some(from) = from {
                tbl.set("from", from.0)?;
            }
            if let Some(to) = to {
                tbl.set("to", to.0)?;
            }
        }
        ScriptEvent::TriggerScript {
            fn_name,
            sender,
            target,
        } => {
            tbl.set("kind", "TriggerScript")?;
            tbl.set("fn_name", fn_name.as_str())?;
            if let Some(sender) = sender {
                tbl.set("sender", pack_instance_luau(*sender))?;
            }
            if let Some(target) = target {
                tbl.set("target", pack_instance_luau(*target))?;
            }
        }
        ScriptEvent::LandingImpact {
            actor,
            fall_height,
            material,
        } => {
            tbl.set("kind", "LandingImpact")?;
            tbl.set("actor", pack_instance_luau(*actor))?;
            tbl.set("fall_height", *fall_height)?;
            tbl.set("material", format!("{material:?}").to_ascii_lowercase())?;
        }
    }
    Ok(tbl)
}

// ======================= Compact State Snapshot Codec ======================= //

const TAG_NIL: u8 = 0;
const TAG_BOOL: u8 = 1;
const TAG_NUMBER: u8 = 2;
const TAG_STRING: u8 = 3;
const TAG_VECTOR: u8 = 4;
const TAG_TABLE: u8 = 5;
const MAX_SNAPSHOT_DEPTH: u32 = 32;
const MAX_SNAPSHOT_TABLE_ENTRIES: usize = 100_000;

fn bump_state_revision(state: &Table, field: &str) {
    let next = match state.get::<Value>(field) {
        Ok(Value::Integer(v)) => v.saturating_add(1),
        Ok(Value::Number(v)) => (v + 1.0) as i64,
        _ => 1,
    };
    let _ = state.set(field, next);
}

fn snapshot_supported_key(v: &Value) -> bool {
    matches!(
        v,
        Value::Boolean(_)
            | Value::Integer(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Vector(_)
    )
}

fn snapshot_key_cmp(a: &Value, b: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let rank = |v: &Value| match v {
        Value::Boolean(_) => 0u8,
        Value::Integer(_) | Value::Number(_) => 1,
        Value::String(_) => 2,
        Value::Vector(_) => 3,
        _ => 4,
    };
    match (a, b) {
        (Value::Integer(ai), Value::Number(bn)) => (*ai as f64).total_cmp(bn),
        (Value::Number(an), Value::Integer(bi)) => an.total_cmp(&(*bi as f64)),
        _ => {
            let ra = rank(a);
            let rb = rank(b);
            if ra != rb {
                return ra.cmp(&rb);
            }
            match (a, b) {
                (Value::Boolean(x), Value::Boolean(y)) => x.cmp(y),
                (Value::Integer(x), Value::Integer(y)) => x.cmp(y),
                (Value::Number(x), Value::Number(y)) => x.total_cmp(y),
                (Value::String(x), Value::String(y)) => x.as_bytes().cmp(&y.as_bytes()),
                (Value::Vector(x), Value::Vector(y)) => x
                    .x()
                    .total_cmp(&y.x())
                    .then_with(|| x.y().total_cmp(&y.y()))
                    .then_with(|| x.z().total_cmp(&y.z())),
                _ => Ordering::Equal,
            }
        }
    }
}

fn encode_lua_value(
    val: &Value,
    out: &mut Vec<u8>,
    depth: u32,
    visiting: &mut HashSet<usize>,
) -> Result<(), ScriptError> {
    if depth > MAX_SNAPSHOT_DEPTH {
        return Err(ScriptError::Lua(mlua::Error::external(
            "Luau state snapshot exceeds maximum nesting depth",
        )));
    }
    match val {
        Value::Boolean(b) => {
            out.push(TAG_BOOL);
            out.push(u8::from(*b));
        }
        Value::Integer(i) => {
            out.push(TAG_NUMBER);
            out.extend_from_slice(&(*i as f64).to_le_bytes());
        }
        Value::Number(n) => {
            out.push(TAG_NUMBER);
            out.extend_from_slice(&n.to_le_bytes());
        }
        Value::String(s) => {
            out.push(TAG_STRING);
            let bytes = s.as_bytes();
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(&bytes);
        }
        Value::Vector(v) => {
            out.push(TAG_VECTOR);
            out.extend_from_slice(&v.x().to_le_bytes());
            out.extend_from_slice(&v.y().to_le_bytes());
            out.extend_from_slice(&v.z().to_le_bytes());
        }
        Value::Table(tbl) => {
            let ptr = tbl.to_pointer() as usize;
            if !visiting.insert(ptr) {
                return Err(ScriptError::Lua(mlua::Error::external(
                    "Luau state snapshot contains a cyclic table",
                )));
            }
            out.push(TAG_TABLE);
            let mut pairs: Vec<(Value, Value)> = Vec::new();
            for pair in tbl.pairs::<Value, Value>() {
                let (k, v) = pair?;
                if pairs.len() >= MAX_SNAPSHOT_TABLE_ENTRIES {
                    return Err(ScriptError::Lua(mlua::Error::external(
                        "Luau state table exceeds snapshot entry limit",
                    )));
                }
                if !snapshot_supported_key(&k) {
                    continue;
                }
                if matches!(
                    v,
                    Value::Nil
                        | Value::Boolean(_)
                        | Value::Integer(_)
                        | Value::Number(_)
                        | Value::String(_)
                        | Value::Vector(_)
                        | Value::Table(_)
                ) {
                    pairs.push((k, v));
                }
            }
            pairs.sort_by(|(ak, _), (bk, _)| snapshot_key_cmp(ak, bk));
            out.extend_from_slice(&(pairs.len() as u32).to_le_bytes());
            for (k, v) in pairs {
                encode_lua_value(&k, out, depth + 1, visiting)?;
                encode_lua_value(&v, out, depth + 1, visiting)?;
            }
            visiting.remove(&ptr);
        }
        _ => out.push(TAG_NIL),
    }
    Ok(())
}

fn snapshot_take<'a>(data: &'a [u8], pos: &mut usize, len: usize) -> Result<&'a [u8], ScriptError> {
    let end = pos
        .checked_add(len)
        .ok_or_else(|| ScriptError::Lua(mlua::Error::external("snapshot offset overflow")))?;
    let slice = data.get(*pos..end).ok_or_else(|| {
        ScriptError::Lua(mlua::Error::external("truncated state snapshot section"))
    })?;
    *pos = end;
    Ok(slice)
}

fn decode_lua_value(
    lua: &Lua,
    data: &[u8],
    pos: &mut usize,
    depth: u32,
) -> Result<Value, ScriptError> {
    if depth > MAX_SNAPSHOT_DEPTH {
        return Err(ScriptError::Lua(mlua::Error::external(
            "Luau state snapshot exceeds maximum nesting depth",
        )));
    }
    let tag_bytes = snapshot_take(data, pos, 1)?;
    match tag_bytes[0] {
        TAG_BOOL => {
            let b = snapshot_take(data, pos, 1)?[0];
            Ok(Value::Boolean(b != 0))
        }
        TAG_NUMBER => {
            let slice = snapshot_take(data, pos, 8)?;
            let mut arr = [0u8; 8];
            arr.copy_from_slice(slice);
            Ok(Value::Number(f64::from_le_bytes(arr)))
        }
        TAG_STRING => {
            let len_bytes = snapshot_take(data, pos, 4)?;
            let len = u32::from_le_bytes([len_bytes[0], len_bytes[1], len_bytes[2], len_bytes[3]])
                as usize;
            let bytes = snapshot_take(data, pos, len)?;
            Ok(Value::String(lua.create_string(bytes)?))
        }
        TAG_VECTOR => {
            let slice = snapshot_take(data, pos, 12)?;
            let x = f32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]);
            let y = f32::from_le_bytes([slice[4], slice[5], slice[6], slice[7]]);
            let z = f32::from_le_bytes([slice[8], slice[9], slice[10], slice[11]]);
            Ok(Value::Vector(mlua::Vector::new(x, y, z)))
        }
        TAG_TABLE => {
            let len_bytes = snapshot_take(data, pos, 4)?;
            let count = u32::from_le_bytes([len_bytes[0], len_bytes[1], len_bytes[2], len_bytes[3]])
                as usize;
            if count > MAX_SNAPSHOT_TABLE_ENTRIES {
                return Err(ScriptError::Lua(mlua::Error::external(
                    "Luau state table exceeds snapshot entry limit",
                )));
            }
            let tbl = lua.create_table_with_capacity(0, count)?;
            for _ in 0..count {
                let k = decode_lua_value(lua, data, pos, depth + 1)?;
                let v = decode_lua_value(lua, data, pos, depth + 1)?;
                tbl.set(k, v)?;
            }
            Ok(Value::Table(tbl))
        }
        TAG_NIL => Ok(Value::Nil),
        _ => Err(ScriptError::Lua(mlua::Error::external(
            "unknown tag in Luau state snapshot",
        ))),
    }
}

/// Bevy [`Resource`] wrapper around the Bevy-independent [`DaedalusRegistry`].
#[derive(Resource, Debug, Default)]
pub struct DaedalusRegistryResource(pub DaedalusRegistry);
