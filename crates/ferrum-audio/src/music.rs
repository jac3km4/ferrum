//! Adaptive music backend trait, `Music.dat` table, and `VZoneMusic`/time/combat theme selection.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use bevy_ecs::prelude::{Local, Res, ResMut, Resource};
use compact_str::CompactString;
use ferrum_core::WorldClock;
use serde::{Deserialize, Serialize};

/// Musical boundary at which a theme transition takes effect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TransitionTiming {
    Immediate,
    Beat,
    #[default]
    Measure,
}

/// Transition embellishment style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Embellishment {
    #[default]
    None,
    Groove,
    Intro,
    Fill,
    Break,
    End,
    EndAndIntro,
}

/// Transition effect authored on a `C_MusicTheme` definition in `Music.dat`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MusicTransitionEffect {
    #[default]
    Unknown,
    None,
    Groove,
    Fill,
    Break,
    Intro,
    End,
    EndAndIntro,
}

impl MusicTransitionEffect {
    /// Maps a raw `Music.dat` enum integer (0..=7) into a transition effect.
    #[must_use]
    pub const fn from_raw(raw: i32) -> Self {
        match raw {
            1 => Self::None,
            2 => Self::Groove,
            3 => Self::Fill,
            4 => Self::Break,
            5 => Self::Intro,
            6 => Self::End,
            7 => Self::EndAndIntro,
            _ => Self::Unknown,
        }
    }
}

/// Combat urgency tier used for `Std` / `Thr` / `Fgt` music variants.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CombatUrgency {
    #[default]
    Standard,
    Threat,
    Fight,
}

impl CombatUrgency {
    #[must_use]
    pub const fn mode_tag(self) -> &'static str {
        match self {
            Self::Standard => "STD",
            Self::Threat => "THR",
            Self::Fight => "FGT",
        }
    }
}

/// Pure data specification of an adaptive music theme (populated from `Music.dat`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MusicThemeSpec {
    pub name: CompactString,
    pub file: CompactString,
    pub volume: f32,
    pub transition_effect: MusicTransitionEffect,
    pub transition_timing: TransitionTiming,
}

/// Lookup table of all `C_MUSICTHEME` instances parsed from `Music.dat`.
#[derive(Resource, Clone, Debug, Default)]
pub struct MusicTable {
    themes: HashMap<CompactString, MusicThemeSpec>,
}

impl MusicTable {
    /// Inserts or replaces a theme keyed by uppercase name.
    pub fn insert(&mut self, mut theme: MusicThemeSpec) {
        let key = CompactString::new(theme.name.to_ascii_uppercase());
        if theme.name.is_empty() {
            theme.name.clone_from(&key);
        }
        self.themes.insert(key, theme);
    }

    /// Looks up a theme by case-insensitive name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&MusicThemeSpec> {
        self.themes
            .get(CompactString::new(name.to_ascii_uppercase()).as_str())
    }

    /// Returns the number of loaded themes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.themes.len()
    }

    /// Returns true when no themes are loaded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.themes.is_empty()
    }

    /// Iterates over all themes in deterministic name order.
    pub fn sorted_themes(&self) -> Vec<&MusicThemeSpec> {
        let mut themes: Vec<&MusicThemeSpec> = self.themes.values().collect();
        themes.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        themes
    }
}

/// Returns true during Gothic's daytime music window (`04:00` inclusive to `21:00` inclusive).
#[must_use]
pub fn is_music_daytime(seconds_of_day: f32) -> bool {
    let hours = seconds_of_day.rem_euclid(WorldClock::SECONDS_PER_DAY) / 3600.0;
    (4.0..=21.0).contains(&hours)
}

/// Normalizes a `VZoneMusic` VOB name into its theme prefix by stripping the leading
/// `<world>_` portion, matching the original engine's `_` convention.
#[must_use]
pub fn music_zone_tag(zone_name: &str) -> String {
    let trimmed = zone_name.trim();
    trimmed
        .split_once('_')
        .map_or(trimmed, |(_, rest)| rest)
        .to_ascii_uppercase()
}

