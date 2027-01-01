//! Remote control: Xhape obeys a MIDI controller (pads, buttons) and OSC messages (a Stream Deck),
//! so a show can be run from a surface without touching the window.
//!
//! Xhape stays the master clock: this only moves the transport. The choices are the machine's, not
//! the project's (a pad layout follows the controller, not the show), so they live in
//! `control.json` in the app data folder, next to the graphics preferences. A missing file or a
//! port that is not connected is a state to show, never an error: a show must not fail to start
//! because a controller is unplugged.
//!
//! The inputs live as long as the app, not as long as an output: the output is closed and
//! reopened on every timeline change. The decoding and mapping are in [`xhape_engine::control`] and
//! the sockets in [`xhape_engine::control_in`]; what is here is the lifecycle, the preferences and
//! the execution. Executing needs the running output, the session and the window, so it is done on
//! a thread of its own (`xhape-control`), the only one that logs. The threads hold the [`App`], which
//! lives as long as the process.

use crate::osc_api::OscServer;
use crate::transport::{SharedOutput, is_playing, light_snapshot, release, snapshot};
use crate::vj::control::VjRunner;
use crate::watch::Changes;
use crate::{App, Event};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use xhape_core::patience;
use xhape_engine::artnet::DmxView;
use xhape_engine::control::{
    Binding, ControlAction, Feedback, KeyMsg, MidiTrigger, action_for, dedup, marker_target,
    osc_action, seek_target,
};
use xhape_engine::control_in::{ARTNET_UDP_PORT, ArtnetListener, Input, ListenError, MidiListener};
use xhape_engine::control_light::{Facts, Lamps, LightPort, by_port};
use xhape_engine::devices::{self, MidiPort};
use xhape_engine::output::OutputError;
use xhape_engine::transport::{Command, TransportState};
use xhape_engine::virtual_port;
use xhape_project::vj_feedback::Lights as PadLights;
use xhape_project::vj_mapping::{Command as VjCommand, Target};

pub mod bindings;
mod dispatch;
mod lights;
mod midi;
mod open;
mod prefs;

pub use self::dispatch::WindowAction;
use self::dispatch::*;
use self::lights::*;
use self::midi::{MidiLink, SharedLinkState, read};
pub use self::prefs::normalize;
pub(crate) use self::prefs::save_json;
use self::prefs::*;

const FILE_NAME: &str = "control.json";

/// UDP port the OSC input listens on until the user picks another.
pub const DEFAULT_OSC_PORT: u16 = 9000;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MidiPrefs {
    pub enabled: bool,
    /// The name hint of the input port, as a project keeps those of its outputs.
    pub port_name: Option<String>,
    /// Which of the ports with that name, in list order.
    pub port_index: usize,
    pub bindings: Vec<Binding>,
    /// Light the pads of the controller with the state of the show. Off until the user asks: the
    /// output port of the controller may be in use by something else.
    pub feedback: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OscPrefs {
    pub bind_address: String,
    pub tcp_enabled: bool,
    pub enabled: bool,
    pub port: u16,
}

impl OscPrefs {
    /// Whether other devices of the network can reach it: OSC has no password, so this is a choice.
    pub fn from_network(&self) -> bool {
        self.bind_address
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| !address.is_loopback())
    }

    pub fn set_from_network(&mut self, on: bool) {
        self.bind_address = if on { "0.0.0.0" } else { "127.0.0.1" }.into();
    }
}

impl Default for OscPrefs {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_OSC_PORT,
            bind_address: "127.0.0.1".into(),
            tcp_enabled: true,
        }
    }
}

/// The Art-Net (DMX) input. The port is the protocol's own, 6454.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ArtnetPrefs {
    pub enabled: bool,
    /// Only this Port-Address (0 to 32767) is heard; absent hears every universe.
    pub universe: Option<u16>,
    /// The interface to listen on; `0.0.0.0` is all of them.
    pub bind_address: String,
}

