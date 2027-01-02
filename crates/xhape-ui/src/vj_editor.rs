//! The window of a VJ show (plan item V1): the document it edits (`xhape_app::history::Document`, for undo and the
//! unsaved mark), the grid it plays and what the composition bar shows of them. Slint draws and reports; every
//! decision is here or in `xhape_app`.
//!
//! What changes every frame (the beat, the timecode, the faders of what plays) arrives from lane threads and
//! is left in a [`Feed`]; a timer of the UI thread, at 60 Hz, draws it once when something changed.

mod keys;
mod launching;
mod media;
mod menus;
mod saving;
mod transport;
mod wiring;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use slint::winit_030::winit::keyboard::PhysicalKey;
use slint::{CloseRequestResponse, ComponentHandle, Model, Timer, TimerMode};
use xhape_app::App;
use xhape_app::analysis::Levels;
use xhape_app::history::{Document, SaveResult, SavedLinks};
use xhape_app::progress::MediaProgress;
use xhape_app::timecode_in::{InputStatus, Source};
use xhape_app::transport::OutputSinks;
use xhape_app::video::{OutputState, RecordState};
use xhape_app::vj::hardware::VjHardwareStats;
use xhape_app::vj::{BeatOp, GridState};
use xhape_app::vj_view::bar::{self, Quantize};
use xhape_app::vj_view::cells::{self, Edge, Library, Press, Selection};
use xhape_app::vj_view::grid::{self, Fader, Toggle};
use xhape_app::vj_view::inspector::{Focus, Tab};
use xhape_app::vj_view::layout;
use xhape_app::vj_view::library;
use xhape_app::vj_view::output;
use xhape_app::vj_view::presets::Presets;
use xhape_app::vj_view::sketch;
use xhape_core::FrameRate;
use xhape_engine::output::{OutputInfo, Position};
use xhape_engine::transport::{Command, TransportState};
use xhape_project::generator::Generator;
use xhape_project::vj::LayerColor;
use xhape_project::vj::{Autopilot, Clip, ClockSource, Copied, DropAt, Group, Side, Trigger, Vj};
use xhape_project::vj_groups::{MAX_GROUP_DEPTH, MAX_GROUPS, group_fits, group_wraps};
use xhape_project::vj_layout::ClipSize;
use xhape_project::vj_presets::TemplateInfo;
use xhape_project::{Project, ProjectMode, VideoAsset, VideoFit, VjOp};

use crate::editor::{self, Keys, Menu, Run, VjLayerMenu, VjMenuState};
use crate::live::Say;
use crate::monitors::Monitors;
use crate::shell::{ProjectWork, Shell, on_vj};
use crate::timeline::strip_of;
use crate::vj::{Inputs, VjView};
use crate::vj_inspector::InspectorView;
use crate::vj_library::{LibraryView, MediaInputs};
use crate::{VjData, VjWindow, Words, links};

use crate::advanced::{self, Host};
mod browse;
mod convert;
mod dock;
mod file_drop;
mod insp;
mod map;
mod mapfile;
mod outputs;
mod presets;

/// How often the UI thread looks for something new.
const FRAME: Duration = Duration::from_millis(16);
/// How often the LUT library is listed while a LUT effect is shown, for the files put in its folder.
const LUTS: Duration = Duration::from_secs(3);

// The streams the window listens on: it is the only one listening on them.
const PLAY_WATCH: u32 = 0x564a_0001;
const LEVELS_WATCH: u32 = 0x564a_0002;
const TIMECODE_WATCH: u32 = 0x564a_0003;
const HARDWARE_WATCH: u32 = 0x564a_0004;
const RECORD_WATCH: u32 = 0x564a_0005;
const OUTPUT_WATCH: u32 = 0x564a_0006;

/// What the editor does once the unsaved changes are settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    Leave,
    New,
    /// A new cue show, which the cue editor opens.
    NewCue,
    /// A new show from the template of this place in the list.
    Template(usize),
    Open,
}

/// The newest of what the lanes report, left for the UI thread.
#[derive(Default)]
struct Feed {
    position: Mutex<Option<Position>>,
    play: Mutex<Option<GridState>>,
    levels: Mutex<Option<Levels>>,
    incoming: Mutex<Option<InputStatus>>,
    stats: Mutex<Option<VjHardwareStats>>,
    record: Mutex<Option<RecordState>>,
    output: Mutex<Option<OutputState>>,
    /// Something in the feed is newer than what was drawn.
    changed: AtomicBool,
    /// Cleared with the window, so that the lanes drop their sinks.
    gone: AtomicBool,
}

