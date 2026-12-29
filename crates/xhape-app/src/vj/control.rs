//! Running the mappings of a VJ show: what a MIDI controller or an OSC message does to the grid.
//!
//! The decoding, the mappings, the scaling and the plan of each command are pure and live in
//! `xhape_project::vj_mapping` (tested without hardware); what is here carries them out on the
//! `xhape-control` thread, through the same backend paths as the window: an edit of the project
//! goes through the session as `vj_edit` does, a launch or a stop through [`crate::vj_commands`].
//!
//! **Undo.** A discrete edit (an effect's bypass, a learned mapping) is sent to the window at once
//! as the whole project, one entry of the undo history. A value moved by a controller (a fader, a
//! knob) is applied in place, as a fader drag is, and only the edits themselves go to the window, the
//! last of each target, at most [`EMIT_EVERY`] apart; once the control has been still for
//! [`COMMIT_AFTER`] the window is told to close the gesture. So a sweep of a knob is one undo step,
//! not hundreds, and the output follows the hand at once. The live state (a bypass, a deck, the
//! tempo) goes the same way and is no step at all.
//!
//! **Crossing edits.** The window sends its whole project with an edit of its own, which may be from
//! before a move it was not shown yet. [`Moves`] keeps the moves until the window says it has them,
//! and [`Moves::replay`] makes them again over what it sends.
//!
//! **Locks.** The session is locked only to read the mappings, plan and apply the edit, which is
//! all CPU; the window is told and the grid played with no lock held. Nothing here logs from the
//! MIDI callback or the socket threads: they only decode and send, and this thread reports.

use std::collections::HashSet;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use super::{BeatOp, beat, play};
use crate::control::SharedLearn;
use crate::{App, Event};
use xhape_engine::artnet::{self, DmxFrame, DmxLearn, DmxState};
use xhape_engine::control::{KeyMsg, MidiMsg, OscMessage};
use xhape_project::vj_feedback::{self, Lights as PadLights, Pad};
use xhape_project::vj_mapping::{
    Command, Heard, Plan, PlayAction, Source, Target, coalesce, osc_command, osc_level, plan, react,
};
use xhape_project::{ProjectError, ProjectState, Session, VjOp};

/// The least time between two states sent while a control moves.
const EMIT_EVERY: Duration = Duration::from_millis(33);

/// How long a control must be still for its gesture to be closed.
const COMMIT_AFTER: Duration = Duration::from_millis(500);

/// How many taps the tempo is read from.
const TAPS: usize = 16;

/// What the window hears with [`Event::VjControl`], about the document with this id.
#[derive(Debug, Clone)]
pub struct Controlled {
    pub document: String,
    pub change: Change,
}

#[derive(Debug, Clone)]
pub enum Change {
    /// The edits that bring the window's project to the backend's; the window answers with
    /// [`App::vj_moves_seen`] of `upto`.
    Moves { ops: Vec<VjOp>, upto: u64 },
    /// The controls are still: the moves since the last rest are one step of the undo history.
    Rest,
    /// A discrete edit, a step of its own: the project after it.
    Edit(Box<ProjectState>),
}

/// The moves the window has not taken yet, the last of each target.
#[derive(Debug, Default)]
pub struct Moves {
    document: String,
    unseen: Vec<(u64, Target, VjOp)>,
    /// The number of the last move, and of the last one sent to the window.
    last: u64,
    sent: u64,
}

impl Moves {
    fn push(&mut self, document: &str, target: &Target, op: VjOp) {
        if self.document != document {
            self.document = document.to_owned();
            self.unseen.clear();
        }
        self.last += 1;
        self.unseen.retain(|(_, moved, _)| moved != target);
        self.unseen.push((self.last, target.clone(), op));
    }

