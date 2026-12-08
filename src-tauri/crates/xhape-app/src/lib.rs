//! The application API the UI calls: runtime state, one method per operation, the event bus and
//! platform paths. It knows no toolkit; its methods block, and the caller chooses the thread.

pub mod analysis;
pub mod audio;
pub mod control;
pub mod cues;
pub mod devices;
pub mod dropped;
pub mod events;
pub mod export;
pub mod graph;
pub mod history;
pub mod hooks;
pub mod live;
pub mod media;
pub mod modulation;
pub mod osc_api;
pub mod paths;
pub mod preferences;
pub mod progress;
pub mod recents;
pub mod recovery;
pub mod session;
pub mod show;
pub mod startup;
pub mod timecode_in;
pub mod transport;
pub mod vj;
pub mod vj_media_tempos;
pub mod voice;
mod voice_jobs;
pub mod watch;

use std::sync::{Arc, PoisonError, RwLock};

pub use events::{Event, Events};
pub use hooks::Hooks;
pub use paths::Paths;
pub use session::SharedSession;
pub use xhape_audio::SharedAudio;

pub struct App {
    paths: Paths,
    events: Events,
    preferences: preferences::Store,
    session: SharedSession,
    recoveries: recovery::SharedRecoveries,
    audio: SharedAudio,
    output: transport::SharedOutput,
    analysis: analysis::SharedAnalysis,
    modulation: modulation::SharedModulation,
    timecode_in: timecode_in::SharedTimecodeIn,
    control: control::SharedControl,
    voice: Arc<voice::VoiceState>,
    grid: vj::SharedGrid,
    graph_preview: graph::Preview,
    graph_thumbnails: graph::Thumbnails,
    watches: watch::Watches,
    hooks: RwLock<Arc<dyn Hooks>>,
}

impl App {
    pub fn new(paths: Paths) -> Self {
        let recoveries = Arc::new(recovery::Recoveries::new(paths.data.join("recovery")));
        let analysis = analysis::SharedAnalysis::default();
        Self {
            paths,
            events: Events::default(),
            preferences: preferences::Store::default(),
            session: SharedSession::default(),
            recoveries,
            audio: SharedAudio::default(),
            output: transport::SharedOutput::default(),
            modulation: Arc::new(modulation::Modulation::new(Arc::clone(&analysis))),
            analysis,
            timecode_in: timecode_in::SharedTimecodeIn::default(),
            control: control::SharedControl::default(),
            voice: Arc::default(),
            grid: vj::SharedGrid::default(),
            graph_preview: graph::Preview::default(),
            graph_thumbnails: graph::Thumbnails::default(),
            watches: watch::Watches::default(),
            hooks: RwLock::new(Arc::new(hooks::NoHooks)),
        }
    }

    /// Starts the threads that run for as long as the app lives: the audio analysis, the timer
    /// of the grid's modulated sound, the Ableton Link session and the OSC feedback of the grid.
    /// They end when the app is dropped.
    pub fn start_background(self: &Arc<Self>) {
        analysis::start(self);
        modulation::start(self);
        vj::link::start(self);
        vj::osc_feedback::start(self);
    }

    /// Gives the app what it still asks of the code that has not moved here (see [`Hooks`]).
    pub fn set_hooks(&self, hooks: Arc<dyn Hooks>) {
        *self.hooks.write().unwrap_or_else(PoisonError::into_inner) = hooks;
    }

    pub(crate) fn hooks(&self) -> Arc<dyn Hooks> {
        Arc::clone(&self.hooks.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The decoded audio, kept for playback and the lengths of clips.
    pub fn audio(&self) -> &SharedAudio {
        &self.audio
    }

    /// The running output, if any, and the transport it carries.
    pub fn output(&self) -> &transport::SharedOutput {
        &self.output
    }

    /// What the VJ grid plays and the clock its clips play on.
    pub fn grid(&self) -> &vj::SharedGrid {
        &self.grid
    }

    /// The smoothing of the VJ grid's modulation, shared by every screen and the sound.
    pub fn modulation(&self) -> &modulation::SharedModulation {
        &self.modulation
    }

    /// The state watches that run, which a window closes by the id of its stream.
    pub fn watches(&self) -> &watch::Watches {
        &self.watches
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn events(&self) -> &Events {
        &self.events
    }

    /// The project being edited. Shared with the parts of the app that are not moved here yet
    /// (the video output...), which lock it as they always did.
    pub fn session(&self) -> &SharedSession {
        &self.session
    }
}