impl Feed {
    fn put<T>(&self, slot: &Mutex<Option<T>>, value: T) -> bool {
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
        self.changed.store(true, Ordering::Release);
        !self.gone.load(Ordering::Acquire)
    }
}

/// Which menu is open on the screen, so that a row of it knows what it was chosen for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    None,
    Deck(usize),
    Layer(usize),
    Group(usize),
    /// The column of this place in the deck.
    Column(usize),
    /// A clip's cell, or an empty one, by its row and column.
    Clip(i32, i32),
    Slot(i32, i32),
    /// The menu of presets under the key of an effect or a stack.
    Presets,
    /// The gear of a monitor.
    Gear,
}

struct State {
    document: Document,
    keys: Keys,
    info: Option<OutputInfo>,
    position: Option<Position>,
    /// Where the clock rests when no output runs.
    parked: Option<u64>,
    play: GridState,
    levels: Option<Levels>,
    incoming: Option<InputStatus>,
    stats: Option<VjHardwareStats>,
    record: Option<RecordState>,
    /// What the output reports (disabled, test card, displays, full screen), and whether FFmpeg writes HAP once known.
    output: OutputState,
    hap: Option<bool>,
    /// A recording that went wrong is being stopped.
    stopping_record: bool,
    templates: Vec<TemplateInfo>,
    /// The source whose input is being watched.
    watching: Option<ClockSource>,
    menus: Vec<Menu>,
    menu_state: Option<VjMenuState>,
    context: Context,
    context_rows: Vec<Menu>,
    /// The layer the Layer menu acts on, by id.
    selected: Option<String>,
    /// The cell the keys of the grid act on, and the clips the clipboard holds (whole, for a paste to copy).
    selection: Selection,
    clipboard: Vec<Copied>,
    /// What is known of the videos, the ones to read, and of those the ones waiting for a worker.
    library: Library,
    loading: HashSet<String>,
    waiting: VecDeque<String>,
    // None marks pending or silent media; Some marks a confirmed audio stream (even if drawing failed).
    transport_waves: HashMap<String, Option<slint::Image>>,
    then: Option<Then>,
}

pub struct VjEditor {
    app: Arc<App>,
    shell: Weak<Shell>,
    project_work: Arc<ProjectWork>,
    document_id: String,
    window: VjWindow,
    state: RefCell<State>,
    feed: Arc<Feed>,
    timer: Timer,
    /// The words said so far, by key: the inspector says hundreds each time a value moves, and finding one in
    /// `ui/words.slint` compares the key with all of them. Emptied when the language may have changed.
    said: RefCell<HashMap<String, String>>,
    /// A controller moved values that the window does not show yet.
    moved: Cell<bool>,
    /// The pictures of graphs drawn when the window last took them.
    sketches: Cell<u64>,
    file_drag: RefCell<file_drop::FileDrag>,
    /// The place of the last key that moved, for the shortcuts with Shift and a digit and the signs that are mapped.
    place: Cell<Option<PhysicalKey>>,
    view: RefCell<VjView>,
    /// What the inspector shows, and the state of its tabs, folds and scrubs.
    inspector: RefCell<InspectorView>,
    /// What the library panel lists, and the state of its tab, filter and picked file.
    library: RefCell<LibraryView>,
    media_ticket: Cell<u32>,
    /// The presets, and which menu, question or list of them is open.
    presets: RefCell<Presets>,
    /// The layout of the panels, and what is written of it into the window.
    dock: RefCell<dock::Dock>,
    monitors: RefCell<Monitors>,
    /// The Advanced Output window, once it was opened.
    advanced: RefCell<Option<Rc<advanced::AdvancedOutput<Self>>>>,
    /// Map mode: what waits for a source, the marks of the mappings and the keys sent to the backend.
    map: RefCell<map::MapView>,
    /// The import of mappings that waits for the user to decide about the ones it would overwrite.
    mapfile: RefCell<Option<xhape_app::vj_view::mapfile::Pending>>,
    /// The window that converts videos to HAP.
    convert: RefCell<convert::Window>,
    /// The Live input clip the cameras were last listed for.
    cameras_for: RefCell<Option<String>>,
    /// When the LUT library was last listed.
    luts_at: Cell<Option<Instant>>,
    /// The payload of the media tile under the pointer, while its preview is wanted.
    hover_want: RefCell<Option<String>>,
}

/// Opens the output of the show for the clock, parked at the start of its timeline.
fn open_output(app: &App, project: &Project, feed: &Arc<Feed>) -> Result<OutputInfo, String> {
    let sink = Arc::clone(feed);
    let sinks = OutputSinks {
        position: Arc::new(move |position| sink.put(&sink.position, position)),
        ..OutputSinks::silent()
    };
    let info = app
        .output_start(project.clone(), false, false, None, sinks)
        .map_err(|err| err.to_string())?;
    let start = project.timelines.first().map_or(0, |t| t.timecode.start);
    app.send_transport(Command::Seek(start))
        .map_err(|err| err.to_string())?;
    Ok(info)
}

