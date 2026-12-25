//! The controls of the main window: which method of the editor each callback calls.

use super::*;
use crate::preferences::Page;

impl CueEditor {
    pub(super) fn wire(self: &Rc<Self>) {
        self.wire_drop();
        let weak = Rc::downgrade(self);
        self.window.on_lamp_clicked(move |i| {
            if let Some(e) = weak.upgrade() {
                e.with_shell(|s| {
                    s.preferences([Page::Device, Page::Ltc, Page::Mtc][i.clamp(0, 2) as usize])
                });
            }
        });
        crate::media::wire!(self);
        let weak = Rc::downgrade(self);
        self.window.global::<crate::LtcExport>().on_save(move || {
            if let Some(editor) = weak.upgrade() {
                editor.export_ltc();
            }
        });
        let w = &self.window;
        w.on_about(self.forward(|e| e.run(Run::About)));
        w.on_close_editor(self.forward(|e| e.guard(Then::Leave)));
        w.on_play(self.forward(|e| e.play()));
        w.on_pause(self.forward(|e| e.pause()));
        w.on_stop(self.forward(|e| e.stop()));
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
        w.on_open_graph(self.forward(|e| e.with_shell(|s| s.open_graph())));
        w.on_open_advanced_output(self.forward(|e| e.open_advanced()));
        self.wire_live();
        self.wire_show();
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
        self.wire_edit();
        // Its tools belong to the editor: they go with it.
        let weak = Rc::downgrade(self);
        w.window().on_close_requested(move || {
            if let Some(editor) = weak.upgrade() {
                editor.guard(Then::Leave);
            }
            CloseRequestResponse::KeepWindowShown
        });
    }

