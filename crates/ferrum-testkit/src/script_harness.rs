//! Boots the unmodified `scripts/main.luau` gameplay layer and records emitted [`EngineCommand`]s.

use std::path::PathBuf;

use ferrum_core::{GameVersion, WorldClock};
use ferrum_kinematics::CollisionWorld;
use ferrum_scripting::{
    BridgeActor, BridgeAudioZone, BridgeItem, BridgeVob, BridgeWorld, CommandBuffer,
    DialogInfoCatalog, EngineCommand, LuauRuntime, ScriptConfig, ScriptError, ScriptEvent,
    TickContext, WorldReadView, pack_instance_luau,
};
use ferrum_vm::DaedalusRegistry;
use ferrum_world::{BspIndex, FreePointRegistry, SectorTable, WayNet};

/// Deterministic per-tick recorder for the public [`EngineCommand`] contract.
#[derive(Debug, Default, Clone)]
pub struct CommandRecorder {
    commands: Vec<EngineCommand>,
}

impl CommandRecorder {
    /// Clears commands recorded for the previous tick.
    pub fn clear(&mut self) {
        self.commands.clear();
    }

    /// Appends one emitted command.
    pub fn push(&mut self, command: EngineCommand) {
        self.commands.push(command);
    }

    /// Returns all commands recorded for the current tick.
    #[must_use]
    pub fn commands(&self) -> &[EngineCommand] {
        &self.commands
    }

    /// Drains recorded commands.
    pub fn drain(&mut self) -> Vec<EngineCommand> {
        std::mem::take(&mut self.commands)
    }

    /// Returns true when any recorded command satisfies `predicate`.
    #[must_use]
    pub fn any(&self, predicate: impl FnMut(&EngineCommand) -> bool) -> bool {
        self.commands.iter().any(predicate)
    }

    /// Returns true when no commands were emitted.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Number of recorded commands.
    #[must_use]
    pub fn len(&self) -> usize {
        self.commands.len()
    }
}

/// Self-contained Dual-VM scenario harness around an unmodified Luau entrypoint.
pub struct ScriptHarness {
    pub runtime: LuauRuntime,
    pub clock: WorldClock,
    pub waynet: WayNet,
    pub sectors: SectorTable,
    pub collision: CollisionWorld,
    pub free_points: FreePointRegistry,
    pub vm_registry: DaedalusRegistry,
    pub dialog_infos: Option<DialogInfoCatalog>,
    pub bsp: Option<BspIndex>,
    pub hero: Option<BridgeActor>,
    pub actors: Vec<BridgeActor>,
    pub vobs: Vec<BridgeVob>,
    pub items: Vec<BridgeItem>,
    pub audio_zones: Vec<BridgeAudioZone>,
    pub recorder: CommandRecorder,
    buffer: CommandBuffer,
}

impl std::fmt::Debug for ScriptHarness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScriptHarness")
            .field("clock", &self.clock)
            .field("commands", &self.recorder.len())
            .finish_non_exhaustive()
    }
}

fn default_scripts_dir() -> PathBuf {
    crate::harness::workspace_scripts_dir()
}

impl ScriptHarness {
    /// Boots the workspace `scripts/main.luau` for `version`.
    pub fn boot(version: GameVersion) -> Result<Self, ScriptError> {
        Self::boot_with_scripts(default_scripts_dir(), version)
    }

    /// Alias for [`Self::boot`].
    pub fn new(version: GameVersion) -> Result<Self, ScriptError> {
        Self::boot(version)
    }

    /// Boots a custom scripts directory for `version`.
    pub fn boot_with_scripts(
        scripts_dir: PathBuf,
        version: GameVersion,
    ) -> Result<Self, ScriptError> {
        Self::boot_with_config(scripts_dir, Vec::new(), version)
    }

    /// Boots a custom scripts directory plus explicit mod directories.
    pub fn boot_with_config(
        scripts_dir: PathBuf,
        mod_dirs: Vec<PathBuf>,
        version: GameVersion,
    ) -> Result<Self, ScriptError> {
        let mut runtime = LuauRuntime::new(ScriptConfig {
            scripts_dir,
            game_version: version,
            hot_reload: false,
            mod_dirs,
            step_budget: Some(10_000_000),
        })?;
        runtime.load_entrypoint()?;
        Ok(Self {
            runtime,
            clock: WorldClock::default(),
            waynet: WayNet::default(),
            sectors: SectorTable::default(),
            collision: CollisionWorld::default(),
            free_points: FreePointRegistry::default(),
            vm_registry: DaedalusRegistry::default(),
            dialog_infos: None,
            bsp: None,
            hero: None,
            actors: Vec::new(),
            vobs: Vec::new(),
            items: Vec::new(),
            audio_zones: Vec::new(),
            recorder: CommandRecorder::default(),
            buffer: CommandBuffer::default(),
        })
    }