impl Host for VjEditor {
    fn output_error(&self, message: String) {
        self.data().set_message(self.told(&message).into());
    }
    fn slot(&self) -> &RefCell<Option<Rc<advanced::AdvancedOutput<Self>>>> {
        &self.advanced
    }
    fn backend(&self) -> &Arc<App> {
        &self.app
    }
    fn shortcut(&self, combo: &str) -> Option<String> {
        self.state
            .borrow()
            .keys
            .find(combo)
            .map(|binding| binding.action.clone())
    }
    fn native_stop_message(&self) -> String {
        self.say("prefs.stop")
    }
    fn native_window(&self) -> &slint::Window {
        self.window.window()
    }
    fn project(&self) -> std::cell::Ref<'_, xhape_project::Project> {
        std::cell::Ref::map(self.state.borrow(), |s| s.document.project())
    }
    fn accepts_project_input(&self) -> bool {
        self.accepts_project_input()
    }
    fn output_history(&self, fixtures: bool) -> (bool, bool) {
        let document = &self.state.borrow().document;
        if fixtures {
            (document.can_fixture_undo(), document.can_fixture_redo())
        } else {
            (document.can_output_undo(), document.can_output_redo())
        }
    }
    fn step_output_history(self: &Rc<Self>, undo: bool, fixtures: bool) {
        self.step_document(|document| match (fixtures, undo) {
            (true, true) => document.fixture_undo(),
            (true, false) => document.fixture_redo(),
            (false, true) => document.output_undo(),
            (false, false) => document.output_redo(),
        });
    }
    fn background<T: Send + 'static>(
        &self,
        work: impl FnOnce(&App) -> T + Send + 'static,
        done: impl FnOnce(&Rc<Self>, T) + Send + 'static,
    ) {
        self.background(work, done)
    }
    fn apply_output(
        self: &Rc<Self>,
        answer: xhape_project::Result<xhape_project::ProjectState>,
    ) -> Result<(), String> {
        let state = answer.map_err(|e| e.to_string())?;
        if self.project().meta.id == state.project.meta.id {
            let retimed = {
                let document = &mut self.state.borrow_mut().document;
                let clock = document.clock();
                document.apply(state.project, state.active);
                document.clock() != clock
            };
            self.after_edit();
            if retimed {
                self.routes_changed();
            }
        }
        Ok(())
    }
    fn apply_mapping(
        self: &Rc<Self>,
        answer: xhape_project::Result<xhape_project::ProjectState>,
    ) -> Result<(), String> {
        let state = answer.map_err(|e| e.to_string())?;
        if self.project().meta.id == state.project.meta.id {
            self.state
                .borrow_mut()
                .document
                .output_apply(state.project, state.active);
            self.after_edit();
        }
        Ok(())
    }
}

impl VjEditor {
    fn media_changed(self: &Rc<Self>, state: xhape_project::ProjectState) {
        self.state
            .borrow_mut()
            .document
            .apply(state.project, state.active);
        self.after_edit();
    }
    pub(crate) fn edit_signal(self: &Rc<Self>, op: xhape_project::SignalOp) -> Result<(), String> {
        if !self.accepts_project_input() || self.playing() || self.window.get_modal_open() {
            return Err(self.say("prefs.stop"));
        }
        let project = self.state.borrow().document.project().clone();
        let state = self
            .app
            .output_signal_edit(project, op)
            .map_err(|e| e.to_string())?;
        if self.state.borrow().document.project() != &state.project {
            self.media_changed(state);
            self.routes_changed();
        }
        Ok(())
    }

    pub(crate) fn routes_changed(self: &Rc<Self>) {
        let project = self.state.borrow().document.project().clone();
        let feed = self.feed.clone();
        self.background(
            move |app| open_output(app, &project, &feed),
            |editor, opened| {
                editor.state.borrow_mut().info =
                    opened.map_err(|err| log::warn!("audio output: {err}")).ok();
                editor.refresh();
            },
        );
    }

    /// The programme's device can be opened again: the output reopens and the clock stays where it was.
    pub(crate) fn device_back(self: &Rc<Self>) {
        let at = self
            .feed
            .position
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .map(|position| position.frame);
        let project = self.state.borrow().document.project().clone();
        let feed = Arc::clone(&self.feed);
        self.state.borrow_mut().info = None;
        self.background(
            move |app| {
                let info = open_output(app, &project, &feed)?;
                if let Some(frame) = at {
                    app.send_transport(Command::Seek(frame))
                        .map_err(|err| err.to_string())?;
                }
                Ok::<_, String>(info)
            },
            |editor, opened| {
                editor.state.borrow_mut().info =
                    opened.map_err(|err| log::warn!("audio output: {err}")).ok();
                editor.refresh();
            },
        );
    }

