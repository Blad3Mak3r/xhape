//! Adapts the graph draft, its canvas and the project library to the Slint window.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
use std::time::Duration;

use slint::{ComponentHandle, Image, Model, ModelRc, Timer, TimerMode, VecModel};
use xhape_app::graph::{
    self, MediaAsset,
    canvas::{self, Canvas, Hit, Point, Viewport},
};
use xhape_app::{App, video::MonitorFrame};
use xhape_project::graph::{
    CanvasClipboard, CanvasEdit, Macro, Node, NodeKind, NodeMedia, Patch, PatchKind, ValueType,
};

use crate::shell::{ProjectWork, Shell};
use crate::{
    GraphItem, GraphParameter, GraphPatchRow, GraphPort, GraphWindow, GraphWire, MenuEntry, Words,
};

#[derive(Default)]
struct Draft {
    patch: Option<Patch>,
    saved: Option<Patch>,
    selection: Vec<String>,
    scope: Option<String>,
    clipboard: Option<CanvasClipboard>,
    past: Vec<Patch>,
    future: Vec<Patch>,
}

impl Draft {
    fn dirty(&self) -> bool {
        self.patch.is_some() && self.patch != self.saved
    }

    fn set(&mut self, patch: Patch) {
        if let Some(old) = self.patch.replace(patch) {
            self.past.push(old);
            self.future.clear();
        }
    }

    fn step(&mut self, undo: bool) {
        let (from, to) = if undo {
            (&mut self.past, &mut self.future)
        } else {
            (&mut self.future, &mut self.past)
        };
        if let Some(next) = from.pop() {
            if let Some(old) = self.patch.replace(next) {
                to.push(old);
            }
            self.scope = None;
            self.selection.clear();
        }
    }
}

enum Pick {
    Node(NodeKind),
    Macro(String),
}

/// What to do once the person has answered the question the window is showing.
enum Resume {
    Choice(String, i32),
    Action(String),
    Close,
    DeleteMacro,
    RemoveGraph,
}

enum Gesture {
    Pan,
    Move(Point),
    Wire(Point),
    Marquee(Point),
}

#[derive(Default)]
struct CanvasState {
    view: Viewport,
    size: Point,
    fit_pending: bool,
    pointer: Point,
    gesture: Option<Gesture>,
    connection: Option<(String, Point)>,
    add_at: Option<Point>,
}

pub struct GraphEditor {
    pub window: GraphWindow,
    shell: Weak<Shell>,
    project_work: Arc<ProjectWork>,
    app: Arc<App>,
    project: Option<String>,
    draft: RefCell<Draft>,
    canvas: RefCell<CanvasState>,
    patches: RefCell<Vec<Patch>>,
    macros: RefCell<Vec<Macro>>,
    media: RefCell<Vec<MediaAsset>>,
    /// The cameras and NDI sources, as `(name, label)`, listed off the UI thread each time a live
    /// input node is selected; the node they were last listed for.
    devices: Arc<Mutex<Vec<(String, String)>>>,
    devices_for: RefCell<Option<String>>,
    presets: Vec<&'static Patch>,
    picks: RefCell<Vec<Pick>>,
    macro_pick: RefCell<Option<String>>,
    search: RefCell<String>,
    active: RefCell<BTreeMap<PatchKind, String>>,
    images: RefCell<BTreeMap<String, Image>>,
    items: Rc<VecModel<GraphItem>>,
    visible_viewers: RefCell<Vec<(String, usize)>>,
    timer: Timer,
    asking: RefCell<Option<Resume>>,
    forced: Cell<bool>,
    saving: Cell<bool>,
    generation: Cell<u64>,
    textured: Cell<bool>,
    viewer_cursor: Cell<usize>,
    preview_request: FrameRequest<Frame>,
    viewer_request: FrameRequest<(String, Frame)>,
}

type Frame = xhape_project::Result<MonitorFrame>;
type FrameRequest<T> = RefCell<Option<mpsc::Receiver<(u64, T)>>>;

fn frame_ready<T>(pending: &FrameRequest<T>) -> Option<(u64, T)> {
    let result = pending.borrow().as_ref()?.try_recv();
    match result {
        Ok(frame) => {
            pending.take();
            Some(frame)
        }
        Err(mpsc::TryRecvError::Disconnected) => {
            pending.take();
            None
        }
        Err(mpsc::TryRecvError::Empty) => None,
    }
}

type FrameJob = Box<dyn FnOnce() + Send>;

struct FrameWorker {
    name: &'static str,
    sender: OnceLock<Option<mpsc::SyncSender<FrameJob>>>,
}

impl FrameWorker {
    const fn new(name: &'static str) -> Self {
        Self {
            name,
            sender: OnceLock::new(),
        }
    }

    fn request<T: Send + 'static>(
        &self,
        pending: &FrameRequest<T>,
        project: Arc<ProjectWork>,
        generation: u64,
        render: impl FnOnce() -> T + Send + 'static,
    ) -> bool {
        let worker = self.sender.get_or_init(|| {
            let (sender, jobs) = mpsc::sync_channel::<FrameJob>(1);
            std::thread::Builder::new()
                .name(self.name.into())
                .spawn(move || {
                    for job in jobs {
                        job();
                    }
                })
                .ok()?;
            Some(sender)
        });
        let Some(worker) = worker else { return false };
        let (send, receive) = mpsc::channel();
        if worker
            .try_send(Box::new(move || {
                if let Some(frame) = project.run(render) {
                    let _ = send.send((generation, frame));
                }
            }))
            .is_err()
        {
            return false;
        }
        pending.replace(Some(receive));
        true
    }
}

// wgpu allocates one error-scope stack per calling thread. Keep each graphics lane for the app's lifetime.
static PREVIEW_WORKER: FrameWorker = FrameWorker::new("xhape-graph-preview");
static VIEWER_WORKER: FrameWorker = FrameWorker::new("xhape-graph-viewer");

fn model<T: Clone + 'static>(rows: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows.into_iter().collect::<Vec<_>>()))
}

fn entry(label: impl Into<slint::SharedString>) -> MenuEntry {
    MenuEntry {
        label: label.into(),
        ..MenuEntry::default()
    }
}

/// Where `device` is among `devices`, -1 when it is not connected.
fn place(devices: &[(String, String)], device: &str) -> i32 {
    devices
        .iter()
        .position(|(name, _)| name == device)
        .map_or(-1, |at| at as i32)
}