/// Builds the ordered candidate `Music.dat` theme names for the current zone/day/urgency.
#[must_use]
pub fn music_candidates(
    zone_prefix: Option<&str>,
    default_prefix: Option<&str>,
    is_day: bool,
    urgency: CombatUrgency,
) -> Vec<String> {
    let day_primary = if is_day { "DAY" } else { "NGT" };
    let mut mode_tags: Vec<&str> = vec![urgency.mode_tag()];
    if urgency == CombatUrgency::Threat {
        mode_tags.push("FGT");
    }
    if urgency != CombatUrgency::Standard {
        mode_tags.push("STD");
    }
    let mut day_tags: Vec<&str> = vec![day_primary];
    if !is_day {
        day_tags.push("DAY");
    }

    let mut out = Vec::new();
    let prefixes: Vec<Option<&str>> = [zone_prefix, default_prefix, Some("DEF")].into();
    for prefix in prefixes {
        let Some(prefix) = prefix.map(str::trim).filter(|p| !p.is_empty()) else {
            continue;
        };
        let upper = prefix.to_ascii_uppercase();
        for day in &day_tags {
            for mode in &mode_tags {
                let candidate = format!("{upper}_{day}_{mode}");
                if !out.contains(&candidate) {
                    out.push(candidate);
                }
            }
        }
    }
    out
}

fn find_music_theme<'a>(
    table: &'a MusicTable,
    zone_prefix: Option<&str>,
    default_prefix: Option<&str>,
    is_day: bool,
    urgency: CombatUrgency,
) -> Option<&'a MusicThemeSpec> {
    let day_primary = if is_day { "DAY" } else { "NGT" };
    let day_tags = [day_primary, "DAY"];
    let day_count = if is_day { 1 } else { 2 };
    let mut mode_tags = [urgency.mode_tag(), "FGT", "STD"];
    let mut mode_count = 1usize;
    if urgency == CombatUrgency::Threat {
        mode_tags[mode_count] = "FGT";
        mode_count += 1;
    }
    if urgency != CombatUrgency::Standard {
        mode_tags[mode_count] = "STD";
        mode_count += 1;
    }
    let mut candidate = compact_str::CompactString::new("");
    for prefix in [zone_prefix, default_prefix, Some("DEF")] {
        let Some(prefix) = prefix.map(str::trim).filter(|value| !value.is_empty()) else {
            continue;
        };
        let upper = prefix.to_ascii_uppercase();
        for day in &day_tags[..day_count] {
            for mode in &mode_tags[..mode_count] {
                candidate.clear();
                candidate.push_str(&upper);
                candidate.push('_');
                candidate.push_str(day);
                candidate.push('_');
                candidate.push_str(mode);
                if let Some(theme) = table.get(candidate.as_str()) {
                    return Some(theme);
                }
            }
        }
    }
    None
}

/// Computes the transition effect using Gothic's urgency/day transition heuristics.
#[must_use]
pub fn compute_transition_effect(
    previous_urgency: CombatUrgency,
    next_urgency: CombatUrgency,
    authored: MusicTransitionEffect,
) -> MusicTransitionEffect {
    if next_urgency == CombatUrgency::Standard {
        if previous_urgency == CombatUrgency::Fight {
            return MusicTransitionEffect::Intro;
        }
        if previous_urgency == CombatUrgency::Threat {
            return MusicTransitionEffect::Groove;
        }
    } else if next_urgency == CombatUrgency::Fight && previous_urgency == CombatUrgency::Threat {
        return MusicTransitionEffect::Fill;
    } else if next_urgency == CombatUrgency::Threat && previous_urgency == CombatUrgency::Fight {
        return MusicTransitionEffect::None;
    }
    if matches!(
        authored,
        MusicTransitionEffect::Unknown | MusicTransitionEffect::Break
    ) {
        // `BREAK` is effectively the default authored value in vanilla scripts.
        MusicTransitionEffect::End
    } else {
        authored
    }
}

/// Converts a computed transition effect into target-specific embellishment metadata.
#[must_use]
pub const fn effect_to_embellishment(effect: MusicTransitionEffect) -> Embellishment {
    match effect {
        MusicTransitionEffect::Unknown | MusicTransitionEffect::None => Embellishment::None,
        MusicTransitionEffect::Groove => Embellishment::Groove,
        MusicTransitionEffect::Fill => Embellishment::Fill,
        MusicTransitionEffect::Break => Embellishment::Break,
        MusicTransitionEffect::Intro => Embellishment::Intro,
        MusicTransitionEffect::End => Embellishment::End,
        MusicTransitionEffect::EndAndIntro => Embellishment::EndAndIntro,
    }
}

