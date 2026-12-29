//! The real-time output and the transport.
//!
//! `output_start` opens the devices a project names and `output_stop` closes them; the
//! transport commands only send a message to the running audio callback. While an output runs it
//! reports over lanes, each with a thread and a [`Sink`] of its own: the position of the transport,
//! where the show stands among its cues, the peak level of every track and the audio routing,
//! about 30 times a second each. A slow consumer of the meters never holds up the timecode, and a
//! sink, unlike a broadcast event, is ordered and goes to the caller alone. A reloaded window
//! replaces those sinks through `output_attach` without touching the devices.
//!
//! These methods block (opening devices, decoding, joining threads): the caller chooses the thread.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use xhape_core::patience;
use xhape_engine::cue_routes::CuePorts;
use xhape_engine::cues::{CueList, LiveState, SharedCues};
use xhape_engine::mixer::{self, Programme, TrackPeak};
use xhape_engine::output::{Output, OutputError, OutputInfo, Position, Reconfigured};
use xhape_engine::transport::{Command, TransportState};
use xhape_project::{OutputConfig, Project, Tempo, TimecodeSettings, Timeline};

use crate::audio::load;
use crate::watch::Sink;
use crate::{App, Events, SharedSession};

mod lanes;
mod logging;
mod playback;
mod running;
mod setup;
mod snapshot;

pub(crate) use self::lanes::ReopenPace;
use self::lanes::*;
use self::playback::{apply_pending, transition};
pub use self::playback::{send, show_reader, show_send};
pub use self::snapshot::{
    is_playing, light_snapshot, release, routing_snapshot, running_info, snapshot,
};

const LANE_INTERVAL: Duration = Duration::from_millis(33);

/// How often a lost programme device is looked for.
const DEVICE_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// A device that worked this long before it was lost is looked for at once.
const DEVICE_STEADY: Duration = Duration::from_secs(10);

/// The longest wait before looking for a device that keeps failing as soon as it opens.
const DEVICE_WAIT_MAX: Duration = Duration::from_secs(8);

#[derive(serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OutputSetup {
    timeline_id: String,
    timecode: TimecodeSettings,
    output: OutputConfig,
    advance: bool,
    audition: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachedOutput {
    info: OutputInfo,
    position: Position,
    timeline_id: String,
    start: u64,
    matches: bool,
}

/// A running output and the threads that report it to the UI.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioRoutingState {
    pub active: Vec<xhape_engine::audio_routing::AudioRouteState>,
    pub active_tracks: Vec<xhape_project::routing::TrackRoute>,
    pub desired_tracks: Vec<xhape_project::routing::TrackRoute>,
    pub pending: bool,
}

/// Where the lanes of an output send what they report.
#[derive(Clone)]
pub struct OutputSinks {
    pub position: Sink<Position>,
    pub levels: Sink<Vec<TrackPeak>>,
    pub live: Sink<LiveState>,
    pub routing: Sink<AudioRoutingState>,
}

impl OutputSinks {
    /// Sinks that drop everything, for an output that nobody watches (the remote control).
    pub fn silent() -> Self {
        Self {
            position: Arc::new(|_| true),
            levels: Arc::new(|_| true),
            live: Arc::new(|_| true),
            routing: Arc::new(|_| true),
        }
    }
}

/// What a running output needs of the app: to announce things and to look at the project.
#[derive(Clone)]
struct Context {
    events: Events,
    session: SharedSession,
    reopen_pace: Arc<Mutex<ReopenPace>>,
}

struct PendingAudio {
    config: OutputConfig,
    timeline: Timeline,
    programme: Programme,
    preferences: crate::preferences::Preferences,
    audition: bool,
}

pub struct Running {
    pending_audio: Option<PendingAudio>,
    stationary_requested: bool,
    sinks: OutputSinks,
    context: Context,
    advance: Option<Advance>,
    desired_audio: Arc<Mutex<OutputConfig>>,
    on_audio_routing: Sender<Sink<AudioRoutingState>>,
    output: Output,
    setup: OutputSetup,
    preferences: crate::preferences::Preferences,
    cues: SharedCues,
    on_position: Sender<Sink<Position>>,
    on_levels: Sender<Sink<Vec<TrackPeak>>>,
    on_live: Sender<Sink<LiveState>>,
    stop_lanes: Arc<AtomicBool>,
    lanes: Vec<JoinHandle<()>>,
}

pub type SharedOutput = Arc<Mutex<Option<Running>>>;

fn lock(state: &SharedOutput) -> MutexGuard<'_, Option<Running>> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
