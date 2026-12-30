//! The windows of the app and which one replaces which, with the decisions
//! `xhape_app::windows` takes for the Tauri app.
//!
//! The next window is always shown before the previous one is hidden, so the app never has zero
//! windows and never quits in between. Every `xhape_app` call blocks, so it runs on a thread of its
//! own and its answer comes back to the event loop.

use crate::preferences::Page;
use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slint::winit_030::{WinitWindowAccessor, winit::monitor::MonitorHandle};
use slint::{ComponentHandle, Model, ModelRc, PlatformError, VecModel};
use xhape_app::App;
use xhape_app::diagnostics::crash;
use xhape_app::history::Document;
use xhape_app::session::ProjectRevision;
use xhape_app::startup::{Step, StepId, StepState};
use xhape_app::update::UpdateError;
use xhape_app::web::WebSummary;
use xhape_app::windows::{AfterLauncher, OriginalOpening};
use xhape_project::ProjectMode;

use crate::cue_editor::{CueEditor, OpenFailure, load_document, open_document};
use crate::graph_editor::GraphEditor;
use crate::vj_editor::VjEditor;
use crate::windowing::WindowPresentation;
use crate::{
    AboutState, LauncherWindow, OpenErrorWindow, StartupRow, StartupState, UpdateStep, UpdateView,
    WebLamp, WelcomeWindow, Words, gpu, language, links, welcome, windowing,
};

/// Long enough to read the list of checks, short enough not to feel like a wait.
const MIN_VISIBLE: Duration = Duration::from_millis(700);
/// A driver that never answers must not keep the app from opening.
const GIVE_UP: Duration = Duration::from_secs(10);

thread_local! {
    static SHELL: OnceCell<Rc<Shell>> = const { OnceCell::new() };
}

/// Runs `job` on the UI thread with the shell, from any thread.
pub fn on_ui(job: impl FnOnce(&Rc<Shell>) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        SHELL.with(|shell| {
            if let Some(shell) = shell.get() {
                job(shell);
            }
        });
    });
}

/// Runs `job` on the UI thread with the editor that is open, from any thread.
pub fn on_editor(job: impl FnOnce(&Rc<CueEditor>) + Send + 'static) {
    on_ui(move |shell| {
        let editor = shell.windows.borrow().editor.clone();
        if let Some(editor) = editor {
            job(&editor);
        }
    });
}

/// Runs `job` on the UI thread with the converter window, when it is open, from any thread.
pub fn on_converter(job: impl FnOnce(&Rc<crate::converter::Converter>) + Send + 'static) {
    on_ui(move |shell| {
        let converter = shell.windows.borrow().converter.clone();
        if let Some(converter) = converter {
            job(&converter);
        }
    });
}

/// Runs `job` on the UI thread with the graph editor, when it is open, from any thread.
pub(crate) fn on_graph(job: impl FnOnce(&Rc<GraphEditor>) + Send + 'static) {
    on_ui(move |shell| {
        let graph = shell.windows.borrow().graph.clone();
        if let Some(graph) = graph {
            job(&graph);
        }
    });
}

/// Runs `job` on the UI thread with the VJ editor that is open, from any thread.
pub fn on_vj(job: impl FnOnce(&Rc<VjEditor>) + Send + 'static) {
    on_ui(move |shell| {
        let editor = shell.windows.borrow().vj.clone();
        if let Some(editor) = editor {
            job(&editor);
        }
    });
}

/// A project's workers share this lifetime. A transition waits for in-flight work and
/// prevents queued work from touching the next project.
#[derive(Default)]
pub(crate) struct ProjectWork {
    gate: RwLock<()>,
    retired: AtomicBool,
}

impl ProjectWork {
    pub(crate) fn active(&self) -> bool {
        !self.retired.load(Ordering::Acquire)
    }

    pub(crate) fn run<T>(&self, work: impl FnOnce() -> T) -> Option<T> {
        let _running = self.gate.read().unwrap_or_else(PoisonError::into_inner);
        self.active().then(work)
    }

    fn transition<T>(
        &self,
        work: impl FnOnce() -> Result<Option<T>, String>,
    ) -> Result<Option<T>, String> {
        let _transition = self.gate.write().unwrap_or_else(PoisonError::into_inner);
        if !self.active() {
            return Ok(None);
        }
        let result = work()?;
        if result.is_some() {
            self.retired.store(true, Ordering::Release);
        }
        Ok(result)
    }
}

#[derive(Default)]
struct Windows {
    vj: Option<Rc<VjEditor>>,
    launcher: Option<LauncherWindow>,
    welcome: Option<WelcomeWindow>,
    open_error: Option<OpenErrorWindow>,
    converter: Option<Rc<crate::converter::Converter>>,
    editor: Option<Rc<CueEditor>>,
    graph: Option<Rc<GraphEditor>>,
}

pub struct Shell {
    app: Arc<App>,
    windows: RefCell<Windows>,
    about_update: RefCell<Option<UpdateView>>,
    preferences: RefCell<Option<crate::PreferencesWindow>>,
    changing_project: Cell<bool>,
    /// The question of [`Shell::leave_tools`] is open.
    asking_to_leave: Cell<bool>,
}

/// Shows a window, watching for the wgpu device it renders with.
pub(crate) fn show<W: ComponentHandle>(window: &W) -> Result<(), PlatformError> {
    gpu::watch(window)?;
    if let Err(err) = window.show() {
        hide(window);
        return Err(err);
    }
    Ok(())
}

fn hide<W: ComponentHandle>(window: &W) {
    if let Err(err) = window.hide() {
        log::warn!("the window could not be hidden: {err}");
    }
}

