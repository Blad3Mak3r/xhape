use super::*;
use crate::show::Action as ShowAction;

/// What only the window can do, told to it with [`Event::ControlAction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowAction {
    /// Play with no output open: the window opens it, as its own play button does.
    Play,
    ViewEdit,
    ViewLive,
}

/// How a timeline action picks the timeline.
#[derive(Debug, Clone, Copy)]
enum Pick {
    Step(isize),
    Place(usize),
}

pub(super) struct Dispatcher {
    pub(super) app: Arc<App>,
    pub(super) bindings: Vec<Binding>,
    pub(super) learning: Arc<AtomicBool>,
    pub(super) vj: VjRunner,
}

/// Inputs taken together at most, so that what they ask for is done even while they keep coming.
const MAX_BATCH: usize = 1024;

impl Dispatcher {
    /// Handles what arrives until the inputs are closed. Messages that come together (a knob
    /// turned fast) are taken as one batch, so only where a control ended is applied; while a
    /// moving control is being followed the wait is cut short to send its state on time.
    pub(super) fn run(mut self, inputs: &Receiver<Input>) {
        loop {
            let first = match self.vj.wait() {
                Some(wait) => match inputs.recv_timeout(wait) {
                    Ok(input) => Some(input),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                },
                None => match inputs.recv() {
                    Ok(input) => Some(input),
                    Err(_) => break,
                },
            };
            if let Some(first) = first {
                let mut commands = Vec::new();
                self.handle(first, &mut commands);
                for input in inputs.try_iter().take(MAX_BATCH) {
                    self.handle(input, &mut commands);
                }
                self.vj.run(commands);
            }
            self.vj.tick();
        }
        // The gesture the last message opened is still the user's.
        self.vj.finish();
    }

    /// A VJ show takes what its mappings are the source of; anything else goes to the cue
    /// bindings and the fixed `/xhape/...` addresses, as before.
    fn handle(&mut self, input: Input, commands: &mut Vec<(Target, VjCommand)>) {
        match input {
            Input::Port(name) => self.vj.set_port(name),
            Input::Midi(message) => {
                if self.vj.midi(&message, commands) {
                    return;
                }
                let Some(trigger) = message.trigger() else {
                    return;
                };
                if self.learning.swap(false, Ordering::Relaxed) {
                    log::info!("remote control: learned {trigger:?}");
                    self.app.events().emit(Event::ControlLearned(trigger));
                } else if let Some(action) = action_for(&self.bindings, trigger) {
                    self.execute(action);
                } else {
                    log::debug!("remote control: {trigger:?} has no action");
                }
            }
            Input::Dmx(frame) => self.vj.dmx(&frame, commands),
            Input::Key(message) => self.vj.key(&message, commands),
            Input::Vj(target, command) => commands.push((target, command)),
            Input::Action(action) => self.execute(action),
            Input::GroupStop(group) => {
                if let Err(err) = self.app.vj_stop_group(&group) {
                    log::debug!("remote control: the group was not stopped: {err}");
                }
            }
            Input::GroupColumn { group, column } => {
                if let Err(err) = self.app.vj_launch_group_column(&group, &column) {
                    log::debug!("remote control: the group column was not launched: {err}");
                }
            }
            Input::Taps(taps) => self.vj.taps(taps),
            Input::Osc(message) => {
                if self.vj.osc(&message, commands) {
                    return;
                }
                if let Some(action) = osc_action(&message) {
                    self.execute(action);
                }
            }
        }
    }

