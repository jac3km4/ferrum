# Ferrum

**Ferrum** is a greenfield, zero-`unsafe` Rust + Bevy 0.20 3D RPG engine designed to run **vanilla Gothic 1** and **Gothic 2: Night of the Raven** from original game data, while keeping the core engine domain-pure and modular.

> **Core Thesis:** Split the engine cleanly into two halves:
> 1. **A domain-pure Rust + Bevy 0.20 core (`crates/ferrum-*`)** — strict layered DAG, zero `unsafe`, zero Gothic-specific crate names or gameplay rules.
> 2. **A hot-reloadable, `--!strict` typed Luau gameplay layer (`scripts/`)** — paired with a pure-Rust Daedalus bytecode VM (`ferrum-vm`) — that implements game rules (`g1`/`g2`), script externals, AI queues, combat, interactions, UI choreography, and sandboxed mods.

<img width="728" alt="Screenshot" src="https://github.com/user-attachments/assets/4b7e1aab-d5be-42cb-ad6c-a2ea7b7e508f" />

---

## Features

- **Native Gothic Asset & VFS Stack**: Pure-Rust VDF v2 / compressed VDF stream / `_work/` overlay mounting (`vfs://`), 3-encoding archive pull-parser (`ASCII`, `BINARY`, `BIN_SAFE`), and decoders for `.TEX` (BC1/BC2/BC3 passthrough + legacy formats), `.MSH`, `.MRM`, `.ZEN`, `.MDH`, `.MDM`/`.MDL`, `.MAN`, `.MMB`, `.MDS`/`.MSB`, `.FNT`, and `OU.BIN`/`OU.CSL`.
- **Single Coordinate-Space Boundary**: Source coordinates (left-handed, centimeters) are converted once at asset decode time into right-handed, meter-scale `glam` world space with flipped triangle winding.
- **Modernized Bevy 0.20 PBR Rendering (with Classic Toggle)**:
  - Custom `.wesl` `MaterialExtension` shaders for world surfaces (baked vertex AO + dynamic CSM sun, alpha modes, UV scroll, animated `_A0` textures), Beer-Lambert PBR water with shoreline foam & refraction, atmospheric 24h day/night sky, rain/lightning, volumetric fog, flickering lights, and post-processing.
  - Runtime presets: `Modern` (default), `Balanced`, and `Classic`.
- **`parry3d` Kinematics & World Simulation**:
  - Multi-layer `CollisionWorld` (`glam`-native `parry3d` 0.31) with a 10-state `KinematicMotor` (`Grounded`, `InAir`, `Falling`, `Sliding`, `Jumping`, `JumpUp`, `ClimbUp`, `Wading`, `Swimming`, `Diving`), 4-tier ledge climbing, ladder attachment, weapon-arc sweeps, and ballistic projectiles.
  - BSP sector tracking (`InSector` / `On<SectorChanged>`), `WayNet` A\* pathfinding, `FreePoint` reservations, and VOB triggers/movers.
- **Skeletal, Overlay & Morph Animation**:
  - Multi-layer bone blending (`<= 96` bones) feeding Bevy `SkinnedMesh`, LIFO `.MDS` overlay stack, root-motion delta extraction, `ZS_*` bone-slot attachments, 4-layer `.MMB` facial morphs, and exact frame-tag observers (`On<AnimTagReached>`).
- **Dual-VM Scripting & Modding**:
  - Standalone, Bevy-independent Daedalus bytecode VM (`ferrum-vm`) with generational `InstanceArena`, `SELF`/`OTHER`/`VICTIM`/`HERO`/`ITEM` scopes, and `Strict`/`Lenient` execution.
  - `--!strict` Luau runtime (`mlua`) with scoped borrowed `TickContext`, zero-alloc `vector` ↔ `Vec3` bridge, `CommandBuffer`, hot-reload, generated `scripts/types/engine.d.luau` / `state.d.luau`, and sandboxed `--mod-dir` mod hooks.
- **Pure-Rust Audio & Adaptive DirectMusic**:
  - Pure-Rust WAV (PCM + IMA/MS-ADPCM) spatial SFX & voice playback (`ferrum-audio`).
  - Pure-Rust DirectMusic RIFF/DLS parser, wavetable synthesizer, and sample-accurate performance sequencer (`ferrum-dmusic`) driven by `Music.dat` and `VZoneMusic` zones.