impl Shell {
    /// Makes the shell the one `on_ui` reaches. Call it on the UI thread, once.
    pub fn install(app: Arc<App>) -> Rc<Self> {
        let shell = Rc::new(Self {
            app,
            windows: RefCell::default(),
            about_update: RefCell::default(),
            preferences: RefCell::default(),
            changing_project: Cell::default(),
            asking_to_leave: Cell::default(),
        });
        SHELL.with(|cell| {
            let _ = cell.set(Rc::clone(&shell));
        });
        shell
    }

    /// Opens the launcher, which runs the startup checks and then hands over to the next window.
    pub fn start(&self) -> Result<(), PlatformError> {
        let launcher = LauncherWindow::new()?;
        crate::apply_theme!(launcher);
        launcher.set_version(concat!("v", env!("CARGO_PKG_VERSION")).into());
        // Once a component exists; the language is read where it blocks nothing.
        self.background(
            |app| app.preferences_get().ok().and_then(|prefs| prefs.locale),
            |_, locale| language::select(locale),
        );
        launcher.on_install_update(|| on_ui(|shell| shell.install_update()));
        launcher.on_continue(|| on_ui(Shell::leave_launcher));
        show(&launcher)?;
        windowing::place(&launcher, None, WindowPresentation::Above);
        self.windows.borrow_mut().launcher = Some(launcher);
        // Known at once, so the launcher can say what it is about to open.
        self.background(
            |app| app.launch_target().map(|(_, name)| name),
            |shell, name| {
                if let (Some(name), Some(launcher)) = (name, &shell.windows.borrow().launcher) {
                    launcher.set_opening(name.into());
                }
            },
        );
        let app = Arc::clone(&self.app);
        self.background(
            move |_| {
                let begun = Instant::now();
                // The checks run on a thread of their own so that a driver that never answers is given up on.
                let (done, finished) = mpsc::channel();
                let checks = Arc::clone(&app);
                let spawned = std::thread::Builder::new()
                    .name("xhape-startup".into())
                    .spawn(move || {
                        checks.startup_run();
                        let _ = done.send(());
                    });
                if spawned.is_err() || finished.recv_timeout(GIVE_UP).is_err() {
                    log::warn!("the startup checks did not finish");
                }
                on_ui(|shell| shell.set_startup_finished());
                let update = app.update_wanted_on_launch().then(|| {
                    on_ui(|shell| shell.set_update(UpdateStep::Checking, "", "", -1.0));
                    app.update_check_on_launch()
                });
                std::thread::sleep(MIN_VISIBLE.saturating_sub(begun.elapsed()));
                update.flatten()
            },
            |shell, update| match update {
                // The launcher stays, asking whether to install it or go on.
                Some(release) => {
                    shell.set_update(UpdateStep::Available, &release.version, "", -1.0);
                }
                None => shell.leave_launcher(),
            },
        );
        Ok(())
    }

    /// Goes on to the next window, with or without an update found.
    fn leave_launcher(self: &Rc<Self>) {
        // Takes the question away, so it is answered once.
        self.set_update(UpdateStep::Idle, "", "", -1.0);
        self.background(|app| app.window_after_launcher(), Self::after_launcher);
    }

    /// Shows what one startup check announced.
    pub fn set_startup_step(&self, step: &Step) {
        let Some(launcher) = &self.windows.borrow().launcher else {
            return;
        };
        let index = match step.id {
            StepId::Audio => 0,
            StepId::Midi => 1,
            StepId::Fonts => 2,
            StepId::Ltc => 3,
            StepId::Mtc => 4,
        };
        let mut rows: Vec<StartupRow> = launcher.get_rows().iter().collect();
        if let Some(row) = rows.get_mut(index) {
            *row = StartupRow {
                state: match step.state {
                    StepState::Running => StartupState::Running,
                    StepState::Ready => StartupState::Ready,
                    StepState::Missing => StartupState::Missing,
                    StepState::Fault => StartupState::Fault,
                },
                count: step
                    .count
                    .map_or(-1, |n| i32::try_from(n).unwrap_or(i32::MAX)),
                message: step.message.clone().unwrap_or_default().into(),
            };
        }
        launcher.set_rows(ModelRc::new(VecModel::from(rows)));
    }

    /// Every startup check is done: a check that never answered is skipped.
    fn set_startup_finished(&self) {
        if let Some(launcher) = &self.windows.borrow().launcher {
            launcher.set_finished(true);
        }
    }

