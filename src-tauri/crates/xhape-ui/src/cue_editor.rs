//! The window of a cue show: the document it edits (`xhape_app::history::Document`, for undo and the unsaved
//! mark), the transport and what the faceplate shows of it. Slint draws and reports; every decision is here or
//! in `xhape_app`.
//!
//! The position of the transport arrives from a lane thread about 30 times a second. The sink only stores the
//! latest one; a timer of the UI thread, at 60 Hz, draws it when it changed.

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
use xhape_app::transport::OutputSinks;
use xhape_core::FrameRate;
use xhape_engine::output::{OutputInfo, Position};
use xhape_engine::transport::{Command, TransportState};
use xhape_project::{OutputConfig, Project, ProjectMode};

use crate::editor::{self, Keys, LampInput, Menu, MenuState, Presence, Presences, Run};
use crate::shell::{Shell, on_editor, show};
use crate::timeline::{TimelineView, media_of};
use crate::{EditorWindow, Words, links};

/// How often the UI thread looks for a new position.
const FRAME: Duration = Duration::from_millis(16);

/// What the editor does once the unsaved changes are settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    Leave,
    New,
    Open,
}

/// The newest position of the transport, left by the lane thread for the UI thread.
#[derive(Default)]
struct Feed {
    position: Mutex<Option<Position>>,
    changed: AtomicBool,
    /// The newest peak of each track (linear, by track id).
    levels: Mutex<HashMap<String, f32>>,
    levels_changed: AtomicBool,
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
    menu_state: Option<MenuState>,
    then: Option<Then>,
}

pub struct CueEditor {
    app: Arc<App>,
    shell: Weak<Shell>,
    window: EditorWindow,
    state: RefCell<State>,
    feed: Arc<Feed>,
    timer: Timer,
    timeline: RefCell<TimelineView>,
    /// The playhead slide of the follow is not done: another frame is due.
    sliding: Cell<bool>,
    bar_playing: Cell<bool>,
    began: Instant,
    last_levels: Cell<Instant>,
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
    if let Some(found) = app.project_document().map_err(|err| err.to_string())? {
        return Ok(Document::restore(
            found.project,
            found.path,
            found.baseline,
            found.active,
        ));
    }
    let state = match (&path, template) {
        (Some(path), _) => app.project_open(path.clone()),
        (None, Some(id)) => app.vj_template_new(id, untitled),
        (None, None) => app.project_new(untitled.to_owned(), FrameRate::Fps25, Some(mode)),
    }
    .map_err(|err| err.to_string())?;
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
) -> Result<OutputInfo, String> {
    let sink = Arc::clone(feed);
    let levels = Arc::clone(feed);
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
        ..OutputSinks::silent()
    };
    // Edit auditions on the preview device, Live plays through the outputs of the show and goes on to the next
    // timeline when one ends.
    let info = app
        .output_start(project.clone(), live, !live, None, sinks)
        .map_err(|err| err.to_string())?;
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

