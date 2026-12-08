//! The windows of the app and which one replaces which, with the decisions
//! `xhape_app::windows` takes for the Tauri app.
//!
//! The next window is always shown before the previous one is hidden, so the app never has zero
//! windows and never quits in between. Every `xhape_app` call blocks, so it runs on a thread of its
//! own and its answer comes back to the event loop.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use slint::{CloseRequestResponse, ComponentHandle, PlatformError};
use xhape_app::App;
use xhape_app::windows::AfterLauncher;

use crate::{
    AdvancedOutputWindow, EditorWindow, GraphWindow, LauncherWindow, WelcomeWindow, gpu, language,
};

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
        self.background(
            |app| {
                app.startup_run();
                app.window_after_launcher()
            },
            Self::after_launcher,
        );
        Ok(())
    }

    /// Shows which startup check was announced last.
    pub fn set_startup_step(&self, step: i32) {
        if let Some(launcher) = &self.windows.borrow().launcher {
            launcher.set_step(step);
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
        welcome.on_new_show(move || {
            if let Some(shell) = shell.upgrade() {
                shell.background(
                    |app| app.window_editor_open(None, false, None, None),
                    |shell, route| match route.and_then(|route| shell.show_editor(&route)) {
                        Ok(()) => shell.windows.borrow_mut().welcome = None,
                        Err(err) => log::error!("the editor did not open: {err}"),
                    },
                );
            }
        });
        show(&welcome).map_err(|err| err.to_string())?;
        self.windows.borrow_mut().welcome = Some(welcome);
        Ok(())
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

    /// Replaces the editor with the welcome window once the show can be left.
    fn close_editor(self: &Rc<Self>) {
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