    /// Play, Stop or a jump was not done: the operator is told why.
    pub(crate) fn transport_failed(&self, error: &str) {
        self.data()
            .set_message(self.say1("transport.failed", &self.told(error)).into());
    }

    pub(crate) fn media_failed(&self, name: &str) {
        self.data()
            .set_message(self.say1("video.failed", name).into());
    }

    pub(crate) fn cutout_failed(&self) {
        self.data().set_message(self.say("cutout.failed").into());
    }

    pub(crate) fn panic_failed(&self, what: &str) {
        self.data()
            .set_message(self.say1("panic.failed", what).into());
    }

    pub(crate) fn autosave_failed(&self) {
        self.data().set_message(self.say("autosave.failed").into());
    }

    pub(crate) fn update_keys(&self, mut actions: Vec<xhape_project::keymap::ActionView>) {
        actions.extend(xhape_project::vj_mapping::vj_keys());
        let keys = Keys::new(&actions);
        self.said.borrow_mut().clear();
        self.state.borrow_mut().menu_state = None;
        self.state.borrow_mut().keys = keys;
        self.refresh();
    }
    /// Opens the window on `document`; the keys and the output are read where they block nothing.
    pub fn open(shell: &Rc<Shell>, app: Arc<App>, document: Document) -> Result<Rc<Self>, String> {
        let window = VjWindow::new().map_err(|err| err.to_string())?;
        crate::apply_widgets!(window);
        let monitors = Monitors::new(Arc::clone(&app), &window);
        let document_id = app
            .session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recovery_revision()
            .0
            .to_owned();
        let editor = Rc::new(Self {
            app,
            shell: Rc::downgrade(shell),
            project_work: Arc::default(),
            document_id,
            window,
            state: RefCell::new(State {
                document,
                keys: Keys::default(),
                info: None,
                position: None,
                parked: None,
                play: GridState::default(),
                levels: None,
                incoming: None,
                stats: None,
                record: None,
                output: OutputState {
                    disabled: false,
                    test_card: false,
                    displays: 1,
                    fullscreen: None,
                    windowed: None,
                },
                hap: None,
                stopping_record: false,
                templates: Vec::new(),
                watching: None,
                menus: Vec::new(),
                menu_state: None,
                context: Context::None,
                context_rows: Vec::new(),
                selected: None,
                selection: Selection::default(),
                clipboard: Vec::new(),
                library: Library::default(),
                loading: HashSet::new(),
                waiting: VecDeque::new(),
                transport_waves: HashMap::new(),
                then: None,
            }),
            feed: Arc::default(),
            timer: Timer::default(),
            said: RefCell::default(),
            moved: Cell::default(),
            sketches: Cell::new(sketch::arrivals()),
            file_drag: RefCell::default(),
            place: Cell::default(),
            view: RefCell::default(),
            inspector: RefCell::default(),
            library: RefCell::default(),
            media_ticket: Cell::new(0),
            presets: RefCell::default(),
            dock: RefCell::default(),
            monitors: RefCell::new(monitors),
            advanced: RefCell::default(),
            cameras_for: RefCell::default(),
            luts_at: Cell::default(),
            hover_want: RefCell::default(),
            map: RefCell::default(),
            mapfile: RefCell::default(),
            convert: RefCell::default(),
        });
        editor.view.borrow().attach(&editor.window);
        editor.library.borrow_mut().attach(&editor.window);
        editor.dock.borrow().attach(&editor.window);
        editor.changed();
        editor.wire();
        editor.refresh();
        shell
            .show_editor_window(&editor.window)
            .map_err(|err| err.to_string())?;
        let weak = Rc::downgrade(&editor);
        editor.timer.start(TimerMode::Repeated, FRAME, move || {
            if let Some(editor) = weak.upgrade() {
                editor.tick();
            }
        });
        Ok(editor)
    }

    pub fn window(&self) -> &VjWindow {
        &self.window
    }

    fn forward(self: &Rc<Self>, call: impl Fn(&Rc<Self>) + 'static) -> impl Fn() + 'static {
        let weak = Rc::downgrade(self);
        move || {
            if let Some(editor) = weak.upgrade()
                && editor.accepts_project_input()
            {
                call(&editor);
            }
        }
    }

    fn data(&self) -> VjData<'_> {
        self.window.global::<VjData>()
    }

