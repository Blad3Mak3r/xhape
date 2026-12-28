//! The window of a cue show: the document it edits (`xhape_app::history::Document`, for undo and the unsaved
//! mark), the transport and what the faceplate shows of it. Slint draws and reports; every decision is here or
//! in `xhape_app`.
//!
//! The position of the transport arrives from a lane thread about 30 times a second. The sink only stores the
//! latest one; a timer of the UI thread, at 60 Hz, draws it when it changed.

mod export;
mod items;
mod keys;
mod outputs;
mod rail_menus;
mod saving;
mod show_run;
mod takes;
mod transport;
mod wiring;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};
use xhape_app::App;
use xhape_app::history::{Document, SaveResult, SavedLinks};
use xhape_app::show::{Action as ShowAction, ShowState};
use xhape_app::show_view::{Call, EntryPatch, Visit, view_lock_reason};
use xhape_app::transport::OutputSinks;
use xhape_core::FrameRate;
use xhape_engine::cues::LiveState;
use xhape_engine::output::{OutputInfo, Position};
use xhape_engine::transport::{Command, TransportState};
use xhape_project::{OutputConfig, Project, ProjectMode};

use crate::advanced::{self, Host};
use crate::editor::{self, Keys, LampInput, Menu, MenuState, Presence, Presences, Run};
use crate::live::{LiveView, Say};
use crate::shell::{ProjectWork, Shell, on_editor};
use crate::show_screen::ShowView;
use crate::timeline::{Mods, TimelineView, Used, media_of};
use crate::{EditorWindow, Words, links};
use xhape_app::timeline_view::context;
use xhape_app::timeline_view::edit::{self, Request};
use xhape_app::timeline_view::inspector::Slide;
use xhape_app::timeline_view::inspector::{Converting, Job, Live, Outcome, Takes};
use xhape_app::timeline_view::rails::{self, Action};

/// How often the UI thread looks for a new position.
const FRAME: Duration = Duration::from_millis(16);

/// What the editor does once the unsaved changes are settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    Leave,
    New,
    Open,
}

/// The stream the prepared show is watched on: the window is the only one listening on it.
const OUTPUT_WATCH: u32 = 0x4355_0006;
const SHOW_WATCH: u32 = 0x5348_4f57;

/// The newest position of the transport, left by the lane thread for the UI thread.
#[derive(Default)]
struct Feed {
    position: Mutex<Option<Position>>,
    changed: AtomicBool,
    /// The newest peak of each track (linear, by track id).
    levels: Mutex<HashMap<String, f32>>,
    levels_changed: AtomicBool,
    /// The newest state of the show, for the Live screen.
    live: Mutex<Option<LiveState>>,
    live_changed: AtomicBool,
    /// The newest state of the prepared show (`Some(None)`: none is prepared), from its watch.
    show: Mutex<Option<Option<ShowState>>>,
    show_changed: AtomicBool,
    /// Cleared with the window, so that the lane drops its sink.
    gone: AtomicBool,
}

struct State {
    document: Document,
    live: bool,
    keys: Keys,
    show_locked: bool,
    output: OutputConfig,
    presence: Presences,
    info: Option<OutputInfo>,
    position: Option<Position>,
    /// Where the playhead rests when no output runs; `None` is the start of the timeline.
    parked: Option<u64>,
    menus: Vec<Menu>,
    /// The Snap and Ripple option popups of the toolbar.
    popups: Vec<Menu>,
    /// The menu of the rail that was right-clicked, and what each of its rows does.
    rail_menu: Vec<Menu>,
    rail_actions: Vec<Action>,
    /// The timeline that is about to be removed, while the confirmation is asked.
    removing: Option<String>,
    menu_state: Option<MenuState>,
    then: Option<Then>,
}

pub struct CueEditor {
    advanced: RefCell<Option<Rc<advanced::AdvancedOutput<Self>>>>,
    video_menu: Cell<xhape_app::vj_view::output::Menu>,
    app: Arc<App>,
    shell: Weak<Shell>,
    project_work: Arc<ProjectWork>,
    window: EditorWindow,
    state: RefCell<State>,
    feed: Arc<Feed>,
    timer: Timer,
    #[cfg(target_os = "linux")]
    wayland: RefCell<Option<crate::wayland_drop::Receiver>>,
    timeline: RefCell<TimelineView>,
    /// The playhead slide of the follow is not done: another frame is due.
    sliding: Cell<bool>,
    bar_playing: Cell<bool>,
    /// A slow edit (it reads audio) is in flight: another waits until it answers.
    editing: Cell<bool>,
    /// A slider or a colour of the panel is held: its edits are one step of undo, made when it is let go.
    holding: Cell<bool>,
    began: Instant,
    last_levels: Cell<Instant>,
    /// The long work the SELECTION panel started, which it shows while it runs.
    jobs: RefCell<Jobs>,
    /// The Live screen: the cues, the state of the show and the search.
    live: RefCell<LiveView>,
    /// The prepared show, its setlists and the report of the check.
    show: RefCell<ShowView>,
    /// The project the check was made of, to say when the results are old, and the answer to wait for.
    checked: RefCell<Option<Project>>,
    check_ticket: Cell<u32>,
    media_ticket: Cell<u32>,
    /// The entry of the prepared show whose cues the Live screen has.
    shown_entry: RefCell<String>,
    /// The answer to the last request for the cues; an older one is dropped.
    live_ticket: Cell<u32>,
    /// The openings of the output: the number of the newest, and the lock that has them one after another.
    openings: Arc<(AtomicU32, Mutex<()>)>,
    /// The frame the state was last asked for, when no output reports it.
    live_asked: Cell<Option<u64>>,
}