    /// Sets the synthetic hero pose exposed via `engine.world.hero_pose`, mirroring the
    /// bound instance into the gameplay state so UI/interaction scenarios see the hero.
    pub fn set_hero(&mut self, hero: Option<BridgeActor>) {
        let source = match &hero {
            Some(actor) => format!(
                "State.hero_instance = {}",
                pack_instance_luau(actor.instance)
            ),
            None => "State.hero_instance = nil".to_string(),
        };
        let _ = self.runtime.lua().load(source).exec();
        self.hero = hero;
    }

    /// Sets the synthetic non-hero actors exposed via `engine.world.*`.
    pub fn set_actors(&mut self, actors: Vec<BridgeActor>) {
        self.actors = actors;
    }

    /// Sets the synthetic interactive VOBs exposed via `engine.world.vob_info`.
    pub fn set_vobs(&mut self, vobs: Vec<BridgeVob>) {
        self.vobs = vobs;
    }

    /// Sets the synthetic inventory item rows exposed via `engine.world.inventory`.
    pub fn set_items(&mut self, items: Vec<BridgeItem>) {
        self.items = items;
    }

    /// Sets the synthetic acoustic zones exposed via `engine.world.music_zone`.
    pub fn set_audio_zones(&mut self, audio_zones: Vec<BridgeAudioZone>) {
        self.audio_zones = audio_zones;
    }

    fn with_bridge_context<T>(
        &mut self,
        run: impl FnOnce(&mut LuauRuntime, &mut TickContext<'_>) -> Result<T, ScriptError>,
    ) -> Result<T, ScriptError> {
        self.buffer = CommandBuffer::default();
        let value = {
            let Self {
                runtime,
                clock,
                waynet,
                sectors,
                collision,
                free_points,
                vm_registry,
                dialog_infos,
                bsp,
                hero,
                actors,
                vobs,
                items,
                audio_zones,
                buffer,
                ..
            } = self;
            let bridge = BridgeWorld {
                hero: hero.clone(),
                actors,
                vobs,
                items,
                audio_zones,
                menu_items: &[],
                bsp: bsp.as_ref(),
                cutscenes: None,
                index: None,
            };
            let mut ctx = TickContext {
                game_version: runtime.config().game_version,
                clock,
                world_view: WorldReadView { waynet, sectors },
                free_points,
                collision,
                vm_registry,
                commands: buffer.commands_mut(),
                dialog_infos: dialog_infos.as_ref(),
                bridge_depth: 0,
                bridge: Some(&bridge),
            };
            run(runtime, &mut ctx)?
        };
        for command in self.buffer.drain() {
            self.recorder.push(command);
        }
        Ok(value)
    }

    /// Executes one deterministic script tick and returns the commands emitted by it.
    pub fn tick(&mut self, events: &[ScriptEvent]) -> Result<&[EngineCommand], ScriptError> {
        self.recorder.clear();
        self.with_bridge_context(|runtime, ctx| runtime.tick(ctx, events))?;
        Ok(self.recorder.commands())
    }

    /// Runs `on_world_startup` against the current synthetic world state.
    pub fn start_world(&mut self, world_name: &str) -> Result<(), ScriptError> {
        self.recorder.clear();
        self.with_bridge_context(|runtime, ctx| runtime.call_world_startup(ctx, world_name))
    }

    /// Evaluates `source` inside the stack-borrowed bridge scope and records emitted commands.
    pub fn eval_scoped<T: mlua::FromLuaMulti>(&mut self, source: &str) -> Result<T, ScriptError> {
        self.recorder.clear();
        self.with_bridge_context(|runtime, ctx| runtime.eval_in_context::<T>(ctx, source))
    }

    /// Runs a typed Luau scenario module (`scripts/tests/scenarios/<name>.luau`).
    pub fn run_scenario<T: mlua::FromLuaMulti>(&mut self, name: &str) -> Result<T, ScriptError> {
        let source = format!("return require('tests/scenarios/{name}')()");
        self.eval_scoped(&source)
    }

    /// Runs a typed Luau scenario module with a primitive Lua argument list.
    pub fn run_scenario_with<T: mlua::FromLuaMulti>(
        &mut self,
        name: &str,
        args: &str,
    ) -> Result<T, ScriptError> {
        let source = format!("return require('tests/scenarios/{name}')({args})");
        self.eval_scoped(&source)
    }

    /// Evaluates a Luau expression against the live runtime.
    pub fn eval<T: mlua::FromLuaMulti>(&self, source: &str) -> Result<T, ScriptError> {
        self.runtime.lua().load(source).eval().map_err(Into::into)
    }
}
