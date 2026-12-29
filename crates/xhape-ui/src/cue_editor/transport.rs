//! The clock: play, pause, stop, seeking and what the output answers.

use super::*;

impl CueEditor {
    pub(super) fn playing(&self) -> bool {
        self.state
            .borrow()
            .position
            .is_some_and(|position| position.state == TransportState::Playing)
    }

    /// Sends a transport command to the output; with none open, `done` runs instead of it.
    pub(super) fn send(self: &Rc<Self>, command: Command) {
        let open = self.state.borrow().info.is_some();
        if !open {
            return;
        }
        self.background(
            move |app| app.send_transport(command).map_err(|err| err.to_string()),
            |editor, sent| {
                if let Err(err) = sent {
                    log::warn!("the transport did not answer: {err}");
                    editor.transport_failed(&err);
                }
            },
        );
    }

    pub(crate) fn remote_action(self: &Rc<Self>, action: xhape_app::control::WindowAction) {
        use xhape_app::control::WindowAction;
        if !self.accepts_project_input() {
            return;
        }
        match action {
            WindowAction::Play => self.play(),
            WindowAction::ViewEdit => self.set_view(false),
            WindowAction::ViewLive => self.set_view(true),
        }
    }

    /// The programme's device can be opened again: the output reopens and the playhead stays where it was.
    pub(crate) fn device_back(self: &Rc<Self>) {
        let at = self.state.borrow().position.map(|position| position.frame);
        // With no output, Play tries again should this attempt fail.
        self.state.borrow_mut().info = None;
        match at {
            Some(frame) => self.reopen_output_then(Command::Seek(frame)),
            None => self.reopen_output(),
        }
    }

    /// Play, Stop or a jump was not done: the operator is told why.
    pub(crate) fn transport_failed(&self, error: &str) {
        self.window
            .global::<crate::TimelineData>()
            .set_message(self.say1("transport.failed", &self.told(error)).into());
    }

    pub(crate) fn media_failed(&self, name: &str) {
        self.window
            .global::<crate::TimelineData>()
            .set_message(self.say1("video.failed", name).into());
    }

    pub(crate) fn panic_failed(&self, what: &str) {
        self.window
            .global::<crate::TimelineData>()
            .set_message(self.say1("panic.failed", what).into());
    }

    pub(crate) fn autosave_failed(&self) {
        self.tell("autosave.failed");
    }

    /// The dispatcher released the old output. Keep local edits and change only the active timeline.
    pub(crate) fn timeline_advanced(self: &Rc<Self>, project: &str, active: String) {
        {
            let mut state = self.state.borrow_mut();
            if state.document.project().meta.id != project
                || state.document.project().timeline(&active).is_none()
            {
                return;
            }
            state.document.set_active(active);
        }
        self.reload_timeline();
        self.after_edit_state();
        self.reopen_output();
    }

    pub(super) fn play(self: &Rc<Self>) {
        if self.state.borrow().info.is_none() {
            // The devices may be back: try to open the output again, then play. One that does not answer takes a while.
            self.tell("transport.opening");
            return self.reopen_output_then(Command::Play);
        }
        self.send(Command::Play);
    }

    pub(super) fn reopen_output_then(self: &Rc<Self>, command: Command) {
        let (project, active, live) = {
            let state = self.state.borrow();
            (
                state.document.project().clone(),
                state.document.active().to_owned(),
                state.live,
            )
        };
        let feed = Arc::clone(&self.feed);
        self.open_newest(
            move |app| {
                let info = open_output(app, &project, &active, live, &feed, None)?;
                app.send_transport(command).map_err(|err| err.to_string())?;
                Ok::<_, String>(info)
            },
            |editor, opened| {
                match opened {
                    Ok(info) => {
                        editor.state.borrow_mut().info = Some(info);
                        let data = editor.window.global::<crate::TimelineData>();
                        data.set_message(Default::default());
                    }
                    Err(err) => {
                        log::warn!("the output did not open: {err}");
                        editor.transport_failed(&err);
                    }
                }
                editor.refresh();
            },
        );
    }

    pub(super) fn pause(self: &Rc<Self>) {
        self.send(Command::Pause);
    }

    pub(super) fn stop(self: &Rc<Self>) {
        {
            let mut state = self.state.borrow_mut();
            // With no output the playhead is parked at the start of the timeline.
            if state.info.is_none() {
                state.position = None;
                state.parked = None;
            }
        }
        self.send(Command::Stop);
        self.refresh();
    }

    /// Moves the playhead by a frame or a second.
    pub(super) fn seek_by(self: &Rc<Self>, direction: i64, second: bool) {
        let frame = {
            let state = self.state.borrow();
            let (rate, _) = Self::rate_and_start(&state);
            let now = Self::frame_of(&state);
            let step = if second {
                i64::from(rate.nominal_fps())
            } else {
                1
            };
            u64::try_from((i64::try_from(now).unwrap_or(i64::MAX) + direction * step).max(0))
                .unwrap_or(0)
        };
        if self.state.borrow().info.is_some() {
            self.send(Command::Seek(frame));
        } else {
            self.state.borrow_mut().parked = Some(frame);
            self.refresh();
        }
    }
}
