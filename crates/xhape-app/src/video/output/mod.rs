//! The video output: a window for each screen of the project, on the display the setup chose for
//! it, drawn by the GPU from the engine position. It is black while the transport is stopped or no
//! clip shows. A VJ project shows its grid instead: the clips launched by hand, on the grid's own
//! clock.
//!
//! Each window has a render thread that owns its GPU surface; every window shares one
//! [`VideoDeck`], so a clip is decoded once however many screens show it. Where windows can share a
//! GPU device the composition is drawn once for all of them too ([`stage`]). Each refresh a render
//! thread reads where the transport is, asks the deck for the pictures at that frame and draws the
//! top one; the decoding runs on the deck's own threads. The render loop logs nothing per frame: failures are counted and
//! the status command reports them, and a window writes one summary line of its frame times
//! every 10 s ([`frame_stats`]).

use super::files::{SharedProbes, VideoProbes};
use super::windowing::{LABEL_PREFIX, Monitor, OutputWindow, WindowSpec, Windowing};
use crate::transport::{ReopenPace, SharedOutput};
use crate::{App, SharedSession};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};
use xhape_core::patience;
use xhape_engine::output::PositionReader;
use xhape_engine::transport::TransportState;
use xhape_project::Timeline;
use xhape_project::mapping::{NDI_DISPLAY, SPOUT_DISPLAY};
use xhape_render::pattern::{CardSlice, Logo};
use xhape_render::{GraphMedia, Mask, Picture, Pixels, Quad, Screen};
use xhape_video::{Cue, Drawing, VideoDeck};

mod awake;
pub(crate) mod card;
mod frame_stats;
pub(crate) mod graph_feed;
mod grid;
pub(crate) use grid::tick_grid;
pub(crate) mod menu;
mod monitor_gpu;
pub(crate) use self::monitor_gpu::shared_picture_gpu;
pub use self::monitor_gpu::{MonitorFrame, MonitorTexture, gpu_shared, share_gpu};
pub(crate) mod outputs;
mod preview;
mod render;
mod sending;
mod stage;
pub(crate) mod trace;
mod window;

pub use self::card::video_card_base;
use self::card::*;
use self::grid::*;
pub(crate) use self::grid::{
    GridSources, SharedFrame, composition_size, graph_media, grid_frame, media_pictures, outlines,
    routed_items,
};
pub use self::menu::{Control, OutputState, Snapshot};
pub use self::outputs::restore;
use self::preview::*;
pub(crate) use self::preview::{ensure_deck, preview_media};
use self::render::*;
pub(crate) use self::stage::{Pace, Stage, show_of};

/// A display the output can open on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Display {
    /// The display identifier saved by the project.
    pub id: String,
    pub width: u32,
    pub height: u32,
    /// A window of Xhape is on it: the output opens there as a window, not full screen.
    pub main: bool,
}

/// What the setup page shows about the output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoOutputStatus {
    pub displays: Vec<Display>,
    /// The screens of the project, the main one first.
    pub screens: Vec<ScreenStatus>,
    /// Where the open clips are decoded: `cpu`, or the GPU device's name (`d3d11va`,
    /// `videotoolbox`, `vaapi`...); `None` with no clip open.
    pub decoding: Option<String>,
}

/// What the setup page shows about one screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenStatus {
    pub id: String,
    pub name: String,
    /// The display chosen for this project.
    pub chosen: Option<String>,
    /// The fullscreen override, or automatic when absent.
    pub fullscreen: Option<bool>,
    /// The window is open and drawing.
    pub open: bool,
    /// The chosen display is not connected.
    pub missing: bool,
    /// Why the window could not draw, when it could not.
    pub error: Option<String>,
    /// Who is watching a screen sent through NDI, while it is sent.
    pub ndi: Option<NdiAudience>,
}

/// Who is watching a screen sent through NDI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NdiAudience {
    pub receivers: u32,
    /// A receiver has it on air.
    pub program: bool,
    /// A receiver has it next to go on air.
    pub preview: bool,
}

/// Where a screen is drawn.
#[derive(Clone)]
enum Surface {
    Window(Arc<dyn OutputWindow>),
    Sent(sending::Sink),
}

struct Live {
    surface: Surface,
    display: String,
    name: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// When it opened, or when starting it again last failed.
    since: Instant,
    /// The last error the GPU reported while drawing.
    gpu_errors: xhape_render::Errors,
    /// The window covers its display.
    fullscreen: bool,
    /// Successful presentations, read by the VJ hardware watch.
    frames: Arc<AtomicU64>,
    gpu: xhape_hardware::Gpu,
}