/// What the work of the panel is doing now.
#[derive(Default)]
struct Jobs {
    takes: Option<Takes>,
    generating: Option<String>,
    detecting: Option<String>,
    converting: Option<Converting>,
    /// Whether this build of FFmpeg writes HAP, asked once.
    hap: Option<bool>,
}

/// How a document is found or made for the editor: the one the session already holds (a recovery copy), else
/// the file at `path`, else a new show of `mode` (or from the VJ template).
pub fn load_document(
    app: &App,
    path: Option<PathBuf>,
    mode: ProjectMode,
    template: Option<&str>,
    untitled: &str,
) -> Result<Document, String> {
    open_document(app, path, mode, template, untitled, false).map_err(|failure| failure.message)
}

/// Why a document did not open, and whether opening it with the values this version cannot read reset to their
/// defaults would work.
#[derive(Debug)]
pub struct OpenFailure {
    pub message: String,
    pub resettable: bool,
    /// The file that did not open.
    pub path: Option<PathBuf>,
}

impl From<String> for OpenFailure {
    fn from(message: String) -> Self {
        Self {
            message,
            resettable: false,
            path: None,
        }
    }
}

/// As [`load_document`]; with `repair`, the values of the file that cannot be read fall back to their defaults.
pub fn open_document(
    app: &App,
    path: Option<PathBuf>,
    mode: ProjectMode,
    template: Option<&str>,
    untitled: &str,
    repair: bool,
) -> Result<Document, OpenFailure> {
    if let Some(found) = app.project_document().map_err(|err| err.to_string())? {
        return Ok(Document::restore(
            found.project,
            found.path,
            found.baseline,
            found.active,
        ));
    }
    let state = match (&path, template) {
        (Some(path), _) if repair => app.project_open_repaired(path.clone()),
        (Some(path), _) => app.project_open(path.clone()),
        (None, Some(id)) => app.vj_template_new(id, untitled),
        (None, None) => app.project_new(untitled.to_owned(), FrameRate::Fps25, Some(mode)),
    }
    .map_err(|err| OpenFailure {
        path: path.clone(),
        resettable: matches!(
            err,
            xhape_project::ProjectError::Value {
                resettable: true,
                ..
            }
        ),
        message: err.to_string(),
    })?;
    Ok(Document::load(state.project, path, state.active))
}

/// Opens the output of the document for the transport, parked at the start of its timeline. The sinks of the
/// lanes that nothing draws yet (levels, the live state, the routing) drop what they get.
fn open_output(
    app: &App,
    project: &Project,
    active: &str,
    live: bool,
    feed: &Arc<Feed>,
    setlist: Option<String>,
) -> Result<OutputInfo, String> {
    let sink = Arc::clone(feed);
    let levels = Arc::clone(feed);
    let show = Arc::clone(feed);
    let sinks = OutputSinks {
        position: Arc::new(move |position| {
            *sink.position.lock().unwrap_or_else(PoisonError::into_inner) = Some(position);
            sink.changed.store(true, Ordering::Release);
            !sink.gone.load(Ordering::Acquire)
        }),
        levels: Arc::new(move |peaks| {
            let mut held = levels.levels.lock().unwrap_or_else(PoisonError::into_inner);
            held.clear();
            held.extend(peaks.into_iter().map(|t| (t.id, t.peak)));
            levels.levels_changed.store(true, Ordering::Release);
            !levels.gone.load(Ordering::Acquire)
        }),
        live: Arc::new(move |state| {
            *show.live.lock().unwrap_or_else(PoisonError::into_inner) = Some(state);
            show.live_changed.store(true, Ordering::Release);
            !show.gone.load(Ordering::Acquire)
        }),
        ..OutputSinks::silent()
    };
    // Edit auditions on the preview device, Live plays through the outputs of the show and goes on to the next
    // timeline when one ends.
    // A prepared setlist runs on the outputs of the show and moves through its entries itself.
    let prepared = setlist.is_some();
    let info = app
        .output_start(project.clone(), live && !prepared, !live, setlist, sinks)
        .map_err(|err| err.to_string())?;
    if prepared {
        return Ok(info);
    }
    let start = project.timeline(active).map_or(0, |t| t.timecode.start);
    app.send_transport(Command::Seek(start))
        .map_err(|err| err.to_string())?;
    Ok(info)
}