    /// Runs `work` on its own thread; `done` gets its answer on the UI thread.
    fn background<T: Send + 'static>(
        &self,
        work: impl FnOnce(&App) -> T + Send + 'static,
        done: impl FnOnce(&Rc<Self>, T) + Send + 'static,
    ) -> bool {
        let app = Arc::clone(&self.app);
        let spawned = std::thread::Builder::new()
            .name("xhape-ui-work".into())
            .spawn(move || {
                let answer = work(&app);
                on_ui(move |shell| done(shell, answer));
            });
        if let Err(err) = spawned {
            log::error!("no thread for the work of a window: {err}");
            return false;
        }
        true
    }

    fn after_launcher(self: &Rc<Self>, next: Result<AfterLauncher, String>) {
        match next {
            Ok(AfterLauncher::Welcome) => self.welcome_after_launcher(),
            // The system asked to open a show: the editor opens it.
            Ok(AfterLauncher::Editor(_)) => {
                let untitled = self.say("project.untitled");
                self.edit_with(
                    move |app| {
                        let path = app.pending_open().path();
                        let mode = path
                            .as_deref()
                            .and_then(|p| xhape_project::read_meta(p).ok())
                            .map_or(ProjectMode::default(), |meta| meta.mode);
                        Ok((open_document(app, path, mode, None, &untitled, false)?, ()))
                    },
                    |shell, ()| shell.hide_launcher(),
                    Self::welcome_after_launcher,
                );
            }
            Err(err) => {
                log::error!("the launcher could not choose a window: {err}");
                self.welcome_after_launcher();
            }
        }
    }

    fn welcome_after_launcher(self: &Rc<Self>) {
        match self.show_welcome() {
            Ok(()) => self.hide_launcher(),
            Err(err) => log::error!("the launcher could not hand over: {err}"),
        }
    }

    fn hide_launcher(&self) {
        if let Some(launcher) = self.windows.borrow_mut().launcher.take() {
            hide(&launcher);
        }
    }

    fn hide_welcome(&self) {
        let mut windows = self.windows.borrow_mut();
        if let Some(welcome) = windows.welcome.take() {
            hide(&welcome);
        }
    }

    fn close_welcome(&self) {
        let busy = self
            .windows
            .borrow()
            .welcome
            .as_ref()
            .is_some_and(WelcomeWindow::get_busy);
        if !busy {
            self.hide_welcome();
        }
    }

    fn current_monitor(&self) -> Option<MonitorHandle> {
        let windows = self.windows.borrow();
        let window = windows
            .welcome
            .as_ref()
            .map(ComponentHandle::window)
            .or_else(|| windows.launcher.as_ref().map(ComponentHandle::window))
            .or_else(|| {
                windows
                    .editor
                    .as_ref()
                    .map(|editor| editor.window().window())
            })
            .or_else(|| windows.vj.as_ref().map(|editor| editor.window().window()))?;
        window
            .with_winit_window(|native| native.current_monitor())
            .flatten()
    }

    pub(crate) fn show_editor_window<W: ComponentHandle + 'static>(
        &self,
        editor: &W,
    ) -> Result<(), PlatformError> {
        let monitor = self.current_monitor();
        show(editor)?;
        windowing::place(editor, monitor, WindowPresentation::Maximized);
        Ok(())
    }

    /// Words of the UI from the first window that is open: every window evaluates the same catalogue.
    fn say(&self, key: &str) -> String {
        let windows = self.windows.borrow();
        let words = if let Some(editor) = &windows.editor {
            editor.window().global::<Words>().invoke_label(key.into())
        } else if let Some(vj) = &windows.vj {
            vj.window().global::<Words>().invoke_label(key.into())
        } else if let Some(welcome) = &windows.welcome {
            welcome.global::<Words>().invoke_label(key.into())
        } else if let Some(launcher) = &windows.launcher {
            launcher.global::<Words>().invoke_label(key.into())
        } else {
            return key.to_owned();
        };
        words.to_string()
    }

    /// Opens the editor on the document `work` loads; `shown` runs when it is up and `failed` when it is not.
    fn edit_with<T: Send + 'static>(
        self: &Rc<Self>,
        work: impl FnOnce(&App) -> Result<(Document, T), OpenFailure> + Send + 'static,
        shown: impl FnOnce(&Rc<Self>, T) + Send + 'static,
        failed: impl FnOnce(&Rc<Self>) + Send + 'static,
    ) {
        self.background(work, |shell, loaded| {
            let opened = loaded.and_then(|(document, extra)| {
                shell.show_editor(document).map_err(OpenFailure::from)?;
                Ok(extra)
            });
            match opened {
                Ok(extra) => shown(shell, extra),
                Err(failure) => {
                    log::error!("the editor did not open: {}", failure.message);
                    // Windows that were up stay up (the launcher gives way to the welcome window), and the answer
                    // comes in a window of its own: a native dialog would wait under the launcher and hold the UI.
                    failed(shell);
                    shell.show_open_error(failure);
                }
            }
        });
    }

    /// Says that a show did not open, in a window over the rest. When the file can open with its incompatible
    /// values reset to their defaults, the window offers it.
    fn show_open_error(self: &Rc<Self>, failure: OpenFailure) {
        let window = match OpenErrorWindow::new() {
            Ok(window) => window,
            Err(err) => {
                log::error!("the error window did not open: {err}");
                return;
            }
        };
        crate::apply_theme!(window);
        let name = failure
            .path
            .as_deref()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        window.set_name(name.into());
        let message = crate::errors::told(&window.global::<crate::Words>(), &failure.message);
        window.set_message(message.into());
        let retry = failure.path.filter(|_| failure.resettable);
        window.set_can_reset(retry.is_some());
        let weak = Rc::downgrade(self);
        window.on_dismiss({
            let weak = weak.clone();
            move || {
                if let Some(shell) = weak.upgrade() {
                    shell.close_open_error();
                }
            }
        });
        window.window().on_close_requested({
            let weak = weak.clone();
            move || {
                if let Some(shell) = weak.upgrade() {
                    shell.close_open_error();
                }
                slint::CloseRequestResponse::KeepWindowShown
            }
        });
        window.on_reset(move || {
            if let Some(shell) = weak.upgrade() {
                shell.close_open_error();
                if let Some(path) = retry.clone() {
                    shell.open_repaired(path);
                }
            }
        });
        if let Err(err) = show(&window) {
            log::error!("the error window did not show: {err}");
            return;
        }
        windowing::place(&window, self.current_monitor(), WindowPresentation::Above);
        // The welcome window stays above the rest too and could cover this one: it waits hidden.
        if let Some(welcome) = &self.windows.borrow().welcome {
            hide(welcome);
        }
        if let Some(old) = self.windows.borrow_mut().open_error.replace(window) {
            hide(&old);
        }
    }

    fn close_open_error(&self) {
        let Some(window) = self.windows.borrow_mut().open_error.take() else {
            return;
        };
        let monitor = self.current_monitor();
        if let Some(welcome) = &self.windows.borrow().welcome {
            // Not `show`: the window is watched since it first opened, and only one watch fits.
            if let Err(err) = welcome.show() {
                log::error!("the welcome window did not show: {err}");
            }
            windowing::place(welcome, monitor, WindowPresentation::Above);
        }
        hide(&window);
    }

    /// Opens the editor on `path` with the values it cannot read reset to their defaults.
    fn open_repaired(self: &Rc<Self>, path: PathBuf) {
        self.set_welcome_busy(true);
        let untitled = self.say("project.untitled");
        self.edit_with(
            move |app| {
                app.window_editor_open(Some(path.clone()), false, None, None)?;
                let mode = xhape_project::read_meta(&path)
                    .map_or(ProjectMode::default(), |meta| meta.mode);
                Ok((
                    open_document(app, Some(path), mode, None, &untitled, true)?,
                    (),
                ))
            },
            |shell, ()| shell.hide_welcome(),
            |shell| shell.set_welcome_busy(false),
        );
    }

    fn show_welcome(self: &Rc<Self>) -> Result<(), String> {
        if self.windows.borrow().welcome.is_some() {
            return Ok(());
        }
        let monitor = self.current_monitor();
        let welcome = WelcomeWindow::new().map_err(|err| err.to_string())?;
        crate::apply_theme!(welcome);
        crate::apply_menu_nav!(welcome);
        welcome.set_version(concat!("v", env!("CARGO_PKG_VERSION")).into());
        let shell = Rc::downgrade(self);
        // Each callback of the window is a method of the shell, found through a weak reference.
        macro_rules! forward {
            ($on:ident, |$shell:ident $(, $arg:ident)*| $body:expr) => {{
                let shell = shell.clone();
                welcome.$on(move |$($arg),*| {
                    if let Some($shell) = shell.upgrade() {
                        $body;
                    }
                });
            }};
        }
        // The window has no API of its own to minimise, maximise or close from the .slint.
        {
            let window = welcome.as_weak();
            welcome.on_minimize(move || {
                if let Some(window) = window.upgrade() {
                    window.window().set_minimized(true);
                }
            });
            let window = welcome.as_weak();
            welcome.on_maximize(move || {
                if let Some(window) = window.upgrade() {
                    let window = window.window();
                    window.set_maximized(!window.is_maximized());
                }
            });
            let window = welcome.as_weak();
            welcome.on_drag_window(move || {
                if let Some(window) = window.upgrade() {
                    use slint::winit_030::WinitWindowAccessor;
                    window.window().with_winit_window(|w| {
                        let _ = w.drag_window();
                    });
                }
            });
            let weak = shell.clone();
            welcome.window().on_close_requested(move || {
                if let Some(shell) = weak.upgrade() {
                    shell.close_welcome();
                }
                slint::CloseRequestResponse::KeepWindowShown
            });
        }
        forward!(on_close_window, |shell| shell.close_welcome());
        forward!(on_open_picker, |shell| shell.pick_and_open());
        forward!(on_open_converter, |shell| shell.open_converter());
        forward!(on_open_show, |shell, path| shell.open_editor(
            Some(PathBuf::from(path.as_str())),
            false,
            None,
            None
        ));
        forward!(on_open_pending, |shell| shell
            .open_editor(None, true, None, None));
        forward!(on_new_show, |shell, vj| {
            let mode = if vj {
                ProjectMode::Vj
            } else {
                ProjectMode::Timeline
            };
            shell.open_editor(None, false, Some(mode), None);
        });
        forward!(on_new_from_template, |shell, id| shell.open_editor(
            None,
            false,
            Some(ProjectMode::Vj),
            Some(id.to_string())
        ));
        forward!(on_forget, |shell, path| {
            let path = PathBuf::from(path.as_str());
            shell.welcome_action(move |app| {
                app.recents_forget(&path);
                Ok(())
            });
        });
        forward!(on_delete_show, |shell, path| {
            let path = PathBuf::from(path.as_str());
            shell
                .welcome_action(move |app| app.project_delete(path).map_err(|err| err.to_string()));
        });
        forward!(on_discard, |shell, id| {
            let id = id.to_string();
            shell.welcome_action(move |app| {
                app.recovery_discard(&id).map_err(|err| err.to_string())
            });
        });
        forward!(on_restore, |shell, id| shell
            .restore_recovery(id.to_string()));
        forward!(on_open_original, |shell, id| shell
            .open_original(id.to_string()));
        if let Some(crash) = crash::last() {
            welcome::set_crash(&welcome, &crash);
        }
        forward!(on_save_report, |shell| shell.save_report());
        welcome.on_report_crash(|| {
            if let Some(crash) = crash::last() {
                links::report(&crash);
            }
        });
        welcome.on_dismiss_crash(crash::dismiss);
        show(&welcome).map_err(|err| err.to_string())?;
        windowing::place(&welcome, monitor, WindowPresentation::Above);
        self.windows.borrow_mut().welcome = Some(welcome);
        self.reload_welcome();
        Ok(())
    }

    /// Fills the lists of the welcome window with what `xhape_app` has now.
    fn reload_welcome(&self) {
        self.background(
            |app| {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_secs());
                let recents = app.recents_list();
                let recoveries = app.recovery_list().unwrap_or_else(|err| {
                    log::warn!("the recovery copies could not be listed: {err}");
                    Vec::new()
                });
                let templates = app.vj_templates_list();
                let pending = app.pending_open().path().and_then(|path| {
                    path.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                });
                (recents, recoveries, templates, pending, now)
            },
            |shell, (recents, recoveries, templates, pending, now)| {
                if let Some(window) = &shell.windows.borrow().welcome {
                    welcome::set_recents(window, &recents, now);
                    window.set_recoveries(welcome::recovery_model(&recoveries));
                    window.set_templates(welcome::template_model(&templates));
                    window.set_pending_name(pending.unwrap_or_default().into());
                }
            },
        );
    }

    /// Runs `work` with the welcome window busy (one action at a time), then lists again.
    /// Opens the window that converts videos to HAP, or brings it forward.
    fn open_converter(self: &Rc<Self>) {
        let existing = self.windows.borrow().converter.clone();
        let converter = match existing {
            Some(converter) => converter,
            None => match crate::converter::Converter::new(Arc::clone(&self.app)) {
                Ok(converter) => {
                    self.windows.borrow_mut().converter = Some(Rc::clone(&converter));
                    converter
                }
                Err(err) => return log::error!("the converter did not open: {err}"),
            },
        };
        let shell = Rc::downgrade(self);
        converter.on_closed(move || {
            if let Some(shell) = shell.upgrade() {
                shell.windows.borrow_mut().converter = None;
            }
        });
        converter.open();
    }

    fn welcome_action(
        self: &Rc<Self>,
        work: impl FnOnce(&App) -> Result<(), String> + Send + 'static,
    ) {
        self.set_welcome_busy(true);
        self.background(work, |shell, result| {
            if let Err(err) = result {
                log::error!("the action failed: {err}");
            }
            shell.set_welcome_busy(false);
            shell.reload_welcome();
        });
    }

    fn set_welcome_busy(&self, busy: bool) {
        if let Some(window) = &self.windows.borrow().welcome {
            window.set_busy(busy);
        }
    }

    /// Asks for a show with the file dialog and opens it.
    fn pick_and_open(self: &Rc<Self>) {
        self.ask_for_file(
            rfd::FileDialog::new().add_filter("Xhape", &["xhape"]),
            |_, dialog| dialog.pick_file(),
            |shell, picked| match picked {
                Some(path) => shell.open_editor(Some(path), false, None, None),
                None => shell.set_welcome_busy(false),
            },
        );
    }

    /// Asks where to save the report of the session that was interrupted, and says where it went.
    fn save_report(self: &Rc<Self>) {
        self.ask_for_file(
            rfd::FileDialog::new()
                .add_filter("Zip", &["zip"])
                .set_file_name("xhape-diagnostics.zip"),
            |app, dialog| {
                let path = dialog.save_file()?;
                Some(app.diagnostics_export(&path).map(|()| path))
            },
            |shell, saved| {
                shell.set_welcome_busy(false);
                if let (Some(saved), Some(welcome)) = (saved, &shell.windows.borrow().welcome) {
                    welcome.set_report_failed(saved.is_err());
                    let path =
                        saved.map_or_else(|_| String::new(), |path| path.display().to_string());
                    welcome.set_report_path(path.into());
                }
            },
        );
    }

    /// Shows `dialog` over the welcome window, which is busy meanwhile. `pick` runs on another thread.
    fn ask_for_file<T: Send + 'static>(
        self: &Rc<Self>,
        dialog: rfd::FileDialog,
        pick: impl FnOnce(&App, rfd::FileDialog) -> T + Send + 'static,
        done: impl FnOnce(&Rc<Self>, T) + Send + 'static,
    ) {
        self.set_welcome_busy(true);
        let windows = self.windows.borrow();
        let Some(welcome) = &windows.welcome else {
            return;
        };
        let dialog = welcome
            .window()
            .with_winit_window(|native| dialog.clone().set_parent(native))
            .unwrap_or(dialog);
        #[cfg(target_os = "linux")]
        windowing::set_gtk_picker_open(welcome.window(), true);
        self.background(
            move |app| pick(app, dialog),
            |shell, picked| {
                #[cfg(target_os = "linux")]
                if let Some(welcome) = &shell.windows.borrow().welcome {
                    windowing::set_gtk_picker_open(welcome.window(), false);
                }
                done(shell, picked);
            },
        );
    }

    /// Replaces the welcome window with the editor on `path` (or the pending file), or on a new show of
    /// the kind `mode`, from the VJ template `template`.
    fn open_editor(
        self: &Rc<Self>,
        path: Option<PathBuf>,
        use_pending: bool,
        mode: Option<ProjectMode>,
        template: Option<String>,
    ) {
        self.set_welcome_busy(true);
        let untitled = self.say("project.untitled");
        self.edit_with(
            move |app| {
                let path = if use_pending {
                    app.pending_open().path()
                } else {
                    path
                };
                app.window_editor_open(path.clone(), false, mode, template.as_deref())?;
                let mode = match &path {
                    Some(path) => xhape_project::read_meta(path)
                        .map_or(ProjectMode::default(), |meta| meta.mode),
                    None => mode.unwrap_or_default(),
                };
                Ok((
                    open_document(app, path, mode, template.as_deref(), &untitled, false)?,
                    (),
                ))
            },
            |shell, ()| shell.hide_welcome(),
            |shell| shell.set_welcome_busy(false),
        );
    }

    /// Opens the editor on a recovery copy.
    fn restore_recovery(self: &Rc<Self>, id: String) {
        self.set_welcome_busy(true);
        let untitled = self.say("project.untitled");
        self.edit_with(
            move |app| {
                app.window_restore_recovery(id)?;
                Ok((
                    load_document(app, None, ProjectMode::default(), None, &untitled)?,
                    (),
                ))
            },
            |shell, ()| shell.hide_welcome(),
            |shell| {
                // The record was claimed for the editor that did not open.
                shell.app.recovery_abandon();
                shell.set_welcome_busy(false);
            },
        );
    }

    /// Opens the project a recovery copy was made from; the copy is dropped once the editor is up.
    fn open_original(self: &Rc<Self>, id: String) {
        self.set_welcome_busy(true);
        let untitled = self.say("project.untitled");
        self.edit_with(
            move |app| {
                let opening = app.window_open_original(id)?;
                let document = load_document(app, None, ProjectMode::default(), None, &untitled)?;
                Ok((document, opening))
            },
            |shell, opening: OriginalOpening| {
                shell.hide_welcome();
                shell.background(
                    move |app| app.window_original_opened(opening),
                    |_, done| {
                        if let Err(err) = done {
                            log::warn!("the recovery copy was not dropped: {err}");
                        }
                    },
                );
            },
            |shell| shell.set_welcome_busy(false),
        );
    }

    pub(crate) fn learned(&self, trigger: xhape_engine::control::MidiTrigger) {
        let slot = self.preferences.borrow();
        let Some(w) = slot
            .as_ref()
            .filter(|w| w.get_learning() && w.window().is_visible())
        else {
            return;
        };
        w.set_learning(false);
        let Some(&(_, action)) =
            xhape_app::control::bindings::ACTIONS.get(w.get_learn_action() as usize)
        else {
            return;
        };
        let app = self.app.clone();
        let weak = w.as_weak();
        w.set_busy(true);
        std::thread::spawn(move || {
            let mut prefs = app.control_view().prefs;
            prefs.midi.assign(trigger, action);
            app.control_set(prefs);
            let _ = weak.upgrade_in_event_loop(|w| {
                w.set_busy(false);
                w.invoke_refresh();
            });
        });
    }

    /// The web remote was switched or its devices changed.
    pub(crate) fn web_changed(self: &Rc<Self>, summary: WebSummary) {
        self.show_web(summary);
        if let Some(window) = self.preferences.borrow().as_ref() {
            window.invoke_web_changed();
        }
    }

    /// Lights the lamp of the status bar of the editor that is open.
    fn show_web(self: &Rc<Self>, summary: WebSummary) {
        let light = |lamp: WebLamp<'_>| {
            lamp.set_on(summary.on);
            lamp.set_waiting(summary.waiting as i32);
            lamp.set_connected(summary.connected as i32);
            let shell = Rc::downgrade(self);
            lamp.on_open(move || {
                if let Some(shell) = shell.upgrade() {
                    shell.preferences(Page::Web);
                }
            });
        };
        let windows = self.windows.borrow();
        if let Some(editor) = &windows.editor {
            light(editor.window().global::<WebLamp>());
        }
        if let Some(editor) = &windows.vj {
            light(editor.window().global::<WebLamp>());
        }
    }

    /// The editor shows another timeline, or its timecode changed: the Preferences that are open say so.
    pub(crate) fn timeline_changed(&self) {
        if let Some(window) = self.preferences.borrow().as_ref() {
            window
                .global::<crate::ProjectOutputs>()
                .invoke_project_changed();
        }
    }

    pub(crate) fn preferences(&self, page: Page) {
        let mut slot = self.preferences.borrow_mut();
        if slot.is_none() {
            match crate::preferences::create(
                self.app.clone(),
                self.windows.borrow().editor.as_ref().map(Rc::downgrade),
                self.windows.borrow().vj.as_ref().map(Rc::downgrade),
            ) {
                Ok(window) => {
                    if let Err(err) = gpu::watch(&window) {
                        log::error!("{err}");
                        return;
                    }
                    *slot = Some(window)
                }
                Err(err) => {
                    log::error!("{err}");
                    return;
                }
            }
        }
        if let Some(window) = slot.as_ref() {
            window.invoke_navigate(page.index());
            let opening = !window.window().is_visible();
            if let Err(err) = window.show() {
                log::error!("{err}");
                return;
            }
            if opening {
                windowing::place(window, self.current_monitor(), WindowPresentation::Above);
            }
            window.invoke_refresh();
        }
    }

    /// Open the shared About overlay in the active CUE or VJ editor.
    pub(crate) fn show_about(self: &Rc<Self>) {
        let windows = self.windows.borrow();
        macro_rules! open_about {
            ($window:expr) => {{
                let about = $window.global::<AboutState>();
                if about.get_visible() {
                    return;
                }
                about.set_version(env!("CARGO_PKG_VERSION").into());
                about.set_midi_preview(self.app.devices_midi_preview());
                if let Some(update) = self.about_update.borrow().clone() {
                    about.set_update(update);
                }
                let shell = Rc::downgrade(self);
                about.on_check_update(move || {
                    if let Some(shell) = shell.upgrade() {
                        shell.check_update();
                    }
                });
                let shell = Rc::downgrade(self);
                about.on_install_update(move || {
                    if let Some(shell) = shell.upgrade() {
                        shell.install_update();
                    }
                });
                let shell = Rc::downgrade(self);
                about.on_open_link(move |name| {
                    if let Some(shell) = shell.upgrade() {
                        let version = shell
                            .about_update
                            .borrow()
                            .as_ref()
                            .map(|update| update.version.to_string())
                            .unwrap_or_default();
                        links::open(&name, &version);
                    }
                });
                about.set_visible(true);
            }};
        }
        if let Some(editor) = &windows.editor {
            open_about!(editor.window());
        } else if let Some(editor) = &windows.vj {
            open_about!(editor.window());
        } else {
            return;
        }
        drop(windows);
        // Reopening the dialog must not restart an ongoing check or installation.
        if !self.update_busy() {
            self.check_update();
        }
    }

    fn update_busy(&self) -> bool {
        self.about_update.borrow().as_ref().is_some_and(|update| {
            matches!(update.step, UpdateStep::Checking | UpdateStep::Installing)
        })
    }

    fn set_update(&self, step: UpdateStep, version: &str, code: &str, progress: f32) {
        let update = UpdateView {
            step,
            version: version.into(),
            code: code.into(),
            progress,
        };
        *self.about_update.borrow_mut() = Some(update.clone());
        let windows = self.windows.borrow();
        if let Some(launcher) = &windows.launcher {
            launcher.set_update(update.clone());
        }
        if let Some(editor) = &windows.editor {
            editor
                .window()
                .global::<AboutState>()
                .set_update(update.clone());
        }
        if let Some(editor) = &windows.vj {
            editor.window().global::<AboutState>().set_update(update);
        }
    }

    fn check_update(self: &Rc<Self>) {
        if self.update_busy() {
            return;
        }
        self.set_update(UpdateStep::Checking, "", "", -1.0);
        self.background(
            |app| app.update_check(),
            |shell, found| match found {
                Ok(Some(release)) => {
                    shell.set_update(UpdateStep::Available, &release.version, "", -1.0);
                }
                Ok(None) => shell.set_update(UpdateStep::Current, "", "", -1.0),
                Err(err) => shell.set_update(UpdateStep::Failed, "", &update_code(&err), -1.0),
            },
        );
    }

    fn install_update(self: &Rc<Self>) {
        if self.update_busy() {
            return;
        }
        let version = self
            .about_update
            .borrow()
            .as_ref()
            .map(|update| update.version.to_string())
            .unwrap_or_default();
        if version.is_empty() {
            return;
        }
        self.set_update(UpdateStep::Installing, &version, "", -1.0);
        let shown = version.clone();
        self.background(
            move |app| {
                let mut received = 0_u64;
                app.update_install(|chunk, total| {
                    received += chunk as u64;
                    let progress = total.filter(|total| *total > 0).map_or(-1.0, |total| {
                        (received as f64 / total as f64).min(1.0) as f32
                    });
                    let version = shown.clone();
                    on_ui(move |shell| {
                        shell.set_update(UpdateStep::Installing, &version, "", progress);
                    });
                })
            },
            move |shell, installed| {
                // On success the app restarts, so there is no state to come back to.
                if let Err(err) = installed {
                    shell.set_update(UpdateStep::Failed, &version, &update_code(&err), -1.0);
                }
            },
        );
    }

    /// Opens the editor on `document`, the show `xhape_app` readied for it.
    fn show_editor(self: &Rc<Self>, document: Document) -> Result<(), String> {
        log::info!("opening the editor on {:?}", document.project().name);
        if document.project().mode == ProjectMode::Vj {
            let editor = VjEditor::open(self, Arc::clone(&self.app), document)?;
            self.close_editors();
            self.windows.borrow_mut().vj = Some(editor.clone());
            editor.start();
        } else {
            let editor = CueEditor::open(self, Arc::clone(&self.app), document)?;
            self.close_editors();
            self.windows.borrow_mut().editor = Some(editor.clone());
            editor.start();
        }
        // Opening the server of the remote may take a while, and it is asked for with it locked.
        self.background(App::web_summary, Self::show_web);
        self.app.pending_open().take();
        Ok(())
    }

    fn close_editors(&self) {
        self.close_tools();
        let (cue, vj) = {
            let mut windows = self.windows.borrow_mut();
            (windows.editor.take(), windows.vj.take())
        };
        if let Some(editor) = cue {
            hide(editor.window());
        }
        if let Some(editor) = vj {
            hide(editor.window());
        }
    }

    pub(crate) fn changing_project(&self) -> bool {
        self.changing_project.get()
    }

    /// Does `then` once the tools of the editor can be closed: a graph with changes that were not saved asks first.
    fn leave_tools(self: &Rc<Self>, then: impl FnOnce(&Rc<Self>) + Send + 'static) {
        if self.changing_project() || self.asking_to_leave.get() {
            return;
        }
        let graph = self.windows.borrow().graph.clone();
        let Some(question) = graph.and_then(|graph| graph.unsaved_question()) else {
            return then(self);
        };
        let asked = self.background(
            move |_| matches!(question.show(), rfd::MessageDialogResult::Ok),
            |shell, leave| {
                shell.asking_to_leave.set(false);
                if leave && !shell.changing_project() {
                    then(shell);
                }
            },
        );
        self.asking_to_leave.set(asked);
    }

    /// The tools of the editor go with it.
    fn close_tools(&self) {
        if let Some(window) = self.preferences.take() {
            window.invoke_done();
        }
        let graph = self.windows.borrow_mut().graph.take();
        if let Some(graph) = graph {
            graph.close();
        }
    }

    /// The Graph Editor window, which only a VJ show has.
    pub(crate) fn open_graph(self: &Rc<Self>) {
        if self.changing_project() {
            return;
        }
        if !self.app.project_is_vj() {
            log::warn!("the Graph Editor requires an open VJ project");
            return;
        }
        let (graph, project_work) = {
            let windows = self.windows.borrow();
            (
                windows.graph.clone(),
                windows.vj.as_ref().map(|editor| editor.project_work()),
            )
        };
        let Some(project_work) = project_work else {
            return;
        };
        let graph = match graph {
            Some(graph) => graph,
            None => match GraphEditor::new(self, Arc::clone(&self.app), project_work) {
                Ok(graph) => {
                    self.windows.borrow_mut().graph = Some(graph.clone());
                    graph
                }
                Err(err) => return log::error!("the Graph Editor did not open: {err}"),
            },
        };
        if let Err(err) = graph.show() {
            log::error!("the Graph Editor did not open: {err}");
        }
    }

    pub(crate) fn graph_changed(&self) {
        let graph = self.windows.borrow().graph.clone();
        if let Some(graph) = graph {
            graph.load_library();
        }
    }

    /// Replaces the current editor only after the next document has been opened.
    pub(crate) fn replace_editor(
        self: &Rc<Self>,
        project: Arc<ProjectWork>,
        make: impl FnOnce(&App, &ProjectRevision) -> Result<Option<Document>, String> + Send + 'static,
    ) {
        self.leave_tools(|shell| {
            shell.change_editor(project, make, |shell, document| {
                if let Err(err) = shell.show_editor(document) {
                    shell.show_welcome()?;
                    shell.close_editors();
                    return Err(err);
                }
                Ok(())
            });
        });
    }

    /// Replaces the editor with the welcome window once the show can be left.
    pub(crate) fn leave_editor(self: &Rc<Self>, project: Arc<ProjectWork>) {
        self.leave_tools(|shell| shell.close_editor(project));
    }

    fn close_editor(self: &Rc<Self>, project: Arc<ProjectWork>) {
        if let Err(err) = self.show_welcome() {
            self.project_change_failed(&err);
            return;
        }
        self.set_welcome_busy(true);
        self.change_editor(
            project,
            |app, expected| {
                let _closing = app.window_editor_closing()?;
                app.window_editor_closed_at(Some(expected))?;
                Ok(Some(()))
            },
            |shell, ()| {
                shell.close_editors();
                shell.set_welcome_busy(false);
                Ok(())
            },
        );
    }

    fn project_change_failed(&self, err: &str) {
        log::warn!("the editor could not change projects: {err}");
        let windows = self.windows.borrow();
        if let Some(editor) = &windows.vj {
            let window = editor.window();
            let message = crate::errors::told(&window.global::<crate::Words>(), err);
            window.global::<crate::VjData>().set_message(message.into());
        } else if let Some(editor) = &windows.editor {
            let window = editor.window();
            let message = crate::errors::told(&window.global::<crate::Words>(), err);
            window
                .global::<crate::TimelineData>()
                .set_message(message.into());
        }
    }

    fn change_editor<T: Send + 'static>(
        self: &Rc<Self>,
        project: Arc<ProjectWork>,
        work: impl FnOnce(&App, &ProjectRevision) -> Result<Option<T>, String> + Send + 'static,
        finish: impl FnOnce(&Rc<Self>, T) -> Result<(), String> + Send + 'static,
    ) {
        if self.changing_project.replace(true) {
            return;
        }
        let closing = self.windows.borrow().welcome.is_some();
        let expected = {
            let session = self
                .app
                .session()
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let (id, revision) = session.recovery_revision();
            (id.to_owned(), revision)
        };
        let spawned = self.background(
            move |app| project.transition(|| work(app, &expected)),
            move |shell, result| {
                shell.changing_project.set(false);
                match result {
                    Ok(Some(value)) => {
                        if let Err(err) = finish(shell, value) {
                            shell.project_change_failed(&err);
                        }
                    }
                    Ok(None) | Err(_) if closing => {
                        shell.hide_welcome();
                        if let Err(err) = result {
                            shell.project_change_failed(&err);
                        }
                    }
                    Err(err) => shell.project_change_failed(&err),
                    Ok(None) => {}
                }
            },
        );
        if !spawned {
            self.changing_project.set(false);
            if closing {
                self.hide_welcome();
            }
        }
    }
}

