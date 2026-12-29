//! The clock of the VJ window and the timecode it can follow.

use super::*;

impl VjEditor {
    pub(super) fn playing(&self) -> bool {
        self.state
            .borrow()
            .position
            .is_some_and(|position| position.state == TransportState::Playing)
    }

    pub(super) fn external(&self) -> bool {
        self.state.borrow().document.project().vj.clock != ClockSource::Internal
    }

    pub(super) fn send(self: &Rc<Self>, command: Command) {
        if self.external() || self.state.borrow().info.is_none() {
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

    pub(crate) fn remote_play(self: &Rc<Self>) {
        if self.accepts_project_input() {
            self.play();
        }
    }

    pub(super) fn play(self: &Rc<Self>) {
        if self.external() {
            return;
        }
        if self.state.borrow().info.is_some() {
            return self.send(Command::Play);
        }
        // The devices may be back: try to open the output again, then play. One that does not answer takes a while.
        self.data()
            .set_message(self.say("transport.opening").into());
        let project = self.state.borrow().document.project().clone();
        let feed = Arc::clone(&self.feed);
        self.background(
            move |app| {
                let info = open_output(app, &project, &feed)?;
                app.send_transport(Command::Play)
                    .map_err(|err| err.to_string())?;
                Ok::<_, String>(info)
            },
            |editor, opened| {
                match opened {
                    Ok(info) => {
                        editor.state.borrow_mut().info = Some(info);
                        editor.data().set_message(Default::default());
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

    pub(super) fn stop(self: &Rc<Self>) {
        if self.external() {
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            if state.info.is_none() {
                state.position = None;
                state.parked = None;
            }
        }
        self.send(Command::Stop);
        self.refresh();
    }

    /// Moves the clock to a typed timecode, when it parses.
    pub(super) fn go_to(self: &Rc<Self>, text: &str) {
        let rate = self.rate();
        let Some(frame) = self.app.parse_timecode(text, rate) else {
            return self.refresh();
        };
        if self.state.borrow().info.is_some() {
            self.send(Command::Seek(frame));
        } else {
            self.state.borrow_mut().parked = Some(frame);
            self.refresh();
        }
    }

    pub(super) fn rate(&self) -> FrameRate {
        self.state
            .borrow()
            .document
            .project()
            .timelines
            .first()
            .map_or(FrameRate::Fps25, |t| t.timecode.frame_rate)
    }

    /// Listens to the input of the clock while the source is LTC or MTC, and to none otherwise.
    pub(super) fn sync_clock_input(&self) {
        let source = self.state.borrow().document.project().vj.clock;
        if self.state.borrow().watching == Some(source) {
            return;
        }
        self.state.borrow_mut().watching = Some(source);
        self.state.borrow_mut().incoming = None;
        *self
            .feed
            .incoming
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        let kind = match source {
            ClockSource::Internal => {
                self.app.watches().stop(TIMECODE_WATCH);
                return;
            }
            ClockSource::Ltc => Source::Ltc,
            ClockSource::Mtc => Source::Mtc,
        };
        let feed = Arc::clone(&self.feed);
        self.app
            .timecode_in_watch(kind, TIMECODE_WATCH, move |status| {
                feed.put(&feed.incoming, status)
            });
    }
}
