//! The windows of the app and which one replaces which, with the decisions
//! `xhape_app::windows` takes for the Tauri app.
//!
//! The next window is always shown before the previous one is hidden, so the app never has zero
//! windows and never quits in between. Every `xhape_app` call blocks, so it runs on a thread of its
//! own and its answer comes back to the event loop.

use std::cell::{OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, PlatformError, VecModel};
use xhape_app::App;
use xhape_app::startup::{Step, StepId, StepState};
use xhape_app::update::UpdateError;
use xhape_app::windows::{AfterLauncher, OriginalOpening};
use xhape_project::ProjectMode;

use crate::{
    AboutWindow, AdvancedOutputWindow, EditorWindow, GraphWindow, LauncherWindow, StartupRow,
    StartupState, UpdateStep, UpdateView, WelcomeWindow, gpu, language, links, welcome,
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

#[derive(Default)]
struct Windows {
    launcher: Option<LauncherWindow>,
    welcome: Option<WelcomeWindow>,
    editor: Option<EditorWindow>,
    about: Option<AboutWindow>,
    graph: Option<GraphWindow>,
    advanced_output: Option<AdvancedOutputWindow>,
}

pub struct Shell {
    app: Arc<App>,
    windows: RefCell<Windows>,
}

/// Shows a window, watching for the wgpu device it renders with.
fn show<W: ComponentHandle>(window: &W) -> Result<(), PlatformError> {
    gpu::watch(window)?;
    window.show()
}

impl Shell {
    /// Makes the shell the one `on_ui` reaches. Call it on the UI thread, once.
    pub fn install(app: Arc<App>) -> Rc<Self> {
        let shell = Rc::new(Self {
            app,
            windows: RefCell::default(),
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
        // Once a component exists; the language is read where it blocks nothing.
        self.background(
            |app| app.preferences_get().ok().and_then(|prefs| prefs.locale),
            |_, locale| language::select(locale),
        );
        show(&launcher)?;
        self.windows.borrow_mut().launcher = Some(launcher);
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
                std::thread::sleep(MIN_VISIBLE.saturating_sub(begun.elapsed()));
                app.window_after_launcher()
            },
            Self::after_launcher,
        );
        Ok(())
    }

    /// Shows what one startup check announced.
    pub fn set_startup_step(&self, step: &Step) {
        let Some(launcher) = &self.windows.borrow().launcher else {
            return;
        };
        let index = match step.id {
            StepId::Audio => 0,
            StepId::Midi => 1,
            StepId::Ltc => 2,
            StepId::Mtc => 3,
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
    ) {
        let app = Arc::clone(&self.app);
        let spawned = std::thread::Builder::new()
            .name("xhape-ui-work".into())
            .spawn(move || {
                let answer = work(&app);
                on_ui(move |shell| done(shell, answer));
            });
        if let Err(err) = spawned {
            log::error!("no thread for the work of a window: {err}");
        }
    }

    fn after_launcher(self: &Rc<Self>, next: Result<AfterLauncher, String>) {
        let shown = match next {
            Ok(AfterLauncher::Welcome) => self.show_welcome(),
            Ok(AfterLauncher::Editor(route)) => self.show_editor(&route),
            Err(err) => Err(err),
        };
        match shown {
            Ok(()) => self.windows.borrow_mut().launcher = None,
            Err(err) => log::error!("the launcher could not hand over: {err}"),
        }
    }

    fn show_welcome(self: &Rc<Self>) -> Result<(), String> {
        let welcome = WelcomeWindow::new().map_err(|err| err.to_string())?;
        crate::apply_theme!(welcome);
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
        forward!(on_about, |shell| shell.show_about());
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
            let window = welcome.as_weak();
            welcome.on_close_window(move || {
                if let Some(window) = window.upgrade() {
                    let _ = window.hide();
                }
            });
        }
        forward!(on_open_picker, |shell| shell.pick_and_open());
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
        show(&welcome).map_err(|err| err.to_string())?;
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
                    window.set_recents(welcome::recent_model(&recents, now));
                    window.set_recoveries(welcome::recovery_model(&recoveries));
                    window.set_templates(welcome::template_model(&templates));
                    window.set_pending_name(pending.unwrap_or_default().into());
                }
            },
        );
    }

    /// Runs `work` with the welcome window busy (one action at a time), then lists again.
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
        self.set_welcome_busy(true);
        self.background(
            |_| {
                rfd::FileDialog::new()
                    .add_filter("Xhape", &["xhape"])
                    .pick_file()
            },
            |shell, picked| match picked {
                Some(path) => shell.open_editor(Some(path), false, None, None),
                None => shell.set_welcome_busy(false),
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
        self.background(
            move |app| app.window_editor_open(path, use_pending, mode, template.as_deref()),
            |shell, route| match route.and_then(|route| shell.show_editor(&route)) {
                Ok(()) => shell.windows.borrow_mut().welcome = None,
                Err(err) => {
                    log::error!("the editor did not open: {err}");
                    shell.set_welcome_busy(false);
                }
            },
        );
    }

    /// Opens the editor on a recovery copy.
    fn restore_recovery(self: &Rc<Self>, id: String) {
        self.set_welcome_busy(true);
        self.background(
            move |app| app.window_restore_recovery(id),
            |shell, route| match route.and_then(|route| shell.show_editor(&route)) {
                Ok(()) => shell.windows.borrow_mut().welcome = None,
                Err(err) => {
                    // The record was claimed for the editor that did not open.
                    shell.app.recovery_abandon();
                    log::error!("the recovery copy did not open: {err}");
                    shell.set_welcome_busy(false);
                }
            },
        );
    }

    /// Opens the project a recovery copy was made from; the copy is dropped once the editor is up.
    fn open_original(self: &Rc<Self>, id: String) {
        self.set_welcome_busy(true);
        self.background(
            move |app| app.window_open_original(id),
            |shell, opening: Result<OriginalOpening, String>| {
                let shown = opening.and_then(|opening| {
                    shell.show_editor(&opening.url)?;
                    Ok(opening)
                });
                match shown {
                    Ok(opening) => {
                        shell.windows.borrow_mut().welcome = None;
                        shell.background(
                            move |app| app.window_original_opened(opening),
                            |_, done| {
                                if let Err(err) = done {
                                    log::warn!("the recovery copy was not dropped: {err}");
                                }
                            },
                        );
                    }
                    Err(err) => {
                        log::error!("the original project did not open: {err}");
                        shell.set_welcome_busy(false);
                    }
                }
            },
        );
    }

    /// The About window, which also looks for an update, as asking which build this is asks whether it is the latest.
    pub fn show_about(self: &Rc<Self>) {
        if self.windows.borrow().about.is_none() {
            match AboutWindow::new() {
                Ok(window) => {
                    crate::apply_theme!(window);
                    window.set_version(env!("CARGO_PKG_VERSION").into());
                    self.install_about(&window);
                    self.windows.borrow_mut().about = Some(window);
                }
                Err(err) => return log::error!("About did not open: {err}"),
            }
        }
        let windows = self.windows.borrow();
        if let Some(window) = &windows.about {
            if let Err(err) = show(window) {
                return log::error!("About did not open: {err}");
            }
            drop(windows);
            self.check_update();
        }
    }

    fn install_about(self: &Rc<Self>, window: &AboutWindow) {
        let shell = Rc::downgrade(self);
        window.on_check_update({
            let shell = shell.clone();
            move || {
                if let Some(shell) = shell.upgrade() {
                    shell.check_update();
                }
            }
        });
        window.on_install_update({
            let shell = shell.clone();
            move || {
                if let Some(shell) = shell.upgrade() {
                    shell.install_update();
                }
            }
        });
        let weak = window.as_weak();
        window.on_open_link(move |name| {
            let version = weak
                .upgrade()
                .map(|window| window.get_update().version.to_string())
                .unwrap_or_default();
            links::open(&name, &version);
        });
        let weak = window.as_weak();
        window.on_close_requested(move || {
            if let Some(window) = weak.upgrade() {
                let _ = window.hide();
            }
        });
    }

    fn set_update(&self, step: UpdateStep, version: &str, code: &str, progress: f32) {
        if let Some(window) = &self.windows.borrow().about {
            window.set_update(UpdateView {
                step,
                version: version.into(),
                code: code.into(),
                progress,
            });
        }
    }

    fn check_update(self: &Rc<Self>) {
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
        let version = self
            .windows
            .borrow()
            .about
            .as_ref()
            .map(|window| window.get_update().version.to_string())
            .unwrap_or_default();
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

    /// Opens the editor for `route`, the place `xhape_app` readied it for. The editor of the Slint
    /// UI reads what to open from the session; the route only tells the kind of show.
    fn show_editor(self: &Rc<Self>, route: &str) -> Result<(), String> {
        log::info!("opening the editor at {route}");
        let editor = EditorWindow::new().map_err(|err| err.to_string())?;
        crate::apply_theme!(editor);
        let shell = Rc::downgrade(self);
        editor.on_open_graph({
            let shell = shell.clone();
            move || {
                if let Some(shell) = shell.upgrade() {
                    shell.open_graph();
                }
            }
        });
        editor.on_open_advanced_output({
            let shell = shell.clone();
            move || {
                if let Some(shell) = shell.upgrade() {
                    shell.open_advanced_output();
                }
            }
        });
        editor.on_close_editor({
            let shell = shell.clone();
            move || {
                if let Some(shell) = shell.upgrade() {
                    shell.close_editor();
                }
            }
        });
        editor.on_save_and_close({
            let shell = shell.clone();
            move || {
                if let Some(shell) = shell.upgrade() {
                    shell.save_and_leave();
                }
            }
        });
        editor.on_discard_and_close({
            let shell = shell.clone();
            move || {
                if let Some(shell) = shell.upgrade() {
                    shell.leave_editor();
                }
            }
        });
        // Its tools belong to the editor: they go with it.
        editor.window().on_close_requested({
            let shell = shell.clone();
            move || {
                if let Some(shell) = shell.upgrade() {
                    let mut windows = shell.windows.borrow_mut();
                    windows.graph = None;
                    windows.advanced_output = None;
                }
                CloseRequestResponse::HideWindow
            }
        });
        show(&editor).map_err(|err| err.to_string())?;
        self.app.pending_open().take();
        self.windows.borrow_mut().editor = Some(editor);
        Ok(())
    }

    /// The Graph Editor window, which only a VJ show has.
    fn open_graph(self: &Rc<Self>) {
        if !self.app.project_is_vj() {
            log::warn!("the Graph Editor requires an open VJ project");
            return;
        }
        let mut windows = self.windows.borrow_mut();
        if windows.graph.is_none() {
            match GraphWindow::new() {
                Ok(window) => {
                    crate::apply_theme!(window);
                    windows.graph = Some(window);
                }
                Err(err) => return log::error!("the Graph Editor did not open: {err}"),
            }
        }
        if let Some(Err(err)) = windows.graph.as_ref().map(show) {
            log::error!("the Graph Editor did not open: {err}");
        }
    }

    fn open_advanced_output(self: &Rc<Self>) {
        if !self.app.project_is_vj() {
            log::warn!("the advanced output requires an open VJ project");
            return;
        }
        let mut windows = self.windows.borrow_mut();
        if windows.advanced_output.is_none() {
            match AdvancedOutputWindow::new() {
                Ok(window) => {
                    crate::apply_theme!(window);
                    windows.advanced_output = Some(window);
                }
                Err(err) => return log::error!("the advanced output did not open: {err}"),
            }
        }
        if let Some(Err(err)) = windows.advanced_output.as_ref().map(show) {
            log::error!("the advanced output did not open: {err}");
        }
    }

    /// Leaves the show: asks first when it has unsaved changes.
    fn close_editor(self: &Rc<Self>) {
        self.background(
            |app| {
                let document = app.project_document().ok().flatten()?;
                (document.project != document.baseline).then_some(document.project.name)
            },
            |shell, unsaved| match unsaved {
                Some(name) => {
                    if let Some(editor) = &shell.windows.borrow().editor {
                        editor.set_show_name(name.into());
                        editor.set_asking_unsaved(true);
                    }
                }
                None => shell.leave_editor(),
            },
        );
    }

    /// Saves the show, asking where when it never was saved, and leaves it.
    fn save_and_leave(self: &Rc<Self>) {
        self.background(
            |app| {
                let Some(document) = app.project_document().ok().flatten() else {
                    return Ok(());
                };
                let path = document.path.or_else(|| {
                    rfd::FileDialog::new()
                        .add_filter("Xhape", &["xhape"])
                        .set_file_name(format!("{}.xhape", document.project.name))
                        .save_file()
                });
                // No path is a dialog that was cancelled: the show stays open.
                let path = path.ok_or_else(|| "the save was cancelled".to_string())?;
                app.project_save(document.project, path)
                    .map(drop)
                    .map_err(|err| err.to_string())
            },
            |shell, saved| match saved {
                Ok(()) => shell.leave_editor(),
                Err(err) => log::warn!("the editor stays open: {err}"),
            },
        );
    }

    /// Replaces the editor with the welcome window once the show can be left.
    fn leave_editor(self: &Rc<Self>) {
        self.background(
            |app| {
                let _closing = app.window_editor_closing()?;
                app.window_editor_closed()
            },
            |shell, closed| match closed.and_then(|()| shell.show_welcome()) {
                Ok(()) => {
                    let mut windows = shell.windows.borrow_mut();
                    windows.graph = None;
                    windows.advanced_output = None;
                    windows.editor = None;
                }
                Err(err) => log::warn!("the editor stays open: {err}"),
            },
        );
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