    pub(super) fn wire_timeline(self: &Rc<Self>) {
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
                e.set_ruler(mode == 1);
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
        data.on_seek_at(move |x, alt| {
            if let Some(e) = weak.upgrade() {
                let frame = e.timeline.borrow().snapped_frame_at(f64::from(x), alt);
                e.seek_to_offset(frame);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_hover_at(move |x, alt| {
            if let Some(e) = weak.upgrade() {
                let frame = e
                    .timeline
                    .borrow_mut()
                    .hover_snapped(&e.window, f64::from(x), alt);
                let (rate, start) = Self::rate_and_start(&e.state.borrow());
                e.window
                    .global::<TimelineData>()
                    .set_cursor(editor::readout(start + frame, rate).into());
            }
        });
    }

    /// The editing controls of the timeline: the pointer over the lanes, the toolbar and the track headers.
    pub(super) fn wire_edit(self: &Rc<Self>) {
        use crate::TimelineData;
        let data = self.window.global::<TimelineData>();
        let weak = Rc::downgrade(self);
        data.on_lane_pressed(move |x, y, shift, ctrl, alt| {
            if let Some(e) = weak.upgrade() {
                if e.state.borrow().show_locked {
                    return;
                }
                e.leave_field();
                let mods = Mods { shift, ctrl, alt };
                e.timeline
                    .borrow_mut()
                    .press(&e.window, f64::from(x), f64::from(y), mods);
                e.after_edit_state();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_lane_moved(move |x, y, alt| {
            if let Some(e) = weak.upgrade() {
                let (x, y) = (f64::from(x), f64::from(y));
                let scroll = e.timeline.borrow().scroll().0;
                let frame = e.timeline.borrow_mut().hover(&e.window, x + scroll);
                let (rate, start) = Self::rate_and_start(&e.state.borrow());
                e.window
                    .global::<TimelineData>()
                    .set_cursor(editor::readout(start + frame, rate).into());
                e.timeline.borrow_mut().pointer(&e.window, x, y, alt);
                if e.timeline.borrow().dragging() {
                    e.sync_panel();
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_lane_released(move || {
            if let Some(e) = weak.upgrade() {
                let request = e.timeline.borrow_mut().release(&e.window);
                if let Some(request) = request {
                    e.edit(request);
                }
                e.after_edit_state();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_lane_double_clicked(move |x, y| {
            if let Some(e) = weak.upgrade() {
                let (x, y) = (f64::from(x), f64::from(y));
                let label = e.timeline.borrow().clip_label_at(x, y);
                if let Some(id) = label {
                    e.timeline.borrow_mut().rename_clip(&e.window, &id);
                    return;
                }
                // On a selected clip a double click adds a point of its envelope; on a point it removes it.
                let envelope = e.timeline.borrow_mut().envelope_request(x, y);
                if let Some(request) = envelope {
                    e.edit(request);
                    return;
                }
                // A double click on the empty part of a lane adds what the lane holds, as React does.
                let spot = e.timeline.borrow().add_spot(x, y);
                if let Some((kind, track, at)) = spot
                    && let Some(action) = context::add_action(kind, &track, at)
                    && let Some(request) =
                        action.request(e.timeline.borrow().timeline_id(), &|key| e.say(key))
                {
                    e.edit(request);
                }
            }
        });
        self.wire_rails();
        self.wire_context();
        let weak = Rc::downgrade(self);
        data.on_snap_toggled(move || {
            if let Some(e) = weak.upgrade() {
                e.run(Run::ToggleSnap);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_options_chosen(move |popup, row| {
            if let Some(e) = weak.upgrade() {
                let run = editor::run_of(&e.state.borrow().popups, popup, row, -1);
                if let Some(run) = run {
                    e.run(run);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_ripple_cycled(move || {
            if let Some(e) = weak.upgrade() {
                e.run(Run::CycleRipple);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_click_toggled(move || {
            if let Some(e) = weak.upgrade() {
                let state = e.state.borrow();
                let project = state.document.project();
                let click = project
                    .timeline(state.document.active())
                    .is_some_and(|t| t.tempo.click);
                let has_output = project.output.metronome.is_some();
                drop(state);
                if has_output {
                    e.edit(Request::Tempo {
                        bpm: None,
                        beats_per_bar: None,
                        click: Some(!click),
                    });
                } else {
                    e.tell("tempo.click.setup");
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_bpm_committed(move |text| {
            if let Some(e) = weak.upgrade() {
                match edit::parse_bpm(text.as_str()) {
                    Some(bpm) => e.edit(Request::Tempo {
                        bpm: Some(bpm),
                        beats_per_bar: None,
                        click: None,
                    }),
                    None => {
                        e.window.global::<TimelineData>().set_bpm_invalid(true);
                        e.tell("tempo.bpm.invalid");
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_beats_picked(move |i| {
            if let Some(e) = weak.upgrade() {
                e.edit(Request::Tempo {
                    bpm: None,
                    beats_per_bar: u8::try_from(i + 1).ok(),
                    click: None,
                });
            }
        });
        let weak = Rc::downgrade(self);
        data.on_unit_picked(move |i| {
            if let Some(e) = weak.upgrade()
                && let Some(&unit) = usize::try_from(i)
                    .ok()
                    .and_then(|i| edit::BEAT_UNITS.get(i))
            {
                let timeline = e.state.borrow().document.active().to_owned();
                e.edit(Request::BeatUnit { timeline, unit });
            }
        });
        let weak = Rc::downgrade(self);
        data.on_tempo_change_added(move || {
            if let Some(e) = weak.upgrade() {
                let timeline = e.state.borrow().document.active().to_owned();
                let at = e.timeline.borrow().playhead_frame().max(0.0) as u64;
                e.edit(Request::TempoChange { timeline, at });
            }
        });
        let weak = Rc::downgrade(self);
        data.on_collapse_toggled(move |i| {
            if let Some(e) = weak.upgrade() {
                let fold = usize::try_from(i).ok().and_then(|i| {
                    let timeline = e.timeline.borrow();
                    let lane = timeline.lanes().lanes.get(i)?;
                    Some((lane.id.clone(), !lane.collapsed))
                });
                if let Some((track, on)) = fold {
                    let track = Some(track);
                    e.edit(Request::Collapse { track, on });
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_switch_toggled(move |i, lock| {
            if let Some(e) = weak.upgrade() {
                let track = usize::try_from(i)
                    .ok()
                    .and_then(|i| e.timeline.borrow().track_id(i).map(str::to_owned));
                if let Some(id) = track {
                    e.edit(Request::Item(if lock {
                        xhape_project::ItemOp::ToggleLock { id }
                    } else {
                        xhape_project::ItemOp::ToggleSolo { id }
                    }));
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_mute_toggled(move |i| {
            if let Some(e) = weak.upgrade() {
                let track = usize::try_from(i)
                    .ok()
                    .and_then(|i| e.timeline.borrow().track_id(i).map(str::to_owned));
                if let Some(track) = track {
                    e.edit(Request::ToggleMute { track });
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_gain_previewed(move |i, position| {
            if let Some(e) = weak.upgrade() {
                e.preview_gain(i, position);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_gain_cancelled(move |_| {
            if let Some(e) = weak.upgrade() {
                e.reload_timeline();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_gain_committed(move |i, position| {
            if let Some(e) = weak.upgrade() {
                let track = usize::try_from(i)
                    .ok()
                    .and_then(|i| e.timeline.borrow().track_id(i).map(str::to_owned));
                if let Some(track) = track {
                    let db = xhape_app::timeline_view::meter::fader_to_db(position);
                    e.edit(Request::TrackGain { track, db });
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_timeline_added(move || {
            if let Some(e) = weak.upgrade() {
                e.add_timeline();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_timelines_requested(move || {
            if let Some(e) = weak.upgrade() {
                e.show_timelines();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_picked(move |i| {
            if let Some(e) = weak.upgrade() {
                e.select_timeline(i);
            }
        });
    }

    /// The Live screen: going to a cue, the search, the lock and the panic.
    pub(super) fn wire_live(self: &Rc<Self>) {
        use crate::LiveData;
        let data = self.window.global::<LiveData>();
        let weak = Rc::downgrade(self);
        data.on_go(move |index| {
            if let Some(e) = weak.upgrade() {
                let frame = e.live.borrow().frame_of(index);
                if let Some(frame) = frame {
                    e.seek_to_frame(frame);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_go_mark(move |index| {
            if let Some(e) = weak.upgrade() {
                let frame = e.live.borrow().frame_of_mark(index);
                if let Some(frame) = frame {
                    e.seek_to_frame(frame);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_go_hit(move |index| {
            if let Some(e) = weak.upgrade() {
                let frame = e.with_say(|say| e.live.borrow_mut().go_hit(&e.window, index, say));
                if let Some(frame) = frame {
                    e.seek_to_frame(frame);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_point_hit(move |index| {
            if let Some(e) = weak.upgrade() {
                e.with_say(|say| e.live.borrow_mut().point_hit(&e.window, index, say));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_search_edited(move |text| {
            if let Some(e) = weak.upgrade() {
                e.with_say(|say| e.live.borrow_mut().typed(&e.window, &text, say));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_search_key(move |key| {
            let Some(e) = weak.upgrade() else {
                return false;
            };
            let (taken, frame) =
                e.with_say(|say| e.live.borrow_mut().search_key(&e.window, key, say));
            if let Some(frame) = frame {
                e.seek_to_frame(frame);
            }
            taken
        });
        let weak = Rc::downgrade(self);
        data.on_lock(move |locked| {
            if let Some(e) = weak.upgrade() {
                e.set_show_lock(locked);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_panic(move || {
            if let Some(e) = weak.upgrade() {
                e.panic();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_show_edit(move || {
            if let Some(e) = weak.upgrade() {
                e.set_view(false);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_key(move |text, ctrl, alt, shift, meta| {
            weak.upgrade()
                .is_some_and(|e| e.key(&text, ctrl, alt, shift, meta))
        });
        let weak = self.window.as_weak();
        data.on_refocus(move || {
            if let Some(window) = weak.upgrade() {
                window.invoke_focus_keys();
            }
        });
    }
}
