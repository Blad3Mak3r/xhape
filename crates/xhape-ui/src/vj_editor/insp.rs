//! The inspector of the VJ window: what its controls say the user did, as the edits the backend makes of it
//! (`xhape_app::vj_view::inspector`). A number dragged goes through `Document::controlled` and the backend's
//! preview, so a sweep is one step of undo; every other control is one edit.

use std::rc::Rc;

use xhape_app::vj_view::inspector::{self, Do};
use xhape_project::VjOp;
use xhape_project::vj_modulation::Curve;

use super::VjEditor;
use crate::InspectorData;
use crate::vj_inspector::Scrub;

/// A number that differs from one call to the next, to name what the user creates.
fn unique() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

impl VjEditor {
    fn on_inspector<A: 'static>(
        self: &Rc<Self>,
        install: impl FnOnce(&InspectorData<'_>, Box<dyn Fn(A)>),
        call: impl Fn(&Rc<Self>, A) + 'static,
    ) {
        use slint::ComponentHandle;
        let weak = Rc::downgrade(self);
        install(
            &self.window.global::<InspectorData>(),
            Box::new(move |args| {
                if let Some(editor) = weak.upgrade() {
                    call(&editor, args);
                }
            }),
        );
    }

    /// Hooks the callbacks of the inspector to the methods below.
    pub(super) fn wire_inspector(self: &Rc<Self>) {
        self.on_inspector(
            |d, f| d.on_slid(move |row, field, at| f((row, field, at))),
            |e, (row, field, at)| e.slide(row, field, at, false),
        );
        self.on_inspector(
            |d, f| d.on_slid_end(move |row, field, at| f((row, field, at))),
            |e, (row, field, at)| e.slide(row, field, at, true),
        );
        self.on_inspector(
            |d, f| d.on_scrubbed(move |row, field, dx, fine, end| f((row, field, dx, fine, end))),
            |e, (row, field, dx, fine, end)| e.scrub(row, field, f64::from(dx), fine, end),
        );
        self.on_inspector(
            |d, f| d.on_typed(move |row, field, text| f((row, field, text))),
            |e, (row, field, text)| {
                let op = e
                    .inspector
                    .borrow()
                    .number(row, field)
                    .and_then(|n| n.typed(&text).and_then(|v| n.at(v)));
                match op {
                    Some(op) => e.edit(op),
                    // What was typed is not a number: the box shows the value again.
                    None => e.redraw_inspector(),
                }
            },
        );
        self.on_inspector(
            |d, f| {
                d.on_stepped(move |row, field, direction, fine| f((row, field, direction, fine)))
            },
            |e, (row, field, direction, fine)| {
                let op = e
                    .inspector
                    .borrow()
                    .number(row, field)
                    .and_then(|n| n.at(n.stepped(direction, fine)));
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on_inspector(
            |d, f| d.on_reset(move |row, field| f((row, field))),
            |e, (row, field)| {
                let op = e
                    .inspector
                    .borrow()
                    .number(row, field)
                    .and_then(|n| n.at(n.default));
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on_inspector(
            |d, f| d.on_modulate(move |row, field| f((row, field))),
            |e, (row, field)| {
                let act = e
                    .inspector
                    .borrow()
                    .number(row, field)
                    .and_then(|n| n.modulation.map(|m| m.press()));
                if let Some(act) = act {
                    e.run_do(act);
                }
            },
        );
        self.on_inspector(
            |d, f| d.on_picked(move |row, at| f((row, at))),
            |e, (row, at)| {
                let act = usize::try_from(at)
                    .ok()
                    .and_then(|at| e.inspector.borrow().row(row).map(|r| r.choose(at)));
                if let Some(act) = act {
                    e.run_do(act);
                }
            },
        );
        self.on_inspector(
            |d, f| d.on_flipped(move |row, on| f((row, on))),
            |e, (row, on)| {
                let act = e.inspector.borrow().row(row).map(|r| r.flip(on));
                if let Some(act) = act {
                    e.run_do(act);
                }
            },
        );
        self.on_inspector(
            |d, f| d.on_written(move |row, text| f((row, text))),
            |e, (row, text)| {
                let colour = e.inspector.borrow().row(row).and_then(|r| {
                    let id = format!("m{:x}", unique());
                    r.colour_edits(text.as_str(), &id)
                });
                if let Some(ops) = colour {
                    if ops.is_empty() {
                        e.redraw_inspector();
                    }
                    for op in ops {
                        e.edit(op);
                    }
                    return;
                }
                let op = e
                    .inspector
                    .borrow()
                    .row(row)
                    .and_then(|r| r.text(text.to_string()));
                match op {
                    Some(op) => e.edit(op),
                    None => e.redraw_inspector(),
                }
            },
        );
        self.on_inspector(
            |d, f| d.on_eyedrop(f),
            |e, row| {
                use slint::ComponentHandle;
                let weak = e.window.as_weak();
                crate::eyedropper::start(&e.window, move |hex| {
                    if let Some(window) = weak.upgrade() {
                        window
                            .global::<InspectorData>()
                            .invoke_written(row, hex.into());
                    }
                });
            },
        );
        self.on_inspector(
            |d, f| d.on_pressed(move |row, button, alt| f((row, button, alt))),
            |e, (row, button, alt)| {
                let act = usize::try_from(button)
                    .ok()
                    .and_then(|button| e.inspector.borrow().row(row).map(|r| r.press(button, alt)));
                if let Some(act) = act {
                    e.run_do(act);
                }
            },
        );
        self.on_inspector(
            |d, f| d.on_transport_seek(move |clip, at| f((clip, at))),
            |e, (clip, at)| {
                if e.state.borrow().selection.clip.as_deref() == Some(clip.as_str()) {
                    e.play_answer(|app| app.vj_seek_clip(clip.as_str(), f64::from(at)));
                }
            },
        );
        self.on_inspector(
            |d, f| d.on_transport_audio(move |clip, removed| f((clip, removed))),
            |e, (clip, removed)| {
                let selected = e.selected_clip();
                if selected.is_some_and(|found| found.id == clip.as_str()) {
                    e.edit(VjOp::ClipAudioRemoved {
                        clip: clip.to_string(),
                        removed,
                    });
                }
            },
        );
        self.on_inspector(
            |d, f| d.on_transport_region(move |clip, end, at, done| f((clip, end, at, done))),
            |e, (clip, end, at, done)| {
                let Some(found) = e.selected_clip().filter(|found| found.id == clip.as_str())
                else {
                    return;
                };
                let (start, stop) = (found.region.start, found.region.end);
                let (start, stop) = if end {
                    (start, at.max(start))
                } else {
                    (at.min(stop), stop)
                };
                e.hand(
                    VjOp::ClipRegion {
                        clip: found.id,
                        start,
                        end: stop,
                    },
                    done,
                );
            },
        );
        self.on_inspector(
            |d, f| d.on_curve_moved(move |row, point, x, y, end| f((row, point, x, y, end))),
            |e, (row, point, x, y, end)| {
                if let Some(op) =
                    e.curve_edit(row, |c| c.moved(usize::try_from(point).ok()?, [x, y]))
                {
                    e.hand(op, end);
                }
            },
        );
        self.on_inspector(
            |d, f| d.on_curve_added(move |row, x, y| f((row, x, y))),
            |e, (row, x, y)| {
                if let Some(op) = e.curve_edit(row, |c| c.with_point_at([x, y])) {
                    e.edit(op);
                }
            },
        );
        self.on_inspector(
            |d, f| d.on_curve_removed(move |row, point| f((row, point))),
            |e, (row, point)| {
                if let Some(op) =
                    e.curve_edit(row, |c| c.without_point(usize::try_from(point).ok()?))
                {
                    e.edit(op);
                }
            },
        );
        self.on_inspector(
            |d, f| d.on_folded(f),
            |e, row| {
                // The rows are made again, and the focus would go with the one that had it.
                e.window.invoke_focus_keys();
                let act = e.inspector.borrow().row(row).map(|r| r.fold());
                if let Some(act) = act {
                    e.run_do(act);
                }
            },
        );
    }

    /// Writes the words the inspector's controls need, once the window knows its language.
    pub(super) fn word_inspector(&self) {
        use slint::ComponentHandle;
        let data = self.window.global::<InspectorData>();
        data.set_mod_tip(self.say("vj.mod.label").into());
    }

    /// Makes the rows again, so that a control that was typed in shows what the project holds.
    pub(super) fn redraw_inspector(&self) {
        self.inspector.borrow_mut().changed();
        self.refresh();
    }

    /// What a control asked for.
    fn run_do(self: &Rc<Self>, act: Do) {
        match &act {
            Do::Nothing => {}
            Do::Edit(op) => self.edit(op.clone()),
            Do::Start(_, op) => {
                self.inspector.borrow_mut().state.apply(&act);
                self.edit(op.clone());
            }
            Do::Fold(_) | Do::Open(_) | Do::Filter(_) => {
                if self.inspector.borrow_mut().state.apply(&act) {
                    self.redraw_inspector();
                }
            }
            Do::Knob(scope, knob) => {
                if self.inspector.borrow_mut().state.apply(&act) {
                    self.redraw_inspector();
                }
                // Picking another knob while one is being linked goes on linking, with the new one.
                if self.map_linking(scope) {
                    self.map_link_to(scope.clone(), *knob);
                }
            }
            Do::Link(scope, knob) => self.map_link(scope.clone(), *knob),
            Do::SetCue { clip, index } => {
                // At the playhead; a clip that does not play puts it at the start of its region.
                let state = self.state.borrow();
                let position = state
                    .play
                    .playing
                    .iter()
                    .find(|p| p.clip == *clip && !p.stopping)
                    .and_then(|p| p.position)
                    .or_else(|| {
                        state
                            .document
                            .project()
                            .vj
                            .find_clip(clip)
                            .map(|(_, c)| f64::from(c.region.start))
                    })
                    .unwrap_or(0.0);
                drop(state);
                self.edit(VjOp::ClipCue {
                    clip: clip.clone(),
                    index: *index,
                    position: Some(position as f32),
                });
            }
            Do::Jump { clip, index } => {
                self.play_answer(|app| app.vj_cue(clip, *index));
            }
            Do::Presets(menu) => self.open_presets_menu(menu.clone()),
            Do::MapMode => self.map_toggle(),
            Do::ImportMappings => self.import_mappings(),
            Do::ControllerPreset(controller) => self.controller_preset(*controller),
            Do::ExportMappings => self.export_mappings(),
            Do::ConvertHap(asset) => self.open_convert(Some(asset.clone())),
            Do::DetectBpm(asset) => self.detect_bpm(asset),
            Do::LoadLut(effect) => self.load_lut(effect.clone(), || {
                rfd::FileDialog::new()
                    .add_filter("LUT", &[xhape_project::lut::EXTENSION])
                    .pick_file()
            }),
            Do::UseLut { effect, path } => {
                let path = path.clone();
                self.load_lut(effect.clone(), || Some(path));
            }
            Do::ImportGraphImage { clip, node } => {
                self.import_graph_image(clip.clone(), node.clone());
            }
            Do::OpenLutFolder => self.background(xhape_app::App::vj_lut_folder, |_, folder| {
                let opened = folder
                    .map_err(|err| err.to_string())
                    .and_then(|dir| open::that_detached(dir).map_err(|err| err.to_string()));
                if let Err(err) = opened {
                    log::warn!("the LUT folder did not open: {err}");
                }
            }),
            Do::Web(link) => crate::links::open(link, ""),
        }
    }

    /// Gives the `.cube` file that `pick` answers to a LUT effect, as an edit (one step of undo).
    fn load_lut(
        self: &Rc<Self>,
        effect: String,
        pick: impl FnOnce() -> Option<std::path::PathBuf> + Send + 'static,
    ) {
        self.background(
            |app| {
                let path = pick()?;
                Some(app.vj_lut_read(&path).map_err(|err| err.to_string()))
            },
            move |editor, read| match read {
                Some(Ok(lut)) => editor.edit(VjOp::EffectLut { effect, lut }),
                Some(Err(err)) => {
                    log::warn!("the LUT was not read: {err}");
                    editor.data().set_message(editor.told(&err).into());
                }
                None => {}
            },
        );
    }

    /// Picks an image file, adds it to the media and shows it in the Media node `node` of the graph of `clip`, all
    /// as one edit.
    fn import_graph_image(self: &Rc<Self>, clip: String, node: String) {
        let before = self.state.borrow().document.project().clone();
        let project = before.clone();
        self.background(
            move |app| {
                let path = rfd::FileDialog::new()
                    .add_filter("Image", xhape_project::media::IMAGE_EXTENSIONS)
                    .pick_file()?;
                let state = app.vj_import_graph_image(project, &path, &clip, &node);
                Some(state.map_err(|err| err.to_string()))
            },
            move |editor, state| {
                let message = match state {
                    None => return,
                    Some(Ok(_)) if editor.state.borrow().document.project() != &before => {
                        editor.say("prefs.importChanged")
                    }
                    Some(Ok(state)) => return editor.media_changed(state),
                    Some(Err(err)) => editor.told(&err),
                };
                editor.data().set_message(message.into());
            },
        );
    }

    /// Finds the tempo of the sound of a video and sets it as its source BPM, as an edit (one step of undo).
    fn detect_bpm(self: &Rc<Self>, id: &str) {
        use crate::Words;
        use slint::ComponentHandle;
        let Some(asset) = self
            .state
            .borrow()
            .document
            .project()
            .videos
            .iter()
            .find(|video| video.id == id)
            .cloned()
        else {
            return;
        };
        self.data()
            .set_message(self.say1("status.tempoLooking", &asset.name).into());
        self.background(
            move |app| {
                let bpm = app.video_detect_bpm(&asset).map_err(|e| e.to_string());
                (asset, bpm)
            },
            |editor, (asset, bpm)| match bpm {
                Ok(Some(bpm)) => {
                    let found = (bpm * 100.0).round() / 100.0;
                    editor.edit(VjOp::SetVideoBpm {
                        asset: asset.id.clone(),
                        value: found.to_string(),
                    });
                    let text = editor
                        .window
                        .global::<Words>()
                        .invoke_label2(
                            "status.tempoFound".into(),
                            asset.name.as_str().into(),
                            found.to_string().into(),
                        )
                        .to_string();
                    editor.data().set_message(text.into());
                }
                Ok(None) => {
                    let text = editor.say1("status.tempoNone", &asset.name);
                    editor.data().set_message(text.into());
                }
                Err(err) => editor
                    .data()
                    .set_message(format!("{}: {}", asset.name, editor.told(&err)).into()),
            },
        );
    }

    /// The edit of what `change` makes of the curve of `row`.
    fn curve_edit(&self, row: i32, change: impl FnOnce(&Curve) -> Option<Curve>) -> Option<VjOp> {
        self.inspector.borrow().row(row)?.curve(change)
    }

    /// A slider was moved (or let go) to `at` along its range.
    fn slide(self: &Rc<Self>, row: i32, field: i32, at: f32, end: bool) {
        let op = self
            .inspector
            .borrow()
            .number(row, field)
            .and_then(|n| n.at(n.along(f64::from(at))));
        if let Some(op) = op {
            self.hand(op, end);
        }
    }

    /// A number was scrubbed by its handle, `dx` pixels from where the hand took it.
    fn scrub(self: &Rc<Self>, row: i32, field: i32, dx: f64, fine: bool, end: bool) {
        let (number, id) = {
            let view = self.inspector.borrow();
            let Some(number) = view.number(row, field) else {
                return;
            };
            (
                number,
                view.row(row).map(|r| r.id.clone()).unwrap_or_default(),
            )
        };
        let from = {
            let mut view = self.inspector.borrow_mut();
            let field = usize::try_from(field).unwrap_or(0);
            match &view.scrub {
                Some(scrub) if scrub.row == id && scrub.field == field => scrub.from,
                _ => {
                    view.scrub = Some(Scrub {
                        row: id,
                        field,
                        from: number.value,
                    });
                    number.value
                }
            }
        };
        if end {
            self.inspector.borrow_mut().scrub = None;
        }
        if let Some(op) = number.at(number.dragged(from, dx, fine)) {
            self.hand(op, end);
        }
    }

    /// A move of the hand, or its end: the value is previewed while the hand moves and the edit made when it lets go,
    /// the whole sweep being one step of undo.
    fn hand(self: &Rc<Self>, op: VjOp, end: bool) {
        let result = {
            let mut state = self.state.borrow_mut();
            let mut view = self.inspector.borrow_mut();
            if end {
                let moved = std::mem::take(&mut view.moved);
                inspector::commit(&self.app, &mut state.document, op, moved).map(|()| true)
            } else {
                let shown = inspector::drag(&self.app, &mut state.document, op);
                if matches!(shown, Ok(true)) {
                    view.moved = true;
                }
                shown
            }
        };
        match result {
            Ok(true) if end => self.after_edit(),
            Ok(true) => self.redraw_inspector_and_grid(),
            Ok(false) => {}
            Err(err) => {
                log::warn!("the edit was refused: {err}");
                self.data().set_message(self.told(&err.to_string()).into());
                self.inspector.borrow_mut().moved = false;
                self.redraw_inspector();
            }
        }
    }

    /// The project moved under the hand: the inspector and the grid show it, with no more than that.
    pub(super) fn redraw_inspector_and_grid(&self) {
        self.values_moved();
        self.refresh();
    }
}