    // ---- What is shown ----

    fn say(&self, key: &str) -> String {
        if let Some(said) = self.said.borrow().get(key) {
            return said.clone();
        }
        let said = self
            .window
            .global::<Words>()
            .invoke_label(key.into())
            .to_string();
        self.said.borrow_mut().insert(key.to_owned(), said.clone());
        said
    }

    /// The words an error is shown with, which the log keeps as it came.
    fn told(&self, error: &str) -> String {
        crate::errors::told(&self.window.global::<Words>(), error)
    }

    fn say1(&self, key: &str, value: &str) -> String {
        self.window
            .global::<Words>()
            .invoke_label1(key.into(), value.into())
            .to_string()
    }

    /// Looks for what the lanes left, and draws it once.
    fn tick(self: &Rc<Self>) {
        self.tick_file_drag();
        self.look_for_luts();
        let sketches = sketch::arrivals();
        if self.sketches.replace(sketches) != sketches {
            self.view.borrow_mut().changed();
            self.library.borrow_mut().changed();
            self.refresh();
        }
        let moved = self.moved.take();
        if moved {
            self.values_moved();
        }
        if !self.feed.changed.swap(false, Ordering::AcqRel) && !moved {
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            if let Some(position) = take(&self.feed.position) {
                state.position = Some(position);
            }
            if let Some(play) = take(&self.feed.play) {
                state.play = play;
            }
            if let Some(levels) = take(&self.feed.levels) {
                state.levels = Some(levels);
            }
            if let Some(incoming) = take(&self.feed.incoming) {
                state.incoming = Some(incoming);
            }
            if let Some(stats) = take(&self.feed.stats) {
                state.stats = Some(stats);
            }
            if let Some(record) = take(&self.feed.record) {
                state.record = Some(record);
            }
            if let Some(output) = take(&self.feed.output) {
                state.output = output;
            }
        }
        self.stop_failed_recording();
        self.refresh();
    }

    /// Puts the document, what the grid plays and the clock into the window.
    /// Lists the LUT library, off the UI thread, while a LUT effect is shown.
    fn look_for_luts(&self) {
        let listed = self.luts_at.get();
        if listed.is_some_and(|at| at.elapsed() < LUTS) || !self.inspector.borrow().shows_a_lut() {
            return;
        }
        self.luts_at.set(Some(Instant::now()));
        self.background(App::vj_lut_library, |editor, luts| {
            editor.inspector.borrow_mut().set_luts(luts);
            editor.refresh();
        });
    }

    /// Lists the cameras, off the UI thread, each time a Live input clip is selected.
    fn look_for_cameras(&self) {
        let selected = {
            let state = self.state.borrow();
            let vj = &state.document.project().vj;
            state.selection.clip.clone().filter(|id| {
                vj.find_clip(id).is_some_and(|(_, clip)| {
                    matches!(clip.generator, Some(Generator::LiveInput { .. }))
                })
            })
        };
        if *self.cameras_for.borrow() == selected {
            return;
        }
        self.cameras_for.replace(selected.clone());
        if selected.is_some() {
            self.background(App::vj_capture_devices, |editor, cameras| {
                editor.inspector.borrow_mut().set_cameras(cameras);
                editor.refresh();
            });
        }
    }

    fn refresh(&self) {
        self.look_for_cameras();
        let say = |key: &str| self.say(key);
        let with = |key: &str, value: &str| self.say1(key, value);
        let words = Say {
            plain: &say,
            with: &with,
        };
        {
            let state = self.state.borrow();
            let project = state.document.project();
            let inputs = Inputs {
                frame: state
                    .position
                    .map(|position| position.frame)
                    .or(state.parked)
                    .unwrap_or(0),
                playing: state
                    .position
                    .is_some_and(|position| position.state == TransportState::Playing),
                incoming: state.incoming.as_ref(),
                levels: state.levels.as_ref(),
                stats: state.stats.as_ref(),
                record: state.record.as_ref(),
                library: Some(&state.library),
                selection: Some(&state.selection),
            };
            self.view
                .borrow_mut()
                .draw(&self.window, project, &state.play, &inputs, &words);
            let shown = self.dock_shown();
            self.inspector.borrow_mut().draw(
                project,
                &Focus {
                    clip: state.selection.clip.as_deref(),
                    layer: state.selected.as_deref(),
                },
                &self.heavy_videos(project),
                state
                    .selection
                    .clip
                    .as_deref()
                    .and_then(|id| project.vj.find_clip(id))
                    .is_some_and(|(_, clip)| self.app.vj_has_audio(&clip.asset)),
                &words,
            );
            self.inspector.borrow_mut().draw_transport(
                &self.window,
                project,
                state.selection.clip.as_deref(),
                &state.library,
                &state.play,
                &state.transport_waves,
            );
            self.draw_library(&state, &words);
            let on_air = state.play.playing.iter().any(|p| p.level > 0.0);
            self.dock_draw(&shown, &words, on_air);
            self.map_marks(&project.vj);
            let w = &self.window;
            if w.get_show_name().as_str() != project.name {
                w.set_show_name(project.name.as_str().into());
            }
            if w.get_dirty() != state.document.is_dirty() {
                w.set_dirty(state.document.is_dirty());
            }
        }
        self.refresh_menus();
        self.load_transport_wave();
    }

