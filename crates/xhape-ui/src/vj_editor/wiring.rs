//! The controls of the VJ window: which method of the editor each callback calls.

use super::*;
use crate::preferences::Page;
use crate::windowing::digit;

impl VjEditor {
    /// Hooks the window's callbacks to the methods below.
    pub(super) fn wire(self: &Rc<Self>) {
        crate::media::wire!(self);
        let w = &self.window;
        w.on_about(self.forward(|e| e.run(Run::About)));
        w.on_close_editor(self.forward(|e| e.guard(Then::Leave)));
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
        w.on_key(move |text, ctrl, alt, shift, meta, repeat| {
            weak.upgrade().is_some_and(|e| {
                // With Shift the text is the sign over the digit, which every keyboard layout has its own of.
                let digit = e
                    .place
                    .get()
                    .and_then(digit)
                    .filter(|_| shift && (ctrl || meta));
                let text = digit.map_or(text, |digit| digit.to_string().into());
                e.key(&text, [ctrl, alt, shift, meta], repeat)
            })
        });
        let weak = Rc::downgrade(self);
        w.on_keys_lost(move || {
            if let Some(e) = weak.upgrade() {
                e.release_keys();
            }
        });
        let weak = Rc::downgrade(self);
        w.on_key_released(move |text, ctrl, alt, shift, meta| {
            if let Some(e) = weak.upgrade() {
                e.key_released(&text, [ctrl, alt, shift, meta]);
            }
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
        let weak = Rc::downgrade(self);
        w.window().on_close_requested(move || {
            if let Some(editor) = weak.upgrade() {
                editor.guard(Then::Leave);
            }
            CloseRequestResponse::KeepWindowShown
        });
        self.wire_grid();
        self.wire_file_drop();
        self.wire_bar();
        self.wire_inspector();
        self.wire_library();
        self.wire_presets();
        self.wire_dock();
        self.wire_map();
        self.wire_mapfile();
        self.wire_convert();
    }

    /// Runs `call` with the editor for a callback of the global of the screen.
    pub(super) fn on<A: 'static>(
        self: &Rc<Self>,
        install: impl FnOnce(&VjData<'_>, Box<dyn Fn(A)>),
        call: impl Fn(&Rc<Self>, A) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        install(
            &self.data(),
            Box::new(move |args| {
                if let Some(editor) = weak.upgrade()
                    && editor.accepts_project_input()
                {
                    call(&editor, args);
                }
            }),
        );
    }

    pub(super) fn wire_grid(self: &Rc<Self>) {
        self.data().on_layer_of(|data| {
            data.plain_text()
                .ok()
                .and_then(|text| text.strip_prefix("layer:").map(slint::SharedString::from))
                .unwrap_or_default()
        });
        self.on(
            |d, f| d.on_layer_dropped(move |source, target, above| f((source, target, above))),
            |e, (source, target, above)| {
                let op = grid::layer_drop(
                    &e.state.borrow().document.project().vj,
                    &source,
                    &target,
                    above,
                );
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_layer_toggled(move |at, key| f((at, key))),
            |e, (at, key)| {
                let toggle = match key {
                    0 => Toggle::Bypass,
                    1 => Toggle::Solo,
                    2 => Toggle::Fold,
                    3 => Toggle::Side(Side::A),
                    _ => Toggle::Side(Side::B),
                };
                let op = if e.group_id(at).is_some() {
                    e.with_group(at, |group| grid::toggle_group(group, toggle))
                        .flatten()
                } else {
                    e.with_layer(at, |layer| grid::toggle(layer, toggle))
                };
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_layer_stopped(f),
            |e, at| {
                if let Some(group) = e.group_id(at) {
                    e.play_answer(|app| app.vj_stop_group(&group));
                } else if let Some(id) = e.layer_id(at) {
                    e.play_answer(|app| app.vj_stop(Some(&id)));
                }
            },
        );
        self.on(
            |d, f| d.on_layer_selected(f),
            |e, at| {
                // A group's header shows the group in the inspector, a layer's the layer.
                if let Some(group) = e.group_id(at) {
                    e.inspector.borrow_mut().state.group = Some(group);
                    e.show_inspector(Tab::Group, false);
                    e.state.borrow_mut().selected = None;
                } else {
                    let id = e.layer_id(at);
                    e.state.borrow_mut().selected = id;
                    e.show_inspector(Tab::Layer, false);
                }
                e.refresh();
                e.refresh_menus();
            },
        );
        self.on(|d, f| d.on_layer_menu(f), |e, at| e.open_layer_menu(at));
        self.on(
            |d, f| d.on_layer_renamed(move |at, name| f((at, name))),
            |e, (at, name)| {
                let name = name.to_string();
                if let Some(group) = e.group_id(at) {
                    e.edit(VjOp::RenameGroup { group, name });
                } else if let Some(layer) = e.layer_id(at) {
                    e.edit(VjOp::RenameLayer { layer, name });
                }
            },
        );
        self.on(
            |d, f| d.on_layer_blend_picked(move |at, row| f((at, row))),
            |e, (at, row)| {
                let op = e.view.borrow().blend_edit(at, row);
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_layer_transition_picked(move |at, row| f((at, row))),
            |e, (at, row)| {
                let op = e
                    .with_layer(at, |layer| {
                        let view = e.view.borrow();
                        grid::transition_edit(layer, view.transition_row(row)?)
                    })
                    .flatten();
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_group_launched(move |at, column| f((at, column))),
            |e, (at, column)| {
                if let (Some(group), Some(column)) = (e.group_id(at), e.column_id(column)) {
                    e.play_answer(|app| app.vj_launch_group_column(&group, &column));
                }
            },
        );
        self.wire_cells();
        self.on(
            |d, f| d.on_record_stopped(move || f(())),
            |e, ()| e.stop_recording(),
        );
        self.on(
            |d, f| d.on_fader_moved(move |at, which, v| f((at, which, v))),
            |e, (at, which, v)| {
                if let Some(op) = e.fader_op(at, which, v)
                    && let Err(err) = e.app.vj_preview(op)
                {
                    log::warn!("a fader did not move: {err}");
                }
            },
        );
        self.on(
            |d, f| d.on_fader_set(move |at, which, v| f((at, which, v))),
            |e, (at, which, v)| {
                if let Some(op) = e.fader_op(at, which, v) {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_fader_nudged(move |at, which, steps| f((at, which, steps))),
            |e, (at, which, steps)| {
                let current = Fader::from_index(which).and_then(|fader| e.fader_value(at, fader));
                if let Some(current) = current
                    && let Some(op) = e.fader_op(at, which, grid::nudged(current, steps))
                {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_fader_reset(move |at, which| f((at, which))),
            |e, (at, which)| {
                let Some(fader) = Fader::from_index(which) else {
                    return;
                };
                let op = match e.group_id(at) {
                    Some(group) => fader.group_reset(&group),
                    None => e.layer_id(at).map(|id| fader.reset(&id)),
                };
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_deck_picked(f),
            |e, at| {
                if let Some(id) = e.deck_id(at) {
                    e.edit(VjOp::SelectDeck { deck: id });
                }
            },
        );
        self.on(
            |d, f| d.on_deck_step(f),
            |e, step| e.step_deck(i64::from(step)),
        );
        self.on(
            |d, f| d.on_deck_added(move || f(())),
            |e, ()| e.edit(VjOp::AddDeck),
        );
        self.on(|d, f| d.on_deck_menu(f), |e, at| e.open_deck_menu(at));
        self.on(
            |d, f| d.on_deck_renamed(move |at, name| f((at, name))),
            |e, (at, name)| {
                if let Some(id) = e.deck_id(at) {
                    e.edit(VjOp::RenameDeck {
                        deck: id,
                        name: name.to_string(),
                    });
                }
            },
        );
        self.on(
            |d, f| d.on_menu_chosen(move |row, sub| f((row, sub))),
            |e, (row, sub)| {
                let context = e.state.borrow().context;
                let run = {
                    let state = e.state.borrow();
                    state
                        .context_rows
                        .first()
                        .and_then(|menu| editor::run_of(std::slice::from_ref(menu), 0, row, sub))
                };
                if let Some(Run::Context(index)) = run {
                    e.context_row(context, index);
                }
            },
        );
        self.on(
            |d, f| d.on_crossfader_moved(f),
            |e, position| {
                e.play_answer(|app| app.vj_crossfader(position));
            },
        );
        self.on(
            |d, f| d.on_crossfader_reset(move || f(())),
            |e, ()| {
                e.play_answer(|app| app.vj_crossfader_reset());
            },
        );
        self.on(
            |d, f| d.on_master_moved(f),
            |e, value| {
                e.play_answer(|app| app.vj_master(value));
            },
        );
        self.on(
            |d, f| d.on_master_reset(move || f(())),
            |e, ()| {
                e.play_answer(|app| app.vj_master(1.0));
            },
        );
        self.on(
            |d, f| d.on_stop_all(move || f(())),
            |e, ()| {
                e.play_answer(|app| app.vj_stop(None));
            },
        );
        self.on(
            |d, f| d.on_blackout_toggled(move || f(())),
            |e, ()| {
                e.play_answer(|app| app.vj_toggle_blackout());
            },
        );
        self.on(
            |d, f| d.on_layer_added(f),
            |e, global| e.edit(VjOp::AddLayer { global }),
        );
        self.on(
            |d, f| d.on_column_added(move || f(())),
            |e, ()| e.edit(VjOp::AddColumn),
        );
        self.on(
            |d, f| d.on_clip_size_picked(f),
            |e, index| {
                let size = match index {
                    0 => ClipSize::Small,
                    2 => ClipSize::Large,
                    _ => ClipSize::Medium,
                };
                match e.app.vj_layout_set_clip_size(size) {
                    Ok(_) => e.data().set_clip_size(index),
                    Err(err) => log::warn!("the size of the clips was not kept: {err}"),
                }
            },
        );
    }

    /// The cells of the grid and the heads of its columns.
    pub(super) fn wire_cells(self: &Rc<Self>) {
        self.data().on_clip_transfer(|clip| {
            let mut data = slint::DataTransfer::default();
            data.set_plain_text(cells::payload(&clip).into());
            data
        });
        self.data().on_clip_of(|data| {
            data.plain_text()
                .ok()
                .and_then(|text| cells::dragged(&text).map(str::to_owned))
                .unwrap_or_default()
                .into()
        });
        self.on(
            |d, f| d.on_cell_launched(move |row, column| f((row, column))),
            |e, (row, column)| e.launch_cell(row, column),
        );
        self.on(
            |d, f| d.on_cell_released(move |row, column| f((row, column))),
            |e, (row, column)| e.release_cell(row, column),
        );
        self.on(
            |d, f| d.on_grid_step(move |across, down| f((across, down))),
            |e, (across, down)| {
                let at = e.selected_cell();
                let Some((row, column)) = e.view.borrow().grid.step(at, across, down) else {
                    return;
                };
                let (row, column) = (row as i32, column as i32);
                e.select(row, column);
                let data = e.data();
                data.set_grid_row(row);
                data.set_grid_column(column);
                data.set_grid_serial(data.get_grid_serial() + 1);
            },
        );
        self.on(
            |d, f| d.on_grid_launched(move || f(())),
            |e, ()| {
                if let Some((row, column)) = e.selected_cell() {
                    e.launch_cell(row as i32, column as i32);
                }
            },
        );
        self.on(
            |d, f| d.on_grid_released(move || f(())),
            |e, ()| {
                if let Some((row, column)) = e.selected_cell() {
                    e.release_cell(row as i32, column as i32);
                }
            },
        );
        self.on(
            |d, f| d.on_grid_rename(move || f(())),
            |e, ()| {
                if e.state.borrow().selection.clip.is_some()
                    && let Some((row, column)) = e.selected_cell()
                {
                    let columns = e.view.borrow().grid.columns.len();
                    e.data().set_renaming_cell((row * columns + column) as i32);
                }
            },
        );
        self.on(
            |d, f| d.on_cell_selected(move |row, column| f((row, column))),
            |e, (row, column)| e.select(row, column),
        );
        self.on(
            |d, f| d.on_cell_toggled(move |row, column| f((row, column))),
            |e, (row, column)| {
                let Some(target) = e.view.borrow().target(row, column) else {
                    return;
                };
                if let Some(clip) = target.clip {
                    e.state.borrow_mut().selection.toggle(&clip.id);
                    e.show_inspector(Tab::Clip, false);
                    e.refresh();
                }
            },
        );
        self.on(
            |d, f| d.on_cell_ranged(move |row, column| f((row, column))),
            |e, (row, column)| e.select_to(row, column),
        );
        self.on(|d, f| d.on_lock_set(f), |e, locked| e.set_locked(locked));
        self.on(
            |d, f| d.on_cell_menu(move |row, column| f((row, column))),
            |e, (row, column)| e.open_cell_menu(row, column),
        );
        self.on(
            |d, f| d.on_cell_renamed(move |row, column, name| f((row, column, name))),
            |e, (row, column, name)| {
                let clip = e
                    .view
                    .borrow()
                    .target(row, column)
                    .and_then(|target| target.clip);
                if let Some(clip) = clip {
                    e.edit(VjOp::RenameClip {
                        clip: clip.id,
                        name: name.to_string(),
                    });
                }
            },
        );
        self.on(
            |d, f| d.on_cell_dropped(move |row, column, edge, clip| f((row, column, edge, clip))),
            |e, (row, column, edge, text)| {
                let (Some(target), Some(dragged)) =
                    (e.view.borrow().target(row, column), library::dragged(&text))
                else {
                    return;
                };
                let at = cells::drop_at(Edge::of(edge), &target.column, target.next.as_deref());
                let over = target.clip.as_ref().map(|clip| clip.id.as_str());
                e.drop_on_grid(&dragged, &target.layer, at, over);
            },
        );
        self.on(
            |d, f| d.on_end_dropped(move |row, clip| f((row, clip))),
            |e, (row, text)| {
                if let Some(layer) = e.layer_id(row)
                    && let Some(dragged) = library::dragged(&text)
                {
                    e.drop_on_grid(&dragged, &layer, DropAt::End, None);
                }
            },
        );
        self.on(
            |d, f| d.on_column_launched(f),
            |e, at| {
                if let Some(column) = e.column_id(at) {
                    e.play_answer(|app| app.vj_launch_column(&column));
                }
            },
        );
        self.on(
            |d, f| d.on_column_menu(f),
            |e, at| {
                let mut state = e.state.borrow_mut();
                state.context = Context::Column(usize::try_from(at).unwrap_or(0));
                e.show_context(&mut state, editor::vj_column_rows());
            },
        );
        self.on(
            |d, f| d.on_column_renamed(move |at, name| f((at, name))),
            |e, (at, name)| {
                if let Some(column) = e.column_id(at) {
                    e.edit(VjOp::RenameColumn {
                        column,
                        name: name.to_string(),
                    });
                }
            },
        );
    }

    pub(super) fn wire_bar(self: &Rc<Self>) {
        self.on(
            |d, f| d.on_bpm_typed(f),
            |e, text| {
                if let Some(op) = bar::commit_bpm(&text) {
                    e.edit(op);
                } else {
                    e.refresh();
                }
            },
        );
        self.on(
            |d, f| d.on_bpm_step(f),
            |e, key| {
                e.edit(match key {
                    0 => VjOp::NudgeBpm { by: -1.0 },
                    1 => VjOp::NudgeBpm { by: 1.0 },
                    2 => VjOp::ScaleBpm { factor: 0.5 },
                    _ => VjOp::ScaleBpm { factor: 2.0 },
                });
            },
        );
        self.on(
            |d, f| d.on_nudge(f),
            |e, direction| {
                e.beat(BeatOp::Nudge {
                    direction: direction as i8,
                });
            },
        );
        self.on(
            |d, f| d.on_tapped(move || f(())),
            |e, ()| {
                let op = e.view.borrow_mut().tap();
                if let Some(op) = op {
                    e.edit(op);
                }
            },
        );
        self.on(
            |d, f| d.on_resynced(move || f(())),
            |e, ()| e.beat(BeatOp::Resync),
        );
        self.on(
            |d, f| d.on_hold_toggled(move || f(())),
            |e, ()| {
                let on = !e.state.borrow().play.beats_paused;
                e.beat(BeatOp::Pause { on });
            },
        );
        self.on(
            |d, f| d.on_quantum_picked(f),
            |e, index| {
                let beats = Quantize::from_index(index);
                e.beat(BeatOp::Quantum { beats });
            },
        );
        self.on(
            |d, f| d.on_bars_typed(f),
            |e, text| match text.trim().parse::<u16>() {
                Ok(bars) => e.beat(BeatOp::Quantum {
                    beats: Quantize::bars_to_beats(bars),
                }),
                Err(_) => e.refresh(),
            },
        );
        self.on(
            |d, f| d.on_link_toggled(move || f(())),
            |e, ()| {
                let on = !e.state.borrow().document.project().vj.link;
                e.edit(VjOp::SetLink { on });
            },
        );
        self.on(
            |d, f| d.on_source_picked(f),
            |e, index| {
                if let Some(source) = bar::source_at(index)
                    && e.state.borrow().document.project().vj.clock != source
                {
                    e.edit(VjOp::SetClock { source });
                }
            },
        );
        self.on(|d, f| d.on_timecode_typed(f), |e, text| e.go_to(&text));
        self.on(
            |d, f| d.on_clock_toggled(move || f(())),
            |e, ()| e.run(Run::ClockToggle),
        );
        self.on(
            |d, f| d.on_clock_stopped(move || f(())),
            |e, ()| e.run(Run::ClockStop),
        );
        self.on(
            |d, f| d.on_input_clicked(move || f(())),
            |e, ()| e.with_shell(|shell| shell.preferences(Page::TimecodeIn)),
        );
        self.on(
            |d, f| d.on_meter_clicked(move || f(())),
            |e, ()| e.with_shell(|shell| shell.preferences(Page::Analysis)),
        );
        self.on(
            |d, f| d.on_fx_bypass_toggled(move || f(())),
            |e, ()| {
                let bypass = !e.state.borrow().document.project().vj.composition_bypass;
                e.edit(VjOp::CompositionBypass { bypass });
            },
        );
    }
}
