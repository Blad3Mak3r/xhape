//! Adapts the graph draft, its canvas and the project library to the Slint window.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use slint::{ComponentHandle, Image, ModelRc, Timer, TimerMode, VecModel};
use xhape_app::App;
use xhape_app::graph::{
    self, MediaAsset,
    canvas::{self, Canvas, Hit, Point, Viewport},
};
use xhape_project::graph::{
    CanvasClipboard, CanvasEdit, Macro, NodeKind, NodeMedia, Patch, PatchKind, ValueType,
};

use crate::{GraphItem, GraphParameter, GraphPort, GraphWindow, GraphWire, MenuEntry, Words};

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
    pointer: Point,
    gesture: Option<Gesture>,
    connection: Option<(String, Point)>,
    add_at: Option<Point>,
}

pub struct GraphEditor {
    pub window: GraphWindow,
    app: Arc<App>,
    project: Option<String>,
    draft: RefCell<Draft>,
    canvas: RefCell<CanvasState>,
    patches: RefCell<Vec<Patch>>,
    macros: RefCell<Vec<Macro>>,
    media: RefCell<Vec<MediaAsset>>,
    presets: Vec<&'static Patch>,
    picks: RefCell<Vec<Pick>>,
    macro_pick: RefCell<Option<String>>,
    search: RefCell<String>,
    active: RefCell<BTreeMap<PatchKind, String>>,
    images: RefCell<BTreeMap<String, Image>>,
    timer: Timer,
    generation: Cell<u64>,
    rendering: Cell<bool>,
    thumbnail_cursor: Cell<usize>,
    frames: RefCell<Option<mpsc::Receiver<Frames>>>,
}

struct Frames {
    generation: u64,
    preview: xhape_project::Result<xhape_app::video::MonitorFrame>,
    thumbnail: Option<(String, xhape_app::video::MonitorFrame)>,
}

fn model<T: 'static>(rows: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows.into_iter().collect::<Vec<_>>()))
}

fn entry(label: impl Into<slint::SharedString>) -> MenuEntry {
    MenuEntry {
        label: label.into(),
        ..MenuEntry::default()
    }
}