/// The output the project's active timeline plays on, and whether each device it names is connected.
fn look_at_devices(app: &App, project: &Project, active: &str) -> (OutputConfig, Presences) {
    let output = app
        .preferences_get()
        .ok()
        .zip(project.timeline(active).or(project.timelines.first()))
        .map(|(prefs, timeline)| prefs.resolve_project(project, timeline, false))
        .unwrap_or_default();
    let driver = output.driver.as_deref();
    let audio = |name: &str| {
        // An empty name is the system's default output: there is nothing to look for.
        if name.is_empty() || app.devices_find_audio(name, driver).is_some() {
            Presence::Found
        } else {
            Presence::Missing
        }
    };
    let hint = output
        .audio
        .as_ref()
        .map(|a| a.device_name.as_str())
        .or_else(|| output.ltc.first().map(|l| l.device_name.as_str()));
    let presence = Presences {
        audio: hint.map_or(Presence::Unset, audio),
        ltc: Presence::worst(
            &output
                .ltc
                .iter()
                .map(|ltc| audio(&ltc.device_name))
                .collect::<Vec<_>>(),
        ),
        mtc: Presence::worst(
            &output
                .mtc
                .iter()
                .filter(|mtc| !mtc.port_name.is_empty())
                .map(|mtc| {
                    if app
                        .devices_find_midi(&mtc.port_name, mtc.port_index)
                        .is_some()
                    {
                        Presence::Found
                    } else {
                        Presence::Missing
                    }
                })
                .collect::<Vec<_>>(),
        ),
    };
    (output, presence)
}

impl Host for CueEditor {
    fn output_error(&self, message: String) {
        self.tell_error(&message);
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
        self.accepts_project_input() && !self.editing.get() && !self.state.borrow().show_locked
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
            self.edited(Ok(state));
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
            self.reload_timeline();
            self.after_edit_state();
        }
        Ok(())
    }
}