    /// The moves not sent yet.
    fn send(&mut self) -> Option<Controlled> {
        let sent = std::mem::replace(&mut self.sent, self.last);
        let ops: Vec<VjOp> = self
            .unseen
            .iter()
            .filter(|(number, ..)| *number > sent)
            .map(|(.., op)| op.clone())
            .collect();
        (!ops.is_empty()).then(|| Controlled {
            document: self.document.clone(),
            change: Change::Moves {
                ops,
                upto: self.last,
            },
        })
    }

    /// Makes the moves the window has not taken again, over a project it has just sent.
    pub(crate) fn replay(&self, session: &mut Session) {
        if session.recovery_revision().0 != self.document {
            return;
        }
        for (.., op) in &self.unseen {
            // Refused when the window took away what it moved.
            if let Err(err) = session.preview_vj(op.clone()) {
                log::debug!("vj control: a move was not kept: {err}");
            }
        }
    }
}

/// Makes `op`, a preview or live state, in the project and keeps it for the window.
/// [`send_moves`] tells the window.
pub(crate) fn make_move(app: &App, target: &Target, op: VjOp) -> Result<(), ProjectError> {
    let mut session = app.session().lock().unwrap_or_else(PoisonError::into_inner);
    session.preview_vj(op.clone())?;
    // A relative or a tapped tempo is told as the tempo it came to, so it can be made twice.
    let (target, op) = match op {
        VjOp::NudgeBpm { .. } | VjOp::ScaleBpm { .. } | VjOp::TapBpm { .. } => (
            &Target::Bpm,
            VjOp::SetBpm {
                bpm: session.tempo_bpm(),
            },
        ),
        op => (target, op),
    };
    app.vj_moves
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(session.recovery_revision().0, target, op);
    Ok(())
}

/// Tells the window the moves it was not told yet.
pub(crate) fn send_moves(app: &App) {
    let moves = app
        .vj_moves
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .send();
    if let Some(moves) = moves {
        app.events().emit(Event::VjControl(Box::new(moves)));
    }
}

fn document(app: &App) -> String {
    let session = app.session().lock().unwrap_or_else(PoisonError::into_inner);
    session.recovery_revision().0.to_owned()
}

/// What a gesture has to do at an instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Send the moves, the gesture goes on.
    Send,
    /// Close the gesture.
    Commit,
    /// Nothing yet; look again after this long.
    Wait(Duration),
    /// Nothing to do until a value moves.
    Idle,
}

/// When the states of a moving control are sent: throttled while it moves, closed when it rests.
#[derive(Debug, Default)]
struct Gesture {
    /// A value moved since the last state was sent.
    dirty: bool,
    /// States were sent that no commit closed.
    open: bool,
    last_sent: Option<Instant>,
    last_moved: Option<Instant>,
}

impl Gesture {
    fn moved(&mut self, now: Instant) {
        self.dirty = true;
        self.open = true;
        self.last_moved = Some(now);
    }

    /// What to do at `now`; the caller does it and then calls [`Self::sent`] or [`Self::closed`].
    fn step(&self, now: Instant) -> Step {
        let since =
            |at: Option<Instant>| at.map_or(Duration::MAX, |at| now.saturating_duration_since(at));
        if self.dirty {
            let wait = EMIT_EVERY.saturating_sub(since(self.last_sent));
            return if wait.is_zero() {
                Step::Send
            } else {
                Step::Wait(wait)
            };
        }
        if self.open {
            let wait = COMMIT_AFTER.saturating_sub(since(self.last_moved));
            return if wait.is_zero() {
                Step::Commit
            } else {
                Step::Wait(wait)
            };
        }
        Step::Idle
    }

    fn sent(&mut self, now: Instant) {
        self.dirty = false;
        self.last_sent = Some(now);
    }

    fn closed(&mut self) {
        self.dirty = false;
        self.open = false;
    }
}

