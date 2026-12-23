//! Pure-Rust `ferrum-dmusic` backend adapting the `DirectMusic` engine to [`AdaptiveMusicBackend`].

use ferrum_dmusic::{Embellishment as DmEmbellishment, Loader, Performance, TimingBoundary};

use crate::error::AudioError;
use crate::music::{AdaptiveMusicBackend, Embellishment, MusicThemeSpec, TransitionTiming};

/// Pure-Rust `DirectMusic` backend streaming rendered PCM through the trait API.
pub struct DirectMusicBackend {
    loader: Loader,
    performance: Performance,
    master_volume: f32,
    current_theme_volume: f32,
    last_error: Option<String>,
    diagnostics: Vec<String>,
}

impl std::fmt::Debug for DirectMusicBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectMusicBackend")
            .field("last_error", &self.last_error)
            .field("diagnostics", &self.diagnostics)
            .finish_non_exhaustive()
    }
}

impl DirectMusicBackend {
    /// Creates a backend resolving `.sgt`/`.sty`/`.dls` resources with `resolver`.
    pub fn new<F>(resolver: F) -> Result<Self, AudioError>
    where
        F: Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static,
    {
        let loader = Loader::new(resolver);
        let performance =
            Performance::new(44_100).map_err(|err| AudioError::DirectMusic(err.to_string()))?;
        Ok(Self {
            loader,
            performance,
            master_volume: 1.0,
            current_theme_volume: 1.0,
            last_error: None,
            diagnostics: Vec::new(),
        })
    }

    /// Creates a backend backed by the mounted game VFS.
    pub fn from_vfs(vfs: ferrum_vfs::VfsRegistry) -> Result<Self, AudioError> {
        Self::new(move |name: &str| {
            vfs.read_by_basename(name)
                .or_else(|_| vfs.read_bytes(name))
                .ok()
        })
    }

    /// Returns the last transition/render error reported by the engine, if any.
    #[must_use]
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Returns deduplicated loader/sequencer diagnostics collected so far.
    #[must_use]
    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    fn refresh_diagnostics(&mut self) {
        self.diagnostics.clear();
        for message in self
            .loader
            .diagnostics()
            .messages()
            .iter()
            .chain(self.performance.diagnostics().messages().iter())
        {
            self.diagnostics.push(message.to_string());
        }
    }
}

impl AdaptiveMusicBackend for DirectMusicBackend {
    fn transition(&mut self, theme: &MusicThemeSpec, timing: TransitionTiming, emb: Embellishment) {
        let timing = match timing {
            TransitionTiming::Immediate => TimingBoundary::Immediate,
            TransitionTiming::Beat => TimingBoundary::Beat,
            TransitionTiming::Measure => TimingBoundary::Measure,
        };
        let embellishment = match emb {
            Embellishment::None => DmEmbellishment::None,
            Embellishment::Groove => DmEmbellishment::Groove,
            Embellishment::Intro => DmEmbellishment::Intro,
            Embellishment::Fill => DmEmbellishment::Fill,
            Embellishment::Break => DmEmbellishment::Break,
            Embellishment::End => DmEmbellishment::End,
            Embellishment::EndAndIntro => DmEmbellishment::EndAndIntro,
        };
        self.current_theme_volume = theme.volume.clamp(0.0, 1.0);
        let result = if theme.file.is_empty() {
            self.performance.stop(timing);
            Ok(())
        } else {
            self.loader
                .load_segment(theme.file.as_str())
                .map_err(|err| err.to_string())
                .map(|segment| {
                    self.performance
                        .play_transition(Some(segment), embellishment, timing);
                })
        };
        if let Err(err) = result {
            self.last_error = Some(err);
        } else {
            self.last_error = None;
        }
        self.performance
            .set_volume(self.master_volume * self.current_theme_volume);
        self.refresh_diagnostics();
    }

    fn set_volume(&mut self, volume: f32) {
        self.master_volume = volume.clamp(0.0, 1.0);
        self.performance
            .set_volume(self.master_volume * self.current_theme_volume);
    }

    fn stop(&mut self) {
        self.performance.stop(TimingBoundary::Immediate);
        self.last_error = None;
        self.refresh_diagnostics();
    }

    fn render_stereo(&mut self, out: &mut [f32]) {
        if let Err(err) = self.performance.render_stereo(out) {
            self.last_error = Some(err.to_string());
            out.fill(0.0);
        }
        self.refresh_diagnostics();
    }
}
