//! Thin binary entrypoint assembling Ferrum plugins and mounting game data.

use std::path::PathBuf;

use bevy::prelude::*;
use ferrum::game::{FerrumGamePlugin, GameLaunchConfig};
use ferrum_animation::AnimationPlugin;
use ferrum_assets::AssetsPlugin;
use ferrum_audio::AudioPlugin;
use ferrum_core::{CorePlugin, GameVersion};
use ferrum_kinematics::KinematicsPlugin;
use ferrum_render::{EnhancementsPreset, RenderEnhancements, RenderPlugin};
use ferrum_save::{SavePlugin, read_save_file};
use ferrum_scripting::{ScriptConfig, ScriptingPlugin};
use ferrum_ui::UiPlugin;
use ferrum_vfs::{VfsPlugin, VfsRegistry};
use ferrum_world::WorldPlugin;

/// Parsed CLI launch arguments.
#[derive(Debug)]
struct CliArgs {
    game_dir: Option<PathBuf>,
    scripts_dir: PathBuf,
    mod_dirs: Vec<PathBuf>,
    world_name: String,
    version: GameVersion,
    load_path: Option<PathBuf>,
    gfx_preset: EnhancementsPreset,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            game_dir: None,
            scripts_dir: PathBuf::from("scripts"),
            mod_dirs: Vec::new(),
            world_name: "WORLD.ZEN".to_string(),
            version: GameVersion::Gothic1,
            load_path: None,
            gfx_preset: EnhancementsPreset::Modern,
        }
    }
}

impl CliArgs {
    fn from_env() -> Self {
        let mut args = std::env::args().skip(1);
        let mut parsed = Self::default();

        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--game-dir" | "-g" => {
                    if let Some(val) = args.next() {
                        parsed.game_dir = Some(PathBuf::from(val));
                    }
                }
                "--scripts-dir" => {
                    if let Some(val) = args.next() {
                        parsed.scripts_dir = PathBuf::from(val);
                    }
                }
                "--mod-dir" => {
                    if let Some(val) = args.next() {
                        parsed.mod_dirs.push(PathBuf::from(val));
                    }
                }
                "--help" | "-h" => {
                    print_help();
                    std::process::exit(0);
                }
                "--world" | "-w" => {
                    if let Some(val) = args.next() {
                        parsed.world_name = val;
                    }
                }
                "--g2" => {
                    parsed.version = GameVersion::Gothic2;
                }
                "--load" | "-l" => {
                    if let Some(val) = args.next() {
                        parsed.load_path = Some(PathBuf::from(val));
                    }
                }
                "--classic" => {
                    parsed.gfx_preset = EnhancementsPreset::Classic;
                }
                "--gfx-preset" => {
                    if let Some(val) = args.next() {
                        if let Some(preset) = EnhancementsPreset::from_name(&val) {
                            parsed.gfx_preset = preset;
                        } else {
                            eprintln!(
                                "ferrum: unknown --gfx-preset '{val}' (expected modern, balanced, or classic); using modern"
                            );
                        }
                    }
                }
                _ => {}
            }
        }

        if parsed.game_dir.is_none() {
            let local_default = PathBuf::from("target/Gothic");
            if local_default.is_dir() {
                parsed.game_dir = Some(local_default);
            }
        }

        parsed
    }
}

fn print_help() {
    println!(
        "Ferrum engine\n\nUSAGE:\n  ferrum [OPTIONS]\n\nOPTIONS:\n  -g, --game-dir <DIR>      Gothic data directory (default: target/Gothic)\n      --scripts-dir <DIR>  Luau scripts directory (default: scripts)\n      --mod-dir <DIR>      Load a mod from <DIR>/init.luau (repeatable)\n  -w, --world <NAME>       World name (default: WORLD.ZEN)\n  -l, --load <SAVE>        Load a save archive\n      --g2                 Use Gothic 2 rules/data\n      --classic            Start with Classic render preset\n      --gfx-preset <NAME>  modern | balanced | classic\n  -h, --help               Print this help"
    );
}

fn main() {
    let mut cli = CliArgs::from_env();
    let initial_archive = cli
        .load_path
        .as_deref()
        .and_then(|path| match read_save_file(path) {
            Ok(archive) => {
                cli.world_name = archive.metadata.world_name.to_string();
                cli.version = archive.metadata.game_version;
                Some(archive)
            }
            Err(err) => {
                eprintln!("ferrum: failed to load save '{}': {err}", path.display());
                None
            }
        });
    let vfs = match cli.game_dir.as_deref() {
        Some(dir) => match VfsRegistry::mount_game_dir(dir) {
            Ok(reg) => reg,
            Err(err) => {
                eprintln!(
                    "ferrum: failed to mount game dir '{}': {err}",
                    dir.display()
                );
                VfsRegistry::new()
            }
        },
        None => VfsRegistry::new(),
    };

    let scripts_dir = cli.scripts_dir.clone();
    let script_config = ScriptConfig {
        scripts_dir: cli.scripts_dir,
        game_version: cli.version,
        mod_dirs: cli.mod_dirs,
        ..ScriptConfig::default()
    };

    App::new()
        .add_plugins(VfsPlugin::new(vfs))
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Ferrum".into(),
                ..default()
            }),
            ..default()
        }))
        .insert_resource(RenderEnhancements::from_preset(cli.gfx_preset))
        .insert_resource(GameLaunchConfig {
            world_name: cli.world_name,
            version: cli.version,
            scripts_dir,
            initial_archive,
        })
        .add_plugins((
            CorePlugin,
            AssetsPlugin,
            WorldPlugin,
            KinematicsPlugin::default(),
            AnimationPlugin,
            RenderPlugin,
            AudioPlugin,
            UiPlugin,
            ScriptingPlugin {
                config: script_config,
            },
            SavePlugin,
            FerrumGamePlugin,
        ))
        .run();
}