    /// Writes the library panel: the show's media as they are read and as clips play them, or the generators or the
    /// effects.
    fn draw_library(&self, state: &State, words: &Say<'_>) {
        let project = state.document.project();
        let mut view = self.library.borrow_mut();
        let (infos, on_air) = if view.shows(library::Tab::Media) {
            let probes = self.app.video_probes();
            (
                project
                    .videos
                    .iter()
                    .filter_map(|video| {
                        probes
                            .probed(&video.id)
                            .map(|probe| (video.id.clone(), library::Info::of(&probe)))
                    })
                    .collect(),
                library::on_air(
                    &project.vj,
                    state.play.playing.iter().map(|p| p.clip.as_str()),
                ),
            )
        } else {
            Default::default()
        };
        let presets = self.presets.borrow();
        view.draw(
            &self.window,
            project,
            &MediaInputs {
                state: &state.library,
                infos: &infos,
                on_air: &on_air,
                presets: &presets.list,
            },
            words,
        );
    }

    // ---- Reading the screen ----

    /// The id of the layer on row `at` of the headers (top first).
    fn layer_id(&self, at: i32) -> Option<String> {
        self.view.borrow().layer(at).map(|row| row.id.clone())
    }

    /// Runs `read` on the layer of row `at`, as the project has it now.
    fn with_layer<R>(
        &self,
        at: i32,
        read: impl FnOnce(&xhape_project::vj::Layer) -> R,
    ) -> Option<R> {
        let id = self.layer_id(at)?;
        let state = self.state.borrow();
        state
            .document
            .project()
            .vj
            .layers
            .iter()
            .find(|layer| layer.id == id)
            .map(read)
    }

    /// The id of the group on row `at` of the headers, when the row is one.
    fn group_id(&self, at: i32) -> Option<String> {
        self.view.borrow().group(at).map(|row| row.id.clone())
    }

    /// Runs `read` on the group of row `at`, as the project has it now.
    fn with_group<R>(&self, at: i32, read: impl FnOnce(&Group) -> R) -> Option<R> {
        let id = self.group_id(at)?;
        let state = self.state.borrow();
        state
            .document
            .project()
            .vj
            .groups
            .iter()
            .find(|group| group.id == id)
            .map(read)
    }

    /// The edit of moving fader `which` of the header on row `at` to `value`: a group has two of them.
    fn fader_op(&self, at: i32, which: i32, value: f32) -> Option<VjOp> {
        let fader = Fader::from_index(which)?;
        match self.group_id(at) {
            Some(group) => fader.group_op(&group, value),
            None => Some(fader.op(&self.layer_id(at)?, value)),
        }
    }

    fn fader_value(&self, at: i32, fader: Fader) -> Option<f32> {
        if self.group_id(at).is_some() {
            return self
                .with_group(at, |group| fader.group_value(group))
                .flatten();
        }
        self.with_layer(at, |layer| fader.value(layer))
    }

    /// The id of column `at` of the deck the grid shows.
    fn column_id(&self, at: i32) -> Option<String> {
        let state = self.state.borrow();
        let vj = &state.document.project().vj;
        let deck = vj
            .decks
            .iter()
            .find(|deck| deck.id == vj.deck)
            .or(vj.decks.first())?;
        deck.columns
            .get(usize::try_from(at).ok()?)
            .map(|column| column.id.clone())
    }

    fn deck_id(&self, at: i32) -> Option<String> {
        let state = self.state.borrow();
        state
            .document
            .project()
            .vj
            .decks
            .get(usize::try_from(at).ok()?)
            .map(|deck| deck.id.clone())
    }

    // ---- Editing ----

    /// Makes an edit of the grid: one step of undo, unless it is live state. The backend answers with the project, or says why not.
    /// A choice made on a clip of a selection goes to all of it.
    fn edit(self: &Rc<Self>, op: VjOp) {
        let ops = self
            .state
            .borrow()
            .selection
            .spread(&self.view.borrow().grid, op);
        self.edit_all(ops);
    }

