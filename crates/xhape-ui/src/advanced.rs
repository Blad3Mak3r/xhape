//! The Advanced Output window (plan item V6b): the screens, slices and masks of the show's video output, the picture
//! they are cut from or the screen they are placed on, and the properties of what is picked. What a press lands on,
//! what a drag comes to and what each property asks is `xhape_app::vj_view::advanced`; the maths of a drag is the
//! backend's (`xhape_project::mapping`). This writes the answer into `ui/advanced-output.slint` and forwards what the
//! user did as an edit of the show, which enters the undo history of the editor like any other.

mod files;
mod fixtures;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use slint::platform::Key;
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};
use xhape_app::App;
use xhape_app::video::{FrameSource, VideoOutputStatus};
use xhape_app::vj_view::advanced::{
    Advanced, After, Body, Canvas, Context, Handle, Mode, Navigation, Number, Outcome, Pointer,
    Request, Row, RowKind, Stage, Switch, TreeRow, Word,
};
use xhape_core::FrameRate;
use xhape_project::mapping::{Fixture, MappingOp, Point, ScreenOp, Size, VideoScreen};
use xhape_project::{OperatorOp, ProjectState};

use crate::monitors::{self, Stream};
use crate::windowing::{self, WindowPresentation};
use crate::{
    AdvancedOutputWindow, AoBlock, AoData, AoGrip, AoMark, AoRow, AoShape, InspectorData,
    MenuEntry, MenuKind, VjButton, VjNumber, VjParam, Words,
};

/// How often the displays and the state of each screen are asked again while the window is open.
const STATUS: Duration = Duration::from_secs(2);
/// The size a screen has when no display is chosen for it, and the composition when nothing says.
const DEFAULT: (u32, u32) = (1920, 1080);

/// What the window reads of the show and of the backend to draw one frame.
struct View {
    screens: Vec<VideoScreen>,
    overlaps: bool,
    picture: Size,
    display: Size,
    images: Vec<(String, String)>,
    fixtures: Vec<Fixture>,
    vj: xhape_project::vj::Vj,
}

impl View {
    /// What the middle shows is this large.
    fn stage(&self, ao: &Advanced) -> Size {
        match ao.stage {
            Stage::Input => self.picture,
            Stage::Output => self.display,
            Stage::Fixtures => fixtures::size(ao.current_fixture(&self.fixtures)),
        }
    }
}

struct Inner {
    ao: Advanced,
    navigation: Navigation,
    status: Option<VideoOutputStatus>,
    library: fixtures::Library,
    /// The size of the composition as the backend says, for when the show does not set one.
    composition: Option<(u32, u32)>,
    asking: bool,
    tree: Vec<TreeRow>,
    rows: Vec<Row>,
    /// What each row shows, so that a row is written only when it changed.
    sigs: Vec<String>,
    serial: i32,
    /// Which screen and surfaces the properties were last made for.
    shown: (String, usize),
    /// The picture's source, and the stream of it.
    stream: Option<((Stage, String), Stream)>,
    /// The screen whose LEDs are shown over the picture, and their stream.
    leds: Option<(String, Stream)>,
    message: String,
    /// What the keys of the menu of a right click ask.
    menu: Vec<Outcome>,
}

struct Models {
    tree: Rc<VecModel<AoRow>>,
    blocks: Rc<VecModel<AoBlock>>,
    shapes: Rc<VecModel<AoShape>>,
    grips: Rc<VecModel<AoGrip>>,
    marks: Rc<VecModel<AoMark>>,
    labels: Rc<VecModel<AoMark>>,
    props: Rc<VecModel<VjParam>>,
}

pub(crate) struct AdvancedOutput<E: Host> {
    editor: Weak<E>,
    app: Arc<App>,
    window: AdvancedOutputWindow,
    inner: RefCell<Inner>,
    models: Models,
    textured: Arc<AtomicBool>,
    timer: Timer,
    positioned: Cell<bool>,
}

pub(crate) trait Host: Sized + 'static {
    fn slot(&self) -> &RefCell<Option<Rc<AdvancedOutput<Self>>>>;
    fn backend(&self) -> &Arc<App>;
    fn native_window(&self) -> &slint::Window;
    fn project(&self) -> std::cell::Ref<'_, xhape_project::Project>;
    fn accepts_project_input(&self) -> bool;
    fn shortcut(&self, combo: &str) -> Option<String>;
    /// Whether that history, or that of the `fixtures`, has something to undo and to redo.
    fn output_history(&self, fixtures: bool) -> (bool, bool);
    /// Undoes or redoes a step of the Advanced Output window's own history, or of that of its `fixtures`.
    fn step_output_history(self: &Rc<Self>, undo: bool, fixtures: bool);
    /// Takes the answer to an Advanced Output command as a step of that history.
    fn apply_mapping(
        self: &Rc<Self>,
        answer: xhape_project::Result<ProjectState>,
    ) -> Result<(), String>;
    fn apply_output(
        self: &Rc<Self>,
        answer: xhape_project::Result<ProjectState>,
    ) -> Result<(), String>;
    fn background<T: Send + 'static>(
        &self,
        work: impl FnOnce(&App) -> T + Send + 'static,
        done: impl FnOnce(&Rc<Self>, T) + Send + 'static,
    );

    fn output_error(&self, message: String);
    fn route(self: &Rc<Self>, display: u8, fullscreen: bool) {
        if !self.accepts_project_input() {
            return;
        }
        self.background(
            move |app| app.video_display_route(display.into(), fullscreen),
            |editor, op| {
                if !editor.accepts_project_input() {
                    return;
                }
                let project = editor.project().clone();
                let answer = op.and_then(|op| editor.backend().video_screen_edit(project, op));
                if let Err(message) = editor.apply_mapping(answer) {
                    editor.output_error(message);
                }
            },
        );
    }

    fn rename_project(self: &Rc<Self>, name: &str) -> Result<(), String> {
        if !self.accepts_project_input() {
            return Err(self.native_stop_message());
        }
        let project = self.project().clone();
        let answer = self.backend().project_rename(project, name);
        self.apply_output(answer)
    }

    /// Whether the recovery copy is saved by itself, and every how many seconds: they travel with the project.
    fn autosave(self: &Rc<Self>, autosave: xhape_project::Autosave) -> Result<(), String> {
        if !self.accepts_project_input() {
            return Err(self.native_stop_message());
        }
        let project = self.project().clone();
        let seconds = autosave.interval_seconds.to_string();
        let answer = self
            .backend()
            .project_set_autosave(project, autosave.enabled, seconds);
        self.apply_output(answer)
    }

    /// Pins the voice of this installation to the project, or lets the project follow the installation again.
    fn keep_voice(self: &Rc<Self>, keep: bool) -> Result<(), String> {
        if !self.accepts_project_input() {
            return Err(self.native_stop_message());
        }
        let project = self.project().clone();
        let answer = if keep {
            self.backend().operator_freeze(project)
        } else {
            let op = OperatorOp::SetVoice {
                track_id: None,
                voice: None,
            };
            self.backend().operator_edit(project, op)
        };
        self.apply_output(Ok(answer.map_err(|err| err.message_key())?))
    }

    /// Changes the timecode of the active timeline: the rate it counts at, or the start typed as `start`.
    fn retime(self: &Rc<Self>, rate: Option<FrameRate>, start: &str) -> Result<(), String> {
        let output = self.backend().output();
        if !self.accepts_project_input()
            || xhape_app::transport::is_playing(output)
            || xhape_app::transport::show_reader(output)
                .is_some_and(|reader| reader.show().is_some())
        {
            return Err(self.native_stop_message());
        }
        let project = self.project().clone();
        let answer = match rate {
            Some(rate) => self.backend().timeline_set_rate(project, rate),
            None => {
                let now = self
                    .backend()
                    .active_timeline(&project)
                    .map_err(|err| err.to_string())?;
                let rate = now.timecode.frame_rate;
                let start = self
                    .backend()
                    .parse_timecode(start, rate)
                    .ok_or("prefs.invalid")?;
                self.backend().timeline_set_timecode(project, rate, start)
            }
        };
        self.apply_output(answer)
    }

    fn composition(self: &Rc<Self>, text: &str) -> Result<(), String> {
        if !self.accepts_project_input()
            || xhape_app::transport::is_playing(self.backend().output())
        {
            return Err(self.native_stop_message());
        }
        let project = self.project().clone();
        let answer = self.backend().video_composition_text(project, text);
        self.apply_output(answer)
    }
    fn native_stop_message(&self) -> String;
    fn open_advanced(self: &Rc<Self>) {
        let open = self.slot().borrow().clone();
        let ao = match open {
            Some(ao) => ao,
            None => match AdvancedOutput::new(self) {
                Ok(ao) => {
                    *self.slot().borrow_mut() = Some(Rc::clone(&ao));
                    ao
                }
                Err(err) => return log::error!("the advanced output did not open: {err}"),
            },
        };
        ao.open();
    }

    /// Closes the window, which the show's own window going away takes with it.
    fn close_advanced(&self) {
        let ao = self.slot().borrow().clone();
        if let Some(ao) = ao {
            ao.close();
        }
    }

    /// The project changed: the window shows it.
    fn advanced_changed(&self) {
        let ao = self.slot().borrow().clone();
        if let Some(ao) = ao {
            ao.draw();
        }
    }
}