/// Active music zone/combat state driven by `VZoneMusic`, clock, and fight urgency.
#[derive(Resource, Clone, Debug)]
pub struct MusicDirector {
    pub enabled: bool,
    pub zone_prefix: Option<CompactString>,
    pub default_prefix: Option<CompactString>,
    pub urgency: CombatUrgency,
    /// Optional explicit theme override (for example from `SetMusicTheme` script commands).
    pub forced_theme: Option<CompactString>,
    /// Optional explicit timing override for the forced theme.
    pub forced_timing: Option<TransitionTiming>,
    /// Master music bus volume (0..=1).
    pub volume: f32,
    pub current_theme: Option<CompactString>,
    pub last_urgency: CombatUrgency,
    pub last_timing: Option<TransitionTiming>,
    pub last_embellishment: Option<Embellishment>,
}

impl Default for MusicDirector {
    fn default() -> Self {
        Self {
            enabled: true,
            zone_prefix: None,
            default_prefix: None,
            urgency: CombatUrgency::Standard,
            forced_theme: None,
            forced_timing: None,
            volume: 1.0,
            current_theme: None,
            last_urgency: CombatUrgency::Standard,
            last_timing: None,
            last_embellishment: None,
        }
    }
}

/// Resolved adaptive music transition request.
#[derive(Clone, Debug, PartialEq)]
pub struct MusicDirective {
    pub theme: MusicThemeSpec,
    pub timing: TransitionTiming,
    pub embellishment: Embellishment,
}

/// Selects the best matching theme from `table` and computes its transition plan.
#[must_use]
pub fn resolve_music_directive(
    table: &MusicTable,
    director: &MusicDirector,
    seconds_of_day: f32,
) -> Option<MusicDirective> {
    if !director.enabled {
        return None;
    }
    let is_day = is_music_daytime(seconds_of_day);
    let theme = if let Some(forced) = director.forced_theme.as_deref() {
        table.get(forced)?
    } else {
        find_music_theme(
            table,
            director.zone_prefix.as_deref(),
            director.default_prefix.as_deref(),
            is_day,
            director.urgency,
        )?
    };
    let effect = compute_transition_effect(
        director.last_urgency,
        director.urgency,
        theme.transition_effect,
    );
    Some(MusicDirective {
        theme: theme.clone(),
        timing: director.forced_timing.unwrap_or(theme.transition_timing),
        embellishment: effect_to_embellishment(effect),
    })
}

/// Pluggable adaptive music synthesis backend (`NullMusicBackend` by default; `DirectMusicBackend` optional).
pub trait AdaptiveMusicBackend: Send + Sync + 'static {
    fn transition(&mut self, theme: &MusicThemeSpec, timing: TransitionTiming, emb: Embellishment);
    fn set_volume(&mut self, volume: f32);
    fn render_stereo(&mut self, out: &mut [f32]);
    /// Silences/stops current playback (called when the director is disabled).
    fn stop(&mut self) {}
}

/// Zero-cost silent backend used in headless tests and builds without `--features directmusic`.
#[derive(Clone, Copy, Debug, Default)]
pub struct NullMusicBackend;

impl AdaptiveMusicBackend for NullMusicBackend {
    fn transition(
        &mut self,
        _theme: &MusicThemeSpec,
        _timing: TransitionTiming,
        _emb: Embellishment,
    ) {
    }

    fn set_volume(&mut self, _volume: f32) {}

    fn render_stereo(&mut self, out: &mut [f32]) {
        out.fill(0.0);
    }
}

/// Thread-safe shared backend handle allowing the realtime audio decoder to render the
/// same `DirectMusic` performance driven by the ECS resource.
pub type SharedMusicBackend = Arc<Mutex<Box<dyn AdaptiveMusicBackend>>>;