    /// As [`Self::edit`], with several edits as one step.
    fn edit_all(self: &Rc<Self>, ops: Vec<VjOp>) {
        if ops.is_empty() || !self.accepts_project_input() {
            return;
        }
        let project = self.state.borrow().document.project().clone();
        let live = ops.iter().all(VjOp::is_live);
        match self.app.vj_edit_all(Some(project), ops) {
            Ok(state) => {
                {
                    // Let go before `after_edit`, which borrows the state again.
                    let document = &mut self.state.borrow_mut().document;
                    if live {
                        document.apply_live(state.project, state.active);
                    } else {
                        document.apply(state.project, state.active);
                    }
                }
                self.after_edit();
            }
            Err(err) => {
                log::warn!("the edit was refused: {err}");
                self.data().set_message(self.told(&err.to_string()).into());
                // A box that was typed in shows what the project holds again.
                self.redraw_inspector();
            }
        }
    }

    /// Locks editing, or unlocks it: the backend refuses the edits, and the window says so.
    fn set_locked(&self, locked: bool) {
        self.app.vj_lock_set(locked);
        self.data().set_locked(locked);
        let key = if locked { "vj.lock.on" } else { "vj.lock.off" };
        self.data().set_message(self.say(key).into());
        self.refresh_menus();
    }

    pub(crate) fn project_work(&self) -> Arc<ProjectWork> {
        Arc::clone(&self.project_work)
    }

    pub(crate) fn graph_changed(
        self: &Rc<Self>,
        project_id: &str,
        graphs: xhape_project::graph::Library,
    ) {
        self.state
            .borrow_mut()
            .document
            .set_graphs(project_id, graphs);
        self.after_edit();
    }

    /// The project changed: what is drawn of it is made again.
    fn changed(&self) {
        self.view.borrow_mut().changed();
        self.inspector.borrow_mut().changed();
    }

    /// Values of the project moved, and nothing else of it: what is drawn of them is made again.
    fn values_moved(&self) {
        self.view.borrow_mut().moved();
        self.inspector.borrow_mut().changed();
    }

    fn after_edit(self: &Rc<Self>) {
        self.changed();
        {
            let mut state = self.state.borrow_mut();
            state.menu_state = None;
            // A clip that was removed is not selected any more.
            if !state.selection.is_live(&state.document.project().vj) {
                state.selection = Selection::default();
            }
        }
        self.load_media();
        self.sync_clock_input();
        self.refresh();
        self.advanced_changed();
    }

    /// What the grid plays after an operator's action: the answer replaces what was shown.
    fn play_answer(&self, act: impl FnOnce(&App) -> xhape_project::Result<GridState>) {
        if !self.accepts_project_input() {
            return;
        }
        match act(&self.app) {
            Ok(play) => {
                self.state.borrow_mut().play = play;
                self.refresh();
            }
            Err(err) => log::warn!("the grid did not answer: {err}"),
        }
    }

    fn beat(&self, op: BeatOp) {
        self.play_answer(|app| app.vj_beat(op));
    }

    fn step_deck(self: &Rc<Self>, step: i64) {
        let op = grid::deck_step(&self.state.borrow().document.project().vj, step);
        if let Some(op) = op {
            self.edit(op);
        }
    }

    /// Reads the layer the Layer menu acts on, when there is one.
    fn selected_layer<R>(&self, read: impl FnOnce(&xhape_project::vj::Layer) -> R) -> Option<R> {
        let state = self.state.borrow();
        let id = state.selected.as_ref()?;
        state
            .document
            .project()
            .vj
            .layers
            .iter()
            .find(|layer| &layer.id == id)
            .map(read)
    }

    // ---- Start ----

    /// Starts listening to what the grid plays and to the analysis.
    fn opened(self: &Rc<Self>) {
        let feed = Arc::clone(&self.feed);
        self.app
            .vj_play_watch(PLAY_WATCH, move |play| feed.put(&feed.play, play));
        let feed = Arc::clone(&self.feed);
        self.app
            .vj_analysis_watch(LEVELS_WATCH, move |levels| feed.put(&feed.levels, levels));
        let feed = Arc::clone(&self.feed);
        self.app
            .vj_hardware_watch(HARDWARE_WATCH, move |stats| feed.put(&feed.stats, stats));
        let feed = Arc::clone(&self.feed);
        self.app
            .vj_record_watch(RECORD_WATCH, move |record| feed.put(&feed.record, record));
        let feed = Arc::clone(&self.feed);
        self.app
            .video_output_watch(OUTPUT_WATCH, move |output| feed.put(&feed.output, output));
        self.check_hap();
        self.sync_clock_input();
        self.load_media();
        let name = self.state.borrow().document.project().name.clone();
        self.data()
            .set_message(self.say1("status.opened", &name).into());
        self.word_inspector();
        self.word_library();
        self.sync_presets();
    }