impl GraphEditor {
    pub fn new(
        shell: &Rc<Shell>,
        app: Arc<App>,
        project_work: Arc<ProjectWork>,
    ) -> Result<Rc<Self>, String> {
        let window = GraphWindow::new().map_err(|error| error.to_string())?;
        crate::apply_widgets!(window);
        crate::gpu::watch(&window).map_err(|error| error.to_string())?;
        let project = app.graph_project().map_err(|error| error.to_string())?;
        let presets = xhape_project::graph::generator_presets()
            .iter()
            .chain(xhape_project::graph::effect_presets())
            .chain(xhape_project::graph::mixer_presets())
            .collect();
        let editor = Rc::new(Self {
            window,
            shell: Rc::downgrade(shell),
            project_work,
            app,
            project,
            presets,
            draft: RefCell::default(),
            canvas: RefCell::default(),
            patches: RefCell::default(),
            macros: RefCell::default(),
            media: RefCell::default(),
            devices: Arc::default(),
            devices_for: RefCell::default(),
            picks: RefCell::default(),
            macro_pick: RefCell::default(),
            search: RefCell::default(),
            active: RefCell::default(),
            images: RefCell::default(),
            items: Rc::default(),
            visible_viewers: RefCell::default(),
            timer: Timer::default(),
            asking: RefCell::default(),
            forced: Cell::default(),
            saving: Cell::default(),
            generation: Cell::default(),
            textured: Cell::new(true),
            viewer_cursor: Cell::default(),
            preview_request: RefCell::default(),
            viewer_request: RefCell::default(),
        });
        editor
            .window
            .set_items(ModelRc::from(Rc::clone(&editor.items)));
        editor.window.set_presets(model(
            editor.presets.iter().map(|patch| entry(&patch.name[..])),
        ));
        editor.window.set_templates(model(
            ["graph.generator", "graph.effect", "graph.mixer"].map(|key| entry(editor.say(key))),
        ));
        editor.window.set_sources(model(
            ["graph.previewSample", "graph.previewShow"].map(|key| entry(editor.say(key))),
        ));
        editor.load_library();
        editor.bind();
        editor.refresh();
        Ok(editor)
    }

    fn bind(self: &Rc<Self>) {
        macro_rules! bind {
            ($callback:ident, |$($arg:ident),*| $body:expr) => {{
                let weak = Rc::downgrade(self);
                self.window.$callback(move |$($arg),*| {
                    if let Some(editor) = weak.upgrade()
                        && !editor.changing_project()
                    {
                        ($body)(&editor $(, $arg)*);
                    }
                });
            }};
        }
        bind!(on_action, |key| |e: &Self, key: slint::SharedString| e
            .action(&key));
        bind!(on_choice, |key, row| {
            |e: &Self, key: slint::SharedString, row| e.choice(&key, row)
        });
        bind!(on_typed, |key, value| {
            |e: &Self, key: slint::SharedString, value: slint::SharedString| e.typed(&key, &value)
        });
        bind!(on_ask_answer, |yes| |e: &Self, yes: bool| e.answer(yes));
        let weak = Rc::downgrade(self);
        self.window.on_canvas_size(move |w, h| {
            let Some(editor) = weak.upgrade() else { return };
            let mut canvas = editor.canvas.borrow_mut();
            canvas.size = Point(w, h);
            let fit = w > 0.0 && h > 0.0 && std::mem::take(&mut canvas.fit_pending);
            drop(canvas);
            if fit {
                editor.action("fit");
            } else {
                editor.draw();
            }
        });
        bind!(on_canvas_press, |x, y, shift, alt, pan| {
            |e: &Self, x, y, shift, alt, pan| e.press(Point(x, y), shift, alt, pan)
        });
        bind!(on_canvas_move, |x, y| |e: &Self, x, y| e.moved(Point(x, y)));
        bind!(on_canvas_release, |x, y| |e: &Self, x, y| e
            .release(Point(x, y)));
        bind!(on_canvas_zoom, |x, y, delta| {
            |e: &Self, x, y, delta: f32| {
                let mut canvas = e.canvas.borrow_mut();
                if canvas.gesture.is_none() {
                    canvas
                        .view
                        .zoom(Point(x, y), (delta * 0.002).clamp(-0.4, 0.4).exp());
                    drop(canvas);
                    e.draw();
                }
            }
        });
        bind!(on_canvas_wheel_pan, |x, y| |e: &Self, x, y| {
            let mut canvas = e.canvas.borrow_mut();
            if canvas.gesture.is_none() {
                canvas.view.offset.0 += x;
                canvas.view.offset.1 += y;
                drop(canvas);
                e.draw();
            }
        });
        let weak = Rc::downgrade(self);
        self.window.window().on_close_requested(move || {
            if weak
                .upgrade()
                .is_some_and(|editor| editor.changing_project() || !editor.prepare_close())
            {
                slint::CloseRequestResponse::KeepWindowShown
            } else {
                slint::CloseRequestResponse::HideWindow
            }
        });
    }

    fn changing_project(&self) -> bool {
        self.shell
            .upgrade()
            .is_some_and(|shell| shell.changing_project())
    }

    fn prepare_close(&self) -> bool {
        if !self.guard(Resume::Close) {
            return false;
        }
        self.timer.stop();
        if self.draft.borrow().dirty() {
            self.draft.replace(Draft::default());
            self.invalidate_images();
            self.refresh();
        }
        true
    }

    pub fn show(self: &Rc<Self>) -> Result<(), slint::PlatformError> {
        self.window.show()?;
        let weak = Rc::downgrade(self);
        self.timer
            .start(TimerMode::Repeated, Duration::from_millis(100), move || {
                if let Some(editor) = weak.upgrade() {
                    editor.preview();
                }
            });
        Ok(())
    }

    pub fn close(&self) {
        self.timer.stop();
        let _ = self.window.hide();
    }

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

    fn kind_label(&self, kind: PatchKind) -> String {
        self.say(match kind {
            PatchKind::Generator => "graph.generator",
            PatchKind::Effect => "graph.effect",
            PatchKind::Mixer => "graph.mixer",
        })
    }

    fn input_label(&self, name: &str) -> String {
        let key = format!("graph.input.{name}");
        let label = self.say(&key);
        if label == key { name.into() } else { label }
    }

    fn message(&self, error: impl std::fmt::Display) {
        self.window.set_failed(true);
        self.window.set_status(self.told(&error.to_string()).into());
    }

    pub fn load_library(&self) {
        if let Ok(patches) = self.app.graph_patches() {
            let mut draft = self.draft.borrow_mut();
            if !draft.dirty()
                && let Some(saved) = &draft.saved
            {
                let fresh = patches.iter().find(|patch| patch.id == saved.id).cloned();
                if fresh.as_ref() != Some(saved) {
                    draft.patch.clone_from(&fresh);
                    draft.saved = fresh;
                    draft.scope = None;
                    draft.selection.clear();
                    self.invalidate_images();
                }
            }
            self.patches.replace(patches);
        }
        if let Ok(macros) = self.app.graph_macros() {
            self.macros.replace(macros);
        }
        self.macro_rows();
        if let Ok(active) = self.app.graph_active() {
            self.active.replace(active);
        }
        if let Ok(media) = self.app.graph_media_assets() {
            self.window.set_media(model(
                std::iter::once(entry(self.say("graph.mediaNone")))
                    .chain(media.iter().map(|asset| entry(asset.name.as_str()))),
            ));
            self.media.replace(media);
        }
        self.refresh();
    }

    fn macro_rows(&self) {
        let macros = self.macros.borrow();
        self.window
            .set_macro_rows(model(macros.iter().map(|item| entry(item.name.as_str()))));
        let current = self.macro_pick.borrow();
        let selected = macros
            .iter()
            .position(|item| Some(&item.id) == current.as_ref());
        self.window
            .set_macro_index(selected.map_or(-1, |index| index as i32));
        self.window.set_macro_name(
            selected
                .map_or("", |index| macros[index].name.as_str())
                .into(),
        );
    }

    fn invalidate_frames(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.viewer_cursor.set(0);
    }