impl GraphEditor {
    pub fn new(app: Arc<App>) -> Result<Rc<Self>, String> {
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
            app,
            project,
            presets,
            draft: RefCell::default(),
            canvas: RefCell::default(),
            patches: RefCell::default(),
            macros: RefCell::default(),
            media: RefCell::default(),
            picks: RefCell::default(),
            macro_pick: RefCell::default(),
            search: RefCell::default(),
            active: RefCell::default(),
            images: RefCell::default(),
            timer: Timer::default(),
            generation: Cell::default(),
            rendering: Cell::default(),
            thumbnail_cursor: Cell::default(),
            frames: RefCell::default(),
        });
        editor.window.set_presets(model(
            editor.presets.iter().map(|patch| entry(&patch.name[..])),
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
                    if let Some(editor) = weak.upgrade() {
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
        bind!(on_canvas_size, |w, h| |e: &Self, w, h| {
            e.canvas.borrow_mut().size = Point(w, h);
            e.draw();
        });
        bind!(on_canvas_press, |x, y, shift, alt, pan| {
            |e: &Self, x, y, shift, alt, pan| e.press(Point(x, y), shift, alt, pan)
        });
        bind!(on_canvas_move, |x, y| |e: &Self, x, y| e.moved(Point(x, y)));
        bind!(on_canvas_release, |x, y| |e: &Self, x, y| e
            .release(Point(x, y)));
        bind!(on_canvas_zoom, |x, y, delta| {
            |e: &Self, x, y, delta: f32| {
                e.canvas
                    .borrow_mut()
                    .view
                    .zoom(Point(x, y), (delta * 0.002).clamp(-0.4, 0.4).exp());
                e.draw();
            }
        });
        let weak = Rc::downgrade(self);
        self.window.window().on_close_requested(move || {
            if let Some(editor) = weak.upgrade() {
                if !editor.can_discard() {
                    return slint::CloseRequestResponse::KeepWindowShown;
                }
                editor.timer.stop();
                if editor.draft.borrow().dirty() {
                    editor.draft.replace(Draft::default());
                    editor.invalidate_images();
                    editor.refresh();
                }
            }
            slint::CloseRequestResponse::HideWindow
        });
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

    fn message(&self, error: impl std::fmt::Display) {
        self.window.set_failed(true);
        self.window.set_status(error.to_string().into());
    }

    pub fn load_library(&self) {
        if let Ok(patches) = self.app.graph_patches() {
            self.window.set_patches(model(
                patches.iter().map(|patch| entry(patch.name.as_str())),
            ));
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

    fn invalidate_images(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.images.borrow_mut().clear();
        self.window.set_preview(Image::default());
        self.window.set_preview_status("".into());
    }

    pub(crate) fn can_discard(&self) -> bool {
        !self.draft.borrow().dirty() || self.confirm("graph.unsaved", "graph.discardBody")
    }

    fn confirm(&self, title: &str, body: &str) -> bool {
        matches!(
            rfd::MessageDialog::new()
                .set_title(self.say(title))
                .set_description(self.say(body))
                .set_buttons(rfd::MessageButtons::OkCancel)
                .show(),
            rfd::MessageDialogResult::Ok
        )
    }

    fn open(&self, patch: Patch, saved: bool) {
        self.draft.replace(Draft {
            saved: saved.then(|| patch.clone()),
            patch: Some(patch),
            ..Draft::default()
        });
        let size = self.canvas.borrow().size;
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
        let images = self.images.borrow();
        if let Some(Gesture::Move(start)) = canvas.gesture {
            let from = view.to_canvas(start);
            let to = view.to_canvas(canvas.pointer);
            layout.move_items(&draft.selection, Point(to.0 - from.0, to.1 - from.1));
        }
        self.window.set_zoom(view.scale);
        let mut grid = String::new();
        let step = (32.0 * view.scale).max(16.0);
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
                    path: canvas::wire(view.to_screen(from), view.to_screen(to)).into(),
                    image_wire: image,
                }
            })));
        self.window
            .set_items(model(layout.items.into_iter().map(|item| {
                let Point(x, y) = view.to_screen(item.at);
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
                } else {
                    item.label.clone()
                };
                GraphItem {
                    x,
                    y,
                    w: item.width() * view.scale,
                    h: item.height() * view.scale,
                    label: label.into(),
                    selected: draft.selection.contains(&item.id),
                    output: item.output,
                    comment: item.comment,
                    thumbnail: images.get(&item.id).cloned().unwrap_or_default(),
                    thumbnail_height: if item.image { 58.0 * view.scale } else { 0.0 },
                    ports: model(item.ports.into_iter().map(|port| GraphPort {
                        x: port.at.0 * view.scale,
                        y: port.at.1 * view.scale,
                        image_port: port.image,
                        label: if port.label.is_empty() {
                            "".into()
                        } else {
                            self.say(&format!("graph.input.{}", port.label)).into()
                        },
                        input_port: port.input.is_some(),
                    })),
                }
            })));
    }

    fn refresh(&self) {
        let draft = self.draft.borrow();
        let patch = draft.patch.as_ref();
        let id = (draft.selection.len() == 1).then(|| &draft.selection[0]);
        let node = patch.and_then(|patch| patch.nodes.iter().find(|node| Some(&node.id) == id));
        let group = patch.and_then(|patch| patch.groups.iter().find(|group| Some(&group.id) == id));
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
                draft.selection.len().to_string()
            }
            .into(),
        );
        self.window
            .set_parameters(model(node.zip(patch).into_iter().flat_map(
                |(node, patch)| {
                    node.kind.spec().inputs.iter().filter_map(move |input| {
                        let value = node.values.get(input.name).copied().or(input.default)?;
                        Some(GraphParameter {
                            key: input.name.into(),
                            label: self.say(&format!("graph.input.{}", input.name)).into(),
                            value: value.to_string().into(),
                            choice: value as i32,
                            choices: model(
                                input.options.iter().map(|option| {
                                    entry(self.say(&format!("graph.option.{option}")))
                                }),
                            ),
                            wired: patch
                                .edges
                                .iter()
                                .any(|edge| edge.to == node.id && edge.input == input.name),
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
                results.push(entry(label));
                choices.push(Pick::Node(spec.kind));
            }
        }
        if draft.scope.is_none() && connected.is_none() {
            for item in self.macros.borrow().iter() {
                if item.name.to_lowercase().contains(&query) {
                    results.push(entry(format!(
                        "{} · {}",
                        self.say("graph.macros"),
                        item.name
                    )));
                    choices.push(Pick::Macro(item.id.clone()));
                }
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

    fn change(&self, update: impl FnOnce(&mut Patch, Option<&str>) -> xhape_project::Result<()>) {
        let mut draft = self.draft.borrow_mut();
        let Some(mut patch) = draft.patch.clone() else {
            return;
        };
        match update(&mut patch, draft.selection.first().map(String::as_str)) {
            Ok(()) if draft.patch.as_ref() != Some(&patch) => {
                draft.set(patch);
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
            "patch" => {
                let patch = self.patches.borrow().get(at).cloned();
                if let Some(patch) = patch.filter(|_| self.can_discard()) {
                    self.open(patch, true);
                }
            }
            "preset" if self.can_discard() => {
                if let Some(preset) = self.presets.get(at) {
                    match graph::graph_copy_preset(&preset.id) {
                        Ok(patch) => self.open(patch, false),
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
            "new-generator" | "new-effect" | "new-mixer" if self.can_discard() => {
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
                if let Some(id) = id
                    && self.confirm("graph.deleteMacro", "graph.deleteMacroBody")
                {
                    self.mutate_macro(self.app.graph_macro_remove(&id, self.project.clone()));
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
            "remove" => self.remove(),
            "import" if self.can_discard() => {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter(
                        self.say("graph.importFilter"),
                        &["xhapegraph", "fs", "frag", "isf"],
                    )
                    .pick_file()
                {
                    match self.app.graph_import(&path) {
                        Ok(patch) => self.open(patch, false),
                        Err(error) => self.message(error),
                    }
                }
            }
            "export" => {
                let patch = self.draft.borrow().patch.clone();
                if let Some(patch) = patch
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter(self.say("graph.exportFilter"), &["xhapegraph"])
                        .set_file_name(format!("{}.xhapegraph", patch.name))
                        .save_file()
                    && let Err(error) = self.app.graph_export(path, &patch)
                {
                    self.message(error);
                }
            }
            "pause" => self.window.set_paused(!self.window.get_paused()),
            "thumbnails" => {
                self.window.set_thumbnails(!self.window.get_thumbnails());
                self.draw();
            }
            "source" => {
                self.window.set_show_source(!self.window.get_show_source());
                self.invalidate_images();
            }
            _ => {}
        }
    }

    fn save(&self) {
        let (patch, expected) = {
            let draft = self.draft.borrow();
            (draft.patch.clone(), draft.saved.clone())
        };
        let Some(patch) = patch else { return };
        match self.app.graph_save(patch, expected, self.project.clone()) {
            Ok(patch) => {
                let mut draft = self.draft.borrow_mut();
                draft.patch = Some(patch.clone());
                draft.saved = Some(patch);
                drop(draft);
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
        if !self.confirm("graph.delete", "graph.deleteBody") {
            return;
        }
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

    fn preview(&self) {
        let ready = self.frames.borrow().as_ref().map(mpsc::Receiver::try_recv);
        if let Some(Ok(frame)) = ready {
            self.rendering.set(false);
            if frame.generation == self.generation.get() {
                match frame.preview {
                    Ok(frame) => {
                        let (image, status) = frame_image(frame);
                        if let Some(image) = image {
                            self.window.set_preview(image);
                        }
                        self.window.set_preview_status(
                            status.map_or_else(Default::default, |key| self.say(key).into()),
                        );
                    }
                    Err(error) => self.window.set_preview_status(error.to_string().into()),
                }
                if let Some((id, frame)) = frame.thumbnail
                    && let (Some(image), _) = frame_image(frame)
                {
                    self.images.borrow_mut().insert(id, image);
                    self.draw();
                }
            }
        } else if matches!(ready, Some(Err(mpsc::TryRecvError::Disconnected))) {
            self.rendering.set(false);
        }
        let draft = self.draft.borrow();
        if self.rendering.get() || self.window.get_paused() {
            return;
        }
        let Some(patch) = draft.patch.clone() else {
            return;
        };
        let show = self.window.get_show_source();
        let generation = self.generation.get();
        let candidate = if self.window.get_thumbnails() {
            let layout = self.scope(&patch, draft.scope.as_deref());
            let images: Vec<_> = layout
                .items
                .into_iter()
                .filter(|item| item.image)
                .map(|item| item.id)
                .collect();
            let at = self.thumbnail_cursor.get();
            self.thumbnail_cursor.set(at.wrapping_add(1));
            if images.is_empty() {
                None
            } else {
                Some(images[at % images.len()].clone())
            }
        } else {
            None
        };
        let app = self.app.clone();
        let (send, receive) = mpsc::channel();
        self.frames.replace(Some(receive));
        self.rendering.set(true);
        std::thread::spawn(move || {
            let preview = app.graph_preview_frame(patch.clone(), show);
            let thumbnail = candidate.and_then(|id| {
                app.graph_thumbnail_frame(patch, id.clone(), show)
                    .ok()
                    .map(|frame| (id, frame))
            });
            let _ = send.send(Frames {
                generation,
                preview,
                thumbnail,
            });
        });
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