impl CueEditor {
    fn media_changed(self: &Rc<Self>, state: xhape_project::ProjectState) {
        self.edited(Ok(state));
        self.load_media();
    }
    pub(crate) fn update_keys(&self, keys: Keys) {
        self.state.borrow_mut().menu_state = None;
        self.state.borrow_mut().keys = keys;
        self.refresh();
    }
    /// Opens the window on `document`; the devices and the keys are read where they block nothing.
    pub fn open(shell: &Rc<Shell>, app: Arc<App>, document: Document) -> Result<Rc<Self>, String> {
        let window = EditorWindow::new().map_err(|err| err.to_string())?;
        crate::apply_widgets!(window);
        let editor = Rc::new(Self {
            advanced: RefCell::default(),
            video_menu: Cell::default(),
            app,
            shell: Rc::downgrade(shell),
            project_work: Arc::default(),
            window,
            state: RefCell::new(State {
                document,
                live: false,
                keys: Keys::default(),
                show_locked: false,
                output: OutputConfig::default(),
                presence: Presences::default(),
                info: None,
                position: None,
                parked: None,
                menus: Vec::new(),
                popups: Vec::new(),
                rail_menu: Vec::new(),
                removing: None,
                rail_actions: Vec::new(),
                menu_state: None,
                then: None,
            }),
            feed: Arc::default(),
            timer: Timer::default(),
            #[cfg(target_os = "linux")]
            wayland: RefCell::default(),
            timeline: RefCell::default(),
            sliding: Cell::new(false),
            bar_playing: Cell::new(false),
            editing: Cell::new(false),
            holding: Cell::new(false),
            began: Instant::now(),
            last_levels: Cell::new(Instant::now()),
            jobs: RefCell::default(),
            live: RefCell::default(),
            show: RefCell::default(),
            checked: RefCell::default(),
            check_ticket: Cell::new(0),
            media_ticket: Cell::new(0),
            shown_entry: RefCell::default(),
            live_ticket: Cell::new(0),
            openings: Arc::default(),
            live_asked: Cell::new(None),
        });
        editor.timeline.borrow().attach(&editor.window);
        editor.live.borrow().attach(&editor.window);
        editor.show.borrow().attach(&editor.window);
        editor.wire();
        editor.reload_timeline();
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

    /// The window that is shown.
    pub fn window(&self) -> &EditorWindow {
        &self.window
    }

    /// Runs a method of the editor from a callback of its window.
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

    fn can_import(&self) -> bool {
        self.accepts_project_input()
            && !self.window.get_asking_unsaved()
            && !self.window.global::<crate::AboutState>().get_visible()
            && !self.playing()
            && !self.state.borrow().live
            && !self.state.borrow().show_locked
    }

    fn drop_position(&self, position: (f32, f32)) -> Option<(f64, f64)> {
        if !self.can_import() {
            return None;
        }
        let w = &self.window;
        timeline_point(
            position,
            (w.get_drop_x(), w.get_drop_y()),
            (w.get_drop_w(), w.get_drop_h()),
        )
    }

    fn wire_drop(self: &Rc<Self>) {
        use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
        let weak = Rc::downgrade(self);
        #[cfg(target_os = "linux")]
        crate::wayland_drop::attach(self, &self.window, |editor, receiver| {
            editor.wayland.replace(Some(receiver));
        });
        let batch = Timer::default();
        let pending = Rc::new(RefCell::new(Vec::new()));
        self.window
            .window()
            .on_winit_window_event(move |window, event| {
                let Some(editor) = weak.upgrade() else {
                    return EventResult::Propagate;
                };
                let w = &editor.window;
                match event {
                    WindowEvent::HoveredFile(path) if editor.can_import() => {
                        w.set_drop_active(matches!(
                            xhape_project::media_kind(path),
                            Some(xhape_project::MediaKind::Audio | xhape_project::MediaKind::Video)
                        ));
                    }
                    WindowEvent::HoveredFileCancelled => w.set_drop_active(false),
                    WindowEvent::DroppedFile(path) => {
                        w.set_drop_active(false);
                        let Some((x, y)) =
                            crate::windowing::cursor(window).and_then(|p| editor.drop_position(p))
                        else {
                            return EventResult::Propagate;
                        };
                        let (track, at) = editor.timeline.borrow().drop_spot(x, y);
                        pending.borrow_mut().push(path.clone());
                        let paths = pending.clone();
                        let weak = weak.clone();
                        batch.start(
                            TimerMode::SingleShot,
                            Duration::from_millis(65),
                            move || {
                                let files = paths.take();
                                if let Some(editor) = weak.upgrade() {
                                    editor.import_files(files, track.clone(), at);
                                }
                            },
                        );
                    }
                    _ => {}
                }
                EventResult::Propagate
            });
    }

    fn import_files(self: &Rc<Self>, files: Vec<PathBuf>, track: Option<String>, at: u64) {
        if !self.can_import() || files.is_empty() {
            return;
        }
        let count = files.len() as i32;
        let data = self.window.global::<crate::TimelineData>();
        data.set_importing(data.get_importing() + count);
        let project = self.state.borrow().document.project().clone();
        let before = project.clone();
        self.background(
            move |app| app.project_drop_timeline(project, &files, track.as_deref(), at),
            move |editor, result| {
                let data = editor.window.global::<crate::TimelineData>();
                data.set_importing(data.get_importing() - count);
                if editor.state.borrow().document.project() != &before {
                    editor.tell("prefs.importChanged");
                    return;
                }
                match result {
                    Ok(done) if done.state.project != before => editor.media_changed(done.state),
                    Ok(_) => editor.tell("dialog.error.title"),
                    Err(err) => editor.tell_error(&err.to_string()),
                }
            },
        );
    }

    /// Says something on the status line, by key.
    fn tell(&self, key: &str) {
        let text = self.say(key);
        self.window
            .global::<crate::TimelineData>()
            .set_message(text.into());
    }

    /// The selection or the editing switches changed: the panel and the menus follow.
    /// Takes the keys back from the field that has them, which applies what was typed in it. To be called before the
    /// selection changes: the field is about the item selected, and goes away with it.
    fn leave_field(&self) {
        self.window.invoke_focus_keys();
        // The field applies its text when it sees that the focus left, which it would otherwise do after the change.
        slint::platform::update_timers_and_animations();
    }

    fn after_edit_state(&self) {
        self.sync_panel();
        self.refresh();
    }

    fn add_timeline(self: &Rc<Self>) {
        if self.playing() {
            self.tell("timeline.lockedPlaying");
            return;
        }
        let project = self.state.borrow().document.project().clone();
        let label = self.say("timeline.default");
        let answer = self.app.timeline_add(project, &label);
        self.edited(answer.map_err(|err| err.to_string()));
    }

    fn select_timeline(self: &Rc<Self>, index: i32) {
        if self.playing() || self.show.borrow().prepared() {
            return;
        }
        let (project, id) = {
            let state = self.state.borrow();
            let project = state.document.project();
            let id = usize::try_from(index)
                .ok()
                .and_then(|i| project.timelines.get(i))
                .map(|t| t.id.clone());
            (project.clone(), id)
        };
        let Some(id) = id else { return };
        if id == self.state.borrow().document.active() {
            return;
        }
        let answer = self.app.timeline_select(project, &id);
        self.edited(answer.map_err(|err| err.to_string()));
    }

    /// The ruler counts bars or time from now on. The show keeps it, but it is no step of undo.
    fn set_ruler(&self, bars: bool) {
        let project = self.state.borrow().document.project().clone();
        match self.app.timeline_set_ruler(project, bars) {
            Ok(state) => {
                self.state
                    .borrow_mut()
                    .document
                    .apply_live(state.project, state.active);
                self.timeline
                    .borrow_mut()
                    .set_ruler_bars(&self.window, bars);
            }
            Err(err) => self.tell_error(&err.to_string()),
        }
        self.reload_bar();
        self.refresh();
    }

    /// Moves the playhead to a frame counted from the start of the timeline.
    fn seek_to_offset(self: &Rc<Self>, offset: u64) {
        let frame = Self::rate_and_start(&self.state.borrow()).1 + offset;
        self.seek_to_frame(frame);
    }

    /// Moves the playhead to a timecode frame.
    fn seek_to_frame(self: &Rc<Self>, frame: u64) {
        if self.state.borrow().info.is_some() {
            self.send(Command::Seek(frame));
        } else {
            self.state.borrow_mut().parked = Some(frame);
            self.refresh();
        }
    }

    /// Builds the lanes again from the document, with the media known so far.
    fn reload_timeline(&self) {
        self.advanced_changed();
        let (project, active) = {
            let state = self.state.borrow();
            (
                state.document.project().clone(),
                state.document.active().to_owned(),
            )
        };
        let orders = project.timelines.iter().any(|timeline| {
            timeline
                .tracks
                .iter()
                .any(|track| matches!(track.kind, xhape_project::TrackKind::Operator { .. }))
        });
        let mut timeline = self.timeline.borrow_mut();
        if orders {
            timeline.set_voice(self.app.operator_views(project.clone()).unwrap_or_default());
        }
        timeline.load(&self.window, &project, &active, &|key| self.say(key));
        drop(timeline);
        self.reload_bar();
        self.reload_live();
        self.read_setlists();
    }

    /// Asks for the cues of the active timeline off the UI thread (they come from decoded audio), while Live shows.
    fn reload_live(&self) {
        if !self.state.borrow().live {
            return;
        }
        let ticket = self.live_ticket.get().wrapping_add(1);
        self.live_ticket.set(ticket);
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| {
                (
                    app.live_cues(&project).map_err(|err| err.to_string()),
                    app.live_marks(&project).unwrap_or_default(),
                    app.live_voices(&project),
                )
            },
            move |editor, (cues, marks, voices)| {
                if editor.live_ticket.get() != ticket {
                    return;
                }
                editor.with_say(|say| {
                    editor
                        .live
                        .borrow_mut()
                        .set_voices(&editor.window, voices, say);
                });
                let cues = cues.unwrap_or_else(|err| {
                    log::warn!("the cues were not read: {err}");
                    Vec::new()
                });
                editor.with_say(|say| {
                    let mut live = editor.live.borrow_mut();
                    live.set_marks(&editor.window, marks, say);
                    live.set_cues(&editor.window, cues, say);
                });
                editor.live_asked.set(None);
            },
        );
    }