    fn invalidate_images(&self) {
        self.invalidate_frames();
        self.images.borrow_mut().clear();
        for index in 0..self.items.row_count() {
            if let Some(mut item) = self.items.row_data(index)
                && item.thumbnail_ready
            {
                item.thumbnail = Image::default();
                item.thumbnail_ready = false;
                self.items.set_row_data(index, item);
            }
        }
        self.window.set_preview(Image::default());
        self.window.set_preview_status("".into());
    }

    /// What to ask before the window goes with a draft that was not saved: a native dialog owned by this window, so that
    /// it opens in front of it. It is shown on another thread, since the show goes on meanwhile.
    pub(crate) fn unsaved_question(&self) -> Option<rfd::MessageDialog> {
        use slint::winit_030::WinitWindowAccessor;
        if !self.draft.borrow().dirty() {
            return None;
        }
        let dialog = rfd::MessageDialog::new()
            .set_title(self.say("graph.unsaved"))
            .set_description(self.say("graph.discardBody"))
            .set_buttons(rfd::MessageButtons::OkCancel);
        let owned = self
            .window
            .window()
            .with_winit_window(|owner| dialog.clone().set_parent(owner));
        Some(owned.unwrap_or(dialog))
    }

    /// Runs `work` on a thread of its own; `done` gets the answer on the UI thread, if this editor is still there.
    fn background<T: Send + 'static>(
        &self,
        work: impl FnOnce(&App) -> T + Send + 'static,
        done: impl FnOnce(&Rc<Self>, T) + Send + 'static,
    ) {
        let (app, project) = (Arc::clone(&self.app), Arc::clone(&self.project_work));
        let spawned = std::thread::Builder::new()
            .name("xhape-graph-work".into())
            .spawn(move || {
                if let Some(answer) = project.run(|| work(&app)) {
                    crate::shell::on_graph(move |editor| {
                        if Arc::ptr_eq(&project, &editor.project_work) && project.active() {
                            done(editor, answer);
                        }
                    });
                }
            });
        if let Err(err) = spawned {
            log::error!("no thread for the work of the graph editor: {err}");
        }
    }

    /// True when the draft can be left. Otherwise asks in the window and answers false: `answer` then runs `resume`
    /// again with the question settled, so nothing waits inside a callback.
    fn guard(&self, resume: Resume) -> bool {
        if self.forced.get() || !self.draft.borrow().dirty() {
            return true;
        }
        self.ask(
            "graph.unsaved",
            "graph.discardBody",
            "graph.discard",
            resume,
        );
        false
    }

    fn ask(&self, title: &str, body: &str, confirm: &str, resume: Resume) {
        self.window.set_ask_title(self.say(title).into());
        self.window.set_ask_body(self.say(body).into());
        self.window.set_ask_confirm(self.say(confirm).into());
        self.asking.replace(Some(resume));
        self.window.set_asking(true);
    }

    fn answer(&self, yes: bool) {
        self.window.set_asking(false);
        let Some(resume) = self.asking.take() else {
            return;
        };
        if !yes {
            return;
        }
        match resume {
            Resume::DeleteMacro => {
                let id = self.macro_pick.borrow().clone();
                if let Some(id) = id {
                    self.mutate_macro(self.app.graph_macro_remove(&id, self.project.clone()));
                }
            }
            Resume::RemoveGraph => self.remove(),
            Resume::Choice(key, row) => {
                self.forced.set(true);
                self.choice(&key, row);
                self.forced.set(false);
            }
            Resume::Action(key) => {
                self.forced.set(true);
                self.action(&key);
                self.forced.set(false);
            }
            Resume::Close => {
                self.forced.set(true);
                if self.prepare_close() {
                    let _ = self.window.hide();
                }
                self.forced.set(false);
            }
        }
    }

    fn open(&self, patch: Patch, saved: bool) {
        let had_canvas = self.draft.borrow().patch.is_some();
        self.draft.replace(Draft {
            saved: saved.then(|| patch.clone()),
            patch: Some(patch),
            ..Draft::default()
        });
        let size = if had_canvas {
            self.canvas.borrow().size
        } else {
            Point::default()
        };
        self.canvas.replace(CanvasState {
            size,
            ..CanvasState::default()
        });
        self.window.set_status("".into());
        self.invalidate_images();
        self.refresh();
        self.action("fit");
    }

    fn scope(&self, patch: &Patch, scope: Option<&str>) -> Canvas {
        match patch.view(scope, &self.macros.borrow()) {
            Ok(view) => Canvas::new(patch, &view, self.window.get_thumbnails(), scope.is_none()),
            Err(error) => {
                self.message(error);
                Canvas::default()
            }
        }
    }

    fn canvas_model(&self) -> Canvas {
        let draft = self.draft.borrow();
        draft.patch.as_ref().map_or_else(Canvas::default, |patch| {
            self.scope(patch, draft.scope.as_deref())
        })
    }

    fn draw(&self) {
        let mut layout = self.canvas_model();
        let draft = self.draft.borrow();
        let canvas = self.canvas.borrow();
        let view = canvas.view;
        let mut images = self.images.borrow_mut();
        if let Some(patch) = &draft.patch {
            images.retain(|id, _| patch.nodes.iter().any(|node| node.id == *id));
        } else {
            images.clear();
        }
        if let Some(Gesture::Move(start)) = canvas.gesture {
            let from = view.to_canvas(start);
            let to = view.to_canvas(canvas.pointer);
            layout.move_items(&draft.selection, Point(to.0 - from.0, to.1 - from.1));
        }
        self.window.set_zoom(view.scale);
        self.window.set_zoom_readout(
            format!(
                "{}%",
                format!("{:.1}", view.scale * 100.0).trim_end_matches(".0")
            )
            .into(),
        );
        let mut grid = String::new();
        let step = 24.0;
        let mut x = view.offset.0.rem_euclid(step);
        while x < canvas.size.0 {
            let _ = write!(grid, "M{x} 0v{} ", canvas.size.1);
            x += step;
        }
        let mut y = view.offset.1.rem_euclid(step);
        while y < canvas.size.1 {
            let _ = write!(grid, "M0 {y}h{} ", canvas.size.0);
            y += step;
        }
        if let Some(Gesture::Marquee(start)) = canvas.gesture {
            let Point(x, y) = canvas.pointer;
            self.window
                .set_connection(format!("M{} {}H{x}V{y}H{}Z", start.0, start.1, start.0).into());
        } else {
            self.window.set_connection(
                canvas
                    .connection
                    .as_ref()
                    .map_or_else(Default::default, |(_, at)| {
                        canvas::wire(view.to_screen(*at), canvas.pointer).into()
                    }),
            );
        }
        self.window.set_grid(grid.into());
        self.window
            .set_wires(model(layout.wires.into_iter().map(|(from, to, image)| {
                GraphWire {
                    path: canvas::wire_display(
                        view.to_screen(from),
                        view.to_screen(to),
                        image,
                        view.scale,
                    )
                    .into(),
                    image_wire: image,
                }
            })));
        let mut viewers = Vec::new();
        let items: Vec<_> = layout
            .items
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                let Point(x, y) = view.to_screen(item.at);
                let selected = draft.selection.contains(&item.id);
                if item.viewer_visible(view, canvas.size) {
                    viewers.push((selected, item.id.clone(), index));
                }
                let label = if draft
                    .patch
                    .as_ref()
                    .is_some_and(|patch| patch.nodes.iter().any(|node| node.id == item.id))
                {
                    self.say(&format!("graph.node.{}", item.label))
                } else if item.comment && item.label.is_empty() {
                    self.say("graph.commentEmpty")
                } else if item.label.is_empty() {
                    self.say("graph.outlet")
                } else if !item.selectable {
                    self.say(&format!("graph.node.{}", item.label))
                } else {
                    item.label.clone()
                };
                GraphItem {
                    x,
                    y,
                    w: item.width() * view.scale,
                    h: item.height() * view.scale,
                    label: label.clone().into(),
                    selected,
                    output: item.output,
                    comment: item.comment,
                    group: item.group,
                    stub: !item.selectable,
                    thumbnail: images.get(&item.id).cloned().unwrap_or_default(),
                    thumbnail_height: if item.image {
                        canvas::VIEWER_HEIGHT * view.scale
                    } else {
                        0.0
                    },
                    thumbnail_ready: images.contains_key(&item.id),
                    port_height: item.port_height() * view.scale,
                    ports: model(item.ports.into_iter().map(|port| {
                        let name = if !item.selectable {
                            if port.input.is_none() {
                                self.say1("graph.inlet", &label)
                            } else {
                                label.clone()
                            }
                        } else if port.input.is_some() {
                            self.input_label(&port.label)
                        } else if item.group && !port.label.is_empty() {
                            self.say(&format!("graph.node.{}", port.label))
                        } else {
                            self.say(if item.output {
                                "graph.patchOutput"
                            } else {
                                "graph.output"
                            })
                        };
                        let kind = self.say(if port.image {
                            "graph.imagePort"
                        } else {
                            "graph.scalarPort"
                        });
                        GraphPort {
                            x: port.at.0 * view.scale,
                            y: port.at.1 * view.scale,
                            image_port: port.image,
                            label: format!("{name} · {kind}").into(),
                            input_port: port.input.is_some(),
                            linked: port.linked,
                        }
                    })),
                }
            })
            .collect();
        viewers.sort_by_key(|(selected, _, _)| !selected);
        self.visible_viewers.replace(
            viewers
                .into_iter()
                .map(|(_, id, index)| (id, index))
                .collect(),
        );
        drop(images);
        self.items.set_vec(items);
    }

    fn refresh(&self) {
        let draft = self.draft.borrow();
        let patch = draft.patch.as_ref();
        let id = (draft.selection.len() == 1).then(|| &draft.selection[0]);
        let node = patch.and_then(|patch| patch.nodes.iter().find(|node| Some(&node.id) == id));
        let group = patch.and_then(|patch| patch.groups.iter().find(|group| Some(&group.id) == id));
        self.window
            .set_patch_rows(model(self.patches.borrow().iter().map(|row| {
                let mut detail = self.kind_label(row.kind);
                if self.active.borrow().get(&row.kind) == Some(&row.id) {
                    detail.push_str(" · ");
                    detail.push_str(&self.say("graph.active"));
                }
                GraphPatchRow {
                    label: row.name.as_str().into(),
                    detail: detail.into(),
                    selected: patch.is_some_and(|patch| patch.id == row.id),
                }
            })));
        self.window.set_draft_kind(
            patch
                .map_or_else(String::new, |patch| self.kind_label(patch.kind))
                .into(),
        );
        self.window.set_can_undo(!draft.past.is_empty());
        self.window.set_can_redo(!draft.future.is_empty());
        self.window.set_can_paste(draft.clipboard.is_some());
        self.window.set_has_selection(!draft.selection.is_empty());
        self.window.set_multi_selection(draft.selection.len() > 1);
        self.window.set_selection_node(node.is_some());
        self.window.set_selection_output(
            node.zip(patch)
                .is_some_and(|(node, patch)| node.id == patch.output),
        );
        self.window.set_draft(patch.is_some());
        self.window.set_dirty(draft.dirty());
        self.window.set_saved(draft.saved.is_some());
        self.window
            .set_mixer(patch.is_some_and(|patch| patch.kind == PatchKind::Mixer));
        self.window
            .set_generator(patch.is_some_and(|patch| patch.kind == PatchKind::Generator));
        self.window.set_duration(
            patch
                .map_or_else(String::new, |patch| patch.duration.to_string())
                .into(),
        );
        self.window.set_active(
            patch.is_some_and(|patch| self.active.borrow().get(&patch.kind) == Some(&patch.id)),
        );
        self.window
            .set_groupable(draft.scope.is_none() && !draft.selection.is_empty());
        self.window
            .set_draft_name(patch.map_or("", |patch| patch.name.as_str()).into());
        self.window.set_scope_name(
            patch
                .and_then(|patch| {
                    patch
                        .groups
                        .iter()
                        .find(|group| Some(&group.id) == draft.scope.as_ref())
                })
                .map_or("", |group| group.name.as_str())
                .into(),
        );
        let comment = patch.and_then(|patch| {
            patch
                .comments
                .iter()
                .find(|comment| Some(&comment.id) == id)
        });
        self.window.set_comment_selected(comment.is_some());
        self.window
            .set_comment_text(comment.map_or("", |comment| comment.text.as_str()).into());
        self.window.set_selected_group(group.is_some());
        self.window
            .set_group_linked(group.is_some_and(|group| group.macro_id.is_some()));
        self.window
            .set_group_name(group.map_or("", |group| group.name.as_str()).into());
        self.window
            .set_media_selected(node.is_some_and(|node| node.kind == NodeKind::Media));
        self.live_input(node.filter(|node| node.kind == NodeKind::LiveInput));
        self.window
            .set_shader_selected(node.is_some_and(|node| node.kind == NodeKind::Shader));
        self.window
            .set_output_capable(node.zip(patch).is_some_and(|(node, patch)| {
                node.kind.spec().output == ValueType::Image && node.id != patch.output
            }));
        self.window.set_selection_name(
            if let Some(node) = node {
                self.say(&format!("graph.node.{}", canvas::kind_key(node.kind)))
            } else if let Some(group) = group {
                group.name.clone()
            } else if draft.selection.is_empty() {
                String::new()
            } else {
                self.say1("graph.selectionCount", &draft.selection.len().to_string())
            }
            .into(),
        );
        self.window
            .set_parameters(model(node.zip(patch).into_iter().flat_map(
                |(node, patch)| {
                    node.kind.spec().inputs.iter().filter_map(move |input| {
                        let edge = patch
                            .edges
                            .iter()
                            .find(|edge| edge.to == node.id && edge.input == input.name);
                        let value = node.values.get(input.name).copied().or(input.default);
                        if edge.is_none() && value.is_none() {
                            return None;
                        }
                        let value = value.unwrap_or_default();
                        let source = edge
                            .and_then(|edge| patch.nodes.iter().find(|node| node.id == edge.from));
                        Some(GraphParameter {
                            key: input.name.into(),
                            label: self.input_label(input.name).into(),
                            value: value.to_string().into(),
                            choice: value as i32,
                            choices: model(input.options.iter().map(|option| {
                                let table = if node.kind == NodeKind::Blend {
                                    "vj.blend"
                                } else {
                                    "graph.option"
                                };
                                entry(self.say(&format!("{table}.{option}")))
                            })),
                            wired: edge.is_some(),
                            connected_from: source
                                .map_or_else(String::new, |node| {
                                    self.say1(
                                        "graph.connected",
                                        &self.say(&format!(
                                            "graph.node.{}",
                                            canvas::kind_key(node.kind)
                                        )),
                                    )
                                })
                                .into(),
                        })
                    })
                },
            )));
        drop(draft);
        self.search();
        self.draw();
    }

    fn search(&self) {
        let query = self.search.borrow().to_lowercase();
        let draft = self.draft.borrow();
        let Some(patch) = &draft.patch else { return };
        let canvas = self.canvas.borrow();
        let connected = canvas
            .connection
            .as_ref()
            .and_then(|(from, _)| graph::graph_connectable(patch, from).ok());
        let mut results = Vec::new();
        let mut choices = Vec::new();
        let mut category = None;
        for spec in NodeKind::catalog() {
            if (!spec.patch_kinds.is_empty() && !spec.patch_kinds.contains(&patch.kind))
                || connected
                    .as_ref()
                    .is_some_and(|kinds| !kinds.contains(&spec.kind))
            {
                continue;
            }
            let label = self.say(&format!("graph.node.{}", canvas::kind_key(spec.kind)));
            if label.to_lowercase().contains(&query) {
                let mut row = entry(label);
                if category != Some(spec.category) {
                    let key = format!("graph.category.{:?}", spec.category).to_ascii_lowercase();
                    row.shortcut = self.say(&key).into();
                    category = Some(spec.category);
                }
                results.push(row);
                choices.push(Pick::Node(spec.kind));
            }
        }
        if draft.scope.is_none() && connected.is_none() {
            let macros = self.macros.borrow();
            for (index, item) in macros
                .iter()
                .filter(|item| item.name.to_lowercase().contains(&query))
                .enumerate()
            {
                let mut row = entry(item.name.as_str());
                if index == 0 {
                    row.shortcut = self.say("graph.macros").into();
                }
                results.push(row);
                choices.push(Pick::Macro(item.id.clone()));
            }
        }
        self.window.set_results(model(results));
        self.picks.replace(choices);
    }

    fn edit(&self, edit: CanvasEdit) {
        let mut draft = self.draft.borrow_mut();
        let Some(patch) = draft.patch.clone() else {
            return;
        };
        match self
            .app
            .graph_canvas_edit(patch, draft.selection.clone(), edit, draft.scope.clone())
        {
            Ok(answer) => {
                if let Some(patch) = answer.patch {
                    draft.set(patch);
                    self.invalidate_frames();
                }
                if answer.clipboard.is_some() {
                    draft.clipboard = answer.clipboard;
                }
                draft.selection = answer.selected;
                self.window.set_status("".into());
            }
            Err(error) => self.message(error),
        }
        drop(draft);
        self.refresh();
    }

    /// Shows the device of the live input `node` selected, if one is, and lists the devices for it.
    fn live_input(&self, node: Option<&Node>) {
        self.window.set_live_selected(node.is_some());
        let device = match node.and_then(|node| node.media.as_ref()) {
            Some(NodeMedia::Live { device }) => device.as_str(),
            _ => "",
        };
        self.window.set_live_device(device.into());
        self.window.set_live_index(place(
            &self.devices.lock().unwrap_or_else(PoisonError::into_inner),
            device,
        ));
        let selected = node.map(|node| node.id.clone());
        if *self.devices_for.borrow() == selected {
            return;
        }
        self.devices_for.replace(selected.clone());
        if selected.is_none() {
            return;
        }
        let (app, devices) = (Arc::clone(&self.app), Arc::clone(&self.devices));
        let window = self.window.as_weak();
        let listing = std::thread::Builder::new()
            .name("xhape-graph-devices".into())
            .spawn(move || {
                let found = app.vj_capture_devices();
                let labels: Vec<_> = found.iter().map(|(_, label)| label.clone()).collect();
                let _ = window.upgrade_in_event_loop(move |window| {
                    window.set_devices(model(labels.into_iter().map(entry)));
                    window.set_live_index(place(&found, &window.get_live_device()));
                    *devices.lock().unwrap_or_else(PoisonError::into_inner) = found;
                });
            });
        if let Err(err) = listing {
            log::warn!("the live inputs cannot be listed: {err}");
        }
    }

    fn change(&self, update: impl FnOnce(&mut Patch, Option<&str>) -> xhape_project::Result<()>) {
        let mut draft = self.draft.borrow_mut();
        let Some(mut patch) = draft.patch.clone() else {
            return;
        };
        match update(&mut patch, draft.selection.first().map(String::as_str)) {
            Ok(()) if draft.patch.as_ref() != Some(&patch) => {
                draft.set(patch);
                self.invalidate_frames();
                self.window.set_status("".into());
            }
            Ok(()) => {}
            Err(error) => self.message(error),
        }
        drop(draft);
        self.refresh();
    }

    fn typed(&self, key: &str, value: &str) {
        match key {
            "disconnect" => {
                let node = self.draft.borrow().selection.first().cloned();
                if let Some(node) = node {
                    self.edit(CanvasEdit::Disconnect {
                        node,
                        input: value.into(),
                    });
                }
            }
            "search" => {
                self.search.replace(value.into());
                self.search();
            }
            "name" => self.change(|patch, _| {
                patch.name = value.trim().into();
                Ok(())
            }),
            "macro-name" => {
                let id = self.macro_pick.borrow().clone();
                if let Some(id) = id {
                    self.mutate_macro(self.app.graph_macro_rename(
                        &id,
                        value.trim().into(),
                        self.project.clone(),
                    ));
                }
            }
            "shader-code" => self.change(|patch, selected| {
                if let Some(node) = patch.nodes.iter_mut().find(|node| {
                    Some(node.id.as_str()) == selected && node.kind == NodeKind::Shader
                }) {
                    node.code = Some(value.into());
                }
                Ok(())
            }),
            "duration" => self.change(|patch, _| {
                patch.duration = value
                    .trim()
                    .parse()
                    .ok()
                    .filter(|value: &f32| value.is_finite())
                    .ok_or_else(|| graph_error("Enter a finite number"))?;
                Ok(())
            }),
            "comment" => self.change(|patch, selected| {
                if let Some(comment) = patch
                    .comments
                    .iter_mut()
                    .find(|comment| Some(comment.id.as_str()) == selected)
                {
                    comment.text = value.into();
                }
                Ok(())
            }),
            "group-name" => {
                let group = self.draft.borrow().selection.first().cloned();
                if let Some(group) = group {
                    self.edit(CanvasEdit::RenameGroup {
                        group,
                        name: value.trim().into(),
                    });
                }
            }
            _ => self.change(|patch, selected| {
                let Some(node) = patch
                    .nodes
                    .iter_mut()
                    .find(|node| Some(node.id.as_str()) == selected)
                else {
                    return Ok(());
                };
                let input = node
                    .kind
                    .spec()
                    .inputs
                    .iter()
                    .find(|input| input.name == key)
                    .ok_or_else(|| graph_error("Unknown graph parameter"))?;
                let mut value: f32 = value
                    .trim()
                    .parse()
                    .ok()
                    .filter(|value: &f32| value.is_finite())
                    .ok_or_else(|| graph_error("Enter a finite number"))?;
                if let Some((lo, hi)) = input.range {
                    value = value.clamp(lo, hi);
                }
                node.values.insert(key.into(), value);
                Ok(())
            }),
        }
    }

    fn choice(&self, key: &str, row: i32) {
        let Ok(at) = usize::try_from(row) else { return };
        match key {
            "template" => self.action(match at {
                1 => "new-effect",
                2 => "new-mixer",
                _ => "new-generator",
            }),
            "preview-source" => {
                self.window.set_show_source(at == 1);
                self.invalidate_images();
            }
            "patch" => {
                let patch = self.patches.borrow().get(at).cloned();
                let other = |patch: &Patch| {
                    self.draft
                        .borrow()
                        .patch
                        .as_ref()
                        .is_none_or(|current| current.id != patch.id)
                };
                if let Some(patch) = patch
                    .filter(|patch| other(patch) && self.guard(Resume::Choice(key.into(), row)))
                {
                    self.open(patch, true);
                }
            }
            "preset" if self.guard(Resume::Choice(key.into(), row)) => {
                if let Some(preset) = self.presets.get(at) {
                    match graph::graph_copy_preset(&preset.id) {
                        Ok(mut patch) => {
                            patch.name = self.say1("graph.copyName", &preset.name);
                            self.open(patch, false);
                        }
                        Err(error) => self.message(error),
                    }
                }
            }
            "macro" => {
                let item = self.macros.borrow().get(at).map(|item| item.id.clone());
                self.macro_pick.replace(item);
                self.macro_rows();
            }
            "media" => {
                let asset = at
                    .checked_sub(1)
                    .and_then(|at| self.media.borrow().get(at).map(|media| media.id.clone()));
                self.change(|patch, id| {
                    if let Some(node) = patch
                        .nodes
                        .iter_mut()
                        .find(|node| Some(node.id.as_str()) == id)
                    {
                        node.media = asset.map(|asset| NodeMedia::Asset { asset });
                    }
                    Ok(())
                });
            }
            "device" => {
                let name = self
                    .devices
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(at)
                    .map(|(name, _)| name.clone());
                self.change(|patch, id| {
                    if let Some(node) = patch
                        .nodes
                        .iter_mut()
                        .find(|node| Some(node.id.as_str()) == id)
                        && let Some(device) = name
                    {
                        node.media = Some(NodeMedia::Live { device });
                    }
                    Ok(())
                });
            }
            "add" => {
                let mut canvas = self.canvas.borrow_mut();
                let Point(x, y) = canvas.add_at.take().unwrap_or_else(|| {
                    canvas.view.to_canvas(Point(
                        canvas.size.0 / 2.0 - 70.0,
                        canvas.size.1 / 2.0 - 40.0,
                    ))
                });
                let edit = match self.picks.borrow().get(at) {
                    Some(Pick::Node(kind)) => match canvas.connection.take() {
                        Some((from, _)) => CanvasEdit::AddConnected {
                            kind: *kind,
                            from,
                            x,
                            y,
                        },
                        None => CanvasEdit::Add { kind: *kind, x, y },
                    },
                    Some(Pick::Macro(id)) => CanvasEdit::InsertMacro {
                        r#macro: id.clone(),
                        x,
                        y,
                    },
                    None => return,
                };
                drop(canvas);
                self.edit(edit);
            }
            _ => {}
        }
    }

    fn press(&self, at: Point, shift: bool, alt: bool, pan: bool) {
        let layout = self.canvas_model();
        let mut state = self.canvas.borrow_mut();
        state.pointer = at;
        if alt && let Some((node, input)) = layout.wire_hit(state.view, at) {
            drop(state);
            self.edit(CanvasEdit::Disconnect {
                node: node.into(),
                input: input.into(),
            });
            return;
        }
        if pan {
            state.gesture = Some(Gesture::Pan);
        } else {
            match layout.hit(state.view, at) {
                Hit::Port(port) if alt && port.input.is_some() => {
                    let edit = CanvasEdit::Disconnect {
                        node: port.node.clone(),
                        input: port.input.clone().unwrap_or_default(),
                    };
                    drop(state);
                    self.edit(edit);
                    return;
                }
                Hit::Port(port) if port.input.is_none() => {
                    state.connection = Some((port.node.clone(), state.view.to_canvas(at)));
                    state.gesture = Some(Gesture::Wire(at));
                }
                Hit::Port(port) => {
                    if let Some((from, _)) = state.connection.take() {
                        let edit = CanvasEdit::Connect {
                            from,
                            to: port.node.clone(),
                            input: port.input.clone().unwrap_or_default(),
                        };
                        drop(state);
                        self.edit(edit);
                        return;
                    }
                }
                Hit::Item(item) => {
                    state.connection = None;
                    let mut draft = self.draft.borrow_mut();
                    if shift && draft.selection.contains(&item.id) {
                        draft.selection.retain(|id| id != &item.id);
                    } else if !draft.selection.contains(&item.id) {
                        if !shift {
                            draft.selection.clear();
                        }
                        draft.selection.push(item.id.clone());
                    }
                    state.gesture = Some(Gesture::Move(at));
                }
                Hit::Empty => {
                    state.connection = None;
                    if !shift {
                        self.draft.borrow_mut().selection.clear();
                    }
                    state.gesture = Some(if shift {
                        Gesture::Marquee(at)
                    } else {
                        Gesture::Pan
                    });
                }
            }
        }
        drop(state);
        self.refresh();
    }

    fn moved(&self, at: Point) {
        let mut state = self.canvas.borrow_mut();
        if matches!(state.gesture, Some(Gesture::Pan)) {
            state.view.offset = Point(
                state.view.offset.0 + at.0 - state.pointer.0,
                state.view.offset.1 + at.1 - state.pointer.1,
            );
        }
        state.pointer = at;
        if state.gesture.is_some() || state.connection.is_some() {
            drop(state);
            self.draw();
        }
    }

    fn release(&self, at: Point) {
        let gesture = self.canvas.borrow_mut().gesture.take();
        match gesture {
            Some(Gesture::Move(start)) if distance(start, at) >= 3.0 => {
                let scale = self.canvas.borrow().view.scale;
                self.edit(CanvasEdit::Move {
                    dx: (at.0 - start.0) / scale,
                    dy: (at.1 - start.1) / scale,
                });
            }
            Some(Gesture::Wire(start)) if distance(start, at) >= 3.0 => {
                let mut state = self.canvas.borrow_mut();
                let layout = self.canvas_model();
                if let Hit::Port(port) = layout.hit(state.view, at)
                    && let Some(input) = &port.input
                    && let Some((from, _)) = state.connection.take()
                {
                    drop(state);
                    self.edit(CanvasEdit::Connect {
                        from,
                        to: port.node.clone(),
                        input: input.clone(),
                    });
                } else {
                    state.add_at = Some(state.view.to_canvas(at));
                    drop(state);
                    self.refresh();
                }
            }
            Some(Gesture::Marquee(start)) => {
                let view = self.canvas.borrow().view;
                let layout = self.canvas_model();
                let mut draft = self.draft.borrow_mut();
                for item in layout.items.iter().filter(|item| item.selectable) {
                    let p = view.to_screen(item.at);
                    if p.0 <= start.0.max(at.0)
                        && p.0 + item.width() * view.scale >= start.0.min(at.0)
                        && p.1 <= start.1.max(at.1)
                        && p.1 + item.height() * view.scale >= start.1.min(at.1)
                        && !draft.selection.contains(&item.id)
                    {
                        draft.selection.push(item.id.clone());
                    }
                }
                drop(draft);
                self.refresh();
            }
            _ => self.draw(),
        }
    }

    fn action(&self, key: &str) {
        match key {
            "window-close" => {
                if self.prepare_close() {
                    let _ = self.window.hide();
                }
            }
            "window-minimize" => self.window.window().set_minimized(true),
            "window-maximize" => {
                let window = self.window.window();
                window.set_maximized(!window.is_maximized());
            }
            "window-drag" => {
                use slint::winit_030::WinitWindowAccessor;
                self.window.window().with_winit_window(|window| {
                    let _ = window.drag_window();
                });
            }
            "zoom-in" | "zoom-out" => {
                let mut state = self.canvas.borrow_mut();
                let Point(w, h) = state.size;
                state.view.zoom(
                    Point(w / 2.0, h / 2.0),
                    if key == "zoom-in" { 1.25 } else { 0.8 },
                );
                drop(state);
                self.draw();
            }
            "align-left" | "align-top" => self.edit(CanvasEdit::Align {
                vertical: key == "align-left",
            }),
            "new-generator" | "new-effect" | "new-mixer"
                if self.guard(Resume::Action(key.into())) =>
            {
                let kind = match key {
                    "new-effect" => PatchKind::Effect,
                    "new-mixer" => PatchKind::Mixer,
                    _ => PatchKind::Generator,
                };
                let mut patch = graph::graph_template(kind);
                patch.name = self.say(match kind {
                    PatchKind::Effect => "graph.effect",
                    PatchKind::Mixer => "graph.mixer",
                    PatchKind::Generator => "graph.generator",
                });
                self.open(patch, false);
            }
            "reset" | "fit" => {
                let layout = self.canvas_model();
                let mut canvas = self.canvas.borrow_mut();
                let size = canvas.size;
                if key == "fit" && (size.0 <= 0.0 || size.1 <= 0.0) {
                    canvas.fit_pending = true;
                    return;
                }
                canvas.fit_pending = false;
                if key == "fit" {
                    canvas.view.fit(&layout.items, size);
                } else {
                    canvas.view = Viewport::default();
                }
                drop(canvas);
                self.draw();
            }
            "cancel" => {
                let mut state = self.canvas.borrow_mut();
                state.connection = None;
                state.gesture = None;
                state.add_at = None;
                drop(state);
                self.refresh();
            }
            "enter" | "back" => {
                let mut draft = self.draft.borrow_mut();
                if key == "enter" {
                    let group = draft
                        .selection
                        .first()
                        .filter(|id| {
                            draft.patch.as_ref().is_some_and(|patch| {
                                patch.groups.iter().any(|group| &group.id == *id)
                            })
                        })
                        .cloned();
                    if group.is_none() {
                        return;
                    }
                    draft.scope = group;
                } else {
                    draft.scope = None;
                }
                draft.selection.clear();
                drop(draft);
                self.invalidate_frames();
                self.refresh();
                self.action("fit");
            }
            "delete" => self.edit(CanvasEdit::Delete),
            "copy" => self.edit(CanvasEdit::Copy),
            "duplicate" => self.edit(CanvasEdit::Duplicate),
            "paste" => {
                let clipboard = self.draft.borrow().clipboard.clone();
                if let Some(clipboard) = clipboard {
                    let state = self.canvas.borrow();
                    let Point(x, y) = state.view.to_canvas(state.pointer);
                    drop(state);
                    self.edit(CanvasEdit::Paste { clipboard, x, y });
                }
            }
            "undo" | "redo" => {
                self.draft.borrow_mut().step(key == "undo");
                self.invalidate_frames();
                self.refresh();
            }
            "add-comment" => {
                let canvas = self.canvas.borrow();
                let Point(x, y) = canvas.view.to_canvas(Point(
                    canvas.size.0 / 2.0 - 70.0,
                    canvas.size.1 / 2.0 - 40.0,
                ));
                drop(canvas);
                self.edit(CanvasEdit::AddComment { x, y });
            }
            "group" => self.edit(CanvasEdit::Group {
                name: self.say("graph.subgraph"),
            }),
            "ungroup" => self.edit(CanvasEdit::Ungroup),
            "unlink" => {
                let group = self.draft.borrow().selection.first().cloned();
                if let Some(group) = group {
                    self.edit(CanvasEdit::Unlink { group });
                }
            }
            "macro" => self.save_macro(),
            "insert-macro" => {
                let id = self.macro_pick.borrow().clone();
                if let Some(id) = id {
                    let canvas = self.canvas.borrow();
                    let Point(x, y) = canvas.view.to_canvas(Point(
                        canvas.size.0 / 2.0 - 70.0,
                        canvas.size.1 / 2.0 - 40.0,
                    ));
                    drop(canvas);
                    self.edit(CanvasEdit::InsertMacro { r#macro: id, x, y });
                }
            }
            "delete-macro" => {
                let id = self.macro_pick.borrow().clone();
                if id.is_some() {
                    self.ask(
                        "graph.deleteMacro",
                        "graph.deleteMacroBody",
                        "graph.deleteMacro",
                        Resume::DeleteMacro,
                    );
                }
            }
            "shader" => {
                let draft = self.draft.borrow();
                if let Some(node) = draft.patch.as_ref().and_then(|patch| {
                    patch
                        .nodes
                        .iter()
                        .find(|node| draft.selection.first() == Some(&node.id))
                }) {
                    self.window.set_shader_code(node.shader_code().into());
                    self.window.set_shader_open(true);
                }
            }
            "output" => self.change(|patch, node| {
                if let Some(node) = node {
                    patch.output = node.into();
                }
                Ok(())
            }),
            "save" => self.save(),
            "activate" => self.activate(),
            "remove" => self.ask(
                "graph.delete",
                "graph.deleteBody",
                "graph.delete",
                Resume::RemoveGraph,
            ),
            "import" if self.guard(Resume::Action(key.into())) => {
                let dialog = rfd::FileDialog::new().add_filter(
                    self.say("graph.importFilter"),
                    &["xhapegraph", "fs", "frag", "isf"],
                );
                let before = self.draft.borrow().patch.clone();
                self.background(
                    move |app| dialog.pick_file().map(|path| app.graph_import(&path)),
                    move |editor, read| match read {
                        // The draft was worked on while the dialog was open.
                        Some(Ok(_)) if editor.draft.borrow().patch != before => {
                            editor.message("the graph changed while you were editing it");
                        }
                        Some(Ok(patch)) => editor.open(patch, false),
                        Some(Err(error)) => editor.message(error),
                        None => {}
                    },
                );
            }
            "export" => {
                let patch = self.draft.borrow().patch.clone();
                if let Some(patch) = patch {
                    let dialog = rfd::FileDialog::new()
                        .add_filter(self.say("graph.exportFilter"), &["xhapegraph"])
                        .set_file_name(format!("{}.xhapegraph", patch.name));
                    self.background(
                        move |app| {
                            dialog
                                .save_file()
                                .map_or(Ok(()), |path| app.graph_export(path, &patch))
                        },
                        |editor, done| {
                            if let Err(error) = done {
                                editor.message(error);
                            }
                        },
                    );
                }
            }
            "pause" => self.window.set_paused(!self.window.get_paused()),
            "thumbnails" => {
                self.window.set_thumbnails(!self.window.get_thumbnails());
                self.invalidate_frames();
                self.draw();
            }
            "source" => {
                self.window.set_show_source(!self.window.get_show_source());
                self.invalidate_images();
            }
            _ => {}
        }
    }

    /// Saves the draft in the show. Off the UI thread: a shader is drawn to know what it costs.
    fn save(&self) {
        if self.saving.get() {
            return;
        }
        let (patch, expected) = {
            let draft = self.draft.borrow();
            (draft.patch.clone(), draft.saved.clone())
        };
        let Some(patch) = patch else { return };
        self.saving.set(true);
        self.window.set_failed(false);
        self.window.set_status(self.say("graph.saving").into());
        let (sent, project) = (patch.clone(), self.project.clone());
        self.background(
            move |app| app.graph_save(patch, expected, project),
            move |editor, saved| {
                editor.saving.set(false);
                editor.saved(&sent, saved);
            },
        );
    }

    /// The show has the graph that was `sent`, or says why not. What was edited meanwhile stays in the draft.
    fn saved(&self, sent: &Patch, saved: xhape_project::Result<Patch>) {
        match saved {
            Ok(patch) => {
                {
                    let mut draft = self.draft.borrow_mut();
                    let edited = draft.patch.as_ref() != Some(sent);
                    if draft.patch.as_ref().is_some_and(|open| open.id == patch.id) {
                        if !edited {
                            draft.patch = Some(patch.clone());
                        }
                        draft.saved = Some(patch);
                    }
                }
                self.invalidate_frames();
                self.window.set_status("".into());
                self.load_library();
            }
            Err(error) => self.message(error),
        }
    }

    fn save_macro(&self) {
        let draft = self.draft.borrow();
        let Some(patch) = draft.patch.clone() else {
            return;
        };
        let Some(group) = patch
            .groups
            .iter()
            .find(|group| draft.selection.first() == Some(&group.id))
        else {
            return;
        };
        drop(draft);
        match self.app.graph_macro_save(
            patch.clone(),
            &group.id,
            group.name.clone(),
            self.project.clone(),
        ) {
            Ok(answer) => {
                let mut draft = self.draft.borrow_mut();
                if draft.saved == answer.previous {
                    draft.saved = answer.persisted;
                }
                draft.set(answer.patch);
                drop(draft);
                self.invalidate_frames();
                self.mutate_macro(Ok(answer.macros));
            }
            Err(error) => self.message(error),
        }
    }

    fn mutate_macro(&self, result: xhape_project::Result<Vec<Macro>>) {
        match result {
            Ok(macros) => {
                self.macros.replace(macros);
                self.macro_rows();
                self.refresh();
            }
            Err(error) => self.message(error),
        }
    }

    fn activate(&self) {
        let Some(patch) = self.draft.borrow().saved.clone() else {
            return;
        };
        let result = if self.active.borrow().get(&patch.kind) == Some(&patch.id) {
            self.app.graph_deactivate(patch.kind, self.project.clone())
        } else {
            self.app.graph_activate(&patch.id, self.project.clone())
        };
        match result {
            Ok(()) => self.load_library(),
            Err(error) => self.message(error),
        }
    }

    fn remove(&self) {
        let Some(patch) = self.draft.borrow().saved.clone() else {
            return;
        };
        match self
            .app
            .graph_remove(&patch.id, &patch, self.project.clone())
        {
            Ok(()) => {
                self.draft.replace(Draft::default());
                self.invalidate_images();
                self.load_library();
            }
            Err(error) => self.message(error),
        }
    }

    fn picture(&self, frame: MonitorFrame) -> (Option<Image>, Option<&'static str>) {
        let textured = matches!(&frame, MonitorFrame::Texture(_));
        let answer = frame_image(frame);
        if textured && answer.0.is_none() {
            self.textured.set(false);
        }
        answer
    }

    fn preview(&self) {
        if self.changing_project() {
            return;
        }
        let generation = self.generation.get();
        if let Some((at, answer)) = frame_ready(&self.preview_request)
            && at == generation
        {
            match answer {
                Ok(frame) => {
                    let (image, status) = self.picture(frame);
                    if let Some(image) = image {
                        self.window.set_preview(image);
                        self.window.set_preview_status("".into());
                    } else if let Some(status) = status {
                        self.window.set_preview_status(self.say(status).into());
                    }
                }
                Err(error) => self
                    .window
                    .set_preview_status(self.told(&error.to_string()).into()),
            }
        }
        if let Some((at, (id, answer))) = frame_ready(&self.viewer_request)
            && at == generation
            && let Ok(frame) = answer
            && let (Some(image), _) = self.picture(frame)
        {
            self.images.borrow_mut().insert(id.clone(), image.clone());
            let row = self
                .visible_viewers
                .borrow()
                .iter()
                .find(|(viewer, _)| *viewer == id)
                .map(|(_, row)| *row);
            if let Some(index) = row
                && let Some(mut item) = self.items.row_data(index)
            {
                item.thumbnail = image;
                item.thumbnail_ready = true;
                self.items.set_row_data(index, item);
            }
        }

        if self.window.get_paused() {
            return;
        }
        let draft = self.draft.borrow();
        let Some(patch) = &draft.patch else { return };
        let show = self.window.get_show_source();
        let textured = self.textured.get();

        if self.preview_request.borrow().is_none() {
            let (app, patch) = (self.app.clone(), patch.clone());
            PREVIEW_WORKER.request(
                &self.preview_request,
                Arc::clone(&self.project_work),
                generation,
                move || app.graph_preview_frame(patch, show, textured),
            );
        }
        if self.viewer_request.borrow().is_none() {
            let visible = self.visible_viewers.borrow();
            if !visible.is_empty() {
                let at = self.viewer_cursor.get() % visible.len();
                let id = visible[at].0.clone();
                let (app, patch) = (self.app.clone(), patch.clone());
                if VIEWER_WORKER.request(
                    &self.viewer_request,
                    Arc::clone(&self.project_work),
                    generation,
                    move || {
                        let answer = app.graph_thumbnail_frame(patch, id.clone(), show, textured);
                        (id, answer)
                    },
                ) {
                    self.viewer_cursor.set(at + 1);
                }
            }
        }
    }
}

fn graph_error(error: &str) -> xhape_project::ProjectError {
    xhape_project::graph::invalid(error)
}

fn distance(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn frame_image(frame: xhape_app::video::MonitorFrame) -> (Option<Image>, Option<&'static str>) {
    match frame {
        xhape_app::video::MonitorFrame::Texture(frame) => {
            (Image::try_from(frame.texture).ok(), None)
        }
        xhape_app::video::MonitorFrame::Pixels(bytes) => {
            let [w0, w1, h0, h1, rgba @ ..] = bytes.as_slice() else {
                return (None, (bytes.len() == 1).then_some("graph.previewNoInput"));
            };
            let width = u32::from(u16::from_le_bytes([*w0, *w1]));
            let height = u32::from(u16::from_le_bytes([*h0, *h1]));
            if rgba.len() != width as usize * height as usize * 4 {
                return (None, None);
            }
            let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                rgba, width, height,
            );
            (Some(Image::from_rgba8(pixels)), None)
        }
    }
}