fn colour(hex: &str) -> slint::Color {
    let byte = |at: usize| {
        hex.get(at..at + 2)
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            .unwrap_or(0)
    };
    slint::Color::from_rgb_u8(byte(1), byte(3), byte(5))
}

/// The place `x`, `y` of the viewport on the stage, which is `size` pixels large.
fn pointer(inner: &Inner, size: Size, x: f32, y: f32) -> Pointer {
    let (at, viewport) = inner.navigation.picture_point(size, Point { x, y });
    Pointer { at, viewport }
}

fn entry(label: String) -> MenuEntry {
    ticked(label, false, false)
}

fn ticked(label: String, checked: bool, disabled: bool) -> MenuEntry {
    MenuEntry {
        kind: MenuKind::Item,
        label: label.into(),
        shortcut: Default::default(),
        checked,
        disabled,
        flag: Default::default(),
        sub: ModelRc::default(),
    }
}

fn rule() -> MenuEntry {
    MenuEntry {
        kind: MenuKind::Rule,
        ..entry(String::new())
    }
}

/// The commands of a path through `points`, in a box 1000 high and 1000 times the `aspect` wide, which the window
/// scales to the picture (a path keeps its proportions, so the box has the picture's).
fn path(points: &[Point], close: bool, aspect: f32) -> String {
    let mut commands = String::new();
    for (at, p) in points.iter().enumerate() {
        commands.push_str(&format!(
            "{} {:.1} {:.1} ",
            if at == 0 { "M" } else { "L" },
            p.x * 1000.0 * aspect,
            p.y * 1000.0
        ));
    }
    if close && !points.is_empty() {
        commands.push('Z');
    }
    commands
}

/// A vertical line at `at` of the width, or a horizontal one at `at` of the height, in the box of [`path`].
fn line(vertical: bool, at: f32, aspect: f32) -> String {
    let wide = 1000.0 * aspect;
    if vertical {
        let v = at * wide;
        format!("M {v:.1} 0 L {v:.1} 1000 ")
    } else {
        let v = at * 1000.0;
        format!("M 0 {v:.1} L {wide:.1} {v:.1} ")
    }
}

/// The lines of a grid of cells of `step` (fractions of the picture); no more than a couple of hundred each way.
fn grid_path((x, y): (f32, f32), aspect: f32) -> String {
    let mut commands = String::new();
    for (step, vertical) in [(x, true), (y, false)] {
        if !step.is_finite() || step <= 0.0 {
            continue;
        }
        let every = (1.0 / step / 200.0).ceil().max(1.0);
        let mut at = step * every;
        while at < 1.0 {
            commands.push_str(&line(vertical, at, aspect));
            at += step * every;
        }
    }
    commands
}

/// The lines of the guides of a snap.
fn guides_path(canvas: &Canvas, aspect: f32) -> String {
    let mut commands = String::new();
    for guide in &canvas.guides {
        commands.push_str(&line(guide.axis == 'x', guide.value, aspect));
    }
    for s in &canvas.segments {
        commands.push_str(&path(&[s.from, s.to], false, aspect));
    }
    commands
}

impl<E: Host> AdvancedOutput<E> {
    fn new(editor: &Rc<E>) -> Result<Rc<Self>, String> {
        let window = AdvancedOutputWindow::new().map_err(|err| err.to_string())?;
        crate::apply_widgets!(window);
        crate::gpu::watch(&window).map_err(|err| err.to_string())?;
        let models = Models {
            tree: Rc::default(),
            blocks: Rc::default(),
            shapes: Rc::default(),
            grips: Rc::default(),
            marks: Rc::default(),
            labels: Rc::default(),
            props: Rc::default(),
        };
        let data = window.global::<AoData>();
        data.set_tree(ModelRc::from(models.tree.clone()));
        data.set_blocks(ModelRc::from(models.blocks.clone()));
        data.set_shapes(ModelRc::from(models.shapes.clone()));
        data.set_grips(ModelRc::from(models.grips.clone()));
        data.set_marks(ModelRc::from(models.marks.clone()));
        data.set_labels(ModelRc::from(models.labels.clone()));
        data.set_props(ModelRc::from(models.props.clone()));
        let ao = Rc::new(Self {
            editor: Rc::downgrade(editor),
            app: Arc::clone(editor.backend()),
            window,
            inner: RefCell::new(Inner {
                ao: Advanced::default(),
                navigation: Navigation::default(),
                status: None,
                library: Vec::new(),
                composition: None,
                asking: false,
                tree: Vec::new(),
                rows: Vec::new(),
                sigs: Vec::new(),
                serial: 0,
                shown: (String::new(), 0),
                stream: None,
                leds: None,
                message: String::new(),
                menu: Vec::new(),
            }),
            models,
            // Always pixels: the composition's textures are one ring that the VJ dock's monitors also draw into, so
            // a second consumer made the input stage skip. Pixels share the backend's cached picture, as the
            // screens of the output stage do.
            textured: Arc::new(AtomicBool::new(false)),
            timer: Timer::default(),
            positioned: Cell::new(false),
        });
        ao.wire();
        Ok(ao)
    }