/// What the `xhape-control` thread keeps to run the mappings: the messages it takes and the
/// commands it runs.
pub struct VjRunner {
    app: Arc<App>,
    learn: SharedLearn,
    /// The name of the MIDI port the controller is on.
    port: String,
    /// The mappings whose button is down.
    held: HashSet<String>,
    /// When each tap of the tempo was made, in milliseconds since this started.
    taps: Vec<f64>,
    started: Instant,
    gesture: Gesture,
    /// The last frame of each Art-Net universe, to tell what changed.
    dmx: DmxState,
    /// What the channels did since a DMX learn began.
    dmx_learn: DmxLearn,
}

impl VjRunner {
    pub fn new(app: Arc<App>, learn: SharedLearn) -> Self {
        Self {
            app,
            learn,
            port: String::new(),
            held: HashSet::new(),
            taps: Vec::new(),
            started: Instant::now(),
            gesture: Gesture::default(),
            dmx: DmxState::default(),
            dmx_learn: DmxLearn::default(),
        }
    }

    /// The controller was opened, with this name.
    pub fn set_port(&mut self, port: String) {
        self.port = port;
    }

    /// How long the thread may wait for the next message before it has to look at the gesture
    /// or decide a DMX learn.
    pub fn wait(&self) -> Option<Duration> {
        let now = Instant::now();
        let gesture = match self.gesture.step(now) {
            Step::Send | Step::Commit => Some(Duration::ZERO),
            Step::Wait(wait) => Some(wait),
            Step::Idle => None,
        };
        match (gesture, self.dmx_learn.due_in(now)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// The inputs were closed: what is still open is closed, so the window keeps what was done.
    pub fn finish(&mut self) {
        if self.gesture.open {
            self.rest();
        }
    }

    /// Sends or closes the gesture if its time has come.
    pub fn tick(&mut self) {
        let now = Instant::now();
        if let Some((universe, channel, fine)) = self.dmx_learn.take(now) {
            self.learn_source(Source::Artnet {
                universe,
                channel,
                fine,
            });
        }
        match self.gesture.step(now) {
            Step::Send => {
                send_moves(&self.app);
                self.gesture.sent(now);
            }
            Step::Commit => self.rest(),
            Step::Wait(_) | Step::Idle => {}
        }
    }

    /// Closes the gesture, with what was not sent of it.
    fn rest(&mut self) {
        send_moves(&self.app);
        self.app
            .events()
            .emit(Event::VjControl(Box::new(Controlled {
                document: document(&self.app),
                change: Change::Rest,
            })));
        self.gesture.closed();
    }

    /// Whether the open project is a VJ show, the only one that has mappings.
    fn is_vj(&self) -> bool {
        self.app
            .session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_vj()
    }

    /// Takes a MIDI message for the VJ show: to learn, or to run the mappings it is the source of.
    /// `true` when it was taken, so the cue bindings do not also run it.
    pub fn midi(&mut self, message: &MidiMsg, commands: &mut Vec<(Target, Command)>) -> bool {
        let Some(heard) = message.heard(&self.port) else {
            return false;
        };
        self.hear(heard, commands)
    }

    /// Takes an OSC message for the VJ show: to learn, to run the mappings of its address, or the
    /// fixed addresses. `true` when it was taken.
    pub fn osc(&mut self, message: &OscMessage, commands: &mut Vec<(Target, Command)>) -> bool {
        // The cue addresses and the versioned API are not for mapping.
        if message.address.starts_with("/xhape/") {
            return false;
        }
        let level = osc_level(&message.args);
        let heard = Heard {
            source: Source::Osc {
                address: message.address.clone(),
            },
            level: level.unwrap_or(1.0).clamp(0.0, 1.0),
            // A message with no value is a press; a value of 0 is a release.
            down: level.is_none_or(|level| level > 0.0),
        };
        if self.learn_from(&heard) {
            return true;
        }
        if self.resolve(&heard, commands) {
            return true;
        }
        let session = self
            .app
            .session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let fixed = session
            .vj_project()
            .and_then(|project| osc_command(&project.vj, &message.address, &message.args));
        let taken = fixed.is_some();
        commands.extend(fixed);
        taken
    }

    /// Takes the values of an Art-Net universe: to learn the channel that moved, or to run the
    /// mappings of the channels that changed. Only a change is news (see [`artnet`]).
    pub fn dmx(&mut self, frame: &DmxFrame, commands: &mut Vec<(Target, Command)>) {
        let changes = self.dmx.update(frame);
        if changes.is_empty() {
            return;
        }
        let waiting = self
            .learn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some();
        if waiting {
            self.dmx_learn
                .observe(frame.universe, &changes, Instant::now());
            return;
        }
        if !self.dmx_learn.is_idle() {
            self.dmx_learn.reset();
        }
        let sources: Vec<Source> = {
            let session = self
                .app
                .session()
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            session.vj_project().map_or_else(Vec::new, |project| {
                project
                    .vj
                    .mappings
                    .iter()
                    .map(|m| m.source.clone())
                    .collect()
            })
        };
        for heard in artnet::heard(&self.dmx, frame.universe, &changes, &sources) {
            self.resolve(&heard, commands);
        }
    }

    /// Takes a key of the keyboard: to learn, or to run the mappings of it.
    pub fn key(&mut self, message: &KeyMsg, commands: &mut Vec<(Target, Command)>) {
        self.hear(message.heard(), commands);
    }

    /// Learns `heard` if the window is waiting for a control; else runs its mappings.
    fn hear(&mut self, heard: Heard, commands: &mut Vec<(Target, Command)>) -> bool {
        self.learn_from(&heard) || self.resolve(&heard, commands)
    }

    /// Adds the commands of the mappings `heard` is the source of; `true` when there are any
    /// mappings of it, even when a release asks nothing.
    fn resolve(&mut self, heard: &Heard, commands: &mut Vec<(Target, Command)>) -> bool {
        let session = self
            .app
            .session()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(project) = session.vj_project() else {
            return false;
        };
        commands.extend(react(&project.vj, heard, &mut self.held));
        project
            .vj
            .mappings
            .iter()
            .any(|m| m.source.matches(&heard.source))
    }

    /// Makes `heard` the source of the target the window waits to map, if there is one. A note
    /// that is let go does not count: the press came first.
    fn learn_from(&mut self, heard: &Heard) -> bool {
        let released_button = matches!(
            heard.source,
            Source::Midi {
                kind: xhape_project::vj_mapping::MidiKind::Note,
                ..
            } | Source::Key { .. }
        ) && !heard.down;
        if released_button || !self.is_vj() {
            return false;
        }
        self.learn_source(heard.source.clone())
    }

    /// Makes `source` the source of the target the window waits to map. A key the app uses
    /// itself is refused (the window is told and the wait goes on); `true` when it was taken.
    fn learn_source(&mut self, source: Source) -> bool {
        if !self.is_vj() {
            return false;
        }
        if source.is_app_shortcut()
            && self
                .learn
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some()
        {
            log::info!("vj control: {source:?} is used by the app, not learned");
            self.app.events().emit(Event::VjLearnRefused(source));
            return true;
        }
        let Some(target) = self
            .learn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return false;
        };
        let op = VjOp::AddMapping {
            source: source.clone(),
            target,
        };
        match self.edit(op) {
            Ok(()) => {
                log::info!("vj control: learned {source:?}");
                self.app.events().emit(Event::VjLearned(source));
            }
            Err(err) => {
                log::warn!("vj control: the control was not learned: {err}");
                self.app
                    .events()
                    .emit(Event::VjLearnFailed(err.to_string()));
            }
        }
        true
    }

    /// Runs the commands of one batch of messages, the last value of each target of a burst only.
    pub fn run(&mut self, commands: Vec<(Target, Command)>) {
        for (target, command) in coalesce(commands) {
            let planned = {
                let session = self
                    .app
                    .session()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                session
                    .vj_project()
                    .and_then(|project| plan(&project.vj, &target, command))
            };
            let Some(planned) = planned else {
                log::debug!("vj control: {command:?} asks nothing of {target:?}");
                continue;
            };
            let result = match planned {
                Plan::Edit(op) if op.is_preview() || op.is_live() => self.move_value(&target, op),
                Plan::Edit(op) => self.edit(op),
                Plan::Play(action) => self.play(action),
                Plan::Tap => self.tap(),
            };
            if let Err(err) = result {
                log::debug!("vj control: {target:?} {command:?} failed: {err}");
            }
        }
    }

    /// Moves a value, or the live state, in place; the window is told when the gesture says.
    fn move_value(&mut self, target: &Target, op: VjOp) -> Result<(), ProjectError> {
        make_move(&self.app, target, op)?;
        // A level, a side, a bypass or a solo changes how loud the playing clips are.
        crate::modulation::wake();
        self.app.vj_refresh_sound();
        self.gesture.moved(Instant::now());
        Ok(())
    }

    /// Applies a discrete edit of the project as the window's own would be, and tells the window. It
    /// is a step of its own, after the gesture that was open.
    fn edit(&mut self, op: VjOp) -> Result<(), ProjectError> {
        if self.gesture.open {
            self.rest();
        }
        let (document, state) = {
            let mut session = self
                .app
                .session()
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let state = session.edit_vj(op)?;
            (session.recovery_revision().0.to_owned(), state)
        };
        crate::modulation::wake();
        self.app.vj_refresh_sound();
        self.app
            .events()
            .emit(Event::VjControl(Box::new(Controlled {
                document,
                change: Change::Edit(Box::new(state)),
            })));
        Ok(())
    }

    fn tap(&mut self) -> Result<(), ProjectError> {
        self.taps
            .push(self.started.elapsed().as_secs_f64() * 1000.0);
        if self.taps.len() > TAPS {
            self.taps.remove(0);
        }
        let taps = self.taps.clone();
        self.move_value(&Target::Bpm, VjOp::TapBpm { taps })
    }

    /// Takes the tempo of taps that were timed where they were made.
    pub fn taps(&mut self, taps: Vec<f64>) {
        if let Err(err) = self.move_value(&Target::Bpm, VjOp::TapBpm { taps }) {
            log::debug!("vj control: the taps gave no tempo: {err}");
        }
    }

    fn play(&self, action: PlayAction) -> Result<(), ProjectError> {
        let app = &*self.app;
        let missing = |what: &str| ProjectError::Invalid(format!("no {what}"));
        match action {
            PlayAction::Launch(clip) => play(app, |play, vj, now| {
                play.request_clip(vj, &clip, now)
                    .then_some(())
                    .ok_or_else(|| missing("clip"))
            }),
            PlayAction::Release(clip) => play(app, |play, vj, now| {
                play.release(vj, &clip, now)
                    .then_some(())
                    .ok_or_else(|| missing("clip"))
            }),
            PlayAction::LaunchColumn(column) => play(app, |play, vj, now| {
                play.request_column(vj, &column, None, now)
                    .then_some(())
                    .ok_or_else(|| missing("column"))
            }),
            PlayAction::Stop(layer) => play(app, |play, vj, now| {
                play.stop(vj, layer.as_deref(), now);
                Ok(())
            }),
            PlayAction::Crossfader(position) => play(app, |play, _, _| {
                play.set_crossfader(position);
                Ok(())
            }),
            PlayAction::CompositionMaster(value) => play(app, |play, _, _| {
                play.set_master(value);
                Ok(())
            }),
            PlayAction::Blackout(on) => play(app, |play, _, _| {
                play.set_blackout(on);
                Ok(())
            }),
            PlayAction::BeatPause(on) => {
                let on = on.unwrap_or_else(|| {
                    !app.grid()
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .paused()
                });
                beat(app, BeatOp::Pause { on })
            }
            PlayAction::Resync => beat(app, BeatOp::Resync),
            PlayAction::Nudge(direction) => beat(app, BeatOp::Nudge { direction }),
        }
        .map(|_| ())
    }
}

impl App {
    /// The pads of the VJ mappings with what they show now, and the colours of the grid. The
    /// playing clips are read first and the session is only tried, so the window never waits for
    /// the lights. Empty with no VJ project open, which puts every pad out.
    pub(crate) fn vj_pads(&self) -> (Vec<Pad>, Option<PadLights>) {
        let (playing, paused, blackout) = {
            let grid = self.grid().lock().unwrap_or_else(PoisonError::into_inner);
            let clips: HashSet<String> = grid
                .play
                .playing()
                .values()
                .filter_map(|launched| launched.clip.clone())
                .collect();
            (clips, grid.paused(), grid.play.blackout())
        };
        let Ok(session) = self.session().try_lock() else {
            return (Vec::new(), None);
        };
        session.vj_project().map_or((Vec::new(), None), |project| {
            (
                vj_feedback::pads(&project.vj, &|id| playing.contains(id), paused, blackout),
                project.vj.lights,
            )
        })
    }

