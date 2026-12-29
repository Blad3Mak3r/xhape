//! The show screen and its run: the set list, the check before a show, the lock and the panic.

use super::*;
use crate::preferences::Page;

impl CueEditor {
    /// The prepared show, the setlists dialog and the check of the show.
    pub(super) fn wire_show(self: &Rc<Self>) {
        use crate::ShowData;
        let data = self.window.global::<ShowData>();
        let weak = Rc::downgrade(self);
        data.on_start(move || {
            if let Some(e) = weak.upgrade() {
                e.start_show();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_pick_setlist(move |index| {
            if let Some(e) = weak.upgrade() {
                e.show.borrow_mut().pick_setlist(index);
                e.read_setlists();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_go_pressed(move || {
            if let Some(e) = weak.upgrade() {
                e.show_action(ShowAction::Go);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_cancel_devamp_pressed(move || {
            if let Some(e) = weak.upgrade() {
                e.show_action(ShowAction::CancelDevamp);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_prepare(move |index| {
            if let Some(e) = weak.upgrade() {
                let id = e.show.borrow().order_id(index);
                if let Some(entry_id) = id {
                    e.show_action(ShowAction::Prepare { entry_id });
                }
            }
        });
        let weak = Rc::downgrade(self);
        data.on_leave(move || {
            if let Some(e) = weak.upgrade() {
                e.leave_show();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_manage(move || {
            if let Some(e) = weak.upgrade() {
                e.read_setlists();
                e.window.global::<ShowData>().set_managing(true);
            }
        });
        let weak = Rc::downgrade(self);
        data.on_check(move || {
            if let Some(e) = weak.upgrade() {
                e.window.global::<ShowData>().set_checking(true);
                e.run_check();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_run_check(move || {
            if let Some(e) = weak.upgrade() {
                e.run_check();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_visit(move |index| {
            if let Some(e) = weak.upgrade() {
                e.visit_issue(index);
            }
        });
        let weak = Rc::downgrade(self);
        let close = move || {
            if let Some(e) = weak.upgrade() {
                let data = e.window.global::<ShowData>();
                data.set_managing(false);
                data.set_checking(false);
                e.check_ticket.set(e.check_ticket.get().wrapping_add(1));
                e.window.invoke_focus_keys();
            }
        };
        data.on_dialog_closed(close.clone());
        data.on_open_live(close);
        let weak = Rc::downgrade(self);
        data.on_list_picked(move |index| {
            if let Some(e) = weak.upgrade() {
                e.show.borrow_mut().pick_setlist(index);
                e.read_setlists();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_entry_picked(move |index| {
            if let Some(e) = weak.upgrade() {
                e.show.borrow_mut().pick_entry(index);
                e.read_setlists();
            }
        });
        let weak = Rc::downgrade(self);
        data.on_timeline_picked(move |index| {
            if let Some(e) = weak.upgrade() {
                e.show.borrow_mut().pick_timeline(index);
                e.read_setlists();
            }
        });
        macro_rules! call {
            ($on:ident, |$e:ident $(, $arg:ident)*| $call:expr) => {{
                let weak = Rc::downgrade(self);
                data.$on(move |$($arg),*| {
                    if let Some($e) = weak.upgrade() {
                        $e.setlist_call($call);
                    }
                });
            }};
        }
        call!(on_new_list, |e| Call::NewList(e.say("show.default")));
        call!(on_rename_list, |e, text| Call::RenameList(text.to_string()));
        call!(on_remove_list, |e| Call::RemoveList);
        call!(on_name_edited, |e, text| Call::Patch(EntryPatch::Name(
            text.to_string()
        )));
        call!(on_notes_edited, |e, text| Call::Patch(EntryPatch::Notes(
            text.to_string()
        )));
        call!(on_omitted_edited, |e, omitted| Call::Patch(
            EntryPatch::Omitted(omitted)
        ));
        call!(on_transition_picked, |e, kind| Call::Patch(
            EntryPatch::Transition(kind)
        ));
        call!(on_delay_edited, |e, text| Call::Patch(EntryPatch::Delay(
            text.to_string()
        )));
        call!(on_move_entry, |e, direction| Call::Move(direction));
        call!(on_remove_entry, |e| Call::RemoveEntry);
        call!(on_add_entry, |e| Call::AddEntry(String::new()));
    }

    /// Writes the setlists of the project into the screen.
    pub(super) fn read_setlists(&self) {
        let project = self.state.borrow().document.project().clone();
        self.with_say(|say| self.show.borrow_mut().read(&self.window, &project, say));
        let stale = self
            .checked
            .borrow()
            .as_ref()
            .is_some_and(|checked| *checked != project);
        self.window
            .global::<crate::ShowData>()
            .set_check_stale(stale);
    }

    /// Does what the operator asked of the prepared show: the backend sends it to the output.
    pub(super) fn show_action(self: &Rc<Self>, action: ShowAction) {
        self.background(
            move |app| app.show_action(action),
            |editor, done| {
                if let Err(err) = done {
                    editor.tell_error(&err.to_string());
                }
            },
        );
    }

    /// Says an error on the status line.
    pub(super) fn tell_error(&self, error: &str) {
        let text = self.told(error);
        self.window
            .global::<crate::TimelineData>()
            .set_message(text.into());
    }

    /// Prepares the setlist that is chosen: the output opens on it, and the show watch answers with its state.
    pub(super) fn start_show(self: &Rc<Self>) {
        let (project, active, playing, locked) = {
            let state = self.state.borrow();
            let playing = state
                .position
                .is_some_and(|position| position.state == TransportState::Playing);
            (
                state.document.project().clone(),
                state.document.active().to_owned(),
                playing,
                state.show_locked,
            )
        };
        let id = self.show.borrow().setlist().to_owned();
        if id.is_empty() || playing || locked {
            return;
        }
        let data = self.window.global::<crate::ShowData>();
        data.set_preparing(true);
        let feed = Arc::clone(&self.feed);
        self.background(
            move |app| open_output(app, &project, &active, true, &feed, Some(id)),
            |editor, opened| {
                editor
                    .window
                    .global::<crate::ShowData>()
                    .set_preparing(false);
                match opened {
                    Ok(info) => {
                        let mut state = editor.state.borrow_mut();
                        state.info = Some(info);
                        state.live = true;
                        drop(state);
                        editor.refresh();
                    }
                    Err(err) => {
                        editor.tell_error(&err);
                        // The output that was there is closed: the transport opens it again.
                        editor.reopen_output();
                    }
                }
            },
        );
    }

    /// Leaves the prepared show: the output opens again for the timeline.
    pub(super) fn leave_show(self: &Rc<Self>) {
        self.with_say(|say| self.show.borrow_mut().draw(&self.window, None, say));
        self.shown_entry.borrow_mut().clear();
        self.refresh();
        self.reopen_output();
        self.reload_live();
    }

    /// The state of the prepared show, when its watch left one the window has not drawn.
    pub(super) fn tick_show(&self) {
        if !self.feed.show_changed.swap(false, Ordering::AcqRel) {
            return;
        }
        let Some(state) = self
            .feed
            .show
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        let was = self.show.borrow().prepared();
        self.with_say(|say| {
            self.show
                .borrow_mut()
                .draw(&self.window, state.as_ref(), say)
        });
        let Some(state) = state else {
            if was {
                self.shown_entry.borrow_mut().clear();
                self.refresh();
            }
            return;
        };
        if !was {
            self.state.borrow_mut().live = true;
        }
        // The timeline of the entry is the active one, and the Live screen has its cues.
        let changed = *self.shown_entry.borrow() != state.entry_id;
        if changed {
            *self.shown_entry.borrow_mut() = state.entry_id.clone();
            {
                let mut shown = self.state.borrow_mut();
                let project = shown.document.project().clone();
                shown.document.apply(project, state.timeline_id.clone());
            }
            self.reload_timeline();
            self.live_ticket.set(self.live_ticket.get().wrapping_add(1));
            self.with_say(|say| {
                let mut live = self.live.borrow_mut();
                live.set_marks(&self.window, state.marks.clone(), say);
                live.set_cues(&self.window, state.cues.clone(), say);
            });
        }
        self.with_say(|say| {
            self.live
                .borrow_mut()
                .set_state(&self.window, state.live.clone(), say);
        });
        self.refresh();
    }

    /// One call of the Manage setlists dialog: the backend makes the edit and answers with the project.
    pub(super) fn setlist_call(self: &Rc<Self>, call: Call) {
        if self.show.borrow().locked() || self.state.borrow().show_locked {
            return;
        }
        let project = self.state.borrow().document.project().clone();
        let Some(edit) = self.show.borrow_mut().plan(&project, call) else {
            return;
        };
        let answer = self
            .app
            .show_edit(project, edit)
            .map_err(|err| err.to_string());
        let made = match &answer {
            Ok(state) => {
                self.show.borrow_mut().settle(&state.project);
                true
            }
            Err(_) => false,
        };
        self.edited(answer);
        // A prepared show that was edited is not what runs any more.
        if made && self.show.borrow().prepared() {
            self.leave_show();
        }
    }

    /// Checks the whole show off the UI thread; the report replaces the one on the dialog.
    pub(super) fn run_check(self: &Rc<Self>) {
        let project = self.state.borrow().document.project().clone();
        let ticket = self.check_ticket.get().wrapping_add(1);
        self.check_ticket.set(ticket);
        let data = self.window.global::<crate::ShowData>();
        data.set_check_busy(true);
        data.set_check_stale(false);
        self.show.borrow_mut().clear_report(&self.window);
        *self.checked.borrow_mut() = Some(project.clone());
        self.background(
            move |app| {
                app.operator_preflight(project)
                    .map_err(|err| format!("{err:?}"))
            },
            move |editor, report| {
                if editor.check_ticket.get() != ticket {
                    return;
                }
                editor
                    .window
                    .global::<crate::ShowData>()
                    .set_check_busy(false);
                match report {
                    Ok(report) => editor.with_say(|say| {
                        editor
                            .show
                            .borrow_mut()
                            .report(&editor.window, &report, say);
                    }),
                    Err(err) => editor.tell_error(&err),
                }
            },
        );
    }

    /// Goes to where an issue of the check is fixed: its timeline in Edit, at the order when it has one.
    pub(super) fn visit_issue(self: &Rc<Self>, index: i32) {
        if self.playing() {
            return;
        }
        let (id, frame) = match self.show.borrow().visit(index) {
            Some(Visit::Timeline { id, frame }) => (id, frame),
            Some(target @ (Visit::Audio | Visit::Timecode)) => {
                self.with_shell(|s| {
                    s.preferences(if target == Visit::Audio {
                        Page::Device
                    } else {
                        Page::Ltc
                    })
                });
                return;
            }
            _ => return,
        };
        let data = self.window.global::<crate::ShowData>();
        data.set_checking(false);
        self.window.invoke_focus_keys();
        let position = self
            .state
            .borrow()
            .document
            .project()
            .timelines
            .iter()
            .position(|t| t.id == id);
        if let Some(position) = position {
            self.select_timeline(position as i32);
        }
        self.set_view(false);
        if let Some(frame) = frame {
            self.seek_to_frame(frame);
        }
    }

    /// Locks the show or unlocks it: the backend then refuses to change, open or close the project.
    pub(super) fn set_show_lock(self: &Rc<Self>, locked: bool) {
        let locked = self.app.show_lock_set(locked);
        self.state.borrow_mut().show_locked = locked;
        self.refresh();
    }

    /// Stops the transport and silences the MIDI gear of the project; the backend sends the messages.
    pub(super) fn panic(self: &Rc<Self>) {
        self.stop();
        let project = self.state.borrow().document.project().clone();
        self.background(
            move |app| app.midi_panic(&project),
            |editor, report| {
                let text = match report {
                    Ok(report) if report.failed.is_empty() => {
                        editor.say_with("panic.sent", &[&report.sent.to_string()])
                    }
                    Ok(report) => editor.say_with("panic.failed", &[&report.failed.join(", ")]),
                    Err(err) => {
                        log::warn!("the MIDI panic did not go out: {err}");
                        editor.panic_failed(&err);
                        return;
                    }
                };
                editor
                    .window
                    .global::<crate::TimelineData>()
                    .set_message(text.into());
            },
        );
    }
}
