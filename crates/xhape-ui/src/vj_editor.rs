//! The window of a VJ show (plan item V1): the document it edits (`xhape_app::history::Document`, for undo and the
//! unsaved mark), the grid it plays and what the composition bar shows of them. Slint draws and reports; every
//! decision is here or in `xhape_app`.
//!
//! What changes every frame (the beat, the timecode, the faders of what plays) arrives from lane threads and
//! is left in a [`Feed`]; a timer of the UI thread, at 60 Hz, draws it once when something changed.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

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
use xhape_core::FrameRate;
use xhape_engine::output::{OutputInfo, Position};
use xhape_engine::transport::{Command, TransportState};
use xhape_project::generator::Generator;
use xhape_project::vj::LayerColor;
use xhape_project::vj::{Autopilot, Clip, ClockSource, DropAt, Group, Side, Trigger, Vj};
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
    /// The cell the keys of the grid act on, and the clip the clipboard holds (whole, for a paste to copy).
    selection: Selection,
    clipboard: Option<Clip>,
    /// What is known of the videos, and the ones a worker is reading.
    library: Library,
    loading: HashSet<String>,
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
    file_drag: RefCell<file_drop::FileDrag>,
    /// The digit the last key pressed is, for the shortcuts with Shift and a digit.
    digit: Cell<Option<u8>>,
    view: RefCell<VjView>,
    /// What the inspector shows, and the state of its tabs, folds and scrubs.
    inspector: RefCell<InspectorView>,
    /// What the library panel lists, and the state of its tab, filter and picked file.
    library: RefCell<LibraryView>,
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
    fn step_output_history(self: &Rc<Self>, undo: bool) {
        self.step_document(|document| {
            if undo {
                document.output_undo();
            } else {
                document.output_redo();
            }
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
            self.state
                .borrow_mut()
                .document
                .apply(state.project, state.active);
            self.after_edit();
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
                clipboard: None,
                library: Library::default(),
                loading: HashSet::new(),
                transport_waves: HashMap::new(),
                then: None,
            }),
            feed: Arc::default(),
            timer: Timer::default(),
            file_drag: RefCell::default(),
            digit: Cell::default(),
            view: RefCell::default(),
            inspector: RefCell::default(),
            library: RefCell::default(),
            presets: RefCell::default(),
            dock: RefCell::default(),
            monitors: RefCell::new(monitors),
            advanced: RefCell::default(),
            cameras_for: RefCell::default(),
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

    /// Hooks the window's callbacks to the methods below.
    fn wire(self: &Rc<Self>) {
        crate::media::wire!(self);
        let w = &self.window;
        w.on_about(self.forward(|e| e.run(Run::About)));
        w.on_close_editor(self.forward(|e| e.guard(Then::Leave)));
        w.on_save_and_close(self.forward(|e| e.save_and_then()));
        w.on_name_saved({
            let weak = Rc::downgrade(self);
            move |name| {
                if let Some(e) = weak.upgrade() {
                    e.name_saved(name.as_str());
                }
            }
        });
        w.on_name_cancelled({
            let weak = Rc::downgrade(self);
            move || {
                if let Some(e) = weak.upgrade() {
                    e.state.borrow_mut().then = None;
                }
            }
        });
        w.on_discard_and_close(self.forward(|e| e.discard_and_then()));
        let weak = Rc::downgrade(self);
        w.on_menu_activated(move |menu, row, sub| {
            if let Some(e) = weak.upgrade() {
                let run = editor::run_of(&e.state.borrow().menus, menu, row, sub);
                if let Some(run) = run {
                    e.run(run);
                }
            }
        });
        let weak = Rc::downgrade(self);
        w.on_key(move |text, ctrl, alt, shift, meta, repeat| {
            weak.upgrade().is_some_and(|e| {
                // With Shift the text is the sign over the digit, which every keyboard layout has its own of.
                let digit = e.digit.get().filter(|_| shift && (ctrl || meta));
                let text = digit.map_or(text, |digit| digit.to_string().into());
                e.key(&text, [ctrl, alt, shift, meta], repeat)
            })
        });
        let weak = Rc::downgrade(self);
        w.on_keys_lost(move || {
            if let Some(e) = weak.upgrade() {
                e.release_keys();
            }
        });
        let weak = Rc::downgrade(self);
        w.on_key_released(move |text, ctrl, alt, shift, meta| {
            if let Some(e) = weak.upgrade() {
                e.key_released(&text, [ctrl, alt, shift, meta]);
            }
        });
        let weak = w.as_weak();
        w.on_minimize(move || {
            if let Some(window) = weak.upgrade() {
                window.window().set_minimized(true);
            }
        });
        let weak = w.as_weak();
        w.on_maximize(move || {
            if let Some(window) = weak.upgrade() {
                let window = window.window();
                window.set_maximized(!window.is_maximized());
            }
        });
        let weak = w.as_weak();
        w.on_drag_window(move || {
            if let Some(window) = weak.upgrade() {
                use slint::winit_030::WinitWindowAccessor;
                window.window().with_winit_window(|w| {
                    let _ = w.drag_window();
                });
            }
        });
        let weak = Rc::downgrade(self);
        w.window().on_close_requested(move || {
            if let Some(editor) = weak.upgrade() {
                editor.guard(Then::Leave);
            }
            CloseRequestResponse::KeepWindowShown
        });
        self.wire_grid();
        self.wire_file_drop();
        self.wire_bar();
        self.wire_inspector();
        self.wire_library();
        self.wire_presets();
        self.wire_dock();
        self.wire_map();
        self.wire_mapfile();
        self.wire_convert();
    }

    /// Runs `call` with the editor for a callback of the global of the screen.
    fn on<A: 'static>(
        self: &Rc<Self>,
        install: impl FnOnce(&VjData<'_>, Box<dyn Fn(A)>),
        call: impl Fn(&Rc<Self>, A) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        install(
            &self.data(),
            Box::new(move |args| {
                if let Some(editor) = weak.upgrade()
                    && editor.accepts_project_input()
                {
                    call(&editor, args);
                }
            }),
        );
    }

    fn wire_grid(self: &Rc<Self>) {
        self.data().on_layer_of(|data| {
            data.plain_text()
                .ok()
                .and_then(|text| text.strip_prefix("layer:").map(slint::SharedString::from))
                .unwrap_or_default()
        });
        self.on(
            |d, f| d.on_layer_dropped(move |source, target, above| f((source, target, above))),
            |e, (source, target, above)| {
                let op = grid::layer_drop(
                    &e.state.borrow().document.project().vj,
                    &source,
                    &target,
                    above,
                );
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_layer_toggled(move |at, key| f((at, key))),
            |e, (at, key)| {
                let toggle = match key {
                    0 => Toggle::Bypass,
                    1 => Toggle::Solo,
                    2 => Toggle::Fold,
                    3 => Toggle::Side(Side::A),
                    _ => Toggle::Side(Side::B),
                };
                let op = if e.group_id(at).is_some() {
                    e.with_group(at, |group| grid::toggle_group(group, toggle))
                        .flatten()
                } else {
                    e.with_layer(at, |layer| grid::toggle(layer, toggle))
                };
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_layer_stopped(f),
            |e, at| {
                // On a group's header the key takes the group away.
                if let Some(group) = e.group_id(at) {
                    e.edit(VjOp::Ungroup { group });
                } else if let Some(id) = e.layer_id(at) {
                    e.play_answer(|app| app.vj_stop(Some(&id)));
                }
            },
        );
        self.on(
            |d, f| d.on_layer_selected(f),
            |e, at| {
                // A group's header shows the group in the inspector, a layer's the layer.
                if let Some(group) = e.group_id(at) {
                    e.inspector.borrow_mut().state.group = Some(group);
                    e.show_inspector(Tab::Group, false);
                    e.state.borrow_mut().selected = None;
                } else {
                    let id = e.layer_id(at);
                    e.state.borrow_mut().selected = id;
                    e.show_inspector(Tab::Layer, false);
                }
                e.refresh();
                e.refresh_menus();
            },
        );
        self.on(|d, f| d.on_layer_menu(f), |e, at| e.open_layer_menu(at));
        self.on(
            |d, f| d.on_layer_renamed(move |at, name| f((at, name))),
            |e, (at, name)| {
                let name = name.to_string();
                if let Some(group) = e.group_id(at) {
                    e.edit(VjOp::RenameGroup { group, name });
                } else if let Some(layer) = e.layer_id(at) {
                    e.edit(VjOp::RenameLayer { layer, name });
                }
            },
        );
        self.on(
            |d, f| d.on_layer_blend_picked(move |at, row| f((at, row))),
            |e, (at, row)| {
                let op = e.view.borrow().blend_edit(at, row);
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_layer_transition_picked(move |at, row| f((at, row))),
            |e, (at, row)| {
                let op = e
                    .with_layer(at, |layer| {
                        let view = e.view.borrow();
                        grid::transition_edit(layer, view.transition_row(row)?)
                    })
                    .flatten();
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_group_launched(move |at, column| f((at, column))),
            |e, (at, column)| {
                if let (Some(group), Some(column)) = (e.group_id(at), e.column_id(column)) {
                    e.play_answer(|app| app.vj_launch_group_column(&group, &column));
                }
            },
        );
        self.wire_cells();
        self.on(
            |d, f| d.on_record_stopped(move || f(())),
            |e, ()| e.stop_recording(),
        );
        self.on(
            |d, f| d.on_fader_moved(move |at, which, v| f((at, which, v))),
            |e, (at, which, v)| {
                if let Some(op) = e.fader_op(at, which, v)
                    && let Err(err) = e.app.vj_preview(op)
                {
                    log::warn!("a fader did not move: {err}");
                }
            },
        );
        self.on(
            |d, f| d.on_fader_set(move |at, which, v| f((at, which, v))),
            |e, (at, which, v)| {
                if let Some(op) = e.fader_op(at, which, v) {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_fader_nudged(move |at, which, steps| f((at, which, steps))),
            |e, (at, which, steps)| {
                let current = Fader::from_index(which).and_then(|fader| e.fader_value(at, fader));
                if let Some(current) = current
                    && let Some(op) = e.fader_op(at, which, grid::nudged(current, steps))
                {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_fader_reset(move |at, which| f((at, which))),
            |e, (at, which)| {
                let Some(fader) = Fader::from_index(which) else {
                    return;
                };
                let op = match e.group_id(at) {
                    Some(group) => fader.group_reset(&group),
                    None => e.layer_id(at).map(|id| fader.reset(&id)),
                };
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_deck_picked(f),
            |e, at| {
                if let Some(id) = e.deck_id(at) {
                    e.edit(VjOp::SelectDeck { deck: id });
                }
            },
        );
        self.on(
            |d, f| d.on_deck_step(f),
            |e, step| e.step_deck(i64::from(step)),
        );
        self.on(
            |d, f| d.on_deck_added(move || f(())),
            |e, ()| e.edit(VjOp::AddDeck),
        );
        self.on(|d, f| d.on_deck_menu(f), |e, at| e.open_deck_menu(at));
        self.on(
            |d, f| d.on_deck_renamed(move |at, name| f((at, name))),
            |e, (at, name)| {
                if let Some(id) = e.deck_id(at) {
                    e.edit(VjOp::RenameDeck {
                        deck: id,
                        name: name.to_string(),
                    });
                }
            },
        );
        self.on(
            |d, f| d.on_menu_chosen(move |row, sub| f((row, sub))),
            |e, (row, sub)| {
                let context = e.state.borrow().context;
                let run = {
                    let state = e.state.borrow();
                    state
                        .context_rows
                        .first()
                        .and_then(|menu| editor::run_of(std::slice::from_ref(menu), 0, row, sub))
                };
                if let Some(Run::Context(index)) = run {
                    e.context_row(context, index);
                }
            },
        );
        self.on(
            |d, f| d.on_crossfader_moved(f),
            |e, position| {
                e.play_answer(|app| app.vj_crossfader(position));
            },
        );
        self.on(
            |d, f| d.on_crossfader_reset(move || f(())),
            |e, ()| {
                e.play_answer(|app| app.vj_crossfader_reset());
            },
        );
        self.on(
            |d, f| d.on_master_moved(f),
            |e, value| {
                e.play_answer(|app| app.vj_master(value));
            },
        );
        self.on(
            |d, f| d.on_master_reset(move || f(())),
            |e, ()| {
                e.play_answer(|app| app.vj_master(1.0));
            },
        );
        self.on(
            |d, f| d.on_stop_all(move || f(())),
            |e, ()| {
                e.play_answer(|app| app.vj_stop(None));
            },
        );
        self.on(
            |d, f| d.on_blackout_toggled(move || f(())),
            |e, ()| {
                e.play_answer(|app| app.vj_toggle_blackout());
            },
        );
        self.on(
            |d, f| d.on_layer_added(f),
            |e, global| e.edit(VjOp::AddLayer { global }),
        );
        self.on(
            |d, f| d.on_column_added(move || f(())),
            |e, ()| e.edit(VjOp::AddColumn),
        );
        self.on(
            |d, f| d.on_clip_size_picked(f),
            |e, index| {
                let size = match index {
                    0 => ClipSize::Small,
                    2 => ClipSize::Large,
                    _ => ClipSize::Medium,
                };
                match e.app.vj_layout_set_clip_size(size) {
                    Ok(_) => e.data().set_clip_size(index),
                    Err(err) => log::warn!("the size of the clips was not kept: {err}"),
                }
            },
        );
    }

    /// The cells of the grid and the heads of its columns.
    fn wire_cells(self: &Rc<Self>) {
        self.data().on_clip_transfer(|clip| {
            let mut data = slint::DataTransfer::default();
            data.set_plain_text(cells::payload(&clip).into());
            data
        });
        self.data().on_clip_of(|data| {
            data.plain_text()
                .ok()
                .and_then(|text| cells::dragged(&text).map(str::to_owned))
                .unwrap_or_default()
                .into()
        });
        self.on(
            |d, f| d.on_cell_launched(move |row, column| f((row, column))),
            |e, (row, column)| e.launch_cell(row, column),
        );
        self.on(
            |d, f| d.on_cell_released(move |row, column| f((row, column))),
            |e, (row, column)| e.release_cell(row, column),
        );
        self.on(
            |d, f| d.on_grid_step(move |across, down| f((across, down))),
            |e, (across, down)| {
                let at = e.selected_cell();
                let Some((row, column)) = e.view.borrow().grid.step(at, across, down) else {
                    return;
                };
                let (row, column) = (row as i32, column as i32);
                e.select(row, column);
                let data = e.data();
                data.set_grid_row(row);
                data.set_grid_column(column);
                data.set_grid_serial(data.get_grid_serial() + 1);
            },
        );
        self.on(
            |d, f| d.on_grid_launched(move || f(())),
            |e, ()| {
                if let Some((row, column)) = e.selected_cell() {
                    e.launch_cell(row as i32, column as i32);
                }
            },
        );
        self.on(
            |d, f| d.on_grid_released(move || f(())),
            |e, ()| {
                if let Some((row, column)) = e.selected_cell() {
                    e.release_cell(row as i32, column as i32);
                }
            },
        );
        self.on(
            |d, f| d.on_grid_rename(move || f(())),
            |e, ()| {
                if e.state.borrow().selection.clip.is_some()
                    && let Some((row, column)) = e.selected_cell()
                {
                    let columns = e.view.borrow().grid.columns.len();
                    e.data().set_renaming_cell((row * columns + column) as i32);
                }
            },
        );
        self.on(
            |d, f| d.on_cell_selected(move |row, column| f((row, column))),
            |e, (row, column)| e.select(row, column),
        );
        self.on(
            |d, f| d.on_cell_toggled(move |row, column| f((row, column))),
            |e, (row, column)| {
                let Some(target) = e.view.borrow().target(row, column) else {
                    return;
                };
                if let Some(clip) = target.clip {
                    e.state.borrow_mut().selection.toggle(&clip.id);
                    e.show_inspector(Tab::Clip, false);
                    e.refresh();
                }
            },
        );
        self.on(
            |d, f| d.on_cell_menu(move |row, column| f((row, column))),
            |e, (row, column)| e.open_cell_menu(row, column),
        );
        self.on(
            |d, f| d.on_cell_renamed(move |row, column, name| f((row, column, name))),
            |e, (row, column, name)| {
                let clip = e
                    .view
                    .borrow()
                    .target(row, column)
                    .and_then(|target| target.clip);
                if let Some(clip) = clip {
                    e.edit(VjOp::RenameClip {
                        clip: clip.id,
                        name: name.to_string(),
                    });
                }
            },
        );
        self.on(
            |d, f| d.on_cell_dropped(move |row, column, edge, clip| f((row, column, edge, clip))),
            |e, (row, column, edge, text)| {
                let (Some(target), Some(dragged)) =
                    (e.view.borrow().target(row, column), library::dragged(&text))
                else {
                    return;
                };
                let at = cells::drop_at(Edge::of(edge), &target.column, target.next.as_deref());
                let over = target.clip.as_ref().map(|clip| clip.id.as_str());
                e.drop_on_grid(&dragged, &target.layer, at, over);
            },
        );
        self.on(
            |d, f| d.on_end_dropped(move |row, clip| f((row, clip))),
            |e, (row, text)| {
                if let Some(layer) = e.layer_id(row)
                    && let Some(dragged) = library::dragged(&text)
                {
                    e.drop_on_grid(&dragged, &layer, DropAt::End, None);
                }
            },
        );
        self.on(
            |d, f| d.on_column_launched(f),
            |e, at| {
                if let Some(column) = e.column_id(at) {
                    e.play_answer(|app| app.vj_launch_column(&column));
                }
            },
        );
        self.on(
            |d, f| d.on_column_menu(f),
            |e, at| {
                let mut state = e.state.borrow_mut();
                state.context = Context::Column(usize::try_from(at).unwrap_or(0));
                e.show_context(&mut state, editor::vj_column_rows());
            },
        );
        self.on(
            |d, f| d.on_column_renamed(move |at, name| f((at, name))),
            |e, (at, name)| {
                if let Some(column) = e.column_id(at) {
                    e.edit(VjOp::RenameColumn {
                        column,
                        name: name.to_string(),
                    });
                }
            },
        );
    }

    fn wire_bar(self: &Rc<Self>) {
        self.on(
            |d, f| d.on_bpm_typed(f),
            |e, text| {
                if let Some(op) = bar::commit_bpm(&text) {
                    e.edit(op);
                } else {
                    e.refresh();
                }
            },
        );
        self.on(
            |d, f| d.on_bpm_step(f),
            |e, key| {
                e.edit(match key {
                    0 => VjOp::NudgeBpm { by: -1.0 },
                    1 => VjOp::NudgeBpm { by: 1.0 },
                    2 => VjOp::ScaleBpm { factor: 0.5 },
                    _ => VjOp::ScaleBpm { factor: 2.0 },
                });
            },
        );
        self.on(
            |d, f| d.on_nudge(f),
            |e, direction| {
                e.beat(BeatOp::Nudge {
                    direction: direction as i8,
                });
            },
        );
        self.on(
            |d, f| d.on_tapped(move || f(())),
            |e, ()| {
                let op = e.view.borrow_mut().tap();
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_resynced(move || f(())),
            |e, ()| e.beat(BeatOp::Resync),
        );
        self.on(
            |d, f| d.on_hold_toggled(move || f(())),
            |e, ()| {
                let on = !e.state.borrow().play.beats_paused;
                e.beat(BeatOp::Pause { on });
            },
        );
        self.on(
            |d, f| d.on_quantum_picked(f),
            |e, index| {
                let beats = Quantize::from_index(index);
                e.beat(BeatOp::Quantum { beats });
            },
        );
        self.on(
            |d, f| d.on_bars_typed(f),
            |e, text| match text.trim().parse::<u16>() {
                Ok(bars) => e.beat(BeatOp::Quantum {
                    beats: Quantize::bars_to_beats(bars),
                }),
                Err(_) => e.refresh(),
            },
        );
        self.on(
            |d, f| d.on_link_toggled(move || f(())),
            |e, ()| {
                let on = !e.state.borrow().document.project().vj.link;
                e.edit(VjOp::SetLink { on });
            },
        );
        self.on(
            |d, f| d.on_source_picked(f),
            |e, index| {
                if let Some(source) = bar::source_at(index)
                    && e.state.borrow().document.project().vj.clock != source
                {
                    e.edit(VjOp::SetClock { source });
                }
            },
        );
        self.on(|d, f| d.on_timecode_typed(f), |e, text| e.go_to(&text));
        self.on(
            |d, f| d.on_clock_toggled(move || f(())),
            |e, ()| e.run(Run::ClockToggle),
        );
        self.on(
            |d, f| d.on_clock_stopped(move || f(())),
            |e, ()| e.run(Run::ClockStop),
        );
        self.on(
            |d, f| d.on_input_clicked(move || f(())),
            |e, ()| e.with_shell(|shell| shell.preferences(1)),
        );
        self.on(
            |d, f| d.on_meter_clicked(move || f(())),
            |e, ()| e.with_shell(|shell| shell.preferences(2)),
        );
        self.on(
            |d, f| d.on_fx_bypass_toggled(move || f(())),
            |e, ()| {
                let bypass = !e.state.borrow().document.project().vj.composition_bypass;
                e.edit(VjOp::CompositionBypass { bypass });
            },
        );
    }

    // ---- What is shown ----

    fn say(&self, key: &str) -> String {
        self.window
            .global::<Words>()
            .invoke_label(key.into())
            .to_string()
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
        if !self.feed.changed.swap(false, Ordering::AcqRel) {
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

    /// As in the web inspector, read a video's waveform only when its transport is first shown.
    fn load_transport_wave(&self) {
        use xhape_app::timeline_view::tiles::{Peaks, TileReq, draw_transport_wave};

        if !self.inspector.borrow().transport_visible() {
            return;
        }
        let asset = {
            let mut state = self.state.borrow_mut();
            let project = state.document.project();
            let Some((_, clip)) = state
                .selection
                .clip
                .as_deref()
                .and_then(|id| project.vj.find_clip(id))
            else {
                return;
            };
            let Some(asset) = project
                .videos
                .iter()
                .find(|asset| asset.id == clip.asset)
                .cloned()
            else {
                return;
            };
            if !state.library.ready.contains(&asset.id)
                || state.library.offline.contains(&asset.id)
                || state.transport_waves.contains_key(&asset.id)
            {
                return;
            }
            state.transport_waves.insert(asset.id.clone(), None);
            asset
        };
        let id = asset.id.clone();
        self.background(
            move |app| match app.vj_transport_peaks(&asset) {
                Ok(Some(values)) => {
                    let req = TileReq::Wave {
                        asset: asset.id,
                        x0: 0,
                        x1: 512,
                        height: 44,
                        scale: 1,
                        px_per_second: 512.0f64.to_bits(),
                        start_seconds: 0.0f64.to_bits(),
                        color: [198, 243, 165],
                    };
                    let tile = draw_transport_wave(
                        &Peaks {
                            per_second: 512,
                            values,
                        },
                        &req,
                    );
                    (true, Some(tile))
                }
                Ok(None) => (false, None),
                Err(err) => {
                    log::warn!("could not draw VJ waveform for {}: {err}", asset.name);
                    (app.vj_has_audio(&asset.id), None)
                }
            },
            move |editor, (has_audio, tile)| {
                let wave = has_audio.then(|| {
                    tile.map(|tile| crate::vj::picture(tile.width, tile.height, &tile.rgba))
                        .unwrap_or_default()
                });
                editor.state.borrow_mut().transport_waves.insert(id, wave);
                editor.refresh();
            },
        );
    }

    /// The videos whose codec decodes forward only, which the inspector warns about for reverse and fast play.
    fn heavy_videos(&self, project: &xhape_project::Project) -> std::collections::HashSet<String> {
        let probes = self.app.video_probes();
        project
            .videos
            .iter()
            .filter(|video| {
                probes
                    .probed(&video.id)
                    .is_some_and(|probe| probe.forward_only())
            })
            .map(|video| video.id.clone())
            .collect()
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

    /// The rows of the menus, made again when what they read changed.
    fn refresh_menus(&self) {
        let menu_state = {
            let state = self.state.borrow();
            let project = state.document.project();
            let vj = &project.vj;
            let output = output::Menu::of(
                &state.output,
                state.record.as_ref().is_some_and(|record| record.recording),
                state.hap,
            );
            let layer = state.selected.as_ref().and_then(|id| {
                let at = vj.layers.iter().position(|layer| &layer.id == id)?;
                Some(self.layer_menu(vj, at))
            });
            VjMenuState {
                can_undo: state.document.can_undo(),
                can_redo: state.document.can_redo(),
                external: vj.clock != ClockSource::Internal,
                crossfader: state.play.crossfader,
                decks: grid::decks(vj)
                    .into_iter()
                    .map(|deck| {
                        (
                            deck.name
                                .text(|n| self.say1("vj.deck.default", &n.to_string())),
                            deck.on,
                        )
                    })
                    .collect(),
                layers: vj.layers.len(),
                clip: state.selection.clip.is_some(),
                can_paste: state.clipboard.is_some() && state.selection.target(vj).is_some(),
                templates: state.templates.iter().map(|t| t.name.clone()).collect(),
                layer,
                dock: self
                    .dock
                    .borrow()
                    .state
                    .as_ref()
                    .map(layout::menu)
                    .unwrap_or_default(),
                output,
                display_words: output
                    .display_rows()
                    .map(|n| self.say1("vj.menu.display", &n.to_string()))
                    .collect(),
                map: self.map.borrow().on(),
            }
        };
        let mut state = self.state.borrow_mut();
        if state.menu_state.as_ref() == Some(&menu_state) {
            return;
        }
        state.menus = editor::vj_menus(&menu_state);
        state.menu_state = Some(menu_state);
        let titles = editor::titles(&state.menus, &state.keys, &|key| self.say(key));
        self.window.set_menus(titles);
    }

    fn layer_menu(&self, vj: &Vj, at: usize) -> VjLayerMenu {
        let layer = &vj.layers[at];
        VjLayerMenu {
            name: layer
                .name
                .clone()
                .unwrap_or_else(|| self.say1("vj.layer.default", &(at + 1).to_string())),
            at,
            bypass: layer.bypass,
            solo: layer.solo,
            collapsed: layer.collapsed,
            color: layer.color,
            group: self.group_menu(vj, layer.group.as_deref(), None),
            side: match layer.crossfade {
                None => 0,
                Some(Side::A) => 1,
                Some(Side::B) => 2,
            },
            autopilot: match layer.autopilot {
                Autopilot::Off => 0,
                Autopilot::Next => 1,
                Autopilot::Previous => 2,
                Autopilot::Random => 3,
            },
        }
    }

    /// The Group submenu of a layer in the group `inside`, or of the group `moving` itself.
    fn group_menu(&self, vj: &Vj, inside: Option<&str>, moving: Option<&str>) -> editor::GroupMenu {
        let name = |at: usize, group: &Group| {
            group
                .name
                .clone()
                .unwrap_or_else(|| self.say1("vj.group.default", &(at + 1).to_string()))
        };
        editor::GroupMenu {
            inside: inside.is_some(),
            wraps: vj.groups.len() < MAX_GROUPS
                && moving.map_or_else(
                    || vj.group_chain(inside).count() < MAX_GROUP_DEPTH,
                    |group| group_wraps(vj, group),
                ),
            targets: vj
                .groups
                .iter()
                .enumerate()
                .map(|(at, group)| {
                    let id = group.id.as_str();
                    let fits = inside != Some(id) && moving.is_none_or(|g| group_fits(vj, g, id));
                    (self.say1("vj.group.moveTo", &name(at, group)), fits)
                })
                .collect(),
        }
    }

    /// The row `index` of the Group submenu, for the layer `layer`.
    fn layer_group_row(self: &Rc<Self>, layer: String, index: u8) {
        let op = {
            let state = self.state.borrow();
            let vj = &state.document.project().vj;
            let inside = vj
                .layers
                .iter()
                .find(|l| l.id == layer)
                .and_then(|l| l.group.clone());
            let Some(row) = group_row(vj, inside.as_deref(), index) else {
                return;
            };
            match row {
                GroupRow::New => VjOp::GroupLayers {
                    layers: vec![layer],
                },
                GroupRow::Undo(group) => VjOp::Ungroup { group },
                GroupRow::To(group) => VjOp::LayerGroup {
                    layer,
                    group,
                    to: None,
                },
            }
        };
        self.edit(op);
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
    fn edit(self: &Rc<Self>, op: VjOp) {
        if !self.accepts_project_input() {
            return;
        }
        let project = self.state.borrow().document.project().clone();
        let live = op.is_live();
        match self.app.vj_edit(Some(project), op) {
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

    /// Opens the menu of a layer header where it was right-clicked.
    fn open_layer_menu(self: &Rc<Self>, at: i32) {
        if let Some(collapsed) = self.with_group(at, |group| group.collapsed) {
            let mut state = self.state.borrow_mut();
            // Where the group is among the layers of the one it is in: they are listed bottom first.
            let (top, bottom, menu) = {
                let vj = &state.document.project().vj;
                let Some(id) = self.group_id(at) else { return };
                let parent = vj.group(&id).and_then(|group| group.parent.as_deref());
                let around: Vec<bool> = vj
                    .layers
                    .iter()
                    .filter(|layer| {
                        parent.is_none_or(|p| vj.group_within(layer.group.as_deref(), p))
                    })
                    .map(|layer| vj.group_within(layer.group.as_deref(), &id))
                    .collect();
                (
                    around.last() == Some(&true),
                    around.first() == Some(&true),
                    self.group_menu(vj, parent, Some(&id)),
                )
            };
            state.context = Context::Group(usize::try_from(at).unwrap_or(0));
            self.show_context(
                &mut state,
                editor::vj_group_rows(collapsed, top, bottom, &menu),
            );
            return;
        }
        let Some(id) = self.layer_id(at) else { return };
        let (rows, index) = {
            let state = self.state.borrow();
            let vj = &state.document.project().vj;
            let Some(index) = vj.layers.iter().position(|layer| layer.id == id) else {
                return;
            };
            let menu = self.layer_menu(vj, index);
            (editor::vj_layer_rows(&menu, vj.layers.len()), index)
        };
        // A right click picks the layer the menus act on, as selecting it does.
        let _ = index;
        let mut state = self.state.borrow_mut();
        state.selected = Some(id);
        state.menu_state = None;
        state.context = Context::Layer(usize::try_from(at).unwrap_or(0));
        self.show_context(&mut state, rows);
    }

    fn open_deck_menu(self: &Rc<Self>, at: i32) {
        let only = self.state.borrow().document.project().vj.decks.len() < 2;
        let mut state = self.state.borrow_mut();
        state.context = Context::Deck(usize::try_from(at).unwrap_or(0));
        self.show_context(&mut state, editor::vj_deck_rows(only));
    }

    fn show_context(&self, state: &mut State, rows: Vec<editor::Row>) {
        let entries = editor::entries(&rows, &state.keys, &|key| self.say(key));
        state.context_rows = vec![Menu { title: "", rows }];
        self.view.borrow().set_menu(entries);
    }

    /// A row of the menu of a layer or a deck was chosen.
    fn context_row(self: &Rc<Self>, context: Context, index: u8) {
        match context {
            Context::None => {}
            Context::Presets => self.preset_row(usize::from(index)),
            Context::Gear => self.gear_row(usize::from(index)),
            Context::Group(at) => {
                let row = i32::try_from(at).unwrap_or(0);
                let Some(group) = self.group_id(row) else {
                    return;
                };
                let collapsed = self.with_group(row, |g| g.collapsed).unwrap_or(false);
                match index {
                    0 => self.data().set_renaming_layer(row),
                    1 => self.edit(VjOp::GroupCollapse {
                        group,
                        on: !collapsed,
                    }),
                    2 | 3 => self.edit(VjOp::MoveGroup {
                        group,
                        up: index == 2,
                    }),
                    4 => self.edit(VjOp::Ungroup { group }),
                    _ => {
                        let row = {
                            let state = self.state.borrow();
                            let vj = &state.document.project().vj;
                            let parent = vj.group(&group).and_then(|g| g.parent.as_deref());
                            group_row(vj, parent, index)
                        };
                        match row {
                            Some(GroupRow::New) => self.edit(VjOp::WrapGroup { group }),
                            Some(GroupRow::To(parent)) => {
                                self.edit(VjOp::GroupInto { group, parent });
                            }
                            Some(GroupRow::Undo(_)) | None => {}
                        }
                    }
                }
            }
            Context::Column(at) => {
                let at = i32::try_from(at).unwrap_or(0);
                match index {
                    0 => self.data().set_renaming_column(at),
                    _ => {
                        if let Some(column) = self.column_id(at) {
                            self.edit(VjOp::RemoveColumn { column });
                        }
                    }
                }
            }
            Context::Slot(..) => {
                if index == 0 {
                    self.run(Run::PasteClip);
                }
            }
            Context::Clip(row, column) => {
                let Some(clip) = self.selected_clip() else {
                    return;
                };
                match index {
                    0 => self.run(Run::CutClip),
                    1 => self.run(Run::CopyClip),
                    2 => self.run(Run::PasteClip),
                    3 => self.run(Run::DuplicateClip),
                    4 => {
                        let columns = self.data().get_columns().row_count();
                        let cell = i64::from(row) * columns as i64 + i64::from(column);
                        self.data()
                            .set_renaming_cell(i32::try_from(cell).unwrap_or(-1));
                    }
                    5 => self.run(Run::ClearClip),
                    6 | 7 | 15 => self.edit(VjOp::ClipTrigger {
                        clip: clip.id,
                        trigger: match index {
                            6 => Trigger::Normal,
                            7 => Trigger::Piano,
                            _ => Trigger::Toggle,
                        },
                    }),
                    16 => {
                        let id = clip.id.clone();
                        // The preview may be drawing: its lock is not waited for here.
                        self.background(
                            move |app| app.vj_clip_place(&id),
                            move |editor, place| match place {
                                Ok(at) => editor.edit(VjOp::ClipThumbnail {
                                    clip: clip.id,
                                    at: Some(at),
                                }),
                                Err(err) => log::warn!("no thumbnail was taken: {err}"),
                            },
                        );
                    }
                    17 => self.edit(VjOp::ClipThumbnail {
                        clip: clip.id,
                        at: None,
                    }),
                    12 => self.show_in_media(&clip.id),
                    13 => self.reveal_media(&clip.id),
                    14 => self.edit(VjOp::ClipFit {
                        clip: clip.id,
                        fit: None,
                    }),
                    _ => {
                        let fit = [
                            VideoFit::Fit,
                            VideoFit::Fill,
                            VideoFit::Stretch,
                            VideoFit::None,
                        ]
                        .get(usize::from(index - 8))
                        .copied();
                        if let Some(fit) = fit {
                            self.edit(VjOp::ClipFit {
                                clip: clip.id,
                                fit: Some(fit),
                            });
                        }
                    }
                }
            }
            Context::Deck(at) => {
                let at = i32::try_from(at).unwrap_or(0);
                match index {
                    0 => self.data().set_renaming_deck(at),
                    _ => self.run(Run::RemoveDeckAt(index_of(at))),
                }
            }
            Context::Layer(at) => {
                let row = i32::try_from(at).unwrap_or(0);
                let Some(id) = self.layer_id(row) else { return };
                let layer = self.with_layer(row, |layer| (layer.collapsed, layer.autopilot));
                let Some((collapsed, _)) = layer else { return };
                let position = self
                    .state
                    .borrow()
                    .document
                    .project()
                    .vj
                    .layers
                    .iter()
                    .position(|l| l.id == id);
                match index {
                    0 => self.data().set_renaming_layer(row),
                    1 => self.edit(VjOp::LayerCollapse {
                        layer: id,
                        on: !collapsed,
                    }),
                    2 | 3 => {
                        if let Some(position) = position {
                            let to = if index == 2 {
                                position + 1
                            } else {
                                position.saturating_sub(1)
                            };
                            self.edit(VjOp::MoveLayer { layer: id, to });
                        }
                    }
                    4..=7 => self.edit(VjOp::LayerAutopilot {
                        layer: id,
                        mode: match index {
                            4 => Autopilot::Off,
                            5 => Autopilot::Next,
                            6 => Autopilot::Previous,
                            _ => Autopilot::Random,
                        },
                    }),
                    9..=17 => self.edit(VjOp::LayerColor {
                        layer: id,
                        color: usize::from(index)
                            .checked_sub(10)
                            .and_then(|at| LayerColor::ALL.get(at).copied()),
                    }),
                    8 => self.edit(VjOp::RemoveLayer { layer: id }),
                    _ => self.layer_group_row(id, index),
                }
            }
        }
    }

    // ---- Keys and menus ----

    fn key(self: &Rc<Self>, text: &str, mods: [bool; 4], repeat: bool) -> bool {
        if !self.accepts_project_input() {
            return true;
        }
        if self.window.global::<crate::AboutState>().get_visible() {
            return true;
        }
        if self.map_key(text, mods, repeat) {
            return true;
        }
        let [ctrl, alt, shift, meta] = mods;
        let Some(combo) = editor::combo_of(text, ctrl, alt, shift, meta) else {
            return false;
        };
        // A VJ show has no timeline: only the keys of the files and of the history mean something here.
        let run = {
            let state = self.state.borrow();
            state
                .keys
                .find(&combo)
                .and_then(|binding| match binding.action.as_str() {
                    "new" => Some(Run::NewVj),
                    action @ ("open" | "save" | "saveAs" | "undo" | "redo" | "setup") => {
                        Run::of_action(action)
                    }
                    "mapKeys" | "mapMidi" | "mapOsc" | "mapDmx" => Some(Run::MapMode),
                    "composition" => Some(Run::Composition),
                    "newDeck" => Some(Run::AddDeck),
                    "newColumn" => Some(Run::AddColumn),
                    "newLayer" => Some(Run::AddLayer(false)),
                    "newGroup" => Some(Run::LayerGroup(editor::GROUP_NEW)),
                    "copyClip" => Some(Run::CopyClip),
                    "cutClip" => Some(Run::CutClip),
                    "pasteClip" => Some(Run::PasteClip),
                    "clearClip" => Some(Run::ClearClip),
                    "disableOutput" => Some(Run::DisableOutput),
                    "testCard" => Some(Run::TestCard),
                    "snapshot" => Some(Run::Snapshot),
                    "output" => Some(Run::AdvancedOutput),
                    action => output::display_of_action(action)
                        .and_then(|n| u8::try_from(n).ok())
                        .map(Run::Fullscreen),
                })
        };
        // A name typed in place keeps its own copy, paste and delete.
        let data = self.data();
        let typing = [
            data.get_renaming_cell(),
            data.get_renaming_column(),
            data.get_renaming_layer(),
            data.get_renaming_deck(),
        ]
        .iter()
        .any(|at| *at >= 0);
        if typing
            && matches!(
                run,
                Some(Run::CopyClip | Run::CutClip | Run::PasteClip | Run::ClearClip)
            )
        {
            return false;
        }
        match run {
            // A key held down does its thing once: not a layer, or a blackout, on every repeat.
            Some(run) => {
                if !repeat || matches!(run, Run::Undo | Run::Redo) {
                    self.run(run);
                }
                true
            }
            None => false,
        }
    }

    fn run(self: &Rc<Self>, run: Run) {
        match run {
            Run::NewVj => self.guard(Then::New),
            Run::NewCue => self.guard(Then::NewCue),
            Run::NewFromTemplate(at) => self.guard(Then::Template(usize::from(at))),
            Run::Open => self.guard(Then::Open),
            Run::MapMode => self.map_toggle(),
            Run::MapImport => self.import_mappings(),
            Run::ControllerPreset(controller) => self.controller_preset(controller),
            Run::MapExport => self.export_mappings(),
            Run::Save => self.save(false, None),
            Run::SaveAs => self.save(true, None),
            Run::Close => self.guard(Then::Leave),
            Run::Undo => self.step_history(true),
            Run::Redo => self.step_history(false),
            Run::StopAll => self.play_answer(|app| app.vj_stop(None)),
            Run::ClockToggle => {
                if self.playing() {
                    self.send(Command::Pause);
                } else {
                    self.play();
                }
            }
            Run::ClockStop => self.stop(),
            Run::Crossfader(side) => {
                let position = f32::from(side) / 2.0;
                self.play_answer(|app| app.vj_crossfader(position));
            }
            Run::AddDeck => self.edit(VjOp::AddDeck),
            Run::AddColumn => self.edit(VjOp::AddColumn),
            Run::DeckStep(step) => self.step_deck(i64::from(step)),
            Run::GoToDeck(at) => {
                if let Some(id) = self.deck_id(i32::from(at)) {
                    self.edit(VjOp::SelectDeck { deck: id });
                }
            }
            Run::AddLayer(global) => self.edit(VjOp::AddLayer { global }),
            Run::LayerKey(key) => {
                let toggle = [Toggle::Bypass, Toggle::Solo, Toggle::Fold][usize::from(key.min(2))];
                let op = self.selected_layer(|layer| grid::toggle(layer, toggle));
                if let Some(op) = op {
                    self.edit(op);
                }
            }
            Run::LayerSide(side) => {
                let side = match side {
                    1 => Some(Side::A),
                    2 => Some(Side::B),
                    _ => None,
                };
                let op = self.selected_layer(|layer| VjOp::LayerCrossfade {
                    layer: layer.id.clone(),
                    side,
                });
                if let Some(op) = op {
                    self.edit(op);
                }
            }
            Run::LayerEject => {
                let id = self.state.borrow().selected.clone();
                if let Some(id) = id {
                    self.play_answer(|app| app.vj_stop(Some(&id)));
                }
            }
            Run::Composition => self.show_inspector(Tab::Composition, true),
            Run::LayerGroup(index) => {
                let id = self.selected_layer(|layer| layer.id.clone());
                if let Some(id) = id {
                    self.layer_group_row(id, index);
                }
            }
            Run::LayerMove(step) => {
                let op = self
                    .selected_layer(|layer| layer.id.clone())
                    .and_then(|id| {
                        let at = self
                            .state
                            .borrow()
                            .document
                            .project()
                            .vj
                            .layers
                            .iter()
                            .position(|layer| layer.id == id)?;
                        let to = usize::try_from(i64::try_from(at).ok()? + i64::from(step)).ok()?;
                        Some(VjOp::MoveLayer { layer: id, to })
                    });
                if let Some(op) = op {
                    self.edit(op);
                }
            }
            Run::RemoveLayer => {
                let id = self.state.borrow().selected.clone();
                if let Some(id) = id {
                    self.edit(VjOp::RemoveLayer { layer: id });
                }
            }
            Run::RemoveDeck => {
                let deck = self.state.borrow().document.project().vj.deck.clone();
                self.edit(VjOp::RemoveDeck { deck });
            }
            Run::RemoveDeckAt(at) => {
                if let Some(id) = self.deck_id(i32::from(at)) {
                    self.edit(VjOp::RemoveDeck { deck: id });
                }
            }
            Run::CopyClip => {
                let clip = self.selected_clip();
                self.state.borrow_mut().clipboard = clip;
                self.refresh_menus();
            }
            Run::CutClip => {
                self.run(Run::CopyClip);
                self.run(Run::ClearClip);
            }
            Run::ClearClip => {
                if let Some(clip) = self.selected_clip() {
                    self.edit(cells::remove(&clip.id));
                }
            }
            Run::PasteClip => {
                let op = {
                    let state = self.state.borrow();
                    let target = state.selection.target(&state.document.project().vj);
                    state
                        .clipboard
                        .as_ref()
                        .zip(target)
                        .map(|(clip, (layer, column))| cells::paste(clip, &layer, &column))
                };
                if let Some(op) = op {
                    self.edit(op);
                }
            }
            Run::DuplicateClip => {
                if let Some(clip) = self.selected_clip() {
                    self.edit(VjOp::DuplicateClip { clip: clip.id });
                }
            }
            Run::LaunchClip => {
                if let Some(clip) = self.selected_clip() {
                    self.play_answer(|app| app.vj_launch(&clip.id));
                }
            }
            Run::Deselect => {
                self.state.borrow_mut().selection = Selection::default();
                self.refresh();
            }
            Run::OpenGraph => self.with_shell(|shell| shell.open_graph()),
            Run::Media => self
                .window
                .global::<crate::MediaData>()
                .invoke_request("list".into(), Default::default()),
            Run::About => self.with_shell(|shell| shell.show_about()),
            Run::Preferences => self.with_shell(|shell| shell.preferences(0)),
            Run::OpenDocs => links::open("docs", ""),
            Run::ReportIssue => links::open("issues", ""),
            Run::OpenLogs => self.background(
                |app| app.diagnostics_log_dir().map_err(|err| err.to_string()),
                |_, dir| match dir {
                    Ok(dir) => {
                        if let Err(err) = open::that_detached(&dir) {
                            log::warn!("the log folder did not open: {err}");
                        }
                    }
                    Err(err) => log::warn!("the log folder is not there: {err}"),
                },
            ),
            Run::ExportDiagnostics => self.background(
                |app| {
                    let Some(path) = rfd::FileDialog::new()
                        .add_filter("Zip", &["zip"])
                        .set_file_name("xhape-diagnostics.zip")
                        .save_file()
                    else {
                        return Ok(());
                    };
                    app.diagnostics_export(&path).map_err(|err| err.to_string())
                },
                |_, done| {
                    if let Err(err) = done {
                        log::warn!("the diagnostics were not exported: {err}");
                    }
                },
            ),
            Run::ImportMedia => self.import_media(),
            Run::ImportSequence => self.import_sequence(),
            Run::OutputPresetImport
            | Run::OutputPresetExport
            | Run::DisableOutput
            | Run::TestCard
            | Run::Snapshot
            | Run::Fullscreen(_)
            | Run::Windowed(_)
            | Run::Record => self.output_menu(run),
            Run::AdvancedOutput => self.open_advanced(),
            Run::Panel(_)
            | Run::NewMonitor(_)
            | Run::Layout(_)
            | Run::LayoutDelete(_)
            | Run::LayoutSave
            | Run::LayoutReset => self.dock_menu(run),
            Run::SaveTemplate => self.save_template(),
            Run::ManageTemplates => self.manage_templates(),
            Run::Context(index) => {
                let context = self.state.borrow().context;
                self.context_row(context, index);
            }
            // The rows of the cue editor's timeline mean nothing on this screen.
            Run::New
            | Run::ImportFiles(_)
            | Run::Sheet(_)
            | Run::LtcWav
            | Run::PlayPause
            | Run::Stop
            | Run::FrameBack
            | Run::FrameForward
            | Run::SecondBack
            | Run::SecondForward
            | Run::ViewEdit
            | Run::ViewLive
            | Run::Panic
            | Run::SelectAll
            | Run::StepItem(_)
            | Run::StepTrack(_)
            | Run::Delete
            | Run::Split
            | Run::ToggleSnap
            | Run::SnapSource(_)
            | Run::Ripple(_)
            | Run::CycleRipple
            | Run::GridStep(_)
            | Run::ZoomIn
            | Run::ZoomOut
            | Run::ZoomFit
            | Run::Follow
            | Run::Rail(_)
            | Run::GoToTimeline(_) => {}
        }
    }

    /// The clip the keys of the grid act on, as the project has it now.
    fn selected_clip(&self) -> Option<Clip> {
        let state = self.state.borrow();
        let id = state.selection.clip.as_ref()?;
        let (_, clip) = state.document.project().vj.find_clip(id)?;
        Some(clip.clone())
    }

    fn drop_on_grid(
        self: &Rc<Self>,
        dragged: &library::Dragged,
        layer: &str,
        at: DropAt,
        over: Option<&str>,
    ) {
        let op = match dragged {
            library::Dragged::Clip(id) => self.state.borrow().selection.drop_clips(
                &self.view.borrow().grid,
                id,
                layer,
                at,
                over,
            ),
            library::Dragged::File(path) => {
                // The file joins the show's media where it lands.
                self.drop_library_file(path.clone(), layer, at);
                return;
            }
            _ => library::drop_op(dragged, layer, at, over),
        };
        if let Some(op) = op {
            self.edit(op);
        }
    }

    /// The row and the column of the cell the keys act on, when it is on the deck shown.
    fn selected_cell(&self) -> Option<(usize, usize)> {
        let state = self.state.borrow();
        let (layer, column) = state.selection.target(&state.document.project().vj)?;
        self.view.borrow().place(&layer, &column)
    }

    /// Launches the clip of a cell, or stops the layer of an empty one.
    fn launch_cell(self: &Rc<Self>, row: i32, column: i32) {
        let Some(target) = self.view.borrow().target(row, column) else {
            return;
        };
        let media = target
            .clip
            .as_ref()
            .and_then(|clip| clip.asset.as_deref())
            .map_or(cells::Media::Ready, |asset| {
                self.state.borrow().library.media(asset)
            });
        match cells::press(target.clip.as_ref(), media) {
            Press::Launch(clip) => {
                if !self.state.borrow().selection.contains(&clip) {
                    self.select(row, column);
                }
                self.play_answer(|app| app.vj_launch(&clip));
            }
            Press::Stop => self.play_answer(|app| app.vj_stop(Some(&target.layer))),
            Press::Select(clip) => {
                if !self.state.borrow().selection.contains(&clip) {
                    self.select(row, column);
                }
            }
        }
    }

    /// Lets go of the clip of a cell that plays while it is held.
    fn release_cell(self: &Rc<Self>, row: i32, column: i32) {
        let clip = self
            .view
            .borrow()
            .target(row, column)
            .and_then(|target| target.clip)
            .filter(|clip| clip.trigger == Trigger::Piano);
        if let Some(clip) = clip {
            self.play_answer(|app| app.vj_release(&clip.id));
        }
    }

    /// Makes the cell at `row` and `column` the one the keys act on, and its layer the one the Layer menu acts on.
    fn select(&self, row: i32, column: i32) {
        let Some(target) = self.view.borrow().target(row, column) else {
            return;
        };
        {
            let mut state = self.state.borrow_mut();
            state.selection = match &target.clip {
                Some(clip) => Selection::clip(&clip.id),
                None => Selection::slot(&target.layer, &target.column),
            };
            state.selected = Some(target.layer.clone());
        }
        self.show_inspector(Tab::Clip, false);
        self.refresh();
    }

    /// Opens the menu of the cell at `row` and `column` where it was right-clicked.
    fn open_cell_menu(&self, row: i32, column: i32) {
        let Some(target) = self.view.borrow().target(row, column) else {
            return;
        };
        let mut state = self.state.borrow_mut();
        let can_paste = state.clipboard.is_some();
        let rows = match &target.clip {
            None => {
                state.context = Context::Slot(row, column);
                editor::vj_slot_rows(can_paste)
            }
            Some(clip) => {
                state.context = Context::Clip(row, column);
                let found = state.document.project().vj.find_clip(&clip.id);
                let thumbnail = found.is_some_and(|(_, found)| found.thumbnail.is_some());
                let (trigger, fit) = found.map_or((Trigger::Normal, 0), |(_, found)| {
                    (
                        found.trigger,
                        match found.fit {
                            None => 0,
                            Some(VideoFit::Fit) => 1,
                            Some(VideoFit::Fill) => 2,
                            Some(VideoFit::Stretch) => 3,
                            Some(VideoFit::None) => 4,
                        },
                    )
                });
                let video =
                    browse::on_disk(state.document.project(), &state.library.offline, &clip.id);
                editor::vj_clip_rows(trigger, fit, can_paste, video, thumbnail)
            }
        };
        self.show_context(&mut state, rows);
    }

    // ---- The videos of the clips ----

    /// Reads, in a thread each, the videos of the show that were not yet: probing, thumbnails and the sound, as the
    /// loading bar of their clips shows.
    fn load_media(self: &Rc<Self>) {
        let todo: Vec<VideoAsset> = {
            let mut state = self.state.borrow_mut();
            let project = state.document.project();
            let offline: HashSet<String> = xhape_project::media::offline_ids(project)
                .into_iter()
                .collect();
            let videos = project.videos.clone();
            let changed = state.library.offline != offline;
            state.library.offline = offline;
            if changed {
                self.changed();
            }
            let todo: Vec<VideoAsset> = videos
                .into_iter()
                .filter(|video| {
                    !state.library.offline.contains(&video.id)
                        && !state.library.ready.contains(&video.id)
                        && !state.library.failed.contains(&video.id)
                        && !state.loading.contains(&video.id)
                })
                .collect();
            for video in &todo {
                state.loading.insert(video.id.clone());
            }
            if !todo.is_empty() {
                let data = self.data();
                data.set_total(data.get_total() + todo.len() as i32);
                data.set_remaining(state.loading.len() as i32);
            }
            todo
        };
        self.load_posters();
        for asset in todo {
            let id = asset.id.clone();
            self.background(
                move |app| {
                    app.video_probe(&asset).map_err(|err| err.to_string())?;
                    let strip = app
                        .video_thumbnails_jpeg(&asset)
                        .ok()
                        .and_then(|(meta, jpeg)| strip_of(&meta, &jpeg));
                    app.vj_prepare_sound(&asset);
                    Ok::<_, String>(strip.map(Arc::new))
                },
                move |editor, read| editor.media_read(&id, read),
            );
        }
    }

    /// Reads, in one thread, the pictures chosen for clips that were not yet; the automatic ones show meanwhile.
    fn load_posters(self: &Rc<Self>) {
        let todo: Vec<(VideoAsset, f32)> = {
            let mut state = self.state.borrow_mut();
            let project = state.document.project();
            let wanted: Vec<(VideoAsset, f32)> = project
                .vj
                .layers
                .iter()
                .flat_map(|layer| &layer.clips)
                .filter_map(|clip| Some((clip.asset.as_str(), clip.thumbnail?)))
                .filter(|(asset, at)| {
                    !state.library.offline.contains(*asset)
                        && !state
                            .library
                            .posters
                            .contains_key(&((*asset).to_owned(), at.to_bits()))
                })
                .filter_map(|(asset, at)| {
                    let video = project.videos.iter().find(|video| video.id == asset)?;
                    Some((video.clone(), at))
                })
                .collect();
            for (video, at) in &wanted {
                state
                    .library
                    .posters
                    .insert((video.id.clone(), at.to_bits()), None);
            }
            wanted
        };
        if todo.is_empty() {
            return;
        }
        self.background(
            move |app| {
                todo.into_iter()
                    .filter_map(|(video, at)| {
                        let strip = app
                            .video_poster_jpeg(&video, at)
                            .inspect_err(|err| log::warn!("a thumbnail was not read: {err}"))
                            .ok()
                            .and_then(|(meta, jpeg)| strip_of(&meta, &jpeg))?;
                        Some(((video.id, at.to_bits()), Some(Arc::new(strip))))
                    })
                    .collect::<Vec<_>>()
            },
            |editor, read| {
                editor.state.borrow_mut().library.posters.extend(read);
                editor.changed();
                editor.refresh();
            },
        );
    }

    /// A video was read, or could not be.
    fn media_read(
        self: &Rc<Self>,
        asset: &str,
        read: Result<Option<Arc<xhape_app::timeline_view::tiles::Strip>>, String>,
    ) {
        {
            let mut state = self.state.borrow_mut();
            state.loading.remove(asset);
            self.data().set_remaining(state.loading.len() as i32);
            if state.loading.is_empty() {
                self.data().set_total(0);
            }
            match read {
                Ok(strip) => {
                    if let Some(strip) = strip {
                        state.library.strips.insert(asset.to_owned(), strip);
                    }
                    state.library.ready.insert(asset.to_owned());
                }
                Err(err) => {
                    log::warn!("the video {asset} was not read: {err}");
                    state.library.failed.insert(asset.to_owned());
                }
            }
        }
        self.changed();
        self.refresh();
    }

    /// The backend says how far it is with a file.
    pub fn media_progress(&self, progress: &MediaProgress) {
        self.state.borrow_mut().library.progress.update(
            &progress.asset,
            progress.stage,
            progress.fraction,
            progress.done,
        );
        self.refresh();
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

    // ---- The clock ----

    fn playing(&self) -> bool {
        self.state
            .borrow()
            .position
            .is_some_and(|position| position.state == TransportState::Playing)
    }

    fn external(&self) -> bool {
        self.state.borrow().document.project().vj.clock != ClockSource::Internal
    }

    fn send(self: &Rc<Self>, command: Command) {
        if self.external() || self.state.borrow().info.is_none() {
            return;
        }
        self.background(
            move |app| app.send_transport(command).map_err(|err| err.to_string()),
            |editor, sent| {
                if let Err(err) = sent {
                    log::warn!("the transport did not answer: {err}");
                    editor.transport_failed(&err);
                }
            },
        );
    }

    pub(crate) fn remote_play(self: &Rc<Self>) {
        if self.accepts_project_input() {
            self.play();
        }
    }

    fn play(self: &Rc<Self>) {
        if self.external() {
            return;
        }
        if self.state.borrow().info.is_some() {
            return self.send(Command::Play);
        }
        // The devices may be back: try to open the output again, then play.
        let project = self.state.borrow().document.project().clone();
        let feed = Arc::clone(&self.feed);
        self.background(
            move |app| {
                let info = open_output(app, &project, &feed)?;
                app.send_transport(Command::Play)
                    .map_err(|err| err.to_string())?;
                Ok::<_, String>(info)
            },
            |editor, opened| {
                match opened {
                    Ok(info) => editor.state.borrow_mut().info = Some(info),
                    Err(err) => {
                        log::warn!("the output did not open: {err}");
                        editor.transport_failed(&err);
                    }
                }
                editor.refresh();
            },
        );
    }

    fn stop(self: &Rc<Self>) {
        if self.external() {
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            if state.info.is_none() {
                state.position = None;
                state.parked = None;
            }
        }
        self.send(Command::Stop);
        self.refresh();
    }

    /// Moves the clock to a typed timecode, when it parses.
    fn go_to(self: &Rc<Self>, text: &str) {
        let rate = self.rate();
        let Some(frame) = self.app.parse_timecode(text, rate) else {
            return self.refresh();
        };
        if self.state.borrow().info.is_some() {
            self.send(Command::Seek(frame));
        } else {
            self.state.borrow_mut().parked = Some(frame);
            self.refresh();
        }
    }

    fn rate(&self) -> FrameRate {
        self.state
            .borrow()
            .document
            .project()
            .timelines
            .first()
            .map_or(FrameRate::Fps25, |t| t.timecode.frame_rate)
    }

    /// Listens to the input of the clock while the source is LTC or MTC, and to none otherwise.
    fn sync_clock_input(&self) {
        let source = self.state.borrow().document.project().vj.clock;
        if self.state.borrow().watching == Some(source) {
            return;
        }
        self.state.borrow_mut().watching = Some(source);
        self.state.borrow_mut().incoming = None;
        *self
            .feed
            .incoming
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        let kind = match source {
            ClockSource::Internal => {
                self.app.watches().stop(TIMECODE_WATCH);
                return;
            }
            ClockSource::Ltc => Source::Ltc,
            ClockSource::Mtc => Source::Mtc,
        };
        let feed = Arc::clone(&self.feed);
        self.app
            .timecode_in_watch(kind, TIMECODE_WATCH, move |status| {
                feed.put(&feed.incoming, status)
            });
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

    /// Reads the keys and the size of the clips, then opens the output.
    pub(crate) fn start(self: &Rc<Self>) {
        self.opened();
        let project = self.state.borrow().document.project().clone();
        let feed = Arc::clone(&self.feed);
        self.background(
            move |app| {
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
                let opened = open_output(app, &project, &feed);
                (keys, layout, templates, presets, opened)
            },
            |editor, (keys, layout, templates, presets, opened)| {
                editor.presets.borrow_mut().list = presets;
                editor.library.borrow_mut().changed();
                {
                    let mut state = editor.state.borrow_mut();
                    state.keys = keys;
                    state.templates = templates;
                    state.menu_state = None;
                    match opened {
                        Ok(info) => state.info = Some(info),
                        // The screen works with no output: the clock is parked and seeking only moves it.
                        Err(err) => log::warn!("the output did not open: {err}"),
                    }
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

    // ---- The document ----

    fn step_history(self: &Rc<Self>, undo: bool) {
        self.step_document(|document| {
            if undo {
                document.undo();
            } else {
                document.redo();
            }
        });
    }

    fn step_document(self: &Rc<Self>, step: impl FnOnce(&mut Document)) {
        let project = {
            let mut state = self.state.borrow_mut();
            step(&mut state.document);
            state.document.project().clone()
        };
        self.after_edit();
        // The backend keeps the project the window shows.
        self.background(
            move |app| app.project_sync(project).map_err(|err| err.to_string()),
            |editor, synced| match synced {
                Ok(active) => editor.state.borrow_mut().document.set_active(active),
                Err(err) => log::warn!("the project was not synced: {err}"),
            },
        );
    }

    /// Settles the unsaved changes before `then`: asks when there are some.
    fn guard(self: &Rc<Self>, then: Then) {
        if self
            .shell
            .upgrade()
            .is_some_and(|shell| shell.changing_project())
        {
            return;
        }
        if self.state.borrow().document.is_dirty() {
            self.state.borrow_mut().then = Some(then);
            self.window.set_asking_unsaved(true);
        } else {
            self.perform(then);
        }
    }

    fn save_and_then(self: &Rc<Self>) {
        let then = self.state.borrow_mut().then.take();
        self.save(false, then);
    }

    fn discard_and_then(self: &Rc<Self>) {
        let then = self.state.borrow_mut().then.take();
        if let Some(then) = then {
            self.perform(then);
        }
    }

    fn perform(self: &Rc<Self>, then: Then) {
        let project = Arc::clone(&self.project_work);
        let untitled = self.say("project.untitled");
        self.with_shell(|shell| match then {
            Then::Leave => shell.leave_editor(project),
            Then::New => shell.replace_editor(project, move |app, expected| {
                let state = app
                    .project_new_at(
                        untitled,
                        FrameRate::Fps25,
                        Some(ProjectMode::Vj),
                        Some(expected),
                    )
                    .map_err(|err| err.to_string())?;
                Ok(Some(Document::load(state.project, None, state.active)))
            }),
            Then::NewCue => shell.replace_editor(project, move |app, expected| {
                let state = app
                    .project_new_at(
                        untitled,
                        FrameRate::Fps25,
                        Some(ProjectMode::Timeline),
                        Some(expected),
                    )
                    .map_err(|err| err.to_string())?;
                Ok(Some(Document::load(state.project, None, state.active)))
            }),
            Then::Template(at) => {
                let id = self
                    .state
                    .borrow()
                    .templates
                    .get(at)
                    .map(|template| template.id.clone());
                if let Some(id) = id {
                    shell.replace_editor(project, move |app, expected| {
                        let state = app
                            .vj_template_new_at(&id, &untitled, Some(expected))
                            .map_err(|err| err.to_string())?;
                        Ok(Some(Document::load(state.project, None, state.active)))
                    });
                }
            }
            Then::Open => shell.replace_editor(project, |app, expected| {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("Xhape", &["xhape"])
                    .pick_file()
                else {
                    return Ok(None);
                };
                let state = app
                    .project_open_at(path.clone(), Some(expected))
                    .map_err(|err| err.to_string())?;
                Ok(Some(Document::load(
                    state.project,
                    Some(path),
                    state.active,
                )))
            }),
        });
    }

    /// Stops the recording, which adds its file to the media of the show.
    fn stop_recording(self: &Rc<Self>) {
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| app.vj_record_stop(project).map_err(|err| err.to_string()),
            |editor, stopped| {
                editor.state.borrow_mut().stopping_record = false;
                match stopped {
                    Ok(saved) => {
                        let name = std::path::Path::new(&saved.path).file_name().map_or_else(
                            || saved.path.clone(),
                            |n| n.to_string_lossy().into_owned(),
                        );
                        editor
                            .state
                            .borrow_mut()
                            .document
                            .apply(saved.state.project, saved.state.active);
                        editor.after_edit();
                        editor
                            .data()
                            .set_message(editor.say1("status.recordSaved", &name).into());
                    }
                    Err(err) => {
                        log::warn!("the recording did not stop cleanly: {err}");
                        editor.data().set_message(editor.told(&err).into());
                    }
                }
            },
        );
    }

    /// A recording that went wrong on its own is stopped, which saves what was written.
    fn stop_failed_recording(self: &Rc<Self>) {
        let failed = {
            let mut state = self.state.borrow_mut();
            let failed = !state.stopping_record
                && state
                    .record
                    .as_ref()
                    .is_some_and(|record| record.recording && record.error.is_some());
            state.stopping_record |= failed;
            failed
        };
        if failed {
            self.stop_recording();
        }
    }

    /// Saves the show, asking where when it never was saved or `as_new`; `then` goes on afterwards.
    fn save(self: &Rc<Self>, as_new: bool, then: Option<Then>) {
        if self.state.borrow().document.path().is_none() {
            self.state.borrow_mut().then = then;
            self.window.set_asking_name(true);
            return;
        }
        self.write_save(as_new, then);
    }

    /// The name of a project that was never saved is answered: it is set, and the file is asked for.
    fn name_saved(self: &Rc<Self>, name: &str) {
        let then = self.state.borrow_mut().then.take();
        if name.trim() != self.state.borrow().document.project().name {
            let project = self.state.borrow().document.project().clone();
            match self.app.project_rename(project, name) {
                Ok(state) => self.media_changed(state),
                Err(err) => return log::warn!("the name was refused: {err}"),
            }
        }
        self.write_save(false, then);
    }

    fn write_save(self: &Rc<Self>, as_new: bool, then: Option<Then>) {
        let (project, path) = {
            let state = self.state.borrow();
            (
                state.document.project().clone(),
                state.document.path().cloned().filter(|_| !as_new),
            )
        };
        self.background(
            move |app| {
                let path: PathBuf = path
                    .or_else(|| {
                        rfd::FileDialog::new()
                            .add_filter("Xhape", &["xhape"])
                            .set_file_name(format!("{}.xhape", project.name))
                            .save_file()
                    })
                    // No path is a dialog that was cancelled: the show stays as it is.
                    .ok_or_else(|| "the save was cancelled".to_string())?;
                let path = if path.extension().is_some() {
                    path
                } else {
                    path.with_extension("xhape")
                };
                let saved = app
                    .project_save(project.clone(), path.clone())
                    .map_err(|err| err.to_string())?;
                Ok::<_, String>((path, project, saved))
            },
            move |editor, saved| match saved {
                Ok((path, snapshot, saved)) => {
                    editor.state.borrow_mut().document.mark_saved(
                        path,
                        SaveResult {
                            meta: Some(saved.meta.clone()),
                            links: Some(SavedLinks {
                                assets: saved.assets.clone(),
                                videos: saved.videos.clone(),
                            }),
                            graphs: Some(saved.vj.graphs.clone()),
                            snapshot: Some(snapshot),
                        },
                    );
                    editor.refresh();
                    if let Some(then) = then {
                        editor.guard(then);
                    }
                }
                Err(err) => log::warn!("the show stays open: {err}"),
            },
        );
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