    fn execute(&self, action: ControlAction) {
        log::debug!("remote control: {action:?}");
        let output = self.app.output().clone();
        match action {
            ControlAction::Go | ControlAction::Devamp | ControlAction::CancelDevamp => {
                let action = match action {
                    ControlAction::Go => ShowAction::Go,
                    ControlAction::Devamp => ShowAction::Devamp,
                    _ => ShowAction::CancelDevamp,
                };
                if let Err(e) = self.app.show_action(action) {
                    log::warn!("show control failed: {e}");
                    self.failed(e.to_string());
                }
            }
            ControlAction::Play => self.transport(Command::Play, true),
            ControlAction::Pause => self.transport(Command::Pause, false),
            ControlAction::Stop => self.transport(Command::Stop, false),
            ControlAction::Toggle => {
                let playing = snapshot(&output)
                    .is_some_and(|(position, _)| position.state == TransportState::Playing);
                if playing {
                    self.transport(Command::Pause, false);
                } else {
                    self.transport(Command::Play, true);
                }
            }
            ControlAction::NextCue
            | ControlAction::PrevCue
            | ControlAction::NextMarker
            | ControlAction::PrevMarker
            | ControlAction::GotoCue(_)
            | ControlAction::StepFrames(_)
            | ControlAction::StepSeconds(_) => self.seek(&output, action),
            ControlAction::NextTimeline => self.timeline(&output, Pick::Step(1)),
            ControlAction::PrevTimeline => self.timeline(&output, Pick::Step(-1)),
            ControlAction::SelectTimeline(place) => {
                self.timeline(&output, Pick::Place(place as usize));
            }
            ControlAction::Panic => {
                self.transport(Command::Stop, false);
                match self.app.panic_from_open_project() {
                    Ok(report) if report.failed.is_empty() => {}
                    Ok(report) => self
                        .app
                        .events()
                        .emit(Event::PanicFailed(report.failed.join(", "))),
                    Err(err) => {
                        log::warn!("remote control: panic failed: {err}");
                        self.app.events().emit(Event::PanicFailed(err));
                    }
                }
            }
            ControlAction::ViewEdit => self.tell(WindowAction::ViewEdit),
            ControlAction::ViewLive => self.tell(WindowAction::ViewLive),
        }
    }

    /// The operator is at the window or at the controller: the window says what was not done.
    fn failed(&self, error: String) {
        self.app.events().emit(Event::TransportFailed(error));
    }

    fn tell(&self, action: WindowAction) {
        self.app.events().emit(Event::ControlAction(action));
    }

    /// Sends `command` to the running output. With none running, only play does something: the
    /// window opens the output, which it owns, and plays.
    fn transport(&self, command: Command, open: bool) {
        match self.app.send_transport(command) {
            Ok(()) => {}
            Err(OutputError::NotRunning) if open => self.tell(WindowAction::Play),
            Err(OutputError::NotRunning) => log::debug!("remote control: no output is open"),
            Err(err) => {
                log::warn!("remote control: {command:?} failed: {err}");
                self.failed(err.to_string());
            }
        }
    }

    fn seek(&self, output: &SharedOutput, action: ControlAction) {
        let Some((position, cues)) = snapshot(output) else {
            log::debug!("remote control: no output is open");
            return;
        };
        let timecode = self
            .app
            .session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_timecode();
        let Some(timecode) = timecode else {
            log::debug!("remote control: no project is open");
            return;
        };
        let fps = timecode.frame_rate.nominal_fps();
        let markers = self
            .app
            .session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_timeline_copy()
            .map(|timeline| timeline.markers)
            .unwrap_or_default();
        let target = marker_target(action, position.frame, &markers, timecode.start)
            .or_else(|| seek_target(action, position.frame, cues.cues(), timecode.start, fps));
        match target {
            Some(frame) => {
                if let Err(err) = self.app.send_transport(Command::Seek(frame)) {
                    log::warn!("remote control: seek failed: {err}");
                }
            }
            None => log::info!("remote control: {action:?} has nowhere to go"),
        }
    }

    /// Changes the active timeline as the window's own command does: not while the show plays, and
    /// the output is released because it was opened with the old timecode. The window is told with
    /// the event it already hears when a show ends and the next timeline takes over.
    fn timeline(&self, output: &SharedOutput, pick: Pick) {
        if is_playing(output) {
            log::info!("remote control: the timelines cannot change while the show plays");
            return;
        }
        let changed = {
            let session = self.app.session().clone();
            let mut session = session.lock().unwrap_or_else(PoisonError::into_inner);
            match pick {
                Pick::Step(delta) => session.step_timeline(delta),
                Pick::Place(place) => session.select_timeline_at(place),
            }
        };
        match changed {
            Ok(Some(state)) => {
                release(output);
                self.app
                    .events()
                    .emit(Event::TimelineAdvanced(Box::new(state)));
            }
            Ok(None) => log::info!("remote control: there is no such timeline"),
            Err(err) => log::warn!("remote control: the timeline could not be changed: {err}"),
        }
    }
}