    /// Reads the keys and the size of the clips, and opens the output apart: the screen does not wait for the devices.
    pub(crate) fn start(self: &Rc<Self>) {
        self.app.vj_lock_set(false);
        self.opened();
        self.background(
            |app| {
                let keys = app
                    .preferences_get()
                    .map(|prefs| {
                        let mut actions = prefs.keymap.clone();
                        actions.extend(xhape_project::vj_mapping::vj_keys());
                        Keys::new(&actions)
                    })
                    .unwrap_or_default();
                let layout = app.vj_layout_get().ok();
                let templates = app.vj_templates_list();
                let presets = app.vj_presets_list().unwrap_or_else(|err| {
                    log::warn!("the presets were not read: {err}");
                    Vec::new()
                });
                (keys, layout, templates, presets)
            },
            |editor, (keys, layout, templates, presets)| {
                editor.presets.borrow_mut().list = presets;
                editor.library.borrow_mut().changed();
                {
                    let mut state = editor.state.borrow_mut();
                    state.keys = keys;
                    state.templates = templates;
                    state.menu_state = None;
                }
                if let Some(layout) = layout {
                    editor.data().set_clip_size(match layout.clip_size {
                        ClipSize::Small => 0,
                        ClipSize::Medium => 1,
                        ClipSize::Large => 2,
                    });
                    editor.dock_take(layout);
                }
                editor.monitors.borrow_mut().start();
                editor.refresh();
            },
        );
        // The screen works with no output: the clock is parked and seeking only moves it.
        self.routes_changed();
    }

    fn accepts_project_input(&self) -> bool {
        if self.window.global::<crate::MediaData>().get_visible() {
            return false;
        }
        self.project_work.active()
            && self
                .shell
                .upgrade()
                .is_some_and(|shell| !shell.changing_project())
    }

    fn with_shell(&self, job: impl FnOnce(&Rc<Shell>)) {
        if let Some(shell) = self.shell.upgrade() {
            job(&shell);
        }
    }

    /// Runs `work` on a thread of its own; `done` gets the answer on the UI thread, if the editor is still there.
    fn background<T: Send + 'static>(
        &self,
        work: impl FnOnce(&App) -> T + Send + 'static,
        done: impl FnOnce(&Rc<Self>, T) + Send + 'static,
    ) {
        let app = Arc::clone(&self.app);
        let project = Arc::clone(&self.project_work);
        let spawned = std::thread::Builder::new()
            .name("xhape-vj-work".into())
            .spawn(move || {
                if let Some(answer) = project.run(|| work(&app)) {
                    on_vj(move |editor| {
                        if Arc::ptr_eq(&project, &editor.project_work) && project.active() {
                            done(editor, answer);
                        }
                    });
                }
            });
        if let Err(err) = spawned {
            log::error!("no thread for the work of the VJ screen: {err}");
        }
    }
}

fn index_of(at: i32) -> u8 {
    u8::try_from(at).unwrap_or(u8::MAX)
}

/// What a lane left in `slot`, taken.
fn take<T>(slot: &Mutex<Option<T>>) -> Option<T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

impl Drop for VjEditor {
    fn drop(&mut self) {
        if !self.timer.running() {
            return;
        }
        self.close_advanced();
        self.feed.gone.store(true, Ordering::Release);
        self.app.watches().stop(PLAY_WATCH);
        self.app.watches().stop(LEVELS_WATCH);
        self.app.watches().stop(TIMECODE_WATCH);
        self.app.watches().stop(HARDWARE_WATCH);
        self.app.watches().stop(RECORD_WATCH);
        self.app.watches().stop(OUTPUT_WATCH);
    }
}

/// What a row of the Group submenu does.
enum GroupRow {
    New,
    Undo(String),
    /// To this group, or out of them all.
    To(Option<String>),
}

/// The row `index` of the Group submenu of a layer or a group that is in `inside`.
fn group_row(vj: &Vj, inside: Option<&str>, index: u8) -> Option<GroupRow> {
    match index {
        editor::GROUP_NEW => Some(GroupRow::New),
        // Out of a group that is in another, it stays in the outer one.
        editor::GROUP_OUT => Some(GroupRow::To(vj.group(inside?)?.parent.clone())),
        editor::GROUP_UNDO => Some(GroupRow::Undo(inside?.to_owned())),
        _ => {
            let at = usize::from(index.checked_sub(editor::GROUP_TO)?);
            Some(GroupRow::To(Some(vj.groups.get(at)?.id.clone())))
        }
    }
}