    fn open(self: &Rc<Self>) {
        if let Err(err) = self.window.show() {
            return log::error!("the advanced output did not open: {err}");
        }
        if !self.positioned.replace(true) {
            let monitor = self.editor.upgrade().and_then(|editor| {
                editor
                    .native_window()
                    .with_winit_window(|native| native.current_monitor())
                    .flatten()
            });
            windowing::place(&self.window, monitor, WindowPresentation::Normal);
        }
        self.window.invoke_sync_viewport();
        self.window.invoke_focus_keys();
        let weak = Rc::downgrade(self);
        self.timer.start(TimerMode::Repeated, STATUS, move || {
            if let Some(ao) = weak.upgrade() {
                ao.ask();
            }
        });
        self.load_library();
        self.ask();
        self.draw();
    }

    fn close(&self) {
        self.timer.stop();
        {
            let mut inner = self.inner.borrow_mut();
            inner.stream = None;
            inner.leds = None;
            inner.navigation.end_pan();
            inner.ao.cancel();
        }
        let _ = self.window.hide();
    }

    /// Asks, off the UI thread, for the displays and the state of each screen (the platform answers them).
    fn ask(self: &Rc<Self>) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        if std::mem::replace(&mut self.inner.borrow_mut().asking, true) {
            return;
        }
        editor.background(
            |app| (app.video_output_status(), app.video_composition_size()),
            |editor, (status, composition)| {
                let ao = editor.slot().borrow().clone();
                if let Some(ao) = ao {
                    {
                        let mut inner = ao.inner.borrow_mut();
                        inner.asking = false;
                        inner.status = Some(status);
                        inner.composition = Some(composition);
                    }
                    ao.draw();
                }
            },
        );
    }

    // ---- What is shown ----

    /// The words an error is shown with.
    fn told(&self, error: &str) -> String {
        crate::errors::told(&self.window.global::<Words>(), error)
    }

    fn words(
        &self,
    ) -> (
        impl Fn(&str) -> String + '_,
        impl Fn(&str, &[String]) -> String + '_,
    ) {
        let words = self.window.global::<Words>();
        let say = {
            let words = self.window.global::<Words>();
            move |key: &str| words.invoke_label(key.into()).to_string()
        };
        let many = move |key: &str, values: &[String]| match values {
            [] => words.invoke_label(key.into()).to_string(),
            [a] => words
                .invoke_label1(key.into(), a.as_str().into())
                .to_string(),
            [a, b] => words
                .invoke_label2(key.into(), a.as_str().into(), b.as_str().into())
                .to_string(),
            [a, b, c, ..] => words
                .invoke_label3(
                    key.into(),
                    a.as_str().into(),
                    b.as_str().into(),
                    c.as_str().into(),
                )
                .to_string(),
        };
        (say, many)
    }

    /// What the show and the backend say, as the window draws it.
    fn view(&self, inner: &Inner) -> Option<View> {
        let editor = self.editor.upgrade()?;
        let project = editor.project();
        let screens = xhape_project::mapping::screens(&project.output.screens);
        let (w, h) = project
            .output
            .composition
            .map(|c| (c.width, c.height))
            .or(inner.composition)
            .unwrap_or(DEFAULT);
        let current = inner.ao.current(&screens)?;
        let (dw, dh) = inner
            .status
            .as_ref()
            .and_then(|status| {
                let chosen = status
                    .screens
                    .iter()
                    .find(|s| s.id == current.id)?
                    .chosen
                    .as_ref()?;
                status.displays.iter().find(|d| d.id == *chosen)
            })
            .map_or(DEFAULT, |d| (d.width, d.height));
        Some(View {
            picture: Size {
                width: w as f32,
                height: h as f32,
            },
            display: Size {
                width: dw as f32,
                height: dh as f32,
            },
            images: xhape_app::vj_view::advanced::images(&project.videos),
            fixtures: project.output.fixtures.clone(),
            vj: project.vj.clone(),
            overlaps: xhape_project::mapping::has_overlaps(&screens),
            screens,
        })
    }

    /// Writes what the window shows: the tree, the picture's shapes and handles, the tools and the properties.
    fn draw(self: &Rc<Self>) {
        if !self.window.window().is_visible() {
            return;
        }
        let mut guard = self.inner.borrow_mut();
        let inner = &mut *guard;
        let Some(view) = self.view(inner) else {
            return;
        };
        inner.ao.normalize(&view.screens);
        let (say, many) = self.words();
        let text = |word: &Word| word.text(&say, &many);
        let data = self.window.global::<AoData>();
        let stage = inner.ao.stage;
        let size = view.stage(&inner.ao);
        let current = inner.ao.current(&view.screens).cloned();
        let Some(current) = current else {
            return;
        };

        // The picture and what is over it.
        let aspect = size.width / size.height.max(1.0);
        let fixture = inner.ao.current_fixture(&view.fixtures);
        let mut has_leds = false;
        // Where a drag takes a slice is not in the show yet, so its LEDs wait for the end of it.
        let show_leds = inner.ao.tools.leds && !inner.ao.dragging();
        if let Some(canvas) = inner.ao.canvas(&view.screens, size) {
            has_leds = canvas.blocks.iter().any(|b| b.leds);
            self.models.blocks.set_vec(
                canvas
                    .blocks
                    .iter()
                    .map(|b| {
                        let corners = b.rect.turned_corners(b.rotation, aspect);
                        let plain = b.rotation == 0.0 && !b.shaped;
                        AoBlock {
                            x: if plain { b.rect.x } else { corners[0].x },
                            y: if plain { b.rect.y } else { corners[0].y },
                            w: b.rect.width,
                            h: b.rect.height,
                            plain,
                            commands: path(&b.outline, true, aspect).into(),
                            name: b.name.as_str().into(),
                            selected: b.selected,
                            hidden: b.hidden,
                            leds: b.leds && show_leds,
                        }
                    })
                    .collect::<Vec<_>>(),
            );
            self.models.shapes.set_vec(
                canvas
                    .shapes
                    .iter()
                    .map(|s| AoShape {
                        commands: path(&s.outline, true, aspect).into(),
                        lines: s
                            .lines
                            .iter()
                            .map(|line| path(line, false, aspect))
                            .collect::<String>()
                            .into(),
                        selected: s.selected,
                        hidden: s.hidden,
                        mask: s.surface.kind == xhape_app::vj_view::advanced::Kind::Mask,
                        invert: s.invert,
                    })
                    .collect::<Vec<_>>(),
            );
            self.models.grips.set_vec(
                canvas
                    .grips
                    .iter()
                    .map(|g| AoGrip {
                        x: g.at.x,
                        y: g.at.y,
                        side: g.side,
                        kind: match g.handle {
                            Handle::Scale(_) => 0,
                            Handle::Rotate(_) => 1,
                            Handle::Point(_) if g.mask => 3,
                            Handle::Point(_) => 2,
                        },
                        selected: g.selected,
                        first: g.first,
                        curved: g.curved,
                    })
                    .collect::<Vec<_>>(),
            );
            self.models.marks.set_vec(
                canvas
                    .marks
                    .iter()
                    .map(|m| AoMark {
                        x: m.at.x,
                        y: m.at.y,
                        name: m.name.as_str().into(),
                    })
                    .collect::<Vec<_>>(),
            );
            data.set_frame_path(
                canvas
                    .frame
                    .map(|frame| path(&frame, true, aspect))
                    .unwrap_or_default()
                    .into(),
            );
            data.set_grid_path(
                canvas
                    .grid
                    .map(|grid| grid_path(grid, aspect))
                    .unwrap_or_default()
                    .into(),
            );
            data.set_guides_path(guides_path(&canvas, aspect).into());
            data.set_wire_path(Default::default());
            self.models.labels.set_vec(Vec::new());
        } else {
            self.draw_fixture(&data, fixture, aspect);
        }
        data.set_aspect(aspect);
        self.write_navigation(&inner.navigation);

        // The tree.
        inner.tree = if stage == Stage::Fixtures {
            inner.ao.fixture_rows(&view.fixtures)
        } else {
            inner.ao.tree(&view.screens, inner.status.as_ref())
        };
        self.models.tree.set_vec(
            inner
                .tree
                .iter()
                .map(|row| AoRow {
                    kind: match row.kind {
                        RowKind::Screen => 0,
                        RowKind::Slice => 1,
                        RowKind::Mask => 2,
                        RowKind::Adds => 3,
                        RowKind::Fixture => 4,
                    },
                    name: row.name.as_str().into(),
                    hidden: row.hidden,
                    selected: row.selected,
                    on: row.on,
                    open: row.open,
                })
                .collect::<Vec<_>>(),
        );

        // The tools, the composition and the hints.
        data.set_stage(stage.index());
        if let Some(editor) = self.editor.upgrade() {
            let (undo, redo) = editor.output_history(stage == Stage::Fixtures);
            data.set_can_undo(undo);
            data.set_can_redo(redo);
        }
        data.set_mode(inner.ao.mode.index());
        let tools = inner.ao.tools;
        data.set_grid_on(tools.grid);
        data.set_snap_on(tools.snap);
        data.set_guides_on(tools.guides);
        data.set_linked_on(tools.linked);
        data.set_leds_on(tools.leds);
        data.set_has_leds(has_leds);
        data.set_show_leds(show_leds);
        data.set_grid_w(tools.grid_width.to_string().into());
        data.set_grid_h(tools.grid_height.to_string().into());
        data.set_snap_d(tools.snap_distance.to_string().into());
        data.set_pattern(inner.ao.pattern);
        data.set_comp_w((view.picture.width as u32).to_string().into());
        data.set_comp_h((view.picture.height as u32).to_string().into());
        let hint = match stage {
            Stage::Input if current.slices.is_empty() => say("vj.ao.noSlices"),
            Stage::Input => say("vj.ao.inputHint"),
            Stage::Fixtures if fixture.is_none() => say("vj.fixture.none"),
            Stage::Fixtures => say("vj.fixture.hint"),
            Stage::Output => many(
                "vj.ao.outputHint",
                &[
                    (view.display.width as u32).to_string(),
                    (view.display.height as u32).to_string(),
                ],
            ),
        };
        data.set_hint(hint.into());
        data.set_hint_more(
            if stage == Stage::Output || (stage == Stage::Input && !current.slices.is_empty()) {
                say("vj.ao.selectHint")
            } else {
                String::new()
            }
            .into(),
        );
        data.set_message(inner.message.as_str().into());

        // What is picked.
        if !inner.ao.dragging() {
            let rows = inner.ao.rows(&Context {
                screen: &current,
                overlaps: view.overlaps,
                status: inner.status.as_ref(),
                picture: view.picture,
                display: view.display,
                images: view.images.clone(),
                screens: &view.screens,
                fixtures: &view.fixtures,
                library: &inner.library,
                vj: Some(&view.vj),
            });
            let params: Vec<(VjParam, String)> = rows.iter().map(|row| param(row, &text)).collect();
            let sigs: Vec<String> = rows
                .iter()
                .zip(&params)
                .map(|(row, (_, label))| format!("{label}|{:?}|{:?}", row.hint, row.body))
                .collect();
            let shown = if stage == Stage::Fixtures {
                let id = fixture.map(|f| f.id.clone()).unwrap_or_default();
                (id, usize::MAX)
            } else {
                (current.id.clone(), inner.ao.selection.surfaces.len())
            };
            let fresh = shown != inner.shown;
            if fresh {
                inner.serial += 1;
                inner.shown = shown;
                data.set_props_serial(inner.serial);
            }
            if fresh {
                self.models
                    .props
                    .set_vec(params.into_iter().map(|(p, _)| p).collect::<Vec<_>>());
            } else if sigs != inner.sigs {
                // A row is written where it is, so a dropdown that is open while its ticks are flipped stays open.
                let model = &self.models.props;
                for (at, (p, _)) in params.into_iter().enumerate() {
                    if at >= model.row_count() {
                        model.push(p);
                    } else if inner.sigs.get(at) != Some(&sigs[at]) {
                        model.set_row_data(at, p);
                    }
                }
                while model.row_count() > sigs.len() {
                    model.remove(model.row_count() - 1);
                }
            }
            inner.sigs = sigs;
            inner.rows = rows;
        }

        // The LEDs over it, while a slice of the screen has some.
        let want = (has_leds && tools.leds).then(|| current.id.clone());
        if inner.leds.as_ref().map(|(of, _)| of) != want.as_ref() {
            inner.leds = None;
            data.set_leds(slint::Image::default());
            let weak = self.window.as_weak();
            inner.leds = want.and_then(|id| {
                let source = FrameSource::Leds(id.clone());
                monitors::follow(&self.app, source, &self.textured, move |image| {
                    if let Some(window) = weak.upgrade() {
                        window.global::<AoData>().set_leds(image);
                    }
                })
                .map(|stream| (id, stream))
            });
        }

        // The picture follows the stage and the screen; a fixture has none.
        if stage == Stage::Fixtures {
            inner.stream = None;
            return;
        }
        let want = (stage, current.id.clone());
        if inner.stream.as_ref().map(|(of, _)| of) != Some(&want) {
            inner.stream = None;
            data.set_picture(slint::Image::default());
            let source = match stage {
                Stage::Output => FrameSource::Screen(current.id),
                _ => FrameSource::Input(current.id),
            };
            let weak = self.window.as_weak();
            inner.stream = monitors::follow(&self.app, source, &self.textured, move |image| {
                if let Some(window) = weak.upgrade() {
                    window.global::<AoData>().set_picture(image);
                }
            })
            .map(|stream| (want, stream));
        }
    }

    fn write_navigation(&self, navigation: &Navigation) {
        let data = self.window.global::<AoData>();
        // Fitting uses only the aspect ratio, before the independent logical-pixel zoom.
        let frame = navigation.frame(Size {
            width: data.get_aspect(),
            height: 1.0,
        });
        data.set_picture_x(frame.x);
        data.set_picture_y(frame.y);
        data.set_picture_width(frame.width);
        data.set_picture_height(frame.height);
        data.set_zoom_label(format!("{:.0}%", navigation.percent()).into());
    }

    // ---- What the user did ----

    fn wire(self: &Rc<Self>) {
        let data = self.window.global::<AoData>();
        self.on(
            |d, f| d.on_stage_picked(f),
            |ao, i| {
                if let Some(stage) = Stage::from_index(i) {
                    let mut inner = ao.inner.borrow_mut();
                    // A fixture has nothing to do with the size of the picture, so neither has its zoom.
                    if (stage == Stage::Fixtures) != (inner.ao.stage == Stage::Fixtures) {
                        inner.navigation.fit();
                    }
                    inner.ao.set_stage(stage);
                }
                ao.draw();
            },
        );
        self.on(
            |d, f| d.on_mode_picked(f),
            |ao, i| {
                if let Some(mode) = Mode::from_index(i) {
                    ao.inner.borrow_mut().ao.set_mode(mode);
                }
                ao.draw();
            },
        );
        self.on(
            |d, f| d.on_tool_flipped(f),
            |ao, i| {
                if let Some(switch) = Switch::from_index(i) {
                    ao.inner.borrow_mut().ao.tools.flip(switch);
                }
                ao.draw();
            },
        );
        self.on(
            |d, f| d.on_tool_typed(move |i, text| f((i, text))),
            |ao, (i, text)| {
                if let Some(number) = Number::from_index(i) {
                    ao.inner.borrow_mut().ao.tools.set(number, &text);
                }
                ao.draw();
            },
        );
        self.install_files();
        self.on(
            |d, f| d.on_step(f),
            |ao, undo| {
                // What is being typed in a field is taken when it is left, which Slint says after the timers that are
                // due: the second one comes after it.
                ao.window.invoke_focus_keys();
                let weak = Rc::downgrade(ao);
                Timer::single_shot(Duration::ZERO, move || {
                    Timer::single_shot(Duration::ZERO, move || {
                        if let Some(ao) = weak.upgrade() {
                            ao.step(undo);
                        }
                    });
                });
            },
        );
        self.on(
            |d, f| d.on_pattern_flipped(move || f(())),
            |ao, ()| {
                let on = {
                    let mut inner = ao.inner.borrow_mut();
                    inner.ao.pattern = !inner.ao.pattern;
                    inner.ao.pattern
                };
                ao.app.video_output_pattern(on);
                ao.draw();
            },
        );
        self.on(
            |d, f| d.on_composition_typed(move |i, text| f((i, text))),
            |ao, (i, text)| {
                let Some(view) = ao.view(&ao.inner.borrow()) else {
                    return;
                };
                let (w, h) = (view.picture.width as u32, view.picture.height as u32);
                let (w, h) = if i == 0 {
                    (text.to_string(), h.to_string())
                } else {
                    (w.to_string(), text.to_string())
                };
                ao.apply(
                    |app, project| app.video_composition_set(project, &w, &h),
                    After::Nothing,
                );
            },
        );
        self.on(
            |d, f| d.on_screen_added(move || f(())),
            |ao, ()| {
                if ao.inner.borrow().ao.stage == Stage::Fixtures {
                    return ao.add_fixture();
                }
                ao.edit(
                    Request::Screen(ScreenOp::Add),
                    After::Last(xhape_app::vj_view::advanced::Added::Screen),
                );
            },
        );
        self.on(
            |d, f| d.on_slice_added(move || f(())),
            |ao, ()| {
                if let Some(screen) = ao.current_screen() {
                    ao.edit(
                        Request::Mapping {
                            screen,
                            op: MappingOp::Add,
                        },
                        After::Last(xhape_app::vj_view::advanced::Added::Slice),
                    );
                }
            },
        );
        self.on(
            |d, f| d.on_mask_added(move || f(())),
            |ao, ()| {
                if let Some(screen) = ao.current_screen() {
                    ao.edit(
                        Request::Mask {
                            screen,
                            op: xhape_project::mapping::MaskOp::Add,
                        },
                        After::Last(xhape_app::vj_view::advanced::Added::Mask),
                    );
                }
            },
        );
        self.on(
            |d, f| d.on_row_clicked(move |at, shift| f((at, shift))),
            |ao, (at, shift)| {
                let row = ao.row(at);
                if let Some(row) = row {
                    if row.kind == RowKind::Fixture {
                        ao.inner.borrow_mut().ao.show_fixture(&row.id);
                        return ao.draw();
                    }
                    let surface = match row.kind {
                        RowKind::Slice => {
                            Some(xhape_app::vj_view::advanced::Surface::slice(&row.id))
                        }
                        RowKind::Mask => Some(xhape_app::vj_view::advanced::Surface::mask(&row.id)),
                        _ => None,
                    };
                    if row.kind != RowKind::Adds {
                        ao.inner.borrow_mut().ao.select(&row.screen, surface, shift);
                        ao.draw();
                    }
                }
            },
        );
        self.on(
            |d, f| d.on_row_hidden(f),
            |ao, at| {
                if let Some(request) = ao.row(at).and_then(|row| Advanced::hide(&row)) {
                    ao.edit(request, After::Nothing);
                }
            },
        );
        self.on(
            |d, f| d.on_row_switched(f),
            |ao, at| {
                if let Some(row) = ao.row(at) {
                    ao.edit(
                        Request::Screen(ScreenOp::Enable {
                            id: row.id.clone(),
                            enabled: !row.on,
                        }),
                        After::Nothing,
                    );
                }
            },
        );
        self.on(
            |d, f| d.on_viewport_resized(move |w, h| f((w, h))),
            |ao, (w, h)| {
                let mut inner = ao.inner.borrow_mut();
                let cancelled = inner.ao.cancel();
                inner.navigation.end_pan();
                inner.navigation.resize(w, h);
                ao.write_navigation(&inner.navigation);
                drop(inner);
                if cancelled {
                    ao.draw();
                }
            },
        );
        self.on(
            |d, f| d.on_canvas_down(move |x, y, shift, middle| f((x, y, shift, middle))),
            |ao, (x, y, shift, middle)| {
                ao.window.invoke_focus_keys();
                let mut inner = ao.inner.borrow_mut();
                if inner.ao.dragging() || inner.navigation.panning() {
                    return;
                }
                let at = Point { x, y };
                if middle {
                    inner.navigation.begin_pan(at);
                    return;
                }
                let Some(view) = ao.view(&inner) else {
                    return;
                };
                let size = view.stage(&inner.ao);
                let (at, pixels) = inner.navigation.picture_point(size, at);
                let changed = inner.ao.press(&view.screens, size, at, pixels, shift);
                drop(inner);
                if changed {
                    ao.draw();
                }
            },
        );
        self.on(
            |d, f| d.on_canvas_moved(move |x, y, alt| f((x, y, alt))),
            |ao, (x, y, alt)| {
                let mut inner = ao.inner.borrow_mut();
                let at = Point { x, y };
                if inner.navigation.panning() {
                    inner.navigation.pan_to(at);
                    ao.write_navigation(&inner.navigation);
                    return;
                }
                if !inner.ao.dragging() {
                    return;
                }
                let Some(view) = ao.view(&inner) else {
                    return;
                };
                let size = view.stage(&inner.ao);
                let (at, _) = inner.navigation.picture_point(size, at);
                let changed = inner.ao.drag(&view.screens, size, at, alt);
                drop(inner);
                if changed {
                    ao.draw();
                }
            },
        );
        self.on(
            |d, f| d.on_canvas_up(move |x, y, alt, middle| f((x, y, alt, middle))),
            |ao, (x, y, alt, middle)| {
                let commit = {
                    let mut inner = ao.inner.borrow_mut();
                    if middle || inner.navigation.panning() {
                        inner.navigation.end_pan();
                        let cancelled = inner.ao.cancel();
                        drop(inner);
                        if cancelled {
                            ao.draw();
                        }
                        return;
                    }
                    if !inner.ao.dragging() {
                        return;
                    }
                    let Some(view) = ao.view(&inner) else {
                        return;
                    };
                    let size = view.stage(&inner.ao);
                    let (at, _) = inner.navigation.picture_point(size, Point { x, y });
                    inner.ao.release(size, at, alt)
                };
                match commit {
                    // One undo step for the whole drag.
                    Some(commit) => ao.apply(
                        |app, project| {
                            app.video_mapping_transform(project, &commit.screen, &commit.transform)
                        },
                        After::Nothing,
                    ),
                    None => ao.draw(),
                }
            },
        );
        self.on(
            |d, f| d.on_canvas_doubled(move |x, y| f((x, y))),
            |ao, (x, y)| {
                let outcome = {
                    let mut inner = ao.inner.borrow_mut();
                    let Some(view) = ao.view(&inner) else {
                        return;
                    };
                    let size = view.stage(&inner.ao);
                    let pointer = pointer(&inner, size, x, y);
                    inner
                        .ao
                        .double_click(&view.screens, size, view.picture, pointer)
                };
                ao.run(outcome);
            },
        );
        self.on(
            |d, f| d.on_canvas_menu(move |x, y| f((x, y))),
            |ao, (x, y)| {
                ao.window.invoke_focus_keys();
                let keys = {
                    let mut inner = ao.inner.borrow_mut();
                    let Some(view) = ao.view(&inner) else {
                        return;
                    };
                    let size = view.stage(&inner.ao);
                    let pointer = pointer(&inner, size, x, y);
                    inner.ao.menu(&view.screens, size, view.picture, pointer)
                };
                if keys.is_empty() {
                    return;
                }
                let (keys, asks): (Vec<_>, Vec<_>) = keys.into_iter().unzip();
                ao.inner.borrow_mut().menu = asks;
                ao.draw();
                let (say, many) = ao.words();
                let list: Vec<MenuEntry> = keys
                    .iter()
                    .map(|key| ticked(key.text.text(&say, &many), key.on, key.disabled))
                    .collect();
                let data = ao.window.global::<AoData>();
                data.set_menu(ModelRc::new(VecModel::from(list)));
                ao.window.invoke_open_menu(x, y);
            },
        );
        self.on(
            |d, f| d.on_menu_chosen(f),
            |ao, row| {
                let asks = std::mem::take(&mut ao.inner.borrow_mut().menu);
                let chosen = usize::try_from(row)
                    .ok()
                    .and_then(|i| asks.into_iter().nth(i));
                if let Some(outcome) = chosen {
                    ao.run(outcome);
                }
                ao.window.invoke_focus_keys();
            },
        );
        self.on(
            |d, f| d.on_canvas_cancelled(move || f(())),
            |ao, ()| {
                let mut inner = ao.inner.borrow_mut();
                inner.navigation.end_pan();
                let redraw = inner.ao.cancel();
                drop(inner);
                if redraw {
                    ao.draw();
                }
            },
        );
        self.on(
            |d, f| d.on_wheel_zoom(move |x, y, delta| f((x, y, delta))),
            |ao, (x, y, delta)| {
                let mut inner = ao.inner.borrow_mut();
                if !inner.ao.dragging() && !inner.navigation.panning() {
                    inner
                        .navigation
                        .zoom(Point { x, y }, (delta * 0.002).clamp(-0.4, 0.4).exp());
                    ao.write_navigation(&inner.navigation);
                }
            },
        );
        self.on(
            |d, f| d.on_zoom_step(f),
            |ao, step| {
                let mut inner = ao.inner.borrow_mut();
                if !inner.ao.dragging() && !inner.navigation.panning() {
                    if step == 0 {
                        inner.navigation.fit();
                    } else {
                        inner.navigation.zoom_center(1.25_f32.powi(step));
                    }
                    ao.write_navigation(&inner.navigation);
                    ao.window.invoke_focus_keys();
                }
            },
        );
        let weak = Rc::downgrade(self);
        data.on_key(move |text, ctrl, alt, shift, meta| {
            weak.upgrade()
                .is_some_and(|ao| ao.key(&text, ctrl, alt, shift, meta))
        });
        self.wire_props();
        let weak = self.window.as_weak();
        self.window.on_minimize(move || {
            if let Some(window) = weak.upgrade() {
                window.window().set_minimized(true);
            }
        });
        let weak = self.window.as_weak();
        self.window.on_maximize(move || {
            if let Some(window) = weak.upgrade() {
                let window = window.window();
                window.set_maximized(!window.is_maximized());
            }
        });
        let weak = self.window.as_weak();
        self.window.on_drag_window(move || {
            if let Some(window) = weak.upgrade() {
                window.window().with_winit_window(|native| {
                    let _ = native.drag_window();
                });
            }
        });
        let weak = Rc::downgrade(self);
        self.window.on_close_window(move || {
            if let Some(ao) = weak.upgrade() {
                ao.close();
            }
        });
        let weak = Rc::downgrade(self);
        self.window.window().on_close_requested(move || {
            if let Some(ao) = weak.upgrade() {
                ao.close();
            }
            slint::CloseRequestResponse::KeepWindowShown
        });
    }

    /// Runs `call` with the window for a callback of its global.
    fn on<A: 'static>(
        self: &Rc<Self>,
        install: impl FnOnce(&AoData<'_>, Box<dyn Fn(A)>),
        call: impl Fn(&Rc<Self>, A) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        install(
            &self.window.global::<AoData>(),
            Box::new(move |args| {
                if let Some(ao) = weak.upgrade() {
                    call(&ao, args);
                }
            }),
        );
    }

    /// The controls of the properties, which say the row they are of.
    fn wire_props(self: &Rc<Self>) {
        let data = self.window.global::<InspectorData>();
        // Enter ends the typing, so the undo keys are the window's again and not the field's.
        let weak = Rc::downgrade(self);
        data.on_entered(move || {
            if let Some(ao) = weak.upgrade() {
                ao.window.invoke_focus_keys();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_picked(move |row, index| {
            if let Some(ao) = weak.upgrade() {
                ao.run_row(row, &|r| r.picked(usize::try_from(index).unwrap_or(0)));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_written(move |row, text| {
            if let Some(ao) = weak.upgrade() {
                ao.run_row(row, &|r| r.written(&text));
            }
        });
        let window = self.window.as_weak();
        data.on_eyedrop(move |row| {
            if let Some(window) = window.upgrade() {
                let weak = window.as_weak();
                crate::eyedropper::start(&window, move |hex| {
                    if let Some(window) = weak.upgrade() {
                        window
                            .global::<InspectorData>()
                            .invoke_written(row, hex.into());
                    }
                });
            }
        });
        let weak = Rc::downgrade(self);
        data.on_typed(move |row, _, text| {
            if let Some(ao) = weak.upgrade() {
                ao.run_row(row, &|r| r.written(&text));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_flipped(move |row, on| {
            if let Some(ao) = weak.upgrade() {
                ao.run_row(row, &|r| r.flipped(on));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_pressed(move |row, key, _| {
            if let Some(ao) = weak.upgrade() {
                ao.run_row(row, &|r| r.pressed(usize::try_from(key).unwrap_or(0)));
            }
        });
        // A slider asks once it is let go, so a drag is one step of undo.
        let weak = Rc::downgrade(self);
        data.on_slid_end(move |row, _, fraction| {
            if let Some(ao) = weak.upgrade() {
                ao.run_row(row, &|r| r.slid(fraction));
            }
        });
    }

    /// What the control of a row asks, as the row says.
    fn run_row(self: &Rc<Self>, row: i32, ask: &dyn Fn(&Row) -> Outcome) {
        let outcome = {
            let inner = self.inner.borrow();
            usize::try_from(row)
                .ok()
                .and_then(|i| inner.rows.get(i))
                .map_or(Outcome::Nothing, ask)
        };
        self.run(outcome);
    }

    fn run(self: &Rc<Self>, outcome: Outcome) {
        match outcome {
            Outcome::Nothing => {}
            Outcome::Edit(request, after) => self.edit(request, after),
            Outcome::Library(op) => self.edit_library(op),
            Outcome::Web(link) => crate::links::open(link, ""),
            Outcome::ShowFixture(id) => {
                {
                    let mut inner = self.inner.borrow_mut();
                    inner.navigation.fit();
                    inner.ao.show_fixture(&id);
                }
                self.draw();
            }
        }
    }

    fn key(self: &Rc<Self>, text: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> bool {
        if text.chars().eq([char::from(Key::Escape)]) {
            let changed = self.inner.borrow_mut().ao.escape();
            self.draw();
            return changed;
        }
        let delete = [Key::Delete, Key::Backspace].map(char::from);
        if !(ctrl || alt || shift || meta) && delete.iter().any(|key| text.chars().eq([*key])) {
            let outcome = {
                let inner = self.inner.borrow();
                match self.view(&inner) {
                    Some(view) if !inner.ao.dragging() => {
                        inner.ao.delete_points(&view.screens, view.picture)
                    }
                    _ => Outcome::Nothing,
                }
            };
            let taken = !matches!(outcome, Outcome::Nothing);
            self.run(outcome);
            return taken;
        }
        let Some(editor) = self.editor.upgrade() else {
            return false;
        };
        let Some(combo) = crate::editor::combo_of(text, ctrl, alt, shift, meta) else {
            return false;
        };
        if !editor.accepts_project_input() {
            return false;
        }
        let action = editor.shortcut(&combo);
        let undo = match action.as_deref() {
            Some("undo") => true,
            Some("redo") => false,
            _ => return false,
        };
        self.step(undo);
        true
    }

    /// Undoes or redoes a step of the history of what the middle shows: the fixtures, or the rest.
    fn step(self: &Rc<Self>, undo: bool) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        if !editor.accepts_project_input() {
            return;
        }
        let fixtures = {
            let mut inner = self.inner.borrow_mut();
            inner.ao.cancel();
            inner.ao.selection.points.clear();
            inner.ao.stage == Stage::Fixtures
        };
        editor.step_output_history(undo, fixtures);
    }

    fn row(&self, at: i32) -> Option<TreeRow> {
        self.inner
            .borrow()
            .tree
            .get(usize::try_from(at).ok()?)
            .cloned()
    }

    fn current_screen(&self) -> Option<String> {
        let inner = self.inner.borrow();
        let view = self.view(&inner)?;
        inner.ao.current(&view.screens).map(|s| s.id.clone())
    }

    /// Asks the backend for `request` against the show as it is, and takes the answer.
    fn edit(self: &Rc<Self>, request: Request, after: After) {
        match request {
            Request::Mapping { screen, op } => self.apply(
                |app, project| app.video_mapping_edit(project, &screen, op),
                after,
            ),
            Request::Mask { screen, op } => self.apply(
                |app, project| app.video_mask_edit(project, &screen, op),
                after,
            ),
            Request::Screen(op) => {
                self.apply(|app, project| app.video_screen_edit(project, op), after)
            }
            Request::Fixture(op) => {
                self.apply(|app, project| app.video_fixture_edit(project, op), after)
            }
            Request::ImportLogo {
                screen,
                slice,
                card,
            } => self.import_logo(screen, slice, *card),
        }
    }

    /// Makes an edit of the output: one step of undo, then the selection the edit calls for.
    fn apply(
        self: &Rc<Self>,
        ask: impl FnOnce(&App, xhape_project::Project) -> xhape_project::Result<ProjectState>,
        after: After,
    ) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        if !editor.accepts_project_input() {
            return;
        }
        let project = editor.project().clone();
        let answered = editor.apply_mapping(ask(&self.app, project));
        let mut inner = self.inner.borrow_mut();
        match answered {
            Ok(()) => {
                inner.message.clear();
                let screens = xhape_project::mapping::screens(&editor.project().output.screens);
                inner.ao.after(&after, &screens);
                if after == After::Last(xhape_app::vj_view::advanced::Added::Fixture)
                    && let Some(added) = editor.project().output.fixtures.last()
                {
                    inner.ao.show_fixture(&added.id);
                }
            }
            Err(err) => {
                log::warn!("the output was not changed: {err}");
                inner.message = self.told(&err);
            }
        }
        drop(inner);
        self.draw();
    }

    /// Picks an image file, adds it to the media and makes it the logo of the slice's card.
    fn import_logo(
        self: &Rc<Self>,
        screen: String,
        slice: String,
        card: xhape_project::mapping::TestCard,
    ) {
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let project = editor.project().clone();
        let before: Vec<String> = project.videos.iter().map(|v| v.id.clone()).collect();
        let name = self.words().0("vj.card.logoImage");
        editor.background(
            move |app| {
                let path = rfd::FileDialog::new()
                    .set_title(name)
                    .add_filter(
                        "Image",
                        &[
                            "png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff", "svg",
                        ],
                    )
                    .pick_file()?;
                Some(app.project_import_image(project, &path))
            },
            move |editor, answer| {
                let Some(answer) = answer else {
                    return;
                };
                let ao = editor.slot().borrow().clone();
                let Some(ao) = ao else {
                    return;
                };
                if let Err(err) = editor.apply_mapping(answer) {
                    ao.inner.borrow_mut().message = ao.told(&err);
                    return ao.draw();
                }
                let added = editor
                    .project()
                    .videos
                    .iter()
                    .find(|v| !before.contains(&v.id))
                    .map(|v| v.id.clone());
                if let Some(id) = added {
                    let mut card = card;
                    card.logo = id;
                    card.show_logo = true;
                    ao.edit(
                        Request::Mapping {
                            screen,
                            op: MappingOp::SetTestCard { id: slice, card },
                        },
                        After::Nothing,
                    );
                }
            },
        );
    }
}

/// What a row of the properties shows, and the text of its words (to tell whether it changed).
fn param(row: &Row, text: &dyn Fn(&Word) -> String) -> (VjParam, String) {
    let label = text(&row.label);
    let hint = row.hint.as_ref().map(text).unwrap_or_default();
    let mut param = VjParam {
        kind: 1,
        label: label.as_str().into(),
        hint: hint.into(),
        depth: 0,
        a: VjNumber::default(),
        b: VjNumber::default(),
        segments: ModelRc::default(),
        entries: ModelRc::default(),
        buttons: ModelRc::default(),
        current: -1,
        text: Default::default(),
        placeholder: Default::default(),
        swatch: slint::Color::default(),
        masters: ModelRc::default(),
        can_link: false,
        master_id: Default::default(),
        master_name: Default::default(),
        on: false,
        fold: -1,
        count: Default::default(),
        dim: false,
        ..Default::default()
    };
    let mut signature = label;
    match &row.body {
        Body::Head => param.kind = 0,
        Body::Note => param.kind = 1,
        Body::Fact(word) => {
            param.kind = 9;
            let value = text(word);
            signature.push_str(&value);
            param.text = value.into();
        }
        Body::Text { value, placeholder } => {
            param.kind = 7;
            param.text = value.as_str().into();
            param.placeholder = placeholder.as_ref().map(text).unwrap_or_default().into();
        }
        Body::Colour(value) => {
            param.kind = 5;
            param.text = value.as_str().into();
            param.swatch = colour(value);
        }
        Body::Flag(on) => {
            param.kind = 6;
            param.on = *on;
        }
        Body::Select { options, current } => {
            param.kind = 4;
            let list: Vec<MenuEntry> = options.iter().map(|word| entry(text(word))).collect();
            param.entries = ModelRc::from(Rc::new(VecModel::from(list)));
            param.current = current.map_or(-1, |at| at as i32);
        }
        Body::Slider {
            text: shown,
            fraction,
        } => {
            param.kind = 2;
            param.a = VjNumber {
                present: true,
                tag: Default::default(),
                text: shown.as_str().into(),
                unit: Default::default(),
                fraction: *fraction,
                can_modulate: false,
                modulated: false,
                open: false,
                ..Default::default()
            };
        }
        Body::Multi { keys, summary } => {
            param.kind = 10;
            let list: Vec<MenuEntry> = keys
                .iter()
                .map(|key| ticked(text(&key.text), key.on, key.disabled))
                .collect();
            param.entries = ModelRc::from(Rc::new(VecModel::from(list)));
            param.text = text(summary).into();
        }
        Body::Menu { title, items } => {
            param.kind = 11;
            let list: Vec<MenuEntry> = items
                .iter()
                .map(|item| match item {
                    Some(key) => ticked(text(&key.text), key.on, key.disabled),
                    None => rule(),
                })
                .collect();
            param.entries = ModelRc::from(Rc::new(VecModel::from(list)));
            param.text = text(title).into();
        }
        Body::Keys(keys) => {
            param.kind = 8;
            let list: Vec<VjButton> = keys
                .iter()
                .map(|key| {
                    let words = text(&key.text);
                    VjButton {
                        icon: Default::default(),
                        text: words.as_str().into(),
                        tip: words.into(),
                        on: key.on,
                        disabled: key.disabled,
                        menu: false,
                        ..Default::default()
                    }
                })
                .collect();
            param.buttons = ModelRc::from(Rc::new(VecModel::from(list)));
        }
    }
    (param, signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f32, y: f32) -> Point {
        Point { x, y }
    }

    #[test]
    fn a_path_is_in_a_box_as_wide_as_the_picture_and_closes_when_asked() {
        let square = [pt(0.0, 0.0), pt(1.0, 0.0), pt(0.5, 0.5)];
        assert_eq!(
            path(&square, true, 2.0),
            "M 0.0 0.0 L 2000.0 0.0 L 1000.0 500.0 Z"
        );
        assert_eq!(path(&square[..2], false, 1.0), "M 0.0 0.0 L 1000.0 0.0 ");
        assert_eq!(path(&[], true, 1.0), "");
    }

    #[test]
    fn a_grid_has_a_line_between_the_cells_and_never_a_crowd() {
        // Cells of a quarter: three lines across and three down.
        let grid = grid_path((0.25, 0.25), 1.0);
        assert_eq!(grid.matches('M').count(), 6);
        // A cell of a pixel on a 1920 picture is thinned out.
        let fine = grid_path((1.0 / 1920.0, 1.0 / 1080.0), 1.0);
        assert!(
            fine.matches('M').count() <= 420,
            "{}",
            fine.matches('M').count()
        );
        assert_eq!(grid_path((0.0, f32::NAN), 1.0), "");
    }
}