impl Live {
    /// Its thread ended without being told to: it panicked, or its window takes no new device after a loss.
    fn broken(&self) -> bool {
        !self.stop.load(Ordering::Relaxed)
            && self.thread.as_ref().is_some_and(JoinHandle::is_finished)
    }
}

/// When an output whose drawing panicked starts again.
#[derive(Default)]
struct Revival {
    pace: ReopenPace,
    at: Option<Instant>,
}

/// The window of one screen.
struct VideoOutput {
    document: String,
    screen: String,
    live: Mutex<Option<Live>>,
    revival: Mutex<Revival>,
    error: Mutex<Option<String>>,
    pattern: Arc<AtomicBool>,
    controls: Arc<Controls>,
    deck: SharedDeck,
    /// The grid frame shared by the windows that draw their own composition.
    frame: Arc<SharedFrame>,
    stage: Arc<Stage>,
    windows: Arc<Windows>,
}

/// The windows that are open, by label, so the platform's word of one that was resized or closed
/// reaches the output it belongs to, even before that output has kept the window.
#[derive(Default)]
struct Windows(Mutex<HashMap<String, OpenWindow>>);

impl Windows {
    fn forget(&self, label: &str) -> Option<OpenWindow> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(label)
    }
}

struct OpenWindow {
    size: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    output: Weak<VideoOutput>,
}

/// What Output > Disable Output and Show Test Card set, for every screen at once.
#[derive(Default)]
struct Controls {
    /// Every screen is black.
    disabled: AtomicBool,
    /// Every screen shows the test card instead of the picture.
    card: AtomicBool,
}

/// The one deck every screen's window draws from, so a clip is decoded once however many screens
/// show it. Made when the first window opens.
pub(crate) type SharedDeck = Arc<Mutex<Option<VideoDeck>>>;

/// The windows of every screen, by screen id.
#[derive(Default)]
pub struct VideoOutputs {
    pub(crate) graph_feed: Arc<graph_feed::GraphFeed>,
    outputs: Mutex<BTreeMap<String, Arc<VideoOutput>>>,
    /// A test pattern is shown where there is no picture, to line the slices up with.
    pattern: Arc<AtomicBool>,
    controls: Arc<Controls>,
    deck: SharedDeck,
    /// The grid frame shared by the windows that draw their own composition, so each refresh
    /// evaluates the grid once.
    frame: Arc<SharedFrame>,
    /// The frames whose composition is drawn once for the screens that share a device.
    stage: Arc<Stage>,
    windows: Arc<Windows>,
    /// The app is quitting: no window opens again.
    closing: AtomicBool,
    /// What the editor's monitor remembers of its last frame, for the composition's feedback.
    monitor: Mutex<MonitorFrames>,
    /// Independent high-resolution monitor for the Advanced Output.
    mapping_monitor: Mutex<MonitorFrames>,
    /// The editor's preview of the selected clip: its own clock, playhead and decoders.
    preview: Arc<Mutex<Preview>>,
    /// The cards the monitors of each screen show, by screen id.
    card_previews: Mutex<HashMap<String, CardPreview>>,
}

/// The editor's monitor keeps its own GPU resources and CPU fallback history.
#[derive(Default)]
struct MonitorFrames {
    timeline: Option<Timeline>,
    gpu: monitor_gpu::MonitorGpu,
    scoped_gpu: monitor_gpu::MonitorGpu,
    blackout: bool,
    /// The last picture had something in it.
    playing: bool,
    history: xhape_render::History,
    last: Option<Instant>,
    /// The grid copied from the session, the revision it was copied at, and its modulated copy.
    grid: Option<(u64, String, Option<Arc<xhape_project::vj::Vj>>)>,
    drawn: Option<xhape_project::vj::Vj>,
    /// The last picture drawn per scope (see [`scope_key`]): when, from which revision, and it.
    pictures: HashMap<String, (Instant, u64, Vec<u8>)>,
    /// The size of the display each screen is set to, by screen id, and when it was looked up.
    display_sizes: HashMap<String, (Instant, Option<(u32, u32)>)>,
}

impl VideoOutputs {
    /// Output > Disable Output is on.
    pub(crate) fn is_disabled(&self) -> bool {
        self.controls.disabled.load(Ordering::Relaxed)
    }

    pub(crate) fn reset_project(&self) {
        self.pattern.store(false, Ordering::Relaxed);
        self.controls.disabled.store(false, Ordering::Relaxed);
        self.controls.card.store(false, Ordering::Relaxed);
        *self.preview.lock().unwrap_or_else(PoisonError::into_inner) = Preview::default();
        for monitor in [&self.monitor, &self.mapping_monitor] {
            *monitor.lock().unwrap_or_else(PoisonError::into_inner) = MonitorFrames::default();
        }
        self.card_previews
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.release_live();
    }
}