impl Default for ArtnetPrefs {
    fn default() -> Self {
        Self {
            enabled: false,
            universe: None,
            bind_address: "0.0.0.0".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ControlPrefs {
    pub midi: MidiPrefs,
    pub osc: OscPrefs,
    pub artnet: ArtnetPrefs,
    /// Whether Xhape opens a MIDI port of its own for the other programs. Off on Windows until the user asks: it goes
    /// through the new MIDI service there, which can take long to answer or not answer at all.
    pub virtual_port: bool,
}

// On Windows alone, `virtual_port` is what a derive would give.
#[allow(clippy::derivable_impls)]
impl Default for ControlPrefs {
    fn default() -> Self {
        Self {
            midi: MidiPrefs::default(),
            osc: OscPrefs::default(),
            artnet: ArtnetPrefs::default(),
            virtual_port: cfg!(not(windows)),
        }
    }
}

/// Whether an input is listening, and if not, why.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "detail", rename_all = "camelCase")]
pub enum LinkState {
    /// Switched off, or on without a port chosen.
    #[default]
    Off,
    /// The port's name, or the UDP port.
    Listening(String),
    /// The chosen MIDI port is not connected.
    Missing,
    Error(String),
}

/// What the preferences page shows: the choices, how each input is doing and what can be chosen.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlView {
    pub prefs: ControlPrefs,
    pub midi: LinkState,
    pub osc: LinkState,
    pub artnet: LinkState,
    /// How many ArtDmx packets arrived since the input was opened.
    pub artnet_packets: u64,
    pub inputs: Vec<MidiPort>,
    /// Why MIDI cannot be listed, on a system without it.
    pub midi_error: Option<String>,
    /// The values a binding without its own lights its pad with, for the chosen controller.
    pub feedback_default: Feedback,
}

/// The inputs that are open and the thread that executes what they receive. Dropping it closes
/// the inputs first, which ends the thread.
#[derive(Default)]
struct Running {
    midi: Option<MidiLink>,
    osc: Option<OscServer>,
    artnet: Option<ArtnetListener>,
    /// Where the window's keys go. The worker ends when this and the inputs are dropped.
    keys: Option<mpsc::Sender<Input>>,
    worker: Option<JoinHandle<()>>,
    lights: Option<Lights>,
}

impl Drop for Running {
    fn drop(&mut self) {
        // Out first: the pads are put out while the port is still ours.
        self.lights = None;
        self.midi = None;
        self.osc = None;
        self.artnet = None;
        self.keys = None;
        if let Some(worker) = self.worker.take() {
            patience::join_within(worker, patience::CLOSING);
        }
    }
}

#[derive(Default)]
struct Engine {
    prefs: ControlPrefs,
    running: Running,
    midi: SharedLinkState,
    osc: LinkState,
    artnet: LinkState,
}

#[derive(Default)]
pub struct Control {
    engine: Mutex<Engine>,
    /// Held while the inputs are replaced, which can take seconds: the window's keys go through `engine`.
    applying: Mutex<()>,
    /// The next trigger is the one to learn: it is told to the window instead of executed.
    learning: Arc<AtomicBool>,
    /// The target of a VJ mapping the next control touched is to be learned for (see
    /// [`crate::vj::control`]).
    vj_learn: SharedLearn,
    /// Xhape's own MIDI port was asked for: it is opened once and stays until the app ends.
    virtual_port: AtomicBool,
}

pub type SharedControl = Arc<Control>;

/// The target of a VJ mapping the next control touched is to be learned for.
pub type SharedLearn = Arc<Mutex<Option<Target>>>;

impl App {
    /// Opens the inputs the saved preferences ask for. Called once the app is up.
    pub fn control_start(self: &Arc<Self>) {
        let prefs = load(&self.control_file());
        self.control.apply(self, prefs);
    }

    /// How each input is doing and what can be chosen. Listing the MIDI ports can block.
    pub fn control_view(&self) -> ControlView {
        self.control.view()
    }

    /// Sends the view to `sink` whenever it changes (the Art-Net packet counter moves by itself),
    /// until the watch with `id` is stopped.
    pub fn control_watch(&self, id: u32, sink: impl FnMut(ControlView) -> bool + Send + 'static) {
        let control = Arc::clone(&self.control);
        let mut changes = Changes::default();
        self.watches.start(
            id,
            Duration::from_secs(1),
            move || changes.next(control.view()),
            sink,
        );
    }

    /// The channels the Art-Net input hears of the universe `wanted`, or of the first one heard; `None` while it is
    /// off or nothing has arrived.
    pub fn dmx_view(&self, wanted: Option<u16>) -> Option<DmxView> {
        self.control.dmx_view(wanted)
    }

    /// Keeps `prefs`, opens the inputs they ask for and answers with how that went. Sending the same
    /// preferences again retries a port that was not connected. Opening a MIDI port can block.
    pub fn control_set(self: &Arc<Self>, prefs: ControlPrefs) -> ControlView {
        self.control.apply(self, prefs);
        self.control.view()
    }

    /// A key the window heard in a VJ show, pressed or let go, for the mappings (or to learn).
    pub fn control_key(&self, key: KeyMsg) {
        self.control.send(Input::Key(key));
    }

    /// What a device of the web remote asked for, already told from what it may not do.
    pub(crate) fn control_input(&self, input: Input) {
        self.control.send(input);
    }

    /// Starts or cancels waiting for a trigger to learn: the next one is announced with
    /// [`Event::ControlLearned`] and not executed.
    pub fn control_learn(&self, on: bool) {
        self.control.learning.store(on, Ordering::Relaxed);
    }

    /// What the window is waiting to map, while it is in map mode.
    pub fn vj_learn(&self) -> &SharedLearn {
        &self.control.vj_learn
    }

    pub(crate) fn control_file(&self) -> PathBuf {
        self.paths.data.join(FILE_NAME)
    }
}

#[cfg(test)]
mod tests;