    /// Runs `job` with the words of the window.
    fn with_say<R>(&self, job: impl FnOnce(&Say) -> R) -> R {
        let plain = |key: &str| self.say(key);
        let with = |key: &str, value: &str| self.say1(key, value);
        job(&Say {
            plain: &plain,
            with: &with,
        })
    }

    fn reload_bar(&self) {
        let state = self.state.borrow();
        let playing = state
            .position
            .is_some_and(|position| position.state == TransportState::Playing);
        self.timeline.borrow().bar(
            &self.window,
            state.document.project(),
            state.document.active(),
            playing,
            &|key| self.say(key),
        );
    }

    /// Reads the audio and the video of the show (peaks, thumbnails) off the UI thread, then draws them.
    fn load_media(self: &Rc<Self>) {
        let project = self.state.borrow().document.project().clone();
        let ticket = self.media_ticket.get().wrapping_add(1);
        self.media_ticket.set(ticket);
        self.window
            .global::<crate::TimelineData>()
            .set_preparing(!project.assets.is_empty() || !project.videos.is_empty());
        self.background(
            move |app| {
                let media = media_of(app, &project);
                // The tempo of the songs that have none: derived from the audio, not an edit.
                let tempos: Vec<(String, f64)> = project
                    .assets
                    .iter()
                    .filter(|asset| asset.bpm.is_none())
                    .filter_map(|asset| {
                        let bpm = app.audio_detect_bpm(asset).ok().flatten()?;
                        Some((asset.id.clone(), (bpm * 100.0).round() / 100.0))
                    })
                    .collect();
                (media, tempos)
            },
            move |editor, (media, tempos)| {
                if editor.media_ticket.get() != ticket {
                    return;
                }
                editor
                    .window
                    .global::<crate::TimelineData>()
                    .set_preparing(false);
                {
                    let mut state = editor.state.borrow_mut();
                    for (id, bpm) in tempos {
                        state.document.derived_bpm(&id, bpm);
                    }
                }
                editor.timeline.borrow_mut().set_media(media);
                editor.reload_timeline();
                editor
                    .window
                    .global::<crate::TimelineData>()
                    .set_message(editor.say("status.analysed").into());
            },
        );
    }