    /// The window has made the moves up to number `upto`, so what it sends from now on holds them.
    pub fn vj_moves_seen(&self, upto: u64) {
        self.vj_moves
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .unseen
            .retain(|(number, ..)| *number > upto);
    }

    /// Waits for the next control the user touches, or the next OSC message, and makes it the
    /// source of `target`; `None` stops waiting. The window asks while it is in map mode.
    pub fn vj_learn_set(&self, target: Option<Target>) {
        *self
            .vj_learn()
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = target;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{drop_video, project, vj_app};
    use std::sync::Mutex;
    use xhape_engine::control::WireKind;

    fn at(ms: u64) -> Instant {
        // One fixed origin: instants are only compared with each other.
        static ORIGIN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        *ORIGIN.get_or_init(Instant::now) + Duration::from_millis(ms)
    }

    #[test]
    fn moves_should_be_sent_once_and_kept_until_the_window_has_them() {
        let mut moves = Moves::default();
        let bpm = |bpm| VjOp::SetBpm { bpm };
        moves.push("doc", &Target::Bpm, bpm(100.0));
        moves.push("doc", &Target::Bpm, bpm(110.0));
        let Some(Controlled {
            change: Change::Moves { ops, upto },
            ..
        }) = moves.send()
        else {
            panic!("the moves");
        };
        assert_eq!(ops, [bpm(110.0)], "only the last of a target");
        assert!(moves.send().is_none());
        assert_eq!(moves.unseen.len(), 1);
        moves.push("doc", &Target::Bpm, bpm(120.0));
        moves.unseen.retain(|(number, ..)| *number > upto);
        assert_eq!(moves.unseen.len(), 1, "the one made since stays");
        moves.push("other", &Target::Crossfader, bpm(90.0));
        assert_eq!(moves.unseen.len(), 1, "another document starts afresh");
    }

    #[test]
    fn a_project_from_before_a_move_should_not_take_it_back() {
        let dir = tempfile::TempDir::new().unwrap();
        let app = App::new(crate::Paths {
            data: dir.path().into(),
            logs: dir.path().into(),
            cache: dir.path().into(),
        });
        let before = app
            .project_new(
                "Show".into(),
                xhape_project::FrameRate::Fps25,
                Some(xhape_project::ProjectMode::Vj),
            )
            .unwrap()
            .project;
        let layer = before.vj.layers[0].id.clone();
        let target = Target::LayerMaster {
            layer: layer.clone(),
        };
        let master = |value| VjOp::LayerMaster {
            layer: layer.clone(),
            value,
        };
        make_move(&app, &target, master(0.5)).unwrap();
        make_move(&app, &Target::Bpm, VjOp::NudgeBpm { by: 1.0 }).unwrap();
        let bpm = before.timelines[0].tempo.bpm + 1.0;
        // The window edits its older copy twice before it hears of the moves.
        for on in [true, false] {
            let bypass = VjOp::LayerBypass {
                layer: layer.clone(),
                on,
            };
            let edited = app.vj_edit(Some(before.clone()), bypass).unwrap().project;
            assert_eq!(edited.vj.layers[0].master, 0.5);
            assert_eq!(edited.timelines[0].tempo.bpm, bpm, "moved once, not twice");
        }
        app.vj_moves_seen(u64::MAX);
        let edited = app.vj_edit(Some(before), master(0.8)).unwrap().project;
        assert_eq!(
            edited.vj.layers[0].master, 0.8,
            "the window's own move wins"
        );
        assert_eq!(edited.timelines[0].tempo.bpm, bpm - 1.0);
    }

    #[test]
    fn a_resting_gesture_should_do_nothing() {
        assert_eq!(Gesture::default().step(at(0)), Step::Idle);
    }

    #[test]
    fn a_moving_control_should_send_at_once_then_at_most_every_33_ms() {
        let mut gesture = Gesture::default();
        gesture.moved(at(0));
        assert_eq!(gesture.step(at(0)), Step::Send);
        gesture.sent(at(0));
        gesture.moved(at(10));
        assert_eq!(gesture.step(at(10)), Step::Wait(Duration::from_millis(23)));
        assert_eq!(gesture.step(at(40)), Step::Send);
    }

    #[test]
    fn a_control_at_rest_should_close_its_gesture_once() {
        let mut gesture = Gesture::default();
        gesture.moved(at(0));
        gesture.sent(at(0));
        assert_eq!(
            gesture.step(at(100)),
            Step::Wait(Duration::from_millis(400))
        );
        assert_eq!(gesture.step(at(500)), Step::Commit);
        gesture.closed();
        assert_eq!(gesture.step(at(900)), Step::Idle);
    }

    #[test]
    fn a_value_that_moves_again_should_keep_the_gesture_open() {
        let mut gesture = Gesture::default();
        gesture.moved(at(0));
        gesture.sent(at(0));
        gesture.moved(at(400));
        gesture.sent(at(400));
        assert_eq!(
            gesture.step(at(600)),
            Step::Wait(Duration::from_millis(300)),
            "the 500 ms count from the last move"
        );
    }

    /// A runner with the events it told the window.
    fn runner(app: &Arc<App>) -> (VjRunner, Arc<Mutex<Vec<Event>>>) {
        let told = Arc::new(Mutex::new(Vec::new()));
        let events = Arc::clone(&told);
        app.events()
            .subscribe(move |event| events.lock().unwrap().push(event.clone()));
        let mut runner = VjRunner::new(Arc::clone(app), Arc::clone(app.vj_learn()));
        runner.set_port("Controller".into());
        (runner, told)
    }

    fn cc(value: u16) -> MidiMsg {
        MidiMsg {
            kind: WireKind::Cc,
            channel: 1,
            number: 7,
            value,
        }
    }

    fn learn(runner: &mut VjRunner, app: &App, target: Target, value: u16) {
        app.vj_learn_set(Some(target));
        assert!(runner.midi(&cc(value), &mut Vec::new()));
    }

    #[test]
    fn a_learned_fader_should_move_its_target_and_close_as_one_gesture() {
        let (_dir, app) = vj_app();
        let (mut runner, told) = runner(&app);
        let layer = project(&app).vj.layers[0].id.clone();
        learn(&mut runner, &app, Target::LayerMaster { layer }, 0);
        assert_eq!(project(&app).vj.mappings.len(), 1);
        told.lock().unwrap().clear();

        for value in [30, 60, 127, 0] {
            let mut commands = Vec::new();
            assert!(runner.midi(&cc(value), &mut commands));
            runner.run(commands);
        }
        assert_eq!(project(&app).vj.layers[0].master, 0.0);
        runner.finish();
        let told = told.lock().unwrap();
        let changes: Vec<_> = told
            .iter()
            .filter_map(|event| match event {
                Event::VjControl(controlled) => Some(&controlled.change),
                _ => None,
            })
            .collect();
        assert!(
            matches!(changes[..], [Change::Moves { ops, .. }, Change::Rest] if ops.len() == 1),
            "{changes:?}"
        );
    }

    #[test]
    fn a_control_nothing_is_mapped_to_should_be_left_for_the_cues() {
        let (_dir, app) = vj_app();
        let (mut runner, _) = runner(&app);
        let mut commands = Vec::new();
        assert!(!runner.midi(&cc(64), &mut commands));
        assert!(commands.is_empty());
    }

    #[test]
    fn a_shortcut_of_the_app_should_not_be_learned_and_the_wait_should_go_on() {
        let (_dir, app) = vj_app();
        let (mut runner, told) = runner(&app);
        app.vj_learn_set(Some(Target::StopAll));
        let key = |code: &str, ctrl| KeyMsg {
            code: code.into(),
            ctrl,
            alt: false,
            shift: false,
            meta: false,
            down: true,
        };
        runner.key(&key("KeyZ", true), &mut Vec::new());
        assert!(project(&app).vj.mappings.is_empty());
        assert!(matches!(
            told.lock().unwrap()[..],
            [Event::VjLearnRefused(_)]
        ));
        runner.key(&key("KeyQ", false), &mut Vec::new());
        assert_eq!(project(&app).vj.mappings.len(), 1, "the next key is taken");
    }

    #[test]
    fn a_control_touched_while_editing_is_locked_should_say_why_it_was_not_learned() {
        let (_dir, app) = vj_app();
        let (mut runner, told) = runner(&app);
        app.vj_lock_set(true);
        learn(&mut runner, &app, Target::StopAll, 127);
        assert!(project(&app).vj.mappings.is_empty());
        assert!(matches!(
            &told.lock().unwrap()[..],
            [Event::VjLearnFailed(why)] if why.contains("gridLocked")
        ));
    }

    #[test]
    fn a_mapped_button_should_launch_and_stop_a_clip() {
        let (_dir, app) = vj_app();
        let clip = drop_video(&app, "gray25.mp4");
        let (mut runner, _) = runner(&app);
        learn(
            &mut runner,
            &app,
            Target::ClipLaunch { clip: clip.clone() },
            127,
        );
        let mut commands = Vec::new();
        runner.midi(&cc(0), &mut commands);
        runner.midi(&cc(127), &mut commands);
        runner.run(commands);
        let playing = || {
            let grid = app.grid().lock().unwrap();
            let clips = grid.play.playing().values();
            clips.filter_map(|p| p.clip.clone()).collect::<Vec<_>>()
        };
        assert_eq!(playing(), [clip]);
        runner.run(vec![(Target::StopAll, Command::Press)]);
        assert!(playing().is_empty());
    }

    #[test]
    fn an_osc_message_should_reach_a_layer_by_its_place_and_leave_the_api_alone() {
        let (_dir, app) = vj_app();
        let (mut runner, _) = runner(&app);
        let message = |address: &str| OscMessage {
            address: address.into(),
            args: vec![xhape_project::OscArg::Float(0.25)],
        };
        let mut commands = Vec::new();
        assert!(runner.osc(&message("/composition/layers/1/master"), &mut commands));
        runner.run(commands);
        assert_eq!(project(&app).vj.layers[0].master, 0.25);
        assert!(!runner.osc(&message("/xhape/v1/go"), &mut Vec::new()));
    }
}
