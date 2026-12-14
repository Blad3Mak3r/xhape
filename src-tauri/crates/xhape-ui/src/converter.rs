//! The converter window of the welcome screen: videos picked from disk get a HAP copy beside them, outside of any
//! show. `App::video_convert_file` writes the copy and announces its progress; the window lists the files, converts
//! them one at a time and says where each copy went.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, VecModel};
use xhape_app::App;
use xhape_app::video::ConvertProgress;

use crate::{ConverterRow, ConverterWindow, Words};

/// The extensions the file dialog offers.
const VIDEOS: [&str; 13] = [
    "mp4", "mov", "mkv", "avi", "webm", "m4v", "mpg", "mpeg", "wmv", "flv", "ts", "m2ts", "mxf",
];

struct File {
    path: PathBuf,
    detail: String,
    /// 0 waiting, 1 converted, 2 failed.
    state: i32,
    note: String,
}

struct Running {
    at: usize,
    percent: i32,
}

#[derive(Default)]
struct State {
    files: Vec<File>,
    running: Option<Running>,
}

pub struct Converter {
    window: ConverterWindow,
    app: Arc<App>,
    state: RefCell<State>,
    closed: RefCell<Option<Box<dyn Fn()>>>,
}

fn name(path: &std::path::Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

impl Converter {
    pub fn new(app: Arc<App>) -> Result<Rc<Self>, String> {
        let window = ConverterWindow::new().map_err(|err| err.to_string())?;
        crate::apply_theme!(window);
        let this = Rc::new(Self {
            window,
            app,
            state: RefCell::default(),
            closed: RefCell::default(),
        });
        let weak = Rc::downgrade(&this);
        this.window.on_add_files({
            let weak = weak.clone();
            move || {
                if let Some(this) = weak.upgrade() {
                    this.add_files();
                }
            }
        });
        this.window.on_convert({
            let weak = weak.clone();
            move |at| {
                if let Some(this) = weak.upgrade() {
                    this.start(at);
                }
            }
        });
        this.window
            .on_stopped(xhape_app::video::files::video_convert_cancel);
        this.window.window().on_close_requested({
            let weak = weak.clone();
            move || {
                if let Some(this) = weak.upgrade() {
                    this.close();
                }
                slint::CloseRequestResponse::HideWindow
            }
        });
        this.window.on_close_window({
            let weak = weak.clone();
            move || {
                if let Some(this) = weak.upgrade() {
                    this.close();
                    let _ = this.window.hide();
                }
            }
        });
        // The window has no API of its own to minimise, maximise or drag from the .slint.
        let window = this.window.as_weak();
        this.window.on_minimize({
            let window = window.clone();
            move || {
                if let Some(window) = window.upgrade() {
                    window.window().set_minimized(true);
                }
            }
        });
        this.window.on_maximize({
            let window = window.clone();
            move || {
                if let Some(window) = window.upgrade() {
                    let window = window.window();
                    window.set_maximized(!window.is_maximized());
                }
            }
        });
        this.window.on_drag_window(move || {
            if let Some(window) = window.upgrade() {
                use slint::winit_030::WinitWindowAccessor;
                window.window().with_winit_window(|w| {
                    let _ = w.drag_window();
                });
            }
        });
        Ok(this)
    }

    /// What to do once the window is closed.
    pub fn on_closed(&self, closed: impl Fn() + 'static) {
        *self.closed.borrow_mut() = Some(Box::new(closed));
    }

    /// The window is going away: a conversion that runs is cancelled, and the shell lets go of it.
    fn close(&self) {
        if self.state.borrow().running.is_some() {
            xhape_app::video::files::video_convert_cancel();
        }
        if let Some(closed) = self.closed.borrow().as_ref() {
            closed();
        }
    }

    pub fn open(&self) {
        self.sync();
        if let Err(err) = self.window.show() {
            log::error!("the converter did not open: {err}");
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

    fn add_files(self: &Rc<Self>) {
        let Some(paths) = rfd::FileDialog::new()
            .add_filter(self.say("vj.convert.title"), &VIDEOS)
            .pick_files()
        else {
            return;
        };
        let mut state = self.state.borrow_mut();
        for path in paths {
            if state.files.iter().any(|file| file.path == path) {
                continue;
            }
            let detail = xhape_app::video::files::video_file_detail(&path).unwrap_or_default();
            state.files.push(File {
                path,
                detail,
                state: 0,
                note: String::new(),
            });
        }
        drop(state);
        self.sync();
    }

    fn start(self: &Rc<Self>, at: i32) {
        let Ok(at) = usize::try_from(at) else {
            return;
        };
        let path = {
            let mut state = self.state.borrow_mut();
            if state.running.is_some() {
                return;
            }
            let Some(file) = state.files.get_mut(at) else {
                return;
            };
            file.note.clear();
            file.state = 0;
            let path = file.path.clone();
            state.running = Some(Running { at, percent: 0 });
            path
        };
        self.sync();
        let app = Arc::clone(&self.app);
        let spawned = std::thread::Builder::new()
            .name("xhape-convert".into())
            .spawn(move || {
                let result = app.video_convert_file(&path).map_err(|err| err.to_string());
                crate::shell::on_converter(move |this| this.finished(at, result));
            });
        if let Err(err) = spawned {
            log::error!("no thread to convert a video: {err}");
            self.state.borrow_mut().running = None;
            self.sync();
        }
    }

    fn finished(self: &Rc<Self>, at: usize, result: Result<PathBuf, String>) {
        let (state, note) = match result {
            Ok(copy) => (1, self.say1("convert.done", &copy.to_string_lossy())),
            Err(err) if err.starts_with("media.error.") => (2, self.say(&err)),
            Err(err) => (2, err),
        };
        {
            let mut shared = self.state.borrow_mut();
            shared.running = None;
            if let Some(file) = shared.files.get_mut(at) {
                file.state = state;
                file.note = note;
            }
        }
        self.sync();
    }

    /// How far the conversion has got.
    pub fn progress(&self, progress: &ConvertProgress) {
        let percent = i32::try_from(progress.done * 100 / progress.total.max(1)).unwrap_or(100);
        let mut state = self.state.borrow_mut();
        let Some(run) = state.running.as_mut() else {
            return;
        };
        run.percent = percent;
        drop(state);
        self.window.set_percent(percent);
    }

    fn sync(&self) {
        let window = &self.window;
        window.set_heading(self.say("vj.convert.title").into());
        window.set_body(self.say("vj.convert.body").into());
        window.set_empty(self.say("convert.empty").into());
        window.set_add(self.say("convert.add").into());
        window.set_action(self.say("vj.convert.action").into());
        window.set_stop(self.say("dialog.cancel").into());
        let state = self.state.borrow();
        let rows: Vec<ConverterRow> = state
            .files
            .iter()
            .map(|file| ConverterRow {
                name: name(&file.path).into(),
                detail: file.detail.clone().into(),
                state: file.state,
                note: file.note.clone().into(),
            })
            .collect();
        window.set_rows(ModelRc::new(VecModel::from(rows)));
        match &state.running {
            Some(run) => {
                let shown = state
                    .files
                    .get(run.at)
                    .map_or_else(String::new, |f| name(&f.path));
                window.set_running(self.say1("vj.convert.running", &shown).into());
                window.set_percent(run.percent);
            }
            None => window.set_running("".into()),
        }
    }
}
