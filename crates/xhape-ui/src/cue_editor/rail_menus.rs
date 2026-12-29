//! The rails over the lanes, their context menus and the tabs of the timelines.

use super::*;

impl CueEditor {
    /// The rails under the ruler: the pointer, the names typed over marks, the popovers and the menus.
    pub(super) fn wire_rails(self: &Rc<Self>) {
        use crate::TimelineData;
        let data = self.window.global::<TimelineData>();
        let weak = Rc::downgrade(self);
        data.on_rail_pressed(move |rail, x, alt| {
            if let Some(e) = weak.upgrade()
                && !e.state.borrow().show_locked
            {
                e.timeline
                    .borrow_mut()
                    .rail_press(&e.window, rail as u8, f64::from(x), alt);
                e.after_edit_state();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rail_moved(move |x, alt| {
            if let Some(e) = weak.upgrade() {
                e.timeline
                    .borrow_mut()
                    .rail_moved(&e.window, f64::from(x), alt);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rail_released(move || {
            if let Some(e) = weak.upgrade() {
                let label = e.say("marks.region.label");
                let request = e.timeline.borrow_mut().rail_released(&e.window, &label);
                if let Some(request) = request {
                    e.edit(request);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rail_double_clicked(move |rail, x| {
            if let Some(e) = weak.upgrade()
                && !e.state.borrow().show_locked
            {
                e.timeline
                    .borrow_mut()
                    .rail_double_click(&e.window, rail as u8, f64::from(x));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rail_menu_requested(move |rail, x| {
            if let Some(e) = weak.upgrade() {
                let spot = e.timeline.borrow().rail_spot(rail as u8, f64::from(x));
                e.show_menu(&rails::menu(&spot));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rail_menu_chosen(move |row, sub| {
            if let Some(e) = weak.upgrade() {
                let run = editor::run_of(&e.state.borrow().rail_menu, 0, row, sub);
                if let Some(run) = run {
                    e.run(run);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rename_committed(move |text| {
            if let Some(e) = weak.upgrade() {
                let request = e
                    .timeline
                    .borrow_mut()
                    .rename_request(&e.window, text.as_str());
                if let Some(request) = request {
                    e.edit(request);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_rename_done(move || {
            if let Some(e) = weak.upgrade() {
                e.timeline.borrow_mut().stop_rename(&e.window);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_pop_typed(move |field, text| {
            if let Some(e) = weak.upgrade() {
                let answer = e
                    .timeline
                    .borrow()
                    .popover_typed(&e.window, field, text.as_str());
                match answer {
                    Ok(Some(request)) => e.edit(request),
                    Ok(None) => {}
                    Err("") => {}
                    Err(key) => e.tell(key),
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_pop_picked(move |what, index| {
            if let Some(e) = weak.upgrade() {
                let request = e.timeline.borrow().popover_picked(what, index);
                if let Some(request) = request {
                    e.edit(request);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_pop_deleted(move || {
            if let Some(e) = weak.upgrade() {
                let request = e.timeline.borrow().popover_delete();
                if let Some(request) = request {
                    e.edit(request);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_pop_closed(move || {
            if let Some(e) = weak.upgrade() {
                e.timeline.borrow_mut().drop_mark(&e.window);
                e.after_edit_state();
            }
        });
    }

    /// Writes the list of every timeline, the active one ticked, into the menu the chevron beside the tabs opens.
    pub(super) fn show_timelines(&self) {
        let mut state = self.state.borrow_mut();
        let rows = state
            .document
            .project()
            .timelines
            .iter()
            .enumerate()
            .map(|(i, timeline)| {
                let name = if timeline.name.is_empty() {
                    self.say("timeline.default")
                } else {
                    timeline.name.clone()
                };
                editor::Row::timeline(name, i, timeline.id == state.document.active())
            })
            .collect();
        state.rail_menu = vec![Menu { title: "", rows }];
        let entries = editor::entries(&state.rail_menu[0].rows, &state.keys, &|key| self.say(key));
        self.window
            .global::<crate::TimelineData>()
            .set_rail_menu(entries);
    }

    /// Writes the rows of a right-click menu into the one the timeline opens, and what each does.
    pub(super) fn show_menu(&self, items: &[rails::Item]) {
        let mut state = self.state.borrow_mut();
        let rows = editor::rail_rows(items, &mut state.rail_actions);
        state.rail_menu = vec![Menu { title: "", rows }];
        let entries = editor::entries(&state.rail_menu[0].rows, &state.keys, &|key| self.say(key));
        self.window
            .global::<crate::TimelineData>()
            .set_rail_menu(entries);
    }

    /// The playhead as frames from the origin of the timeline, for the rows that add something at it.
    pub(super) fn playhead_offset(&self) -> u64 {
        let state = self.state.borrow();
        Self::frame_of(&state).saturating_sub(Self::rate_and_start(&state).1)
    }

    /// The menus of the clips, lanes, headers and tabs, the names typed over them, the tab drag and the question
    /// before a timeline goes.
    pub(super) fn wire_context(self: &Rc<Self>) {
        use crate::TimelineData;
        let data = self.window.global::<TimelineData>();
        let weak = Rc::downgrade(self);
        data.on_context_requested(move |area, x, y| {
            if let Some(e) = weak.upgrade() {
                let playhead = e.playhead_offset();
                let spot = e.timeline.borrow_mut().context_spot(
                    &e.window,
                    area,
                    (f64::from(x), f64::from(y)),
                    playhead,
                );
                e.show_menu(&context::menu(&spot, e.app.timeline_pasteable()));
                e.after_edit_state();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_tab_menu_requested(move |index| {
            if let Some(e) = weak.upgrade() {
                let (id, count) = {
                    let state = e.state.borrow();
                    let timelines = &state.document.project().timelines;
                    (
                        usize::try_from(index)
                            .ok()
                            .and_then(|i| timelines.get(i))
                            .map(|t| t.id.clone()),
                        timelines.len(),
                    )
                };
                if let (Some(id), Ok(index)) = (id, usize::try_from(index)) {
                    let locked = e.playing();
                    let tab = context::Spot::Tab {
                        id,
                        index,
                        count,
                        locked,
                    };
                    e.show_menu(&context::menu(&tab, Default::default()));
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_header_double_clicked(move |x, y| {
            if let Some(e) = weak.upgrade()
                && !e.state.borrow().show_locked
            {
                let track = e
                    .timeline
                    .borrow()
                    .header_name_at(f64::from(x), f64::from(y));
                if let Some(track) = track {
                    e.timeline.borrow_mut().rename_track(&e.window, &track);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_header_clicked(move |y| {
            if let Some(e) = weak.upgrade() {
                e.leave_field();
                let track = e.timeline.borrow().header_at(f64::from(y));
                e.timeline
                    .borrow_mut()
                    .select_track(&e.window, track.as_deref());
                e.after_edit_state();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_route_clicked(move |index| {
            if let Some(e) = weak.upgrade() {
                let track = e.timeline.borrow().track_at(index as usize);
                if let Some(track) = track {
                    e.timeline
                        .borrow_mut()
                        .select_track(&e.window, Some(&track));
                    e.window
                        .global::<crate::TimelineData>()
                        .set_inspector_open(true);
                    e.after_edit_state();
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_toggle_inspector(move || {
            if let Some(e) = weak.upgrade() {
                e.run(Run::ToggleInspector);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_inspector_committed(move |key, text| {
            if let Some(e) = weak.upgrade() {
                e.inspect(&key, Used::Text(&text));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_inspector_picked(move |key, index| {
            if let Some(e) = weak.upgrade() {
                e.inspect(&key, Used::Pick(usize::try_from(index).unwrap_or(0)));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_inspector_pressed(move |key, on| {
            if let Some(e) = weak.upgrade() {
                e.inspect(&key, Used::Press(on));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_inspector_slid(move |key, at, done| {
            if let Some(e) = weak.upgrade() {
                e.hold(&key, Used::Slide(Slide::To(at)));
                if done {
                    e.let_go();
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_inspector_nudged(move |key, way, size| {
            if let Some(e) = weak.upgrade() {
                e.hold(&key, Used::Slide(Slide::Nudge(way, size)));
                e.let_go();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_inspector_reset(move |key| {
            if let Some(e) = weak.upgrade() {
                e.hold(&key, Used::Slide(Slide::Reset));
                e.let_go();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_inspector_coloured(move |key, hex| {
            if let Some(e) = weak.upgrade() {
                e.hold(&key, Used::Text(&hex));
            }
        });
        let weak = Rc::downgrade(self);
        data.on_inspector_let_go(move || {
            if let Some(e) = weak.upgrade() {
                e.let_go();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_inspector_eyedrop(move |key| {
            if let Some(e) = weak.upgrade() {
                let weak = Rc::downgrade(&e);
                crate::eyedropper::start(&e.window, move |hex| {
                    if let Some(e) = weak.upgrade() {
                        e.hold(&key, Used::Text(&hex));
                        e.let_go();
                    }
                });
            }
        });
        let weak = Rc::downgrade(self);
        data.on_tab_double_clicked(move |index| {
            if let Some(e) = weak.upgrade() {
                e.rename_tab(index);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_tab_dragged(move |index, dx| {
            if let Some(e) = weak.upgrade() {
                let count = e.state.borrow().document.project().timelines.len();
                if let Ok(from) = usize::try_from(index) {
                    e.timeline
                        .borrow()
                        .drag_tab(&e.window, from, f64::from(dx), count);
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_tab_dropped(move |index, dx| {
            if let Some(e) = weak.upgrade() {
                let (count, id) = {
                    let state = e.state.borrow();
                    let timelines = &state.document.project().timelines;
                    (
                        timelines.len(),
                        usize::try_from(index)
                            .ok()
                            .and_then(|i| timelines.get(i))
                            .map(|t| t.id.clone()),
                    )
                };
                let from = usize::try_from(index).unwrap_or(0);
                let to = e
                    .timeline
                    .borrow()
                    .drag_tab(&e.window, from, f64::from(dx), count);
                e.timeline.borrow().drop_tab(&e.window);
                if let Some(id) = id
                    && to != from
                    && !e.playing()
                {
                    e.edit(Request::MoveTimeline { id, to });
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_confirm_accepted(move || {
            if let Some(e) = weak.upgrade() {
                let id = e.state.borrow_mut().removing.take();
                e.window
                    .global::<TimelineData>()
                    .set_confirm_name(Default::default());
                if let Some(id) = id {
                    e.edit(Request::RemoveTimeline { id });
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_confirm_cancelled(move || {
            if let Some(e) = weak.upgrade() {
                e.state.borrow_mut().removing = None;
                e.window
                    .global::<TimelineData>()
                    .set_confirm_name(Default::default());
            }
        });
    }

    pub(super) fn rename_tab(self: &Rc<Self>, index: i32) {
        let found = {
            let state = self.state.borrow();
            usize::try_from(index).ok().and_then(|i| {
                state
                    .document
                    .project()
                    .timelines
                    .get(i)
                    .map(|t| (i, t.id.clone(), t.name.clone()))
            })
        };
        if let Some((index, id, name)) = found
            && !self.playing()
        {
            self.timeline
                .borrow_mut()
                .rename_tab(&self.window, index, &id, &name);
        }
    }

    /// Asks whether to remove the timeline `id`, with its tracks.
    pub(super) fn ask_remove(&self, id: &str) {
        let name = {
            let state = self.state.borrow();
            state
                .document
                .project()
                .timeline(id)
                .map(|t| t.name.clone())
        };
        let Some(name) = name else { return };
        let name = if name.is_empty() {
            self.say("timeline.default")
        } else {
            name
        };
        self.state.borrow_mut().removing = Some(id.to_owned());
        self.window
            .global::<crate::TimelineData>()
            .set_confirm_name(name.into());
    }

    /// What a row of a right-click menu of the timeline does.
    pub(super) fn rail_action(self: &Rc<Self>, index: u8) {
        let action = self
            .state
            .borrow()
            .rail_actions
            .get(usize::from(index))
            .cloned();
        if let Some(action) = action {
            self.act(action);
        }
    }

    /// Does what a menu of the timeline or a key asks: type over a name, go somewhere, or make the edit.
    pub(super) fn act(self: &Rc<Self>, action: Action) {
        match &action {
            Action::Rename(id) => {
                self.timeline.borrow_mut().start_rename(&self.window, id);
                return;
            }
            Action::RenameTrack(id) => {
                self.timeline.borrow_mut().rename_track(&self.window, id);
                return;
            }
            Action::RenameClip(id) => {
                self.timeline.borrow_mut().rename_clip(&self.window, id);
                return;
            }
            Action::CopyCurves(id) => {
                let project = self.state.borrow().document.project().clone();
                let id = id.clone();
                self.background(
                    move |app| app.timeline_copy_curves(project, &id),
                    |editor, copied| match copied {
                        Ok(_) => editor.tell("status.curvesCopied"),
                        Err(err) => editor.tell_error(&err.to_string()),
                    },
                );
                return;
            }
            Action::Normalise => {
                let ids = self.timeline.borrow().selection().to_vec();
                self.edit(Request::Normalise { ids });
                return;
            }
            Action::PasteCurves => {
                let ids = self.timeline.borrow().selection().to_vec();
                self.edit(Request::PasteCurves { ids });
                return;
            }
            Action::ShowCurve(of) => {
                self.show_curve(*of);
                return;
            }
            Action::TypePoint { id, of, index } => {
                self.timeline
                    .borrow_mut()
                    .type_point(&self.window, id, *of, *index);
                return;
            }
            Action::RenameTimeline(id) => {
                let index = {
                    let state = self.state.borrow();
                    let timelines = &state.document.project().timelines;
                    timelines.iter().position(|t| &t.id == id)
                };
                if let Some(index) = index {
                    self.rename_tab(i32::try_from(index).unwrap_or(0));
                }
                return;
            }
            Action::RemoveTimeline(id) => {
                self.ask_remove(id);
                return;
            }
            Action::GoTo(frame) => {
                self.seek_to_offset(*frame);
                return;
            }
            Action::Edit(Request::EnvelopeAdd { id, of, at, .. }) => {
                self.timeline.borrow_mut().choose_new(id, *of, *at);
            }
            _ => {}
        }
        // Moving or removing the timelines waits until the show stops, as adding one does.
        if matches!(
            &action,
            Action::Edit(Request::MoveTimeline { .. } | Request::RemoveTimeline { .. })
        ) && self.playing()
        {
            self.tell("timeline.lockedPlaying");
            return;
        }
        let timeline = self.timeline.borrow().timeline_id().to_owned();
        if let Some(request) = action.request(&timeline, &|key| self.say(key)) {
            self.edit(request);
        }
    }
}