- **UI, Multi-World Travel & Savegames**:
  - `.FNT` bitmap font rendering, `MENU.DAT` integration, subtitles/choices, grid inventory/container/trade panels, character sheet, quest log, and an in-game Luau developer console.
  - Versioned `FSAV` save archives (`ferrum-save`) built on Bevy `DynamicWorld`, persisting `Persistent` entities/relationships, `VisitedWorldCache` world-travel state, `ferrum-vm` snapshots, Luau `State`, and camera thumbnails.

---

## Architecture

### Workspace Crate Map & Dependency Groups

Strict acyclic dependencies and workspace-wide `#![deny(unsafe_code)]` are enforced by `crates/ferrum-testkit/tests/layering.rs`:

```text
Entrypoint & tooling
  ├── ferrum          (thin binary: CLI, game discovery, plugin assembly, game loop)
  ├── ferrum-dmusic   (standalone pure-Rust DirectMusic & DLS wavetable synthesizer)
  └── ferrum-testkit  (dev-only: synthetic binary builders, headless TestApp, ScriptHarness)

Scripting & persistence
  ├── ferrum-save       ──► ferrum-core, ferrum-world, ferrum-vm, ferrum-scripting
  ├── ferrum-scripting  ──► ferrum-core, ferrum-vfs, ferrum-assets, ferrum-world,
  │                         ferrum-kinematics, ferrum-animation, ferrum-render,
  │                         ferrum-audio, ferrum-ui, ferrum-vm
  └── ferrum-vm         ──► standalone pure-Rust Daedalus bytecode VM

Runtime subsystems
  ├── ferrum-render     ──► ferrum-core, ferrum-assets, ferrum-world
  ├── ferrum-audio      ──► ferrum-core, ferrum-vfs, ferrum-dmusic
  ├── ferrum-world      ──► ferrum-core, ferrum-assets
  ├── ferrum-kinematics ──► ferrum-core, ferrum-assets
  ├── ferrum-animation  ──► ferrum-core, ferrum-assets
  └── ferrum-ui         ──► ferrum-core, ferrum-assets

Data & I/O
  ├── ferrum-assets     ──► ferrum-core
  └── ferrum-vfs        ──► ferrum-core

Foundation
  └── ferrum-core       ──► space conversions, IDs, SimSet/VisualSet, ECS relationships & events
```

---

## Getting Started

### Prerequisites

- **Rust**: 2024 edition (`rust-version = "1.97"` in `Cargo.toml`)
- **Linux system packages** (for windowing/audio/input):
  `pkg-config`, `libasound2-dev`, `libudev-dev`, `libxkbcommon-dev`, `libwayland-dev`
  *(Linux builds default to `clang` + `lld` via `.cargo/config.toml`)*
- **Game Data**: An original Gothic 1 or Gothic 2: NotR installation (placed at `target/Gothic` for auto-discovery, or passed via `--game-dir`).
- **Optional**: [`luau-lsp`](https://github.com/JohnnyMorganz/luau-lsp) for static type-checking `scripts/`.
- **Optional**: [`cargo-nextest`](https://nexte.st/) (`cargo install cargo-nextest --locked`) for running the test suite.

### Building & Running

```bash
# Run against ./target/Gothic (if present)
cargo run -p ferrum

# Fast incremental dev linking on Linux
cargo run -p ferrum --features dynamic

# Explicit game directory (default features include audio, DirectMusic, gamepad, Wayland/X11)
cargo run -p ferrum -- --game-dir /path/to/Gothic

# Minimal/headless build without desktop features
cargo run -p ferrum --no-default-features -- --game-dir /path/to/Gothic
```

---

## Testing & Verification

```bash
# Formatting & strict workspace lints (unwrap/expect/panic/unsafe denied)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings

# Shader validation & hermetic unit/integration tests (no copyrighted assets required)
cargo nextest run -p ferrum-render shader_validation
cargo nextest run --workspace --exclude ferrum
cargo nextest run -p ferrum

# Doc tests (nextest does not run doctests)
cargo test --workspace --doc

# Opt-in corpus tests (requires local Gothic data in target/Gothic or FERRUM_GOTHIC_DIR)
cargo nextest run --workspace --run-ignored only

# Strict Luau static analysis
luau-lsp analyze --platform=standard \
  --defs=scripts/types/engine.d.luau \
  --defs=scripts/types/state.d.luau \
  $(find scripts -name '*.luau' ! -name '*.d.luau' | sort)
```

---

## License

Dual-licensed under **MIT** or **Apache-2.0** (see `Cargo.toml`).
