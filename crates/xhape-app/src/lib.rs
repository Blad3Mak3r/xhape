//! The application API the UI calls: runtime state, one method per operation, the event bus and
//! platform paths. It knows no toolkit; its methods block, and the caller chooses the thread.

pub mod analysis;
pub mod audio;
pub mod control;
pub mod cues;
pub mod devices;
pub mod diagnostics;
pub mod dropped;
pub mod events;
pub mod export;
pub mod graph;
pub mod graphics;
pub mod history;
pub mod live;
pub mod live_view;
pub mod luts;
pub mod media;
pub mod memory;
pub mod messages;
pub mod modulation;
#[cfg(target_os = "linux")]
pub mod motion;
pub mod osc_api;
pub mod paths;
pub mod preferences;
pub mod progress;
pub mod recents;
pub mod recovery;
pub mod session;
pub mod show;
pub mod show_view;
pub mod startup;
#[cfg(test)]
mod testing;
pub mod timecode_in;
pub mod timeline_view;
pub mod transport;
pub mod update;
pub mod video;
mod viewport;
pub mod vj;
pub mod vj_media_tempos;
pub mod vj_view;
pub mod voice;
mod voice_jobs;
pub mod watch;
pub mod web;
pub mod windows;

use std::sync::{Arc, Mutex, RwLock};

use video::{FrameStreams, SharedProbes, SharedRecording, SharedVideoOutput, Windowing};

pub use events::{Event, Events};
pub use paths::Paths;
pub use session::SharedSession;
pub use xhape_audio::SharedAudio;
pub use xhape_cutout::turn_telemetry_off as turn_cutout_telemetry_off;
pub use xhape_ndi as ndi;

pub struct App {
    paths: Paths,
    events: Events,
    preferences: preferences::Store,
    session: SharedSession,
    recoveries: recovery::SharedRecoveries,
    audio: SharedAudio,
    output: transport::SharedOutput,
    reopen_pace: Arc<Mutex<transport::ReopenPace>>,
    analysis: analysis::SharedAnalysis,
    modulation: modulation::SharedModulation,
    timecode_in: timecode_in::SharedTimecodeIn,
    control: control::SharedControl,
    voice: Arc<voice::VoiceState>,
    grid: vj::SharedGrid,
    /// Locked after the session, never before.
    vj_moves: Mutex<vj::control::Moves>,
    graph_preview: graph::Preview,
    graph_thumbnails: graph::Thumbnails,
    watches: watch::Watches,
    video_probes: SharedProbes,
    video_output: SharedVideoOutput,
    recording: SharedRecording,
    frame_streams: FrameStreams,
    windowing: RwLock<Arc<dyn Windowing>>,
    web: web::Web,
    updates: update::Updates,
    pending_open: windows::PendingOpen,
    clipboard: Mutex<timeline_view::clipboard::Clipboard>,
}

impl App {
    pub fn new(paths: Paths) -> Self {
        let recoveries = Arc::new(recovery::Recoveries::new(paths.data.join("recovery")));
        let analysis = analysis::SharedAnalysis::default();
        let video_probes = Arc::new(video::VideoProbes::new(paths.cache.join("video")));
        Self {
            paths,
            events: Events::default(),
            preferences: preferences::Store::default(),
            session: SharedSession::default(),
            recoveries,
            audio: SharedAudio::default(),
            output: transport::SharedOutput::default(),
            reopen_pace: Arc::default(),
            modulation: Arc::new(modulation::Modulation::new(Arc::clone(&analysis))),
            analysis,
            timecode_in: timecode_in::SharedTimecodeIn::default(),
            control: control::SharedControl::default(),
            voice: Arc::default(),
            grid: vj::SharedGrid::default(),
            vj_moves: Mutex::default(),
            graph_preview: graph::Preview::default(),
            graph_thumbnails: graph::Thumbnails::default(),
            watches: watch::Watches::default(),
            video_probes,
            video_output: SharedVideoOutput::default(),
            recording: SharedRecording::default(),
            frame_streams: FrameStreams::default(),
            windowing: RwLock::new(Arc::new(video::windowing::NoWindowing)),
            web: web::Web::default(),
            updates: update::Updates::default(),
            pending_open: windows::PendingOpen::default(),
            clipboard: Mutex::default(),
        }
    }

    /// Starts the threads that run for as long as the app lives: the audio analysis, the timer
    /// of the grid's modulated sound, the Ableton Link session, the OSC feedback of the grid, the
    /// pixel mapping and the one that follows the project's screens with the output windows. They end when the app
    /// is dropped. Give the app its windowing (see [`Self::set_windowing`]) first.
    pub fn start_background(self: &Arc<Self>) {
        self.restore_network();
        analysis::start(self);
        modulation::start(self);
        vj::link::start(self);
        vj::osc_feedback::start(self);
        vj::timecode::start(self);
        video::pixels::start(self);
        let app = Arc::downgrade(self);
        let _ = std::thread::Builder::new()
            .name("xhape-video-screens".into())
            .spawn(move || video::output::restore(&app));
    }

    /// The decoded audio, kept for playback and the lengths of clips.
    pub fn audio(&self) -> &SharedAudio {
        &self.audio
    }

    /// The running output, if any, and the transport it carries.
    pub fn output(&self) -> &transport::SharedOutput {
        &self.output
    }

    /// How the running output sends each track and how healthy its outputs are; none when no output runs.
    pub fn audio_routing(&self) -> Option<transport::AudioRoutingState> {
        transport::routing_snapshot(&self.output)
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

    /// The project being edited.
    pub fn session(&self) -> &SharedSession {
        &self.session
    }
}