    fn accepts_project_input(&self) -> bool {
        if self.window.global::<crate::MediaData>().get_visible()
            || self.window.global::<crate::LtcExport>().get_visible()
        {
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
            .name("xhape-editor-work".into())
            .spawn(move || {
                if let Some(answer) = project.run(|| work(&app)) {
                    on_editor(move |editor| {
                        if Arc::ptr_eq(&project, &editor.project_work) && project.active() {
                            done(editor, answer);
                        }
                    });
                }
            });
        if let Err(err) = spawned {
            log::error!("no thread for the work of the editor: {err}");
        }
    }

    fn say(&self, key: &str) -> String {
        self.window
            .global::<Words>()
            .invoke_label(key.into())
            .to_string()
    }

    /// A message with as many values as it has placeholders.
    fn say_with(&self, key: &str, values: &[&str]) -> String {
        match values {
            [] => self.say(key),
            [one] => self.say1(key, one),
            [one, two, ..] => self
                .window
                .global::<Words>()
                .invoke_label2(key.into(), (*one).into(), (*two).into())
                .to_string(),
        }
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

    // ---- Start ----

    /// Reads the keys and the devices, then opens the output.
    pub(crate) fn start(self: &Rc<Self>) {
        let (project, active) = {
            let state = self.state.borrow();
            (
                state.document.project().clone(),
                state.document.active().to_owned(),
            )
        };
        let (live, feed) = (self.state.borrow().live, Arc::clone(&self.feed));
        self.load_media();
        let watched = Arc::clone(&self.feed);
        self.app.video_output_watch(OUTPUT_WATCH, move |status| {
            on_editor(move |editor| {
                editor
                    .video_menu
                    .set(xhape_app::vj_view::output::Menu::of(&status, false, None));
                editor.state.borrow_mut().menu_state = None;
                editor.refresh();
            });
            true
        });
        self.app.show_watch(SHOW_WATCH, move |state| {
            *watched.show.lock().unwrap_or_else(PoisonError::into_inner) = Some(state);
            watched.show_changed.store(true, Ordering::Release);
            !watched.gone.load(Ordering::Acquire)
        });
        self.background(
            move |app| {
                let keys = app
                    .preferences_get()
                    .map(|prefs| Keys::new(&prefs.keymap))
                    .unwrap_or_default();
                let (output, presence) = look_at_devices(app, &project, &active);
                let locked = app.show_lock_get();
                let opened = open_output(app, &project, &active, live, &feed, None);
                (keys, output, presence, locked, opened)
            },
            |editor, (keys, output, presence, locked, opened)| {
                {
                    let mut state = editor.state.borrow_mut();
                    state.keys = keys;
                    state.menu_state = None;
                    state.output = output;
                    state.presence = presence;
                    state.show_locked = locked;
                    match opened {
                        Ok(info) => state.info = Some(info),
                        // The editor works with no output: the playhead is parked and seeking only moves it.
                        Err(err) => log::warn!("the output did not open: {err}"),
                    }
                }
                editor.refresh();
            },
        );
    }

    /// Opens the output again for the document, after the view or the document changed.
    pub(crate) fn reopen_output(self: &Rc<Self>) {
        let (project, active, live) = {
            let mut state = self.state.borrow_mut();
            state.info = None;
            state.position = None;
            state.parked = None;
            (
                state.document.project().clone(),
                state.document.active().to_owned(),
                state.live,
            )
        };
        *self
            .feed
            .position
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        // The state of the show belongs to the output that closed.
        *self
            .feed
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self.live.borrow_mut().clear_state();
        self.live_asked.set(None);
        self.with_shell(|shell| shell.timeline_changed());
        let feed = Arc::clone(&self.feed);
        self.open_newest(
            move |app| {
                let (output, presence) = look_at_devices(app, &project, &active);
                (
                    output,
                    presence,
                    open_output(app, &project, &active, live, &feed, None),
                )
            },
            |editor, (output, presence, opened)| {
                let moved = {
                    let mut state = editor.state.borrow_mut();
                    state.output = output;
                    state.presence = presence;
                    match opened {
                        Ok(info) => {
                            state.info = Some(info);
                            // The playhead was moved while the output opened.
                            state.parked.take()
                        }
                        Err(err) => {
                            log::warn!("the output did not open: {err}");
                            None
                        }
                    }
                };
                if let Some(frame) = moved {
                    editor.send(Command::Seek(frame));
                }
                editor.refresh();
            },
        );
    }

    /// Runs `open`, which opens the output, once the opening under way ends; not at all when a newer one was asked
    /// for meanwhile, so the output is always the one of the document as it is now.
    fn open_newest<T: Send + 'static>(
        &self,
        open: impl FnOnce(&App) -> T + Send + 'static,
        done: impl FnOnce(&Rc<Self>, T) + Send + 'static,
    ) {
        let openings = Arc::clone(&self.openings);
        let turn = openings.0.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.background(
            move |app| {
                let (newest, gate) = &*openings;
                let _one = gate.lock().unwrap_or_else(PoisonError::into_inner);
                (newest.load(Ordering::Acquire) == turn).then(|| open(app))
            },
            |editor, opened| {
                if let Some(opened) = opened {
                    done(editor, opened);
                }
            },
        );
    }

    /// Opens the output again when the show counts another clock than `before`: another timeline is the active one,
    /// or its timecode changed. The output that is open goes on playing the old one.
    fn follow_clock(self: &Rc<Self>, before: &(String, xhape_project::TimecodeSettings)) {
        let changed = self.state.borrow().document.clock() != *before;
        if changed {
            self.reopen_output();
        }
    }

    // ---- What is shown ----

    /// The latest position, when there is one the window has not drawn.
    fn tick(&self) {
        #[cfg(target_os = "linux")]
        {
            let update = self
                .wayland
                .borrow_mut()
                .as_mut()
                .map(crate::wayland_drop::Receiver::poll);
            if let Some((pointer, batches)) = update {
                self.window
                    .set_drop_active(pointer.and_then(|p| self.drop_position(p)).is_some());
                for (import, paths) in batches {
                    import(paths);
                }
            }
        }
        if self.feed.levels_changed.swap(false, Ordering::AcqRel) {
            let peaks = self
                .feed
                .levels
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            let now = Instant::now();
            let dt = now
                .duration_since(self.last_levels.replace(now))
                .as_secs_f32()
                * 1000.0;
            self.timeline
                .borrow_mut()
                .levels(&self.window, &peaks, dt.min(200.0));
        }
        self.tick_show();
        self.tick_live();
        if !self.feed.changed.swap(false, Ordering::AcqRel) && !self.sliding.get() {
            return;
        }
        let position = *self
            .feed
            .position
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let stopped = position.is_none_or(|p| p.state == TransportState::Stopped);
        let was_stopped = self
            .state
            .borrow()
            .position
            .is_none_or(|p| p.state == TransportState::Stopped);
        self.state.borrow_mut().position = position;
        if stopped != was_stopped {
            self.sync_voice_panel();
        }
        self.refresh();
    }

    /// The state of the show, once per frame at most: the output reports it, or else it is asked for the parked playhead.
    fn tick_live(&self) {
        if !self.state.borrow().live {
            return;
        }
        if self.feed.live_changed.swap(false, Ordering::AcqRel) {
            let state = self
                .feed
                .live
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(state) = state {
                self.with_say(|say| self.live.borrow_mut().set_state(&self.window, state, say));
            }
        }
        let (project, frame) = {
            let state = self.state.borrow();
            if state.info.is_some() || !self.live.borrow().has_cues() {
                return;
            }
            (state.document.project().clone(), Self::frame_of(&state))
        };
        if self.live_asked.replace(Some(frame)) == Some(frame) {
            return;
        }
        self.background(
            move |app| app.live_state(&project, frame).ok(),
            |editor, state| {
                if let Some(state) = state {
                    editor.with_say(|say| {
                        editor
                            .live
                            .borrow_mut()
                            .set_state(&editor.window, state, say)
                    });
                }
            },
        );
    }

    /// Where the playhead is: the output's, else where it was parked.
    fn frame_of(state: &State) -> u64 {
        let (_, start) = Self::rate_and_start(state);
        state
            .position
            .map(|position| position.frame)
            .or(state.parked)
            .unwrap_or(start)
    }

    fn rate_and_start(state: &State) -> (FrameRate, u64) {
        let timeline = state.document.active_timeline();
        (timeline.timecode.frame_rate, timeline.timecode.start)
    }

    /// Puts what the document, the transport and the devices say into the window.
    fn refresh(&self) {
        let menu_state = {
            let state = self.state.borrow();
            let w = &self.window;
            let (rate, start) = Self::rate_and_start(&state);
            let mode = state
                .position
                .map_or(TransportState::Stopped, |position| position.state);
            let frame = Self::frame_of(&state);
            let playing = mode == TransportState::Playing;
            w.set_show_name(state.document.project().name.as_str().into());
            w.set_dirty(state.document.is_dirty());
            w.set_live(state.live);
            let prepared = self.show.borrow().prepared();
            let reason = view_lock_reason(state.show_locked, prepared, playing);
            w.set_view_locked(reason.is_some());
            let lost = state
                .position
                .is_some_and(|position| position.operator_lost);
            self.with_say(|say| self.live.borrow_mut().set_route_lost(w, lost, say));
            self.with_say(|say| {
                self.live.borrow().set_flags(
                    w,
                    playing,
                    state.show_locked,
                    !state.document.project().setlists.is_empty(),
                    say,
                );
            });
            w.set_view_locked_reason(reason.map(|key| self.say(key)).unwrap_or_default().into());
            let sliding = self.timeline.borrow_mut().playhead(
                w,
                frame.saturating_sub(start),
                playing,
                self.began.elapsed().as_secs_f64() * 1000.0,
            );
            self.sliding.set(sliding);
            editor::set_faceplate(
                w,
                &editor::Readout {
                    frame,
                    start,
                    rate,
                    mode,
                },
                &LampInput {
                    output: &state.output,
                    presence: state.presence,
                    info: state.info.as_ref(),
                    position: state.position.as_ref(),
                },
                &|key| self.say(key),
                &|key, value| self.say1(key, value),
            );
            let active = state.document.active();
            let view = self.timeline.borrow();
            let edit = editor::EditMenu {
                has_selection: !view.selection().is_empty(),
                can_paste: self.app.timeline_pasteable().items,
                snap: view.snap_on(),
                sources: {
                    let s = view.sources();
                    [s.grid, s.items, s.playhead, s.markers]
                },
                ripple: match view.ripple() {
                    xhape_project::Ripple::Off => 0,
                    xhape_project::Ripple::Track => 1,
                    xhape_project::Ripple::All => 2,
                },
                step: view.grid_step(),
                follow: view.follow(),
            };
            let track = view.selected_lane().map(|at| {
                let lanes = &view.lanes().lanes;
                let lane = &lanes[at];
                editor::TrackMenu {
                    name: lane.name.clone(),
                    muted: lane.muted,
                    locked: lane.locked,
                    first: at == 0,
                    last: at + 1 == lanes.len(),
                }
            });
            drop(view);
            MenuState {
                edit,
                can_undo: state.document.can_undo(),
                can_redo: state.document.can_redo(),
                playing,
                live: state.live,
                show_locked: state.show_locked,
                prepared,
                timelines: state
                    .document
                    .project()
                    .timelines
                    .iter()
                    .map(|t| (t.name.clone(), t.id == active))
                    .collect(),
                track,
                inspector: w.global::<crate::TimelineData>().get_inspector_open(),
            }
        };
        // The tabs lock while the show plays.
        if self.bar_playing.replace(menu_state.playing) != menu_state.playing {
            self.reload_bar();
        }
        self.refresh_menus(menu_state);
    }

    /// The menus are rebuilt only when what their rows read changed: a menu that is open stays as it is.
    fn refresh_menus(&self, menu_state: MenuState) {
        let mut state = self.state.borrow_mut();
        if state.menu_state.as_ref() == Some(&menu_state) {
            return;
        }
        state.menus = editor::menus(&menu_state);
        let output = self.video_menu.get();
        let words = output
            .display_rows()
            .map(|n| self.say1("vj.menu.display", &n.to_string()))
            .collect::<Vec<_>>();
        let before_help = state.menus.len() - 1;
        state
            .menus
            .insert(before_help, editor::cue_output(&output, &words));
        let edit = menu_state.edit;
        state.menu_state = Some(menu_state);
        let titles = editor::titles(&state.menus, &state.keys, &|key| self.say(key));
        self.window.set_menus(titles);
        // The popups of the toolbar's Snap and Ripple options list the same rows.
        state.popups = vec![
            editor::Menu {
                title: "snap.options",
                rows: editor::snap_rows(&edit),
            },
            editor::Menu {
                title: "ripple.options",
                rows: editor::ripple_rows(&edit),
            },
        ];
        let say = |key: &str| self.say(key);
        let data = self.window.global::<crate::TimelineData>();
        data.set_snap_menu(editor::entries(&state.popups[0].rows, &state.keys, &say));
        data.set_ripple_menu(editor::entries(&state.popups[1].rows, &state.keys, &say));
    }

    fn set_view(self: &Rc<Self>, live: bool) {
        {
            let mut state = self.state.borrow_mut();
            let playing = state
                .position
                .is_some_and(|position| position.state == TransportState::Playing);
            if state.live == live
                || view_lock_reason(state.show_locked, self.show.borrow().prepared(), playing)
                    .is_some()
            {
                return;
            }
            state.live = live;
        }
        self.refresh();
        // The two views may play through other devices.
        self.reopen_output();
        self.reload_live();
    }
}

// Both backends supply logical window coordinates. Timeline::drop_spot applies scrolling.
fn timeline_point(
    (x, y): (f32, f32),
    (left, top): (f32, f32),
    (width, height): (f32, f32),
) -> Option<(f64, f64)> {
    let (x, y) = (x - left, y - top);
    ((0.0..width).contains(&x) && (0.0..height).contains(&y)).then_some((x.into(), y.into()))
}

#[cfg(target_os = "linux")]
impl crate::wayland_drop::Target for CueEditor {
    fn accepts(&self, position: (f32, f32)) -> bool {
        self.drop_position(position).is_some()
    }