impl CueEditor {
    /// Opens the window on `document`; the devices and the keys are read where they block nothing.
    pub fn open(shell: &Rc<Shell>, app: Arc<App>, document: Document) -> Result<Rc<Self>, String> {
        let window = EditorWindow::new().map_err(|err| err.to_string())?;
        crate::apply_widgets!(window);
        let editor = Rc::new(Self {
            app,
            shell: Rc::downgrade(shell),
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
                menu_state: None,
                then: None,
            }),
            feed: Arc::default(),
            timer: Timer::default(),
            timeline: RefCell::default(),
            sliding: Cell::new(false),
            bar_playing: Cell::new(false),
            began: Instant::now(),
            last_levels: Cell::new(Instant::now()),
        });
        editor.timeline.borrow().attach(&editor.window);
        editor.wire();
        editor.reload_timeline();
        editor.refresh();
        show(&editor.window).map_err(|err| err.to_string())?;
        let weak = Rc::downgrade(&editor);
        editor.timer.start(TimerMode::Repeated, FRAME, move || {
            if let Some(editor) = weak.upgrade() {
                editor.tick();
            }
        });
        editor.start();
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
            if let Some(editor) = weak.upgrade() {
                call(&editor);
            }
        }
    }

    fn wire(self: &Rc<Self>) {
        let w = &self.window;
        w.on_about(self.forward(|e| e.run(Run::About)));
        w.on_close_editor(self.forward(|e| e.guard(Then::Leave)));
        w.on_play(self.forward(|e| e.play()));
        w.on_pause(self.forward(|e| e.pause()));
        w.on_stop(self.forward(|e| e.stop()));
        w.on_save_and_close(self.forward(|e| e.save_and_then()));
        w.on_discard_and_close(self.forward(|e| e.discard_and_then()));
        w.on_open_graph(self.forward(|e| e.with_shell(|s| s.open_graph())));
        w.on_open_advanced_output(self.forward(|e| e.with_shell(|s| s.open_advanced_output())));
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
        // Its tools belong to the editor: they go with it.
        let weak = Rc::downgrade(self);
        w.window().on_close_requested(move || {
            if let Some(e) = weak.upgrade() {
                e.with_shell(|shell| shell.close_tools());
            }
            CloseRequestResponse::HideWindow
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
        data.on_seek_at(move |x| {
            if let Some(e) = weak.upgrade() {
                let frame = e.timeline.borrow().frame_at(f64::from(x));
                e.seek_to_offset(frame);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_hover_at(move |x| {
            if let Some(e) = weak.upgrade() {
                let frame = e.timeline.borrow_mut().hover(&e.window, f64::from(x));
                let (rate, start) = Self::rate_and_start(&e.state.borrow());
                e.window
                    .global::<TimelineData>()
                    .set_cursor(editor::readout(start + frame, rate).into());
            }
        });
    }

    /// Moves the playhead to a frame counted from the start of the timeline.
    fn seek_to_offset(self: &Rc<Self>, offset: u64) {
        let frame = Self::rate_and_start(&self.state.borrow()).1 + offset;
        if self.state.borrow().info.is_some() {
            self.send(Command::Seek(frame));
        } else {
            self.state.borrow_mut().parked = Some(frame);
            self.refresh();
        }
    }

    /// Builds the lanes again from the document, with the media known so far.
    fn reload_timeline(&self) {
        let (project, active) = {
            let state = self.state.borrow();
            (
                state.document.project().clone(),
                state.document.active().to_owned(),
            )
        };
        self.timeline
            .borrow_mut()
            .load(&self.window, &project, &active, &|key| self.say(key));
        self.reload_bar();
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
        self.background(
            move |app| media_of(app, &project),
            |editor, media| {
                editor.timeline.borrow_mut().set_media(media);
                editor.reload_timeline();
                editor
                    .window
                    .global::<crate::TimelineData>()
                    .set_message(editor.say("status.analysed").into());
            },
        );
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
        let spawned = std::thread::Builder::new()
            .name("xhape-editor-work".into())
            .spawn(move || {
                let answer = work(&app);
                on_editor(move |editor| done(editor, answer));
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

    fn say1(&self, key: &str, value: &str) -> String {
        self.window
            .global::<Words>()
            .invoke_label1(key.into(), value.into())
            .to_string()
    }

    // ---- Start ----

    /// Reads the keys and the devices, then opens the output.
    fn start(self: &Rc<Self>) {
        let (project, active) = {
            let state = self.state.borrow();
            (
                state.document.project().clone(),
                state.document.active().to_owned(),
            )
        };
        let (live, feed) = (self.state.borrow().live, Arc::clone(&self.feed));
        self.load_media();
        self.background(
            move |app| {
                let keys = app
                    .preferences_get()
                    .map(|prefs| Keys::new(&prefs.keymap))
                    .unwrap_or_default();
                let (output, presence) = look_at_devices(app, &project, &active);
                let locked = app.show_lock_get();
                let opened = open_output(app, &project, &active, live, &feed);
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
    fn reopen_output(self: &Rc<Self>) {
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
        let feed = Arc::clone(&self.feed);
        self.background(
            move |app| {
                let (output, presence) = look_at_devices(app, &project, &active);
                (
                    output,
                    presence,
                    open_output(app, &project, &active, live, &feed),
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
        if !self.feed.changed.swap(false, Ordering::AcqRel) && !self.sliding.get() {
            return;
        }
        let position = *self
            .feed
            .position
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.state.borrow_mut().position = position;
        self.refresh();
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
        let (menu_state, lamps) = {
            let state = self.state.borrow();
            let w = &self.window;
            let (rate, start) = Self::rate_and_start(&state);
            let mode = state
                .position
                .map_or(TransportState::Stopped, |position| position.state);
            let frame = Self::frame_of(&state);
            let text = editor::readout(frame, rate);
            let playing = mode == TransportState::Playing;
            w.set_show_name(state.document.project().name.as_str().into());
            w.set_dirty(state.document.is_dirty());
            w.set_live(state.live);
            w.set_view_locked(playing || state.show_locked);
            w.set_view_locked_reason(
                if state.show_locked {
                    self.say("live.lock.blocked")
                } else if playing {
                    self.say("view.lockedPlaying")
                } else {
                    String::new()
                }
                .into(),
            );
            w.set_glyphs(slint::ModelRc::new(slint::VecModel::from(editor::glyphs(
                &text,
            ))));
            let sliding = self.timeline.borrow_mut().playhead(
                w,
                frame.saturating_sub(start),
                playing,
                self.began.elapsed().as_secs_f64() * 1000.0,
            );
            self.sliding.set(sliding);
            w.set_timecode(text.into());
            w.set_mode(editor::mode_of(mode));
            w.set_state_word(self.say(editor::state_key(mode)).into());
            w.set_rate(self.say(editor::rate_key(rate)).into());
            w.set_start_text(
                self.say1("readout.start", &editor::readout(start, rate))
                    .into(),
            );
            let lamps = editor::lamps(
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
            (
                MenuState {
                    can_undo: state.document.can_undo(),
                    can_redo: state.document.can_redo(),
                    playing,
                    live: state.live,
                    show_locked: state.show_locked,
                    timelines: state
                        .document
                        .project()
                        .timelines
                        .iter()
                        .map(|t| (t.name.clone(), t.id == active))
                        .collect(),
                },
                lamps,
            )
        };
        self.window
            .set_lamps(slint::ModelRc::new(slint::VecModel::from(lamps)));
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
        state.menu_state = Some(menu_state);
        let titles = editor::titles(&state.menus, &state.keys, &|key| self.say(key));
        self.window.set_menus(titles);
    }

    // ---- Keys and menus ----

    fn key(self: &Rc<Self>, text: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> bool {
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

    fn run(self: &Rc<Self>, run: Run) {
        match run {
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
            Run::FrameBack => self.seek_by(-1, false),
            Run::FrameForward => self.seek_by(1, false),
            Run::SecondBack => self.seek_by(-1, true),
            Run::SecondForward => self.seek_by(1, true),
            Run::ViewEdit => self.set_view(false),
            Run::ViewLive => self.set_view(true),
            Run::About => self.with_shell(|shell| shell.show_about()),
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
            |_, sent| {
                if let Err(err) = sent {
                    log::warn!("the transport did not answer: {err}");
                }
            },
        );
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
                let info = open_output(app, &project, &active, live, &feed)?;
                app.send_transport(command).map_err(|err| err.to_string())?;
                Ok::<_, String>(info)
            },
            |editor, opened| {
                match opened {
                    Ok(info) => editor.state.borrow_mut().info = Some(info),
                    Err(err) => log::warn!("the output did not open: {err}"),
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
            // The other view cannot be chosen while the show plays, or when it is locked.
            if state.live == live || playing || state.show_locked {
                return;
            }
            state.live = live;
        }
        self.refresh();
        // The two views may play through other devices.
        self.reopen_output();
    }

    // ---- The document ----

    fn step_history(self: &Rc<Self>, undo: bool) {
        let project = {
            let mut state = self.state.borrow_mut();
            if state.show_locked {
                return;
            }
            if undo {
                state.document.undo();
            } else {
                state.document.redo();
            }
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
        if let Some(then) = self.state.borrow_mut().then.take() {
            self.perform(then);
        }
    }

    fn perform(self: &Rc<Self>, then: Then) {
        match then {
            Then::Leave => self.with_shell(|shell| shell.leave_editor()),
            Then::New => {
                let untitled = self.say("project.untitled");
                self.replace_document(move |app| {
                    app.project_new(untitled, FrameRate::Fps25, Some(ProjectMode::Timeline))
                        .map(|state| Some(Document::load(state.project, None, state.active)))
                        .map_err(|err| err.to_string())
                });
            }
            Then::Open => self.replace_document(|app| {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("Xhape", &["xhape"])
                    .pick_file()
                else {
                    return Ok(None);
                };
                app.project_open(path.clone())
                    .map(|state| Some(Document::load(state.project, Some(path), state.active)))
                    .map_err(|err| err.to_string())
            }),
        }
    }

    /// Switches to the document `make` answers (none when the user cancelled).
    fn replace_document(
        self: &Rc<Self>,
        make: impl FnOnce(&App) -> Result<Option<Document>, String> + Send + 'static,
    ) {
        self.background(make, |editor, made| match made {
            Ok(Some(document)) => {
                {
                    let mut state = editor.state.borrow_mut();
                    state.document = document;
                    state.menu_state = None;
                }
                editor.reopen_output();
                editor.reload_timeline();
                editor.load_media();
                editor.refresh();
            }
            Ok(None) => {}
            Err(err) => log::warn!("the show was not replaced: {err}"),
        });
    }

    /// Saves the show, asking where when it never was saved or `as_new`; `then` goes on afterwards.
    fn save(self: &Rc<Self>, as_new: bool, then: Option<Then>) {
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
                        editor.perform(then);
                    }
                }
                Err(err) => log::warn!("the show stays open: {err}"),
            },
        );
    }
}

impl Drop for CueEditor {
    fn drop(&mut self) {
        self.feed.gone.store(true, Ordering::Release);
    }
}