impl MonitorFrames {
    /// A frame read back on the other side of a blackout transition is no longer valid.
    fn sync_blackout(&mut self, blackout: bool) {
        if self.blackout != blackout {
            self.blackout = blackout;
            self.pictures.clear();
            self.gpu.invalidate();
            self.scoped_gpu.invalidate();
        }
    }
}

/// How long a screen's chosen display size is kept before it is looked up again.
const DISPLAY_SIZE_KEPT: Duration = Duration::from_secs(1);

/// How long a drawn picture is shared by monitor streams, just under their 16.7 ms frame interval (60 fps).
const FRESH: Duration = Duration::from_millis(15);

/// Whether a picture drawn `age` ago at `drawn_at` is still the one to show at `revision`.
fn picture_is_fresh(age: Duration, drawn_at: u64, revision: u64) -> bool {
    age < FRESH && drawn_at == revision
}

fn scope_key(scope: Option<&Scope>) -> String {
    match scope {
        None => String::new(),
        Some(Scope::Layer(id)) => format!("l:{id}"),
        Some(Scope::Group(id)) => format!("g:{id}"),
    }
}

/// What a monitor of one layer or one group of the grid shows, by id.
pub enum Scope {
    Layer(String),
    Group(String),
}

pub type SharedVideoOutput = Arc<VideoOutputs>;

/// The cheap part of an open output window that the hardware watch samples.
pub struct HardwareOutput {
    pub screen: String,
    pub frames: u64,
    /// Whether it is a window, drawn at the rate of its display, and not a source for other programs,
    /// which has a rate of its own.
    pub window: bool,
    pub gpu: xhape_hardware::Gpu,
}

fn displays(app: &App) -> Vec<(Display, Monitor)> {
    app.windowing()
        .monitors()
        .into_iter()
        .map(|monitor| {
            let display = Display {
                main: monitor.main,
                width: monitor.width,
                height: monitor.height,
                id: monitor.id.clone(),
            };
            (display, monitor)
        })
        .collect()
}

/// Whether the display named `id` is connected; for NDI and Spout, whether this computer can send it.
pub fn connected(app: &App, id: &str) -> bool {
    sending::available(id)
        .unwrap_or_else(|| displays(app).iter().any(|(display, _)| display.id == id))
}

impl App {
    /// The output windows of every screen.
    pub fn video_output(&self) -> &SharedVideoOutput {
        &self.video_output
    }

    /// Flips Disable Output or Show Test Card, and answers the state.
    pub fn video_output_toggle(&self, control: Control) -> OutputState {
        self.video_output.toggle(self, control)
    }

    /// Shows or hides the test pattern where there is no picture.
    pub fn video_output_pattern(&self, on: bool) {
        self.video_output.set_pattern(on);
    }

    /// The displays and the state of each screen, as the setup page and the Advanced Output show them. It asks the
    /// platform for the displays, so it is not for the thread of the UI.
    pub fn video_output_status(&self) -> VideoOutputStatus {
        self.video_output.status(self)
    }

    /// The size of the composition: the one the project sets, else its first video's, else the card's.
    pub fn video_composition_size(&self) -> (u32, u32) {
        composition_size(&self.session, &self.video_probes)
    }

    /// Whether the display named `id` is connected.
    pub fn display_connected(&self, id: &str) -> bool {
        connected(self, id)
    }

    /// The platform's word that the output window `label` now has this size inside, in physical
    /// pixels.
    pub fn output_window_resized(&self, label: &str, size: (u32, u32)) {
        self.video_output.window_resized(label, size);
    }

    /// The platform's word that the output window `label` is gone.
    pub fn output_window_gone(&self, label: &str) {
        self.video_output.window_gone(label);
    }

    /// The app is quitting: finishes a recording, closes the output windows for good, and lets go of the
    /// cameras and of NDI, whose runtime asks to be closed before the process ends.
    pub fn quit(&self) {
        self.web_stop();
        self.video_record_shutdown();
        self.video_output.close_all();
        crate::vj::live_sound::keep(&[]);
        match patience::ask("the NDI runtime", patience::PATIENCE, xhape_ndi::close) {
            Some(0) => log::info!("closed"),
            Some(left) => log::warn!("closed with {left} NDI connections still ending"),
            None => log::warn!("closed without NDI, which does not answer"),
        }
    }

    /// Sets what the output windows ask of the platform (see [`Windowing`]).
    pub fn set_windowing(&self, windowing: Arc<dyn Windowing>) {
        *self
            .windowing
            .write()
            .unwrap_or_else(PoisonError::into_inner) = windowing;
    }

    pub(crate) fn windowing(&self) -> Arc<dyn Windowing> {
        Arc::clone(
            &self
                .windowing
                .read()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }
}

#[cfg(test)]
mod tests;