    fn prepare(self: Rc<Self>, position: (f32, f32)) -> Option<crate::wayland_drop::Import> {
        let (x, y) = self.drop_position(position)?;
        let (track, at) = self.timeline.borrow().drop_spot(x, y);
        let weak = Rc::downgrade(&self);
        Some(Box::new(move |paths| {
            if let Some(editor) = weak.upgrade() {
                editor.import_files(paths, track, at);
            }
        }))
    }
}

impl Drop for CueEditor {
    fn drop(&mut self) {
        if !self.timer.running() {
            return;
        }
        self.feed.gone.store(true, Ordering::Release);
        self.close_advanced();
        self.app.watches().stop(takes::WATCH);
        self.app.watches().stop(OUTPUT_WATCH);
        self.app.show_unwatch(SHOW_WATCH);
    }
}

#[cfg(test)]
mod tests {
    use super::timeline_point;

    #[test]
    fn file_drops_are_relative_to_the_visible_timeline() {
        let local = |x, y| timeline_point((x, y), (140., 72.), (640., 240.));
        assert_eq!(local(140., 72.), Some((0., 0.)));
        assert_eq!(local(203.5, 95.), Some((63.5, 23.)));
        assert_eq!(local(139., 95.), None);
        assert_eq!(local(150., 71.), None);
        assert_eq!(local(780., 95.), None);
        assert_eq!(local(203., 312.), None);
    }
}
