//! The window of a cue show: the document it edits (`xhape_app::history::Document`, for undo and the unsaved
//! mark), the transport and what the faceplate shows of it. Slint draws and reports; every decision is here or
//! in `xhape_app`.
//!
//! The position of the transport arrives from a lane thread about 30 times a second. The sink only stores the
//! latest one; a timer of the UI thread, at 60 Hz, draws it when it changed.

mod outputs;
mod takes;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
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
        self.window
            .global::<crate::TimelineData>()
            .set_message(message.into());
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

    fn wire(self: &Rc<Self>) {
        self.wire_drop();
        let weak = Rc::downgrade(self);
        self.window.on_lamp_clicked(move |i| {
            if let Some(e) = weak.upgrade() {
                e.with_shell(|s| s.preferences(if i == 0 { 0 } else { 1 }));
            }
        });
        crate::media::wire!(self);
        let weak = Rc::downgrade(self);
        self.window.global::<crate::LtcExport>().on_save(move || {
            if let Some(editor) = weak.upgrade() {
                editor.export_ltc();
            }
        });
        let w = &self.window;
        w.on_about(self.forward(|e| e.run(Run::About)));
        w.on_close_editor(self.forward(|e| e.guard(Then::Leave)));
        w.on_play(self.forward(|e| e.play()));
        w.on_pause(self.forward(|e| e.pause()));
        w.on_stop(self.forward(|e| e.stop()));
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
        w.on_open_graph(self.forward(|e| e.with_shell(|s| s.open_graph())));
        w.on_open_advanced_output(self.forward(|e| e.open_advanced()));
        self.wire_live();
        self.wire_show();
        let weak = Rc::downgrade(self);
        w.on_view_picked(move |live| {
            if let Some(e) = weak.upgrade() {
                e.set_view(live);
            }
        });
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
        w.on_key(move |text, ctrl, alt, shift, meta| {
            weak.upgrade()
                .is_some_and(|e| e.key(&text, ctrl, alt, shift, meta))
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
        self.wire_timeline();
        self.wire_edit();
        // Its tools belong to the editor: they go with it.
        let weak = Rc::downgrade(self);
        w.window().on_close_requested(move || {
            if let Some(editor) = weak.upgrade() {
                editor.guard(Then::Leave);
            }
            CloseRequestResponse::KeepWindowShown
        });
    }

    fn wire_timeline(self: &Rc<Self>) {
        use crate::TimelineData;
        let data = self.window.global::<TimelineData>();
        let weak = Rc::downgrade(self);
        let on = move |job: fn(&mut TimelineView, &EditorWindow)| {
            let weak = weak.clone();
            move || {
                if let Some(e) = weak.upgrade() {
                    job(&mut e.timeline.borrow_mut(), &e.window);
                }
            }
        };
        data.on_zoom_in(on(TimelineView::zoom_in));
        data.on_zoom_out(on(TimelineView::zoom_out));
        data.on_zoom_fit(on(TimelineView::fit));
        let weak = Rc::downgrade(self);
        data.on_follow_toggled(move || {
            if let Some(e) = weak.upgrade() {
                let mut view = e.timeline.borrow_mut();
                let on = !view.follow();
                view.set_follow(&e.window, on);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_ruler_picked(move |mode| {
            if let Some(e) = weak.upgrade() {
                e.timeline.borrow_mut().set_ruler_bars(&e.window, mode == 1);
                e.reload_bar();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_view_changed(move || {
            if let Some(e) = weak.upgrade() {
                let data = e.window.global::<TimelineData>();
                let (w, h) = (f64::from(data.get_view_w()), f64::from(data.get_view_h()));
                e.timeline.borrow_mut().resize(&e.window, w, h);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_wheel(move |dx, dy, ctrl, shift, pointer| {
            if let Some(e) = weak.upgrade() {
                e.timeline.borrow_mut().wheel(
                    &e.window,
                    (f64::from(dx), f64::from(dy)),
                    ctrl,
                    shift,
                    f64::from(pointer),
                );
            }
        });
        let weak = Rc::downgrade(self);
        data.on_scrolled_to(move |x, y| {
            if let Some(e) = weak.upgrade() {
                e.timeline
                    .borrow_mut()
                    .scrolled_by_hand(&e.window, f64::from(x), f64::from(y));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_seek_at(move |x, alt| {
            if let Some(e) = weak.upgrade() {
                let frame = e.timeline.borrow().snapped_frame_at(f64::from(x), alt);
                e.seek_to_offset(frame);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_hover_at(move |x, alt| {
            if let Some(e) = weak.upgrade() {
                let frame = e
                    .timeline
                    .borrow_mut()
                    .hover_snapped(&e.window, f64::from(x), alt);
                let (rate, start) = Self::rate_and_start(&e.state.borrow());
                e.window
                    .global::<TimelineData>()
                    .set_cursor(editor::readout(start + frame, rate).into());
            }
        });
    }

    /// The editing controls of the timeline: the pointer over the lanes, the toolbar and the track headers.
    fn wire_edit(self: &Rc<Self>) {
        use crate::TimelineData;
        let data = self.window.global::<TimelineData>();
        let weak = Rc::downgrade(self);
        data.on_lane_pressed(move |x, y, shift, ctrl, alt| {
            if let Some(e) = weak.upgrade() {
                if e.state.borrow().show_locked {
                    return;
                }
                let mods = Mods { shift, ctrl, alt };
                e.timeline
                    .borrow_mut()
                    .press(&e.window, f64::from(x), f64::from(y), mods);
                e.after_edit_state();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_lane_moved(move |x, y, alt| {
            if let Some(e) = weak.upgrade() {
                let (x, y) = (f64::from(x), f64::from(y));
                let scroll = e.timeline.borrow().scroll().0;
                let frame = e.timeline.borrow_mut().hover(&e.window, x + scroll);
                let (rate, start) = Self::rate_and_start(&e.state.borrow());
                e.window
                    .global::<TimelineData>()
                    .set_cursor(editor::readout(start + frame, rate).into());
                e.timeline.borrow_mut().pointer(&e.window, x, y, alt);
                if e.timeline.borrow().dragging() {
                    e.sync_panel();
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_lane_released(move || {
            if let Some(e) = weak.upgrade() {
                let request = e.timeline.borrow_mut().release(&e.window);
                if let Some(request) = request {
                    e.edit(request);
                }
                e.after_edit_state();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_lane_double_clicked(move |x, y| {
            if let Some(e) = weak.upgrade() {
                let (x, y) = (f64::from(x), f64::from(y));
                let label = e.timeline.borrow().clip_label_at(x, y);
                if let Some(id) = label {
                    e.timeline.borrow_mut().rename_clip(&e.window, &id);
                    return;
                }
                // On a selected clip a double click adds a point of its envelope; on a point it removes it.
                let envelope = e.timeline.borrow().envelope_request(x, y);
                if let Some(request) = envelope {
                    e.edit(request);
                    return;
                }
                // A double click on the empty part of a lane adds what the lane holds, as React does.
                let spot = e.timeline.borrow().add_spot(x, y);
                if let Some((kind, track, at)) = spot
                    && let Some(action) = context::add_action(kind, &track, at)
                    && let Some(request) =
                        action.request(e.timeline.borrow().timeline_id(), &|key| e.say(key))
                {
                    e.edit(request);
                }
            }
        });
        self.wire_rails();
        self.wire_context();
        let weak = Rc::downgrade(self);
        data.on_snap_toggled(move || {
            if let Some(e) = weak.upgrade() {
                e.run(Run::ToggleSnap);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_options_chosen(move |popup, row| {
            if let Some(e) = weak.upgrade() {
                let run = editor::run_of(&e.state.borrow().popups, popup, row, -1);
                if let Some(run) = run {
                    e.run(run);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_ripple_cycled(move || {
            if let Some(e) = weak.upgrade() {
                e.run(Run::CycleRipple);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_click_toggled(move || {
            if let Some(e) = weak.upgrade() {
                let state = e.state.borrow();
                let project = state.document.project();
                let click = project
                    .timeline(state.document.active())
                    .is_some_and(|t| t.tempo.click);
                let has_output = project.output.metronome.is_some();
                drop(state);
                if has_output {
                    e.edit(Request::Tempo {
                        bpm: None,
                        beats_per_bar: None,
                        click: Some(!click),
                    });
                } else {
                    e.tell("tempo.click.setup");
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_bpm_committed(move |text| {
            if let Some(e) = weak.upgrade() {
                match edit::parse_bpm(text.as_str()) {
                    Some(bpm) => e.edit(Request::Tempo {
                        bpm: Some(bpm),
                        beats_per_bar: None,
                        click: None,
                    }),
                    None => {
                        e.window.global::<TimelineData>().set_bpm_invalid(true);
                        e.tell("tempo.bpm.invalid");
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_beats_picked(move |i| {
            if let Some(e) = weak.upgrade() {
                e.edit(Request::Tempo {
                    bpm: None,
                    beats_per_bar: u8::try_from(i + 1).ok(),
                    click: None,
                });
            }
        });
        let weak = Rc::downgrade(self);
        data.on_unit_picked(move |i| {
            if let Some(e) = weak.upgrade()
                && let Some(&unit) = usize::try_from(i)
                    .ok()
                    .and_then(|i| edit::BEAT_UNITS.get(i))
            {
                let timeline = e.state.borrow().document.active().to_owned();
                e.edit(Request::BeatUnit { timeline, unit });
            }
        });
        let weak = Rc::downgrade(self);
        data.on_tempo_change_added(move || {
            if let Some(e) = weak.upgrade() {
                let timeline = e.state.borrow().document.active().to_owned();
                let at = e.timeline.borrow().playhead_frame().max(0.0) as u64;
                e.edit(Request::TempoChange { timeline, at });
            }
        });
        let weak = Rc::downgrade(self);
        data.on_mute_toggled(move |i| {
            if let Some(e) = weak.upgrade() {
                let track = usize::try_from(i)
                    .ok()
                    .and_then(|i| e.timeline.borrow().track_id(i).map(str::to_owned));
                if let Some(track) = track {
                    e.edit(Request::ToggleMute { track });
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_gain_previewed(move |i, position| {
            if let Some(e) = weak.upgrade() {
                e.preview_gain(i, position);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_gain_cancelled(move |_| {
            if let Some(e) = weak.upgrade() {
                e.reload_timeline();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_gain_committed(move |i, position| {
            if let Some(e) = weak.upgrade() {
                let track = usize::try_from(i)
                    .ok()
                    .and_then(|i| e.timeline.borrow().track_id(i).map(str::to_owned));
                if let Some(track) = track {
                    let db = xhape_app::timeline_view::meter::fader_to_db(position);
                    e.edit(Request::TrackGain { track, db });
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_timeline_added(move || {
            if let Some(e) = weak.upgrade() {
                e.add_timeline();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_timelines_requested(move || {
            if let Some(e) = weak.upgrade() {
                e.show_timelines();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_picked(move |i| {
            if let Some(e) = weak.upgrade() {
                e.select_timeline(i);
            }
        });
    }

    /// The Live screen: going to a cue, the search, the lock and the panic.
    fn wire_live(self: &Rc<Self>) {
        use crate::LiveData;
        let data = self.window.global::<LiveData>();
        let weak = Rc::downgrade(self);
        data.on_go(move |index| {
            if let Some(e) = weak.upgrade() {
                let frame = e.live.borrow().frame_of(index);
                if let Some(frame) = frame {
                    e.seek_to_frame(frame);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_go_hit(move |index| {
            if let Some(e) = weak.upgrade() {
                let frame = e.with_say(|say| e.live.borrow_mut().go_hit(&e.window, index, say));
                if let Some(frame) = frame {
                    e.seek_to_frame(frame);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_point_hit(move |index| {
            if let Some(e) = weak.upgrade() {
                e.with_say(|say| e.live.borrow_mut().point_hit(&e.window, index, say));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_search_edited(move |text| {
            if let Some(e) = weak.upgrade() {
                e.with_say(|say| e.live.borrow_mut().typed(&e.window, &text, say));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_search_key(move |key| {
            let Some(e) = weak.upgrade() else {
                return false;
            };
            let (taken, frame) =
                e.with_say(|say| e.live.borrow_mut().search_key(&e.window, key, say));
            if let Some(frame) = frame {
                e.seek_to_frame(frame);
            }
            taken
        });
        let weak = Rc::downgrade(self);
        data.on_lock(move |locked| {
            if let Some(e) = weak.upgrade() {
                e.set_show_lock(locked);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_panic(move || {
            if let Some(e) = weak.upgrade() {
                e.panic();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_show_edit(move || {
            if let Some(e) = weak.upgrade() {
                e.set_view(false);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_key(move |text, ctrl, alt, shift, meta| {
            weak.upgrade()
                .is_some_and(|e| e.key(&text, ctrl, alt, shift, meta))
        });
        let weak = self.window.as_weak();
        data.on_refocus(move || {
            if let Some(window) = weak.upgrade() {
                window.invoke_focus_keys();
            }
        });
    }

    /// The prepared show, the setlists dialog and the check of the show.
    fn wire_show(self: &Rc<Self>) {
        use crate::ShowData;
        let data = self.window.global::<ShowData>();
        let weak = Rc::downgrade(self);
        data.on_start(move || {
            if let Some(e) = weak.upgrade() {
                e.start_show();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_pick_setlist(move |index| {
            if let Some(e) = weak.upgrade() {
                e.show.borrow_mut().pick_setlist(index);
                e.read_setlists();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_go_pressed(move || {
            if let Some(e) = weak.upgrade() {
                e.show_action(ShowAction::Go);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_cancel_devamp_pressed(move || {
            if let Some(e) = weak.upgrade() {
                e.show_action(ShowAction::CancelDevamp);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_prepare(move |index| {
            if let Some(e) = weak.upgrade() {
                let id = e.show.borrow().order_id(index);
                if let Some(entry_id) = id {
                    e.show_action(ShowAction::Prepare { entry_id });
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_leave(move || {
            if let Some(e) = weak.upgrade() {
                e.leave_show();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_manage(move || {
            if let Some(e) = weak.upgrade() {
                e.read_setlists();
                e.window.global::<ShowData>().set_managing(true);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_check(move || {
            if let Some(e) = weak.upgrade() {
                e.window.global::<ShowData>().set_checking(true);
                e.run_check();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_run_check(move || {
            if let Some(e) = weak.upgrade() {
                e.run_check();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_visit(move |index| {
            if let Some(e) = weak.upgrade() {
                e.visit_issue(index);
            }
        });
        let weak = Rc::downgrade(self);
        let close = move || {
            if let Some(e) = weak.upgrade() {
                let data = e.window.global::<ShowData>();
                data.set_managing(false);
                data.set_checking(false);
                e.check_ticket.set(e.check_ticket.get().wrapping_add(1));
                e.window.invoke_focus_keys();
            }
        };
        data.on_dialog_closed(close.clone());
        data.on_open_live(close);
        let weak = Rc::downgrade(self);
        data.on_list_picked(move |index| {
            if let Some(e) = weak.upgrade() {
                e.show.borrow_mut().pick_setlist(index);
                e.read_setlists();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_entry_picked(move |index| {
            if let Some(e) = weak.upgrade() {
                e.show.borrow_mut().pick_entry(index);
                e.read_setlists();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_timeline_picked(move |index| {
            if let Some(e) = weak.upgrade() {
                e.show.borrow_mut().pick_timeline(index);
                e.read_setlists();
            }
        });
        macro_rules! call {
            ($on:ident, |$e:ident $(, $arg:ident)*| $call:expr) => {{
                let weak = Rc::downgrade(self);
                data.$on(move |$($arg),*| {
                    if let Some($e) = weak.upgrade() {
                        $e.setlist_call($call);
                    }
                });
            }};
        }
        call!(on_new_list, |e| Call::NewList(e.say("show.default")));
        call!(on_rename_list, |e, text| Call::RenameList(text.to_string()));
        call!(on_remove_list, |e| Call::RemoveList);
        call!(on_name_edited, |e, text| Call::Patch(EntryPatch::Name(
            text.to_string()
        )));
        call!(on_notes_edited, |e, text| Call::Patch(EntryPatch::Notes(
            text.to_string()
        )));
        call!(on_omitted_edited, |e, omitted| Call::Patch(
            EntryPatch::Omitted(omitted)
        ));
        call!(on_transition_picked, |e, kind| Call::Patch(
            EntryPatch::Transition(kind)
        ));
        call!(on_delay_edited, |e, text| Call::Patch(EntryPatch::Delay(
            text.to_string()
        )));
        call!(on_move_entry, |e, direction| Call::Move(direction));
        call!(on_remove_entry, |e| Call::RemoveEntry);
        call!(on_add_entry, |e| Call::AddEntry(String::new()));
    }

    /// Writes the setlists of the project into the screen.
    fn read_setlists(&self) {
        let project = self.state.borrow().document.project().clone();
        self.with_say(|say| self.show.borrow_mut().read(&self.window, &project, say));
        let stale = self
            .checked
            .borrow()
            .as_ref()
            .is_some_and(|checked| *checked != project);
        self.window
            .global::<crate::ShowData>()
            .set_check_stale(stale);
    }

    /// Does what the operator asked of the prepared show: the backend sends it to the output.
    fn show_action(self: &Rc<Self>, action: ShowAction) {
        if let Err(err) = self.app.show_action(action) {
            self.tell_error(&err.to_string());
        }
    }

    /// Says an error on the status line; the codes of the show are words of the window.
    fn tell_error(&self, error: &str) {
        let text = if error.starts_with("show.error.") {
            self.say(error)
        } else {
            error.to_owned()
        };
        log::warn!("the show did not do it: {text}");
        self.window
            .global::<crate::TimelineData>()
            .set_message(text.into());
    }

    /// Prepares the setlist that is chosen: the output opens on it, and the show watch answers with its state.
    fn start_show(self: &Rc<Self>) {
        let (project, active, playing, locked) = {
            let state = self.state.borrow();
            let playing = state
                .position
                .is_some_and(|position| position.state == TransportState::Playing);
            (
                state.document.project().clone(),
                state.document.active().to_owned(),
                playing,
                state.show_locked,
            )
        };
        let id = self.show.borrow().setlist().to_owned();
        if id.is_empty() || playing || locked {
            return;
        }
        let data = self.window.global::<crate::ShowData>();
        data.set_preparing(true);
        let feed = Arc::clone(&self.feed);
        self.background(
            move |app| open_output(app, &project, &active, true, &feed, Some(id)),
            |editor, opened| {
                editor
                    .window
                    .global::<crate::ShowData>()
                    .set_preparing(false);
                match opened {
                    Ok(info) => {
                        let mut state = editor.state.borrow_mut();
                        state.info = Some(info);
                        state.live = true;
                        drop(state);
                        editor.refresh();
                    }
                    Err(err) => {
                        editor.tell_error(&err);
                        // The output that was there is closed: the transport opens it again.
                        editor.reopen_output();
                    }
                }
            },
        );
    }

    /// Leaves the prepared show: the output opens again for the timeline.
    fn leave_show(self: &Rc<Self>) {
        self.with_say(|say| self.show.borrow_mut().draw(&self.window, None, say));
        self.shown_entry.borrow_mut().clear();
        self.refresh();
        self.reopen_output();
        self.reload_live();
    }

    /// The state of the prepared show, when its watch left one the window has not drawn.
    fn tick_show(&self) {
        if !self.feed.show_changed.swap(false, Ordering::AcqRel) {
            return;
        }
        let Some(state) = self
            .feed
            .show
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        let was = self.show.borrow().prepared();
        self.with_say(|say| {
            self.show
                .borrow_mut()
                .draw(&self.window, state.as_ref(), say)
        });
        let Some(state) = state else {
            if was {
                self.shown_entry.borrow_mut().clear();
                self.refresh();
            }
            return;
        };
        if !was {
            self.state.borrow_mut().live = true;
        }
        // The timeline of the entry is the active one, and the Live screen has its cues.
        let changed = *self.shown_entry.borrow() != state.entry_id;
        if changed {
            *self.shown_entry.borrow_mut() = state.entry_id.clone();
            {
                let mut shown = self.state.borrow_mut();
                let project = shown.document.project().clone();
                shown.document.apply(project, state.timeline_id.clone());
            }
            self.reload_timeline();
            self.live_ticket.set(self.live_ticket.get().wrapping_add(1));
            self.with_say(|say| {
                self.live
                    .borrow_mut()
                    .set_cues(&self.window, state.cues.clone(), say);
            });
        }
        self.with_say(|say| {
            self.live
                .borrow_mut()
                .set_state(&self.window, state.live.clone(), say);
        });
        self.refresh();
    }

    /// One call of the Manage setlists dialog: the backend makes the edit and answers with the project.
    fn setlist_call(self: &Rc<Self>, call: Call) {
        if self.show.borrow().locked() || self.state.borrow().show_locked {
            return;
        }
        let project = self.state.borrow().document.project().clone();
        let Some(edit) = self.show.borrow_mut().plan(&project, call) else {
            return;
        };
        let answer = self
            .app
            .show_edit(project, edit)
            .map_err(|err| err.to_string());
        let made = match &answer {
            Ok(state) => {
                self.show.borrow_mut().settle(&state.project);
                true
            }
            Err(_) => false,
        };
        self.edited(answer);
        // A prepared show that was edited is not what runs any more.
        if made && self.show.borrow().prepared() {
            self.leave_show();
        }
    }

    /// Checks the whole show off the UI thread; the report replaces the one on the dialog.
    fn run_check(self: &Rc<Self>) {
        let project = self.state.borrow().document.project().clone();
        let ticket = self.check_ticket.get().wrapping_add(1);
        self.check_ticket.set(ticket);
        let data = self.window.global::<crate::ShowData>();
        data.set_check_busy(true);
        data.set_check_stale(false);
        self.show.borrow_mut().clear_report(&self.window);
        *self.checked.borrow_mut() = Some(project.clone());
        self.background(
            move |app| {
                app.operator_preflight(project)
                    .map_err(|err| format!("{err:?}"))
            },
            move |editor, report| {
                if editor.check_ticket.get() != ticket {
                    return;
                }
                editor
                    .window
                    .global::<crate::ShowData>()
                    .set_check_busy(false);
                match report {
                    Ok(report) => editor.with_say(|say| {
                        editor
                            .show
                            .borrow_mut()
                            .report(&editor.window, &report, say);
                    }),
                    Err(err) => editor.tell_error(&err),
                }
            },
        );
    }

    /// Goes to where an issue of the check is fixed: its timeline in Edit, at the order when it has one.
    fn visit_issue(self: &Rc<Self>, index: i32) {
        if self.playing() {
            return;
        }
        let (id, frame) = match self.show.borrow().visit(index) {
            Some(Visit::Timeline { id, frame }) => (id, frame),
            Some(target @ (Visit::Audio | Visit::Timecode)) => {
                self.with_shell(|s| s.preferences(if target == Visit::Audio { 0 } else { 1 }));
                return;
            }
            _ => return,
        };
        let data = self.window.global::<crate::ShowData>();
        data.set_checking(false);
        self.window.invoke_focus_keys();
        let position = self
            .state
            .borrow()
            .document
            .project()
            .timelines
            .iter()
            .position(|t| t.id == id);
        if let Some(position) = position {
            self.select_timeline(position as i32);
        }
        self.set_view(false);
        if let Some(frame) = frame {
            self.seek_to_frame(frame);
        }
    }

    /// Locks the show or unlocks it: the backend then refuses to change, open or close the project.
    fn set_show_lock(self: &Rc<Self>, locked: bool) {
        let locked = self.app.show_lock_set(locked);
        self.state.borrow_mut().show_locked = locked;
        self.refresh();
    }

    /// Stops the transport and silences the MIDI gear of the project; the backend sends the messages.
    fn panic(self: &Rc<Self>) {
        self.stop();
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| app.midi_panic(&project),
            |editor, report| {
                let text = match report {
                    Ok(report) if report.failed.is_empty() => {
                        editor.say_with("panic.sent", &[&report.sent.to_string()])
                    }
                    Ok(report) => editor.say_with("panic.failed", &[&report.failed.join(", ")]),
                    Err(err) => {
                        log::warn!("the MIDI panic did not go out: {err}");
                        editor.panic_failed(&err);
                        return;
                    }
                };
                editor
                    .window
                    .global::<crate::TimelineData>()
                    .set_message(text.into());
            },
        );
    }

    /// The rails under the ruler: the pointer, the names typed over marks, the popovers and the menus.
    fn wire_rails(self: &Rc<Self>) {
        use crate::TimelineData;
        let data = self.window.global::<TimelineData>();
        let weak = Rc::downgrade(self);
        data.on_rail_pressed(move |rail, x, alt| {
            if let Some(e) = weak.upgrade()
                && !e.state.borrow().show_locked
            {
                e.timeline
                    .borrow_mut()
                    .rail_press(&e.window, rail as u8, f64::from(x), alt);
                e.after_edit_state();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rail_moved(move |x, alt| {
            if let Some(e) = weak.upgrade() {
                e.timeline
                    .borrow_mut()
                    .rail_moved(&e.window, f64::from(x), alt);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rail_released(move || {
            if let Some(e) = weak.upgrade() {
                let label = e.say("marks.region.label");
                let request = e.timeline.borrow_mut().rail_released(&e.window, &label);
                if let Some(request) = request {
                    e.edit(request);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rail_double_clicked(move |rail, x| {
            if let Some(e) = weak.upgrade()
                && !e.state.borrow().show_locked
            {
                e.timeline
                    .borrow_mut()
                    .rail_double_click(&e.window, rail as u8, f64::from(x));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rail_menu_requested(move |rail, x| {
            if let Some(e) = weak.upgrade() {
                let spot = e.timeline.borrow().rail_spot(rail as u8, f64::from(x));
                e.show_menu(&rails::menu(&spot));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rail_menu_chosen(move |row, sub| {
            if let Some(e) = weak.upgrade() {
                let run = editor::run_of(&e.state.borrow().rail_menu, 0, row, sub);
                if let Some(run) = run {
                    e.run(run);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rename_committed(move |text| {
            if let Some(e) = weak.upgrade() {
                let request = e
                    .timeline
                    .borrow_mut()
                    .rename_request(&e.window, text.as_str());
                if let Some(request) = request {
                    e.edit(request);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rename_done(move || {
            if let Some(e) = weak.upgrade() {
                e.timeline.borrow_mut().stop_rename(&e.window);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_pop_typed(move |field, text| {
            if let Some(e) = weak.upgrade() {
                let answer = e
                    .timeline
                    .borrow()
                    .popover_typed(&e.window, field, text.as_str());
                match answer {
                    Ok(Some(request)) => e.edit(request),
                    Ok(None) => {}
                    Err("") => {}
                    Err(key) => e.tell(key),
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_pop_picked(move |what, index| {
            if let Some(e) = weak.upgrade() {
                let request = e.timeline.borrow().popover_picked(what, index);
                if let Some(request) = request {
                    e.edit(request);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_pop_deleted(move || {
            if let Some(e) = weak.upgrade() {
                let request = e.timeline.borrow().popover_delete();
                if let Some(request) = request {
                    e.edit(request);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_pop_closed(move || {
            if let Some(e) = weak.upgrade() {
                e.timeline.borrow_mut().drop_mark(&e.window);
                e.after_edit_state();
            }
        });
    }

    /// Writes the list of every timeline, the active one ticked, into the menu the chevron beside the tabs opens.
    fn show_timelines(&self) {
        let mut state = self.state.borrow_mut();
        let rows = state
            .document
            .project()
            .timelines
            .iter()
            .enumerate()
            .map(|(i, timeline)| {
                let name = if timeline.name.is_empty() {
                    self.say("timeline.default")
                } else {
                    timeline.name.clone()
                };
                editor::Row::timeline(name, i, timeline.id == state.document.active())
            })
            .collect();
        state.rail_menu = vec![Menu { title: "", rows }];
        let entries = editor::entries(&state.rail_menu[0].rows, &state.keys, &|key| self.say(key));
        self.window
            .global::<crate::TimelineData>()
            .set_rail_menu(entries);
    }

    /// Writes the rows of a right-click menu into the one the timeline opens, and what each does.
    fn show_menu(&self, items: &[rails::Item]) {
        let mut state = self.state.borrow_mut();
        let rows = editor::rail_rows(items, &mut state.rail_actions);
        state.rail_menu = vec![Menu { title: "", rows }];
        let entries = editor::entries(&state.rail_menu[0].rows, &state.keys, &|key| self.say(key));
        self.window
            .global::<crate::TimelineData>()
            .set_rail_menu(entries);
    }

    /// The playhead as frames from the origin of the timeline, for the rows that add something at it.
    fn playhead_offset(&self) -> u64 {
        let state = self.state.borrow();
        Self::frame_of(&state).saturating_sub(Self::rate_and_start(&state).1)
    }

    /// The menus of the clips, lanes, headers and tabs, the names typed over them, the tab drag and the question
    /// before a timeline goes.
    fn wire_context(self: &Rc<Self>) {
        use crate::TimelineData;
        let data = self.window.global::<TimelineData>();
        let weak = Rc::downgrade(self);
        data.on_context_requested(move |area, x, y| {
            if let Some(e) = weak.upgrade() {
                let playhead = e.playhead_offset();
                let spot = e.timeline.borrow_mut().context_spot(
                    &e.window,
                    area,
                    (f64::from(x), f64::from(y)),
                    playhead,
                );
                e.show_menu(&context::menu(&spot));
                e.after_edit_state();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_tab_menu_requested(move |index| {
            if let Some(e) = weak.upgrade() {
                let (id, count) = {
                    let state = e.state.borrow();
                    let timelines = &state.document.project().timelines;
                    (
                        usize::try_from(index)
                            .ok()
                            .and_then(|i| timelines.get(i))
                            .map(|t| t.id.clone()),
                        timelines.len(),
                    )
                };
                if let (Some(id), Ok(index)) = (id, usize::try_from(index)) {
                    let locked = e.playing();
                    e.show_menu(&context::menu(&context::Spot::Tab {
                        id,
                        index,
                        count,
                        locked,
                    }));
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_header_double_clicked(move |x, y| {
            if let Some(e) = weak.upgrade()
                && !e.state.borrow().show_locked
            {
                let track = e
                    .timeline
                    .borrow()
                    .header_name_at(f64::from(x), f64::from(y));
                if let Some(track) = track {
                    e.timeline.borrow_mut().rename_track(&e.window, &track);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_header_clicked(move |y| {
            if let Some(e) = weak.upgrade() {
                let track = e.timeline.borrow().header_at(f64::from(y));
                if let Some(track) = track {
                    e.timeline.borrow_mut().select_track(&e.window, &track);
                    e.after_edit_state();
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_route_clicked(move |index| {
            if let Some(e) = weak.upgrade() {
                let track = e.timeline.borrow().track_at(index as usize);
                if let Some(track) = track {
                    e.timeline.borrow_mut().select_track(&e.window, &track);
                    e.window
                        .global::<crate::TimelineData>()
                        .set_inspector_open(true);
                    e.after_edit_state();
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_inspector_committed(move |key, text| {
            if let Some(e) = weak.upgrade() {
                e.inspect(&key, Used::Text(&text));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_inspector_picked(move |key, index| {
            if let Some(e) = weak.upgrade() {
                e.inspect(&key, Used::Pick(usize::try_from(index).unwrap_or(0)));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_inspector_pressed(move |key, on| {
            if let Some(e) = weak.upgrade() {
                e.inspect(&key, Used::Press(on));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_tab_double_clicked(move |index| {
            if let Some(e) = weak.upgrade() {
                e.rename_tab(index);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_tab_dragged(move |index, dx| {
            if let Some(e) = weak.upgrade() {
                let count = e.state.borrow().document.project().timelines.len();
                if let Ok(from) = usize::try_from(index) {
                    e.timeline
                        .borrow()
                        .drag_tab(&e.window, from, f64::from(dx), count);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_tab_dropped(move |index, dx| {
            if let Some(e) = weak.upgrade() {
                let (count, id) = {
                    let state = e.state.borrow();
                    let timelines = &state.document.project().timelines;
                    (
                        timelines.len(),
                        usize::try_from(index)
                            .ok()
                            .and_then(|i| timelines.get(i))
                            .map(|t| t.id.clone()),
                    )
                };
                let from = usize::try_from(index).unwrap_or(0);
                let to = e
                    .timeline
                    .borrow()
                    .drag_tab(&e.window, from, f64::from(dx), count);
                e.timeline.borrow().drop_tab(&e.window);
                if let Some(id) = id
                    && to != from
                    && !e.playing()
                {
                    e.edit(Request::MoveTimeline { id, to });
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_confirm_accepted(move || {
            if let Some(e) = weak.upgrade() {
                let id = e.state.borrow_mut().removing.take();
                e.window
                    .global::<TimelineData>()
                    .set_confirm_name(Default::default());
                if let Some(id) = id {
                    e.edit(Request::RemoveTimeline { id });
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_confirm_cancelled(move || {
            if let Some(e) = weak.upgrade() {
                e.state.borrow_mut().removing = None;
                e.window
                    .global::<TimelineData>()
                    .set_confirm_name(Default::default());
            }
        });
    }

    fn rename_tab(self: &Rc<Self>, index: i32) {
        let found = {
            let state = self.state.borrow();
            usize::try_from(index).ok().and_then(|i| {
                state
                    .document
                    .project()
                    .timelines
                    .get(i)
                    .map(|t| (i, t.id.clone(), t.name.clone()))
            })
        };
        if let Some((index, id, name)) = found
            && !self.playing()
        {
            self.timeline
                .borrow_mut()
                .rename_tab(&self.window, index, &id, &name);
        }
    }

    /// Asks whether to remove the timeline `id`, with its tracks.
    fn ask_remove(&self, id: &str) {
        let name = {
            let state = self.state.borrow();
            state
                .document
                .project()
                .timeline(id)
                .map(|t| t.name.clone())
        };
        let Some(name) = name else { return };
        let name = if name.is_empty() {
            self.say("timeline.default")
        } else {
            name
        };
        self.state.borrow_mut().removing = Some(id.to_owned());
        self.window
            .global::<crate::TimelineData>()
            .set_confirm_name(name.into());
    }

    /// What a row of a menu of the timeline does: type over a name, go somewhere, or make the edit.
    fn rail_action(self: &Rc<Self>, index: u8) {
        let action = self
            .state
            .borrow()
            .rail_actions
            .get(usize::from(index))
            .cloned();
        let Some(action) = action else { return };
        match &action {
            Action::Rename(id) => {
                self.timeline.borrow_mut().start_rename(&self.window, id);
                return;
            }
            Action::RenameTrack(id) => {
                self.timeline.borrow_mut().rename_track(&self.window, id);
                return;
            }
            Action::RenameClip(id) => {
                self.timeline.borrow_mut().rename_clip(&self.window, id);
                return;
            }
            Action::RenameTimeline(id) => {
                let index = {
                    let state = self.state.borrow();
                    let timelines = &state.document.project().timelines;
                    timelines.iter().position(|t| &t.id == id)
                };
                if let Some(index) = index {
                    self.rename_tab(i32::try_from(index).unwrap_or(0));
                }
                return;
            }
            Action::RemoveTimeline(id) => {
                self.ask_remove(id);
                return;
            }
            Action::GoTo(frame) => {
                self.seek_to_offset(*frame);
                return;
            }
            _ => {}
        }
        // Moving or removing the timelines waits until the show stops, as adding one does.
        if matches!(
            &action,
            Action::Edit(Request::MoveTimeline { .. } | Request::RemoveTimeline { .. })
        ) && self.playing()
        {
            self.tell("timeline.lockedPlaying");
            return;
        }
        let timeline = self.timeline.borrow().timeline_id().to_owned();
        if let Some(request) = action.request(&timeline, &|key| self.say(key)) {
            self.edit(request);
        }
    }

    /// Says something on the status line, by key.
    fn tell(&self, key: &str) {
        let text = self.say(key);
        self.window
            .global::<crate::TimelineData>()
            .set_message(text.into());
    }

    /// The selection or the editing switches changed: the panel and the menus follow.
    fn after_edit_state(&self) {
        self.sync_panel();
        self.refresh();
    }

    /// The SELECTION panel: the rows of the item or track selected, or else the summary of what has none.
    fn sync_panel(&self) {
        let (rate, start) = Self::rate_and_start(&self.state.borrow());
        self.timeline.borrow().show_selection(
            &self.window,
            rate,
            start,
            &|count| self.say1("inspector.manySelected", &count.to_string()),
            &self.say("inspector.manyHint"),
        );
        let (project, active) = {
            let state = self.state.borrow();
            (
                state.document.project().clone(),
                state.document.active().to_owned(),
            )
        };
        let live = self.live(&project);
        self.timeline.borrow_mut().show_inspector(
            &self.window,
            &project,
            &active,
            live,
            &|key, values| self.say_with(key, values),
        );
    }

    /// What the panel reads from the running application, for the kind of item that is selected.
    fn live(&self, project: &Project) -> Live {
        use xhape_app::timeline_view::lanes::Kind;
        let kind = self.timeline.borrow().selected_kind();
        let (stopped, audition) = {
            let state = self.state.borrow();
            (
                state
                    .position
                    .is_none_or(|position| position.state == TransportState::Stopped),
                !state.live,
            )
        };
        let mut jobs = self.jobs.borrow_mut();
        let mut live = Live {
            takes: jobs
                .takes
                .clone()
                .or_else(|| self.app.voice_pending().then_some(Takes::Unsaved)),
            generating: jobs.generating.clone(),
            detecting: jobs.detecting.clone(),
            converting: jobs.converting.clone(),
            stopped,
            routing: self.app.audio_routing(),
            audition: audition
                && self
                    .app
                    .preferences_get()
                    .is_ok_and(|prefs| prefs.preview.is_some()),
            ..Live::default()
        };
        match kind {
            Some(Kind::Voice) => {
                live.microphone = self
                    .app
                    .preferences_get()
                    .ok()
                    .and_then(|p| p.microphone)
                    .filter(|m| !m.device.is_empty())
                    .map(|m| format!("{} · {}", m.device, m.channel));
                live.views = self.app.operator_views(project.clone()).unwrap_or_default();
            }
            Some(Kind::Midi) => {
                live.ports = self
                    .app
                    .devices_list_midi()
                    .map(|ports| ports.into_iter().map(|port| port.name).collect())
                    .unwrap_or_default();
            }
            Some(Kind::Audio | Kind::Video) => {
                live.media = self.app.media_list(project).items;
                if kind == Some(Kind::Video) {
                    live.codecs = self.timeline.borrow().codecs();
                    live.hap = *jobs
                        .hap
                        .get_or_insert_with(xhape_app::video::files::video_hap_available);
                }
            }
            _ => {}
        }
        live
    }

    /// Runs what a button of the panel asked for; what is long runs off the UI thread and shows while it runs.
    fn run_job(self: &Rc<Self>, job: Job) {
        match job {
            Job::Take(action) => self.take_action(action),
            Job::Generate(id) => self.voice_work(id, false),
            Job::Import(id) => self.voice_work(id, true),
            Job::Listen(id) => {
                let project = self.state.borrow().document.project().clone();
                self.background(
                    move |app| app.voice_preview(project, id),
                    |editor, done| {
                        if let Err(err) = done {
                            editor.tell(&err.message_key());
                        }
                    },
                );
            }
            Job::StopListening => self.app.voice_preview_stop(),
            Job::Convert(asset) => self.convert(&asset),
            Job::CancelConvert => {
                if let Some(run) = self.jobs.borrow_mut().converting.as_mut() {
                    run.cancelled = true;
                }
                xhape_app::video::files::video_convert_cancel();
                self.sync_panel();
            }
            Job::Detect(asset) => self.detect(&asset),
            Job::Relink(id) => self.relink(id),
        }
    }

    /// Has the provider speak the order, or takes its recording from a file the user picks; the audio is then attached.
    fn voice_work(self: &Rc<Self>, id: String, import: bool) {
        if self.jobs.borrow().generating.is_some() {
            return;
        }
        self.jobs.borrow_mut().generating = Some(id.clone());
        self.sync_panel();
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| {
                let job = if import {
                    let Some(path) = rfd::FileDialog::new()
                        .add_filter("Audio", &["wav", "mp3", "aif", "aiff", "flac", "ogg"])
                        .pick_file()
                    else {
                        return Ok(None);
                    };
                    app.voice_import(project.clone(), id, path)?
                } else {
                    app.voice_generate(project.clone(), id)?
                };
                app.voice_commit(project, job, false).map(Some)
            },
            |editor, done| {
                editor.jobs.borrow_mut().generating = None;
                match done {
                    Ok(Some(state)) => {
                        editor.edited(Ok(state));
                        editor.load_media();
                    }
                    Ok(None) => editor.sync_panel(),
                    Err(err) => {
                        editor.sync_panel();
                        editor.tell(&err.message_key());
                    }
                }
            },
        );
    }

    /// Converts the video to HAP, with its progress on the panel, and shows the copy in every clip of the video.
    fn convert(self: &Rc<Self>, id: &str) {
        let project = self.state.borrow().document.project().clone();
        let Some(asset) = project.videos.iter().find(|v| v.id == id).cloned() else {
            return;
        };
        if self.jobs.borrow().converting.is_some() {
            return;
        }
        self.jobs.borrow_mut().converting = Some(Converting {
            asset: asset.id.clone(),
            percent: 0,
            cancelled: false,
        });
        self.sync_panel();
        let name = asset.name.clone();
        self.background(
            move |app| {
                let path = app
                    .video_convert_hap(&asset, None)
                    .map_err(|e| e.to_string())?;
                app.project_replace_video(project, &asset.id, &path)
                    .map(|state| (state, asset.name))
                    .map_err(|e| e.to_string())
            },
            move |editor, done| {
                let cancelled = editor
                    .jobs
                    .borrow_mut()
                    .converting
                    .take()
                    .is_some_and(|run| run.cancelled);
                match done {
                    Ok((state, name)) => {
                        editor.edited(Ok(state));
                        editor.load_media();
                        let text = editor.say1("status.convertedHap", &name);
                        editor
                            .window
                            .global::<crate::TimelineData>()
                            .set_message(text.into());
                    }
                    Err(_) if cancelled => {
                        editor.sync_panel();
                        let text = editor.say1("status.convertCancelled", &name);
                        editor
                            .window
                            .global::<crate::TimelineData>()
                            .set_message(text.into());
                    }
                    Err(err) => {
                        editor.sync_panel();
                        editor
                            .window
                            .global::<crate::TimelineData>()
                            .set_message(err.into());
                    }
                }
            },
        );
    }

    /// How far the conversion has got.
    pub fn convert_progress(&self, progress: &xhape_app::video::ConvertProgress) {
        let percent = progress.done * 100 / progress.total.max(1);
        let changed = {
            let mut jobs = self.jobs.borrow_mut();
            match jobs.converting.as_mut() {
                Some(run) if run.asset == progress.asset && run.percent != percent => {
                    run.percent = percent;
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.sync_panel();
        }
    }

    /// Finds the tempo of the song and sets it, as an edit (one step of undo).
    fn detect(self: &Rc<Self>, id: &str) {
        let project = self.state.borrow().document.project().clone();
        let Some(asset) = project.assets.iter().find(|a| a.id == id).cloned() else {
            return;
        };
        if self.jobs.borrow().detecting.is_some() {
            return;
        }
        self.jobs.borrow_mut().detecting = Some(asset.id.clone());
        self.sync_panel();
        self.background(
            move |app| {
                let bpm = app.audio_detect_bpm(&asset).map_err(|e| e.to_string());
                (asset, bpm)
            },
            |editor, (asset, bpm)| {
                editor.jobs.borrow_mut().detecting = None;
                let found = match bpm {
                    Ok(Some(bpm)) => (bpm * 100.0).round() / 100.0,
                    Ok(None) => {
                        editor.sync_panel();
                        let text = editor.say1("status.tempoNone", &asset.name);
                        editor
                            .window
                            .global::<crate::TimelineData>()
                            .set_message(text.into());
                        return;
                    }
                    Err(err) => {
                        editor.sync_panel();
                        let text = format!("{}: {err}", asset.name);
                        editor
                            .window
                            .global::<crate::TimelineData>()
                            .set_message(text.into());
                        return;
                    }
                };
                editor.edit(Request::Item(xhape_project::ItemOp::SetAssetBpm {
                    id: asset.id.clone(),
                    bpm: Some(found),
                }));
                let text = editor
                    .window
                    .global::<Words>()
                    .invoke_label2(
                        "status.tempoFound".into(),
                        asset.name.as_str().into(),
                        found.to_string().into(),
                    )
                    .to_string();
                editor
                    .window
                    .global::<crate::TimelineData>()
                    .set_message(text.into());
            },
        );
    }

    /// Links the media to the file the user picks (and the other offline media found beside it).
    fn relink(self: &Rc<Self>, id: String) {
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| {
                let Some(path) = rfd::FileDialog::new().pick_file() else {
                    return Ok(None);
                };
                app.media_relink(project, &id, &path)
                    .map(Some)
                    .map_err(|e| e.to_string())
            },
            |editor, done| match done {
                Ok(Some(relinked)) => {
                    editor.edited(Ok(relinked.state));
                    editor.load_media();
                    let text = editor.say1("media.relinked", &relinked.found.to_string());
                    editor
                        .window
                        .global::<crate::TimelineData>()
                        .set_message(text.into());
                }
                Ok(None) => {}
                Err(err) => editor
                    .window
                    .global::<crate::TimelineData>()
                    .set_message(err.into()),
            },
        );
    }

    /// Something was used in the SELECTION panel: the edit it asks for is made, or the field says what is wrong.
    fn inspect(self: &Rc<Self>, key: &str, used: Used<'_>) {
        if self.state.borrow().show_locked {
            return;
        }
        let outcome = self
            .timeline
            .borrow()
            .inspect(key, used, &|k, values| self.say_with(k, values));
        match outcome {
            Outcome::Edit(request) => self.edit(request),
            Outcome::Delete => {
                let request = self.timeline.borrow().delete_request();
                if let Some(request) = request {
                    self.edit(request);
                }
            }
            Outcome::Run(job) => self.run_job(job),
            Outcome::Invalid(message) => self.timeline.borrow().refuse(key, &message),
            Outcome::Nothing => {}
        }
    }

    /// Makes `request` on the timeline: one step of undo. What reads audio runs off the UI thread.
    pub fn edit(self: &Rc<Self>, request: Request) {
        if !self.accepts_project_input() || self.state.borrow().show_locked || self.editing.get() {
            return;
        }
        let project = self.state.borrow().document.project().clone();
        let sound = match &request {
            Request::TrackGain { track, db } => {
                // The output follows the fader alone: rebuilding its clips would restart what plays.
                let _ = self.app.output_set_track_gain(track, *db);
                false
            }
            _ => self.state.borrow().info.is_some(),
        };
        let slow = matches!(
            request,
            Request::Trim { .. }
                | Request::Split { .. }
                | Request::Remove {
                    ripple: xhape_project::Ripple::Track | xhape_project::Ripple::All,
                    ..
                }
        );
        if !slow {
            let answer = self.app.timeline_edit(project, request);
            self.edited(answer.map_err(|err| err.to_string()));
            if sound {
                self.send_clips();
            }
            return;
        }
        self.editing.set(true);
        self.background(
            move |app| {
                app.timeline_edit(project, request)
                    .map_err(|err| err.to_string())
            },
            move |editor, answer| {
                editor.editing.set(false);
                editor.edited(answer);
                if sound {
                    editor.send_clips();
                }
            },
        );
    }

    /// Sends the clips the project has now to the running output, so an edit is heard at once.
    fn send_clips(self: &Rc<Self>) {
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| app.output_set_clips(project).map_err(|err| err.to_string()),
            |_, sent| {
                if let Err(err) = sent {
                    log::warn!("the edit was not sent to the output: {err}");
                }
            },
        );
    }

    /// A fader of a track header is dragged: the header follows the pointer and the running output hears the level.
    fn preview_gain(&self, index: i32, position: f32) {
        let Ok(index) = usize::try_from(index) else {
            return;
        };
        let db = xhape_app::timeline_view::meter::fader_to_db(position);
        let timeline = self.timeline.borrow();
        let Some(track) = timeline.track_id(index) else {
            return;
        };
        timeline.preview_gain(index, position, db);
        if let Err(err) = self.app.output_set_track_gain(track, db) {
            log::debug!("the fader was not sent to the output: {err}");
        }
    }

    /// The backend answered an edit: the project is the document's next step, or the status line says why not.
    fn edited(self: &Rc<Self>, answer: Result<xhape_project::ProjectState, String>) {
        match answer {
            Ok(state) => {
                self.state
                    .borrow_mut()
                    .document
                    .apply(state.project, state.active);
                self.reload_timeline();
                self.after_edit_state();
            }
            Err(err) => {
                log::warn!("the edit was refused: {err}");
                self.reload_timeline();
                self.window
                    .global::<crate::TimelineData>()
                    .set_message(err.into());
            }
        }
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
        if self.playing() {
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
                    app.live_voices(&project),
                )
            },
            move |editor, (cues, voices)| {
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
                editor.with_say(|say| editor.live.borrow_mut().set_cues(&editor.window, cues, say));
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
        let feed = Arc::clone(&self.feed);
        self.background(
            move |app| {
                let (output, presence) = look_at_devices(app, &project, &active);
                (
                    output,
                    presence,
                    open_output(app, &project, &active, live, &feed, None),
                )
            },
            |editor, (output, presence, opened)| {
                {
                    let mut state = editor.state.borrow_mut();
                    state.output = output;
                    state.presence = presence;
                    match opened {
                        Ok(info) => state.info = Some(info),
                        Err(err) => log::warn!("the output did not open: {err}"),
                    }
                }
                editor.refresh();
            },
        );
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

    // ---- Keys and menus ----

    fn key(self: &Rc<Self>, text: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> bool {
        if !self.accepts_project_input() {
            return true;
        }
        if self.window.global::<crate::AboutState>().get_visible() {
            return true;
        }
        // Enter is GO in a prepared show; a button or a row that has the focus takes it for itself first.
        if text == "\n"
            && !(ctrl || alt || meta)
            && self.state.borrow().live
            && self
                .show
                .borrow()
                .panel()
                .is_some_and(|panel| panel.header.go_enabled)
        {
            self.show_action(ShowAction::Go);
            return true;
        }
        let Some(combo) = editor::combo_of(text, ctrl, alt, shift, meta) else {
            return false;
        };
        let binding = self.state.borrow().keys.find(&combo).cloned();
        let Some(binding) = binding else {
            return false;
        };
        let (live, locked) = {
            let state = self.state.borrow();
            (state.live, state.show_locked)
        };
        // Live only follows the show: what places things belongs to the editor.
        if binding.edit_only && live {
            return false;
        }
        // A locked show keeps to the show: nothing that edits, opens, closes or leaves Live.
        if binding.locked && locked {
            return true;
        }
        if let Some(run) = Run::of_action(&binding.action) {
            self.run(run);
        }
        true
    }

    /// The arrow keys: with items selected in the editor they nudge them (a frame, or 25 with Shift), else they move
    /// the playhead.
    fn step_key(self: &Rc<Self>, sign: i64, second: bool) {
        let nudge = !self.state.borrow().live && self.timeline.borrow().can_nudge();
        if !nudge {
            self.seek_by(sign, second);
            return;
        }
        let request = self
            .timeline
            .borrow()
            .nudge_request(sign * if second { 25 } else { 1 });
        if let Some(request) = request {
            self.edit(request);
        }
    }

    fn export_ltc(self: &Rc<Self>) {
        let panel = self.window.global::<crate::LtcExport>();
        if !panel.get_visible() || panel.get_busy() || !panel.get_saved_path().is_empty() {
            return;
        }
        let Some(options) = xhape_app::export::LtcOptions::from_selection(
            panel.get_rate(),
            panel.get_depth(),
            &panel.get_pre_roll(),
        ) else {
            panel.set_error(self.say("show.error.ltcOptions").into());
            return;
        };
        panel.set_error(Default::default());
        panel.set_busy(true);
        let project = self.state.borrow().document.project().clone();
        let work = Arc::clone(&self.project_work);
        self.background(
            move |app| {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("WAV", &["wav"])
                    .set_file_name(format!("{}.wav", project.name))
                    .save_file()
                else {
                    return Ok(None);
                };
                let mut last = -1;
                app.ltc_export(&project, &path, Some(options), |fraction| {
                    let percent = (fraction * 100.0).round() as i32;
                    if percent == last {
                        return;
                    }
                    last = percent;
                    let work = Arc::clone(&work);
                    on_editor(move |editor| {
                        if Arc::ptr_eq(&work, &editor.project_work) && work.active() {
                            editor
                                .window
                                .global::<crate::LtcExport>()
                                .set_percent(percent);
                        }
                    });
                })?;
                Ok(Some(path))
            },
            |editor, result: Result<_, xhape_project::ProjectError>| {
                let panel = editor.window.global::<crate::LtcExport>();
                panel.set_busy(false);
                panel.set_percent(-1);
                match result {
                    Ok(Some(path)) => {
                        let saved = slint::SharedString::from(path.display().to_string());
                        panel.set_saved_path(saved.clone());
                        editor
                            .window
                            .global::<crate::TimelineData>()
                            .set_message(saved);
                    }
                    Ok(None) => {}
                    Err(xhape_project::ProjectError::Invalid(key))
                        if key.starts_with("show.error.") =>
                    {
                        panel.set_error(editor.say(&key).into());
                    }
                    Err(err) => panel.set_error(err.to_string().into()),
                }
            },
        );
    }

    fn export_sheet(self: &Rc<Self>, all: bool) {
        use xhape_app::export::SheetScope;
        use xhape_engine::cue_sheet::SheetLabels;
        let project = self.state.borrow().document.project().clone();
        let labels = |prefix: &str, keys: &[&str]| {
            keys.iter()
                .map(|key| (key.to_string(), self.say(&format!("{prefix}.{key}"))))
                .collect()
        };
        let (scope, labels) = (
            if all {
                SheetScope::All
            } else {
                SheetScope::Active
            },
            SheetLabels {
                lang: self.say("cueSheet.lang"),
                title: self.say("cueSheet.title"),
                timeline: self.say("cueSheet.timeline"),
                frame_rate: self.say("project.frameRate"),
                empty: self.say("cueSheet.empty"),
                number: self.say("cueSheet.number"),
                timecode: self.say("cueSheet.timecode"),
                name: self.say("cueSheet.name"),
                kind: self.say("cueSheet.kind"),
                action: self.say("cueSheet.action"),
                detail: self.say("cueSheet.detail"),
                track: self.say("cueSheet.track"),
                duration: self.say("cueSheet.duration"),
                kinds: labels(
                    "live.kind",
                    &["operator", "audio", "note", "midi", "osc", "dmx", "video"],
                ),
                actions: labels(
                    "live.action",
                    &[
                        "noteOn",
                        "noteOff",
                        "controlChange",
                        "programChange",
                        "msc",
                        "sysEx",
                        "osc",
                    ],
                ),
                rates: labels("frameRate", &["fps24", "fps25", "fps2997Drop", "fps30"]),
            },
        );
        self.background(
            move |app| {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("CSV", &["csv"])
                    .add_filter("HTML", &["html"])
                    .set_file_name(format!("{}.csv", project.name))
                    .save_file()
                else {
                    return Ok(None);
                };
                app.cue_sheet_export(&project, scope, &labels, &path)
                    .map_err(|e| e.to_string())?;
                Ok(Some(path))
            },
            |editor, result: Result<_, String>| match result {
                Err(e) => editor.tell_error(&e),
                Ok(Some(path)) => editor
                    .window
                    .global::<crate::TimelineData>()
                    .set_message(path.display().to_string().into()),
                Ok(None) => {}
            },
        );
    }

    fn run(self: &Rc<Self>, run: Run) {
        match run {
            Run::AdvancedOutput => self.open_advanced(),
            Run::Fullscreen(n) => self.route(n, true),
            Run::Windowed(n) => self.route(n, false),
            Run::New => self.guard(Then::New),
            Run::Open => self.guard(Then::Open),
            Run::Save => self.save(false, None),
            Run::SaveAs => self.save(true, None),
            Run::Close => self.guard(Then::Leave),
            Run::Undo => self.step_history(true),
            Run::Redo => self.step_history(false),
            Run::PlayPause => {
                if self.playing() {
                    self.pause();
                } else {
                    self.play();
                }
            }
            Run::Stop => self.stop(),
            Run::FrameBack => self.step_key(-1, false),
            Run::FrameForward => self.step_key(1, false),
            Run::SecondBack => self.step_key(-1, true),
            Run::SecondForward => self.step_key(1, true),
            Run::ViewEdit => self.set_view(false),
            Run::ViewLive => self.set_view(true),
            Run::Panic => self.panic(),
            Run::SelectAll => {
                self.timeline.borrow_mut().select_all(&self.window);
                self.after_edit_state();
            }
            Run::Deselect => {
                let dragging = self.timeline.borrow_mut().lane_cancel(&self.window)
                    || self.timeline.borrow_mut().rail_cancel(&self.window);
                if !dragging {
                    self.timeline.borrow_mut().drop_mark(&self.window);
                }
                self.timeline.borrow_mut().deselect(&self.window);
                self.after_edit_state();
            }
            Run::Rail(index) => self.rail_action(index),
            Run::GoToTimeline(index) => self.select_timeline(i32::from(index)),
            Run::Delete => {
                let request = {
                    let view = self.timeline.borrow();
                    view.delete_mark_request().or_else(|| view.delete_request())
                };
                if let Some(request) = request {
                    self.edit(request);
                }
            }
            Run::Split => {
                let request = self.timeline.borrow().split_request();
                match request {
                    Ok(request) => self.edit(request),
                    Err(key) => self.tell(key),
                }
            }
            Run::ToggleSnap => {
                self.timeline.borrow_mut().toggle_snap(&self.window);
                self.after_edit_state();
            }
            Run::SnapSource(which) => {
                self.timeline.borrow_mut().toggle_source(which);
                self.after_edit_state();
            }
            Run::Ripple(mode) => {
                let ripple = match mode {
                    0 => xhape_project::Ripple::Off,
                    1 => xhape_project::Ripple::Track,
                    _ => xhape_project::Ripple::All,
                };
                self.timeline.borrow_mut().set_ripple(&self.window, ripple);
                self.after_edit_state();
            }
            Run::GridStep(index) => {
                self.timeline.borrow_mut().set_grid_step(index);
                self.after_edit_state();
            }
            Run::CycleRipple => {
                self.timeline.borrow_mut().cycle_ripple(&self.window);
                self.after_edit_state();
            }
            Run::ZoomIn => self.timeline.borrow_mut().zoom_in(&self.window),
            Run::ZoomOut => self.timeline.borrow_mut().zoom_out(&self.window),
            Run::ZoomFit => self.timeline.borrow_mut().fit(&self.window),
            Run::Follow => {
                let mut view = self.timeline.borrow_mut();
                let on = !view.follow();
                view.set_follow(&self.window, on);
                drop(view);
                self.refresh();
            }
            Run::LtcWav => self
                .window
                .global::<crate::LtcExport>()
                .invoke_open(xhape_engine::ltc_wav::MAX_PRE_ROLL_SECONDS as i32),
            Run::Sheet(all) => self.export_sheet(all),
            Run::Media => self
                .window
                .global::<crate::MediaData>()
                .invoke_request("list".into(), Default::default()),
            Run::About => self.with_shell(|shell| shell.show_about()),
            Run::ImportFiles(video) => {
                if !self.can_import() {
                    return;
                }
                let dialog = rfd::FileDialog::new();
                let dialog = if video {
                    dialog.add_filter(
                        self.say("menu.video"),
                        &["mp4", "mov", "mkv", "webm", "avi"],
                    )
                } else {
                    dialog.add_filter(
                        self.say("menu.audio"),
                        &["wav", "mp3", "ogg", "aiff", "flac", "m4a"],
                    )
                };
                if let Some(paths) = dialog.pick_files() {
                    let track = self.timeline.borrow().selected_track().map(str::to_owned);
                    self.import_files(paths, track, self.playhead_offset());
                }
            }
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
            // The VJ screen's own rows: its window answers them, this one has no such screen.
            Run::NewVj
            | Run::NewCue
            | Run::NewFromTemplate(_)
            | Run::MapMode
            | Run::MapImport
            | Run::ControllerPreset(_)
            | Run::MapExport
            | Run::ImportMedia
            | Run::ImportSequence
            | Run::SaveTemplate
            | Run::ManageTemplates
            | Run::Panel(_)
            | Run::NewMonitor(_)
            | Run::Layout(_)
            | Run::LayoutDelete(_)
            | Run::LayoutSave
            | Run::LayoutReset
            | Run::StopAll
            | Run::ClockToggle
            | Run::ClockStop
            | Run::Crossfader(_)
            | Run::AddDeck
            | Run::AddColumn
            | Run::DeckStep(_)
            | Run::GoToDeck(_)
            | Run::AddLayer(_)
            | Run::LayerKey(_)
            | Run::LayerSide(_)
            | Run::Composition
            | Run::LayerEject
            | Run::LayerGroup(_)
            | Run::LayerMove(_)
            | Run::RemoveLayer
            | Run::RemoveDeck
            | Run::RemoveDeckAt(_)
            | Run::OpenGraph
            | Run::OutputPresetImport
            | Run::OutputPresetExport
            | Run::DisableOutput
            | Run::TestCard
            | Run::Snapshot
            | Run::Record
            | Run::LaunchClip
            | Run::CutClip
            | Run::CopyClip
            | Run::PasteClip
            | Run::DuplicateClip
            | Run::ClearClip
            | Run::Context(_) => {}
        }
    }

    // ---- Transport ----

    fn playing(&self) -> bool {
        self.state
            .borrow()
            .position
            .is_some_and(|position| position.state == TransportState::Playing)
    }

    /// Sends a transport command to the output; with none open, `done` runs instead of it.
    fn send(self: &Rc<Self>, command: Command) {
        let open = self.state.borrow().info.is_some();
        if !open {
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

    pub(crate) fn remote_action(self: &Rc<Self>, action: xhape_app::control::WindowAction) {
        use xhape_app::control::WindowAction;
        if !self.accepts_project_input() {
            return;
        }
        match action {
            WindowAction::Play => self.play(),
            WindowAction::ViewEdit => self.set_view(false),
            WindowAction::ViewLive => self.set_view(true),
        }
    }

    /// The programme's device can be opened again: the output reopens and the playhead stays where it was.
    pub(crate) fn device_back(self: &Rc<Self>) {
        let at = self.state.borrow().position.map(|position| position.frame);
        // With no output, Play tries again should this attempt fail.
        self.state.borrow_mut().info = None;
        match at {
            Some(frame) => self.reopen_output_then(Command::Seek(frame)),
            None => self.reopen_output(),
        }
    }

    /// Play, Stop or a jump was not done: the operator is told why.
    pub(crate) fn transport_failed(&self, error: &str) {
        self.window
            .global::<crate::TimelineData>()
            .set_message(self.say1("transport.failed", error).into());
    }

    pub(crate) fn panic_failed(&self, what: &str) {
        self.window
            .global::<crate::TimelineData>()
            .set_message(self.say1("panic.failed", what).into());
    }

    pub(crate) fn autosave_failed(&self) {
        self.tell("autosave.failed");
    }

    /// The dispatcher released the old output. Keep local edits and change only the active timeline.
    pub(crate) fn timeline_advanced(self: &Rc<Self>, project: &str, active: String) {
        {
            let mut state = self.state.borrow_mut();
            if state.document.project().meta.id != project
                || state.document.project().timeline(&active).is_none()
            {
                return;
            }
            state.document.set_active(active);
        }
        self.reload_timeline();
        self.after_edit_state();
        self.reopen_output();
    }

    fn play(self: &Rc<Self>) {
        if self.state.borrow().info.is_none() {
            // The devices may be back: try to open the output again, then play.
            return self.reopen_output_then(Command::Play);
        }
        self.send(Command::Play);
    }

    fn reopen_output_then(self: &Rc<Self>, command: Command) {
        let (project, active, live) = {
            let state = self.state.borrow();
            (
                state.document.project().clone(),
                state.document.active().to_owned(),
                state.live,
            )
        };
        let feed = Arc::clone(&self.feed);
        self.background(
            move |app| {
                let info = open_output(app, &project, &active, live, &feed, None)?;
                app.send_transport(command).map_err(|err| err.to_string())?;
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

    fn pause(self: &Rc<Self>) {
        self.send(Command::Pause);
    }

    fn stop(self: &Rc<Self>) {
        {
            let mut state = self.state.borrow_mut();
            // With no output the playhead is parked at the start of the timeline.
            if state.info.is_none() {
                state.position = None;
                state.parked = None;
            }
        }
        self.send(Command::Stop);
        self.refresh();
    }

    /// Moves the playhead by a frame or a second.
    fn seek_by(self: &Rc<Self>, direction: i64, second: bool) {
        let frame = {
            let state = self.state.borrow();
            let (rate, _) = Self::rate_and_start(&state);
            let now = Self::frame_of(&state);
            let step = if second {
                i64::from(rate.nominal_fps())
            } else {
                1
            };
            u64::try_from((i64::try_from(now).unwrap_or(i64::MAX) + direction * step).max(0))
                .unwrap_or(0)
        };
        if self.state.borrow().info.is_some() {
            self.send(Command::Seek(frame));
        } else {
            self.state.borrow_mut().parked = Some(frame);
            self.refresh();
        }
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
            if state.show_locked {
                return;
            }
            step(&mut state.document);
            state.document.project().clone()
        };
        self.reload_timeline();
        self.refresh();
        // The backend keeps the project the window shows, and says which timeline is active now.
        self.background(
            move |app| app.project_sync(project).map_err(|err| err.to_string()),
            |editor, synced| match synced {
                Ok(active) => {
                    editor.state.borrow_mut().document.set_active(active);
                    editor.reload_timeline();
                    editor.refresh();
                }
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
        if self.state.borrow().show_locked {
            return;
        }
        let dirty = self.state.borrow().document.is_dirty();
        if dirty {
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
                        Some(ProjectMode::Timeline),
                        Some(expected),
                    )
                    .map_err(|err| err.to_string())?;
                Ok(Some(Document::load(state.project, None, state.active)))
            }),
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
                Ok(state) => self.edited(Ok(state)),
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
                let path = path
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