/// The code the About window words an update failure by: the two the backend names, or the updater's own words.
fn update_code(err: &UpdateError) -> String {
    match err {
        UpdateError::Playing => "updatePlaying".into(),
        UpdateError::NothingPending => "updateNothingPending".into(),
        UpdateError::Updater(words) => words.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_or_failed_project_change_keeps_its_workers_active() {
        let project = ProjectWork::default();
        assert_eq!(project.transition(|| Ok(None::<()>)), Ok(None));
        assert!(
            project
                .transition::<()>(|| Err("open failed".into()))
                .is_err()
        );
        assert_eq!(project.run(|| 42), Some(42));
    }

    #[test]
    fn project_change_waits_for_work_and_rejects_work_from_the_old_editor() {
        let project = ProjectWork::default();
        let (entered, running) = mpsc::channel();
        let (finish, release) = mpsc::channel();
        let (changed, transition) = mpsc::channel();
        std::thread::scope(|threads| {
            threads.spawn(|| {
                project.run(move || {
                    entered.send(()).unwrap();
                    release.recv().unwrap();
                });
            });
            running.recv().unwrap();
            threads.spawn(|| {
                let retired = project.transition(|| Ok(Some(())));
                changed.send(retired).unwrap();
            });
            assert!(transition.try_recv().is_err());
            finish.send(()).unwrap();
            assert_eq!(transition.recv().unwrap(), Ok(Some(())));
        });
        assert!(!project.active());
        assert_eq!(project.run(|| 42), None);
    }

    #[test]
    fn closing_the_welcome_leaves_no_window_to_reuse() {
        i_slint_backend_testing::init_no_event_loop();
        let shell = Shell::install(Arc::new(App::new(xhape_app::Paths {
            data: PathBuf::new(),
            logs: PathBuf::new(),
            cache: PathBuf::new(),
        })));
        let welcome = WelcomeWindow::new().unwrap();
        welcome.show().unwrap();
        let weak = welcome.as_weak();
        shell.windows.borrow_mut().welcome = Some(welcome);

        shell.set_welcome_busy(true);
        shell.close_welcome();
        assert!(weak.upgrade().is_some());

        shell.set_welcome_busy(false);
        shell.close_welcome();
        assert!(weak.upgrade().is_none());
    }
}
