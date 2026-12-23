//! Headless Bevy ECS [`TestApp`] driver and local Gothic corpus path resolver.

use ferrum_vfs::VfsRegistry;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use bevy_app::{App, TaskPoolPlugin};
use bevy_state::app::StatesPlugin;
use bevy_time::{TimePlugin, TimeUpdateStrategy};
use ferrum_core::CorePlugin;

/// Deterministic, GPU-free headless Bevy test application.
pub struct TestApp {
    pub app: App,
    pub fixed_dt: Duration,
}

impl std::fmt::Debug for TestApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TestApp")
            .field("fixed_dt", &self.fixed_dt)
            .finish_non_exhaustive()
    }
}

impl TestApp {
    /// Creates a headless Bevy [`App`] with manual deterministic 60 Hz stepping.
    pub fn headless() -> Self {
        let fixed_dt = Duration::from_secs_f64(1.0 / 60.0);
        let mut app = App::new();
        app.add_plugins((
            TaskPoolPlugin::default(),
            TimePlugin,
            StatesPlugin,
            CorePlugin,
        ))
        .insert_resource(TimeUpdateStrategy::ManualDuration(fixed_dt));
        Self { app, fixed_dt }
    }

    /// Advances the app by exactly `ticks` deterministic updates.
    pub fn step_ticks(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.app.update();
        }
    }
}

/// Returns the canonical workspace `scripts/` directory.
#[must_use]
pub fn workspace_scripts_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("scripts")
}

/// Selects fast structural and sampled prefix lengths for truncation resilience tests.
#[must_use]
pub fn truncation_lengths(len: usize) -> Vec<usize> {
    if len <= 64 {
        return (0..len).collect();
    }
    let mut out: Vec<usize> = Vec::new();
    let mut push = |value: usize| {
        if value < len && !out.contains(&value) {
            out.push(value);
        }
    };
    for value in 0..=24 {
        push(value);
    }
    let step = (len / 64).max(1);
    for value in (0..len).step_by(step) {
        push(value);
        push(value.saturating_add(1).min(len.saturating_sub(1)));
    }
    for value in len.saturating_sub(24)..len {
        push(value);
    }
    out.sort_unstable();
    out
}

/// Resolves the local Gothic installation directory (`$FERRUM_GOTHIC_DIR` or workspace `target/Gothic`).
pub fn gothic_dir() -> Option<PathBuf> {
    if let Ok(env_dir) = std::env::var("FERRUM_GOTHIC_DIR") {
        let path = PathBuf::from(env_dir);
        if path.is_dir() {
            return Some(path);
        }
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir.parent()?.parent()?;
    let default_dir = workspace_root.join("target").join("Gothic");
    default_dir.is_dir().then_some(default_dir)
}

/// Returns the local Gothic directory for `#[ignore]` corpus tests, or an error message if missing.
pub fn require_gothic_dir() -> Result<PathBuf, String> {
    gothic_dir().ok_or_else(|| {
        "local Gothic data not found (set FERRUM_GOTHIC_DIR or place files in target/Gothic)"
            .to_string()
    })
}

/// RAII temporary directory guard for tests that need an isolated filesystem.
#[derive(Debug)]
pub struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    /// Creates a unique temporary directory named `prefix-<pid>-<nanos>`.
    pub fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "ferrum-{prefix}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos())
        ));
        let _ = std::fs::create_dir_all(&path);
        Self { path }
    }

    /// Returns the guarded directory path.
    #[must_use]
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Mounts the local Gothic corpus once per test binary and shares the immutable VFS.
pub fn shared_gothic_vfs() -> Option<&'static VfsRegistry> {
    static SHARED: OnceLock<Option<VfsRegistry>> = OnceLock::new();
    SHARED
        .get_or_init(|| {
            let dir = gothic_dir()?;
            VfsRegistry::mount_game_dir(&dir).ok()
        })
        .as_ref()
}

/// Simple deterministic event collector used by thin ECS boundary tests.
#[derive(Debug, Default)]
pub struct EventLog<E> {
    events: Vec<E>,
}

impl<E> EventLog<E> {
    /// Records one observed event.
    pub fn push(&mut self, event: E) {
        self.events.push(event);
    }

    /// Returns all recorded events.
    #[must_use]
    pub fn events(&self) -> &[E] {
        &self.events
    }

    /// Returns true if any recorded event matches `predicate`.
    pub fn any(&self, predicate: impl FnMut(&E) -> bool) -> bool {
        self.events.iter().any(predicate)
    }

    /// Drains all recorded events.
    pub fn drain(&mut self) -> Vec<E> {
        std::mem::take(&mut self.events)
    }
}