/// Locks a shared backend, recovering the inner value if a render panicked while holding it.
pub(crate) fn lock_music_backend(
    backend: &SharedMusicBackend,
) -> MutexGuard<'_, Box<dyn AdaptiveMusicBackend>> {
    match backend.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Bevy resource owning the active [`AdaptiveMusicBackend`] implementation.
#[derive(Resource)]
pub struct AdaptiveMusicPlayer {
    backend: SharedMusicBackend,
    volume: f32,
    current_theme: Option<CompactString>,
}

impl std::fmt::Debug for AdaptiveMusicPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdaptiveMusicPlayer")
            .field("volume", &self.volume)
            .field("current_theme", &self.current_theme)
            .finish_non_exhaustive()
    }
}

impl Default for AdaptiveMusicPlayer {
    fn default() -> Self {
        Self::new(NullMusicBackend)
    }
}

impl AdaptiveMusicPlayer {
    /// Creates a player using `backend`.
    pub fn new(backend: impl AdaptiveMusicBackend) -> Self {
        let backend: Box<dyn AdaptiveMusicBackend> = Box::new(backend);
        Self {
            backend: Arc::new(Mutex::new(backend)),
            volume: 1.0,
            current_theme: None,
        }
    }

    /// Returns a clone of the shared backend handle for the realtime audio decoder.
    #[must_use]
    pub fn shared_backend(&self) -> SharedMusicBackend {
        Arc::clone(&self.backend)
    }

    /// Replaces the active backend (e.g. swapping in `DirectMusicBackend` at runtime).
    pub fn set_backend(&mut self, backend: impl AdaptiveMusicBackend) {
        let backend: Box<dyn AdaptiveMusicBackend> = Box::new(backend);
        self.backend = Arc::new(Mutex::new(backend));
        self.current_theme = None;
    }

    /// Sets the player master volume (`0..=1`).
    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        lock_music_backend(&self.backend).set_volume(self.volume);
    }

    /// Current theme name, if any theme has been started.
    #[must_use]
    pub fn current_theme(&self) -> Option<&str> {
        self.current_theme.as_deref()
    }

    /// Starts/transitions to `theme`.
    pub fn transition(
        &mut self,
        theme: &MusicThemeSpec,
        timing: TransitionTiming,
        embellishment: Embellishment,
    ) {
        let mut backend = lock_music_backend(&self.backend);
        backend.set_volume(self.volume);
        backend.transition(theme, timing, embellishment);
        self.current_theme = Some(theme.name.clone());
    }

    /// Renders interleaved stereo `f32` samples from the active backend.
    pub fn render_stereo(&mut self, out: &mut [f32]) {
        lock_music_backend(&self.backend).render_stereo(out);
    }

    /// Stops playback and clears the active theme.
    pub fn stop(&mut self) {
        lock_music_backend(&self.backend).stop();
        self.current_theme = None;
    }
}

/// Bevy system updating the adaptive music player whenever the selected theme or urgency changes.
pub fn tick_adaptive_music(
    clock: Option<Res<WorldClock>>,
    table: Res<MusicTable>,
    mut director: ResMut<MusicDirector>,
    mut player: ResMut<AdaptiveMusicPlayer>,
    mut last_volume: Local<f32>,
) {
    if (*last_volume - director.volume).abs() > 0.001 {
        *last_volume = director.volume;
        player.set_volume(director.volume.clamp(0.0, 1.0));
    }
    let seconds = clock.map_or(12.0 * 3600.0, |c| c.seconds_of_day);
    let Some(directive) = resolve_music_directive(&table, &director, seconds) else {
        // Disabling the director (or losing the active theme) must stop the backend,
        // not leave the last theme looping forever.
        if player.current_theme().is_some() {
            player.stop();
        }
        director.current_theme = None;
        return;
    };
    let urgency_changed = director.last_urgency != director.urgency;
    let changed = director.current_theme.as_deref() != Some(directive.theme.name.as_str())
        || director.last_timing != Some(directive.timing)
        || (urgency_changed && director.last_embellishment != Some(directive.embellishment));
    if changed {
        player.transition(&directive.theme, directive.timing, directive.embellishment);
        director.current_theme = Some(directive.theme.name.clone());
        director.last_timing = Some(directive.timing);
        director.last_embellishment = Some(directive.embellishment);
    }
    director.last_urgency = director.urgency;
}
