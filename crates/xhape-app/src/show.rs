//! Setlist preparation and operation. UI, MIDI and OSC share these entry points.
use crate::App;
use crate::transport::{self, SharedOutput};
use crate::watch::Changes;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, PoisonError};
use std::time::Duration;
use xhape_core::Clock;
use xhape_engine::{
    output::OutputError,
    show::{PreparedEntry, ShowCommand, ShowPlan, ShowTick},
};
use xhape_project::{ControlKind, Project, ProjectState, ShowEdit};

use crate::transport::OutputSinks;

pub(crate) fn prepare_plan(
    app: &App,
    project: &Project,
    id: &str,
) -> Result<Arc<ShowPlan>, OutputError> {
    let setlist = project
        .setlists
        .iter()
        .find(|s| s.id == id)
        .ok_or_else(|| OutputError::Stream("show.error.setlist".into()))?;
    let session = app.session();
    let mut entries: Vec<PreparedEntry> = Vec::new();
    for entry in setlist.entries.iter().filter(|e| !e.omitted) {
        let timeline = project
            .timeline(&entry.timeline_id)
            .ok_or_else(|| OutputError::Stream("show.error.timeline".into()))?;
        if let Some(known) = entries.iter().find(|e| e.timeline.id == timeline.id) {
            entries.push(PreparedEntry {
                entry: entry.clone(),
                timeline: timeline.clone(),
                tempo: Arc::clone(&known.tempo),
                clips: Arc::clone(&known.clips),
                end: known.end,
                cues: known.cues.clone(),
            });
            continue;
        }
        let cues = app.cue_list(project, timeline);
        for track in timeline.playing() {
            if let xhape_project::TrackKind::Operator { orders, .. } = &track.kind {
                for order in orders {
                    if order.generated.is_none()
                        || order
                            .interval(Clock::new(48_000, timeline.timecode.frame_rate))
                            .is_none()
                    {
                        return Err(OutputError::Stream(format!(
                            "operator order {} is not ready",
                            order.id
                        )));
                    }
                }
            }
        }
        let mut audible = timeline.clone();
        for (track, own) in audible.tracks.iter_mut().zip(&timeline.tracks) {
            track.solo = false;
            track.muted = !timeline.plays(own);
            if matches!(
                track.kind,
                xhape_project::TrackKind::Audio { .. }
                    | xhape_project::TrackKind::Operator { .. }
                    | xhape_project::TrackKind::Video { .. }
            ) {
                track.muted = false;
            }
        }
        let programme = app.programme(project, &audible, &cues);
        for track in timeline.tracks.iter().filter(|t| !timeline.plays(t)) {
            programme.set.levels().set_gain_db(&track.id, -60.0);
        }
        if !programme.warnings.is_empty() {
            return Err(OutputError::Stream(programme.warnings.join("\n")));
        }
        let clock = Clock::new(48_000, timeline.timecode.frame_rate);
        let control_end = timeline
            .controls
            .iter()
            .map(|c| match c.kind {
                ControlKind::Wait => c.at + 1,
                ControlKind::Loop { end, .. } => end,
            })
            .max()
            .unwrap_or(0);
        let end = cues.end_samples().max(clock.frames_to_samples(control_end));
        if end == 0 {
            return Err(OutputError::Stream(format!(
                "timeline {} has no duration",
                timeline.name
            )));
        }
        entries.push(PreparedEntry {
            entry: entry.clone(),
            timeline: timeline.clone(),
            tempo: Arc::new(xhape_project::TempoMap::of(timeline)),
            clips: Arc::new(programme.set),
            end,
            cues,
        });
    }
    if entries.is_empty() {
        return Err(OutputError::Stream("show.error.empty".into()));
    }
    let execution_lock = Arc::clone(
        &session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .execution_lock,
    );
    Ok(Arc::new(ShowPlan {
        overview: xhape_project::show::overview(project)
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| OutputError::Stream("show.error.setlist".into()))?,
        mix: Default::default(),
        execution_lock,
        setlist_id: id.into(),
        entries,
    }))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShowState {
    pub setlist_name: String,
    pub running_order: Vec<xhape_project::show::RunningEntry>,
    pub live: xhape_engine::cues::LiveState,
    pub start: u64,
    pub setlist_id: String,
    pub entry_id: String,
    pub timeline_id: String,
    pub name: String,
    pub notes: String,
    pub next: Option<String>,
    pub tick: ShowTick,
    pub position: xhape_engine::output::Position,
    pub frame_rate: xhape_project::FrameRate,
    pub cues: Vec<xhape_engine::cues::Cue>,
    pub marks: Vec<xhape_engine::cues::LiveMark>,
    pub duration_frames: Option<u64>,
    pub duration_text: Option<String>,
    /// A MIDI, OSC or DMX message could not be sent since the show was prepared. The show goes on.
    pub sends_failed: bool,
}

pub(crate) fn state(output: &SharedOutput) -> Option<ShowState> {
    let reader = transport::show_reader(output)?;
    let (plan, tick, mut position) = reader.show_snapshot()?;
    let entry = &plan.entries[tick.entry];
    let mut tick = tick;

    if position.device_lost {
        tick.status = xhape_engine::show::ShowStatus::Blocked;
        tick.go = xhape_engine::show::GoAction::None;
        position.state = xhape_engine::transport::TransportState::Stopped;
    }
    let name = |e: &PreparedEntry| {
        if e.entry.name.is_empty() {
            e.timeline.name.clone()
        } else {
            e.entry.name.clone()
        }
    };
    let clock = Clock::new(48_000, entry.timeline.timecode.frame_rate);
    let faults = reader.faults();
    Some(ShowState {
        sends_failed: faults.mtc_errors + faults.cue_errors > 0,
        setlist_name: plan.overview.name.clone(),
        running_order: plan.overview.progress(
            &entry.entry.id,
            tick.status == xhape_engine::show::ShowStatus::Completed,
        ),
        live: entry.cues.state_at(position.frame),
        start: entry.timeline.timecode.start,
        setlist_id: plan.setlist_id.clone(),
        entry_id: entry.entry.id.clone(),
        timeline_id: entry.timeline.id.clone(),
        name: name(entry),
        notes: entry.entry.notes.clone(),
        next: plan.entries.get(tick.entry + 1).map(name),
        tick,
        position,
        frame_rate: entry.timeline.timecode.frame_rate,
        cues: entry.cues.cues().to_vec(),
        marks: entry.cues.marks().to_vec(),
        duration_frames: entry.duration_samples().map(|n| clock.samples_to_frames(n)),
        duration_text: entry.duration_samples().map(|n| {
            let seconds = n / 48_000;
            format!(
                "{:02}:{:02}:{:02}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60
            )
        }),
    })
}

/// How often the show is looked at for a change.
const SHOW_EVERY: Duration = Duration::from_millis(100);

/// The setlists of `project`, as the show screens list them.
pub fn overview(project: &Project) -> Result<Vec<xhape_project::show::SetlistOverview>, String> {
    project.validate().map_err(show_edit_error)?;
    Ok(xhape_project::show::overview(project))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Action {
    Go,
    Devamp,
    CancelDevamp,
    Prepare { entry_id: String },
}

impl App {
    /// The state of the show; `None` while none is prepared.
    pub fn show_state(&self) -> Option<ShowState> {
        state(&self.output)
    }

    /// Sends the state of the show (`None` while none is prepared) to `sink` whenever it changes,
    /// until the watch with `id` is stopped.
    pub fn show_watch(
        &self,
        id: u32,
        sink: impl FnMut(Option<ShowState>) -> bool + Send + 'static,
    ) {
        let output = Arc::clone(&self.output);
        let mut changes = Changes::default();
        self.watches
            .start(id, SHOW_EVERY, move || changes.next(state(&output)), sink);
    }

    /// Stops the watch that sends on stream `id`.
    pub fn show_unwatch(&self, id: u32) {
        self.watches.stop(id);
    }

    /// Does what the operator asked of the show. The UI, MIDI and OSC all come here.
    pub fn show_action(&self, action: Action) -> Result<(), OutputError> {
        let command = match action {
            Action::Go => ShowCommand::Go,
            Action::Devamp => ShowCommand::Devamp,
            Action::CancelDevamp => ShowCommand::CancelDevamp,
            Action::Prepare { entry_id } => {
                let reader = transport::show_reader(&self.output).ok_or(OutputError::NotRunning)?;
                let (plan, _) = reader.show().ok_or(OutputError::NotRunning)?;
                let index = plan
                    .entries
                    .iter()
                    .position(|e| e.entry.id == entry_id)
                    .ok_or_else(|| OutputError::Stream("show.error.entry".into()))?;
                ShowCommand::Prepare(index)
            }
        };
        self.send_show(command)
    }

    /// Changes the setlists of the project.
    pub fn show_edit(&self, project: Project, op: ShowEdit) -> Result<ProjectState, String> {
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        session.ensure_editable().map_err(show_edit_error)?;
        project.validate().map_err(|e| e.to_string())?;
        session.sync(project).map_err(show_edit_error)?;
        session.show_edit(op).map_err(show_edit_error)
    }

    /// Adds a show control (a wait or a loop) at `frame` of a timeline.
    pub fn show_control_add(
        &self,
        project: Project,
        timeline_id: &str,
        frame: u64,
        kind: xhape_project::show::ShowControlKind,
        name: String,
    ) -> Result<xhape_project::CueEdited, String> {
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        session.ensure_editable().map_err(show_edit_error)?;
        session.sync(project).map_err(show_edit_error)?;
        session
            .add_show_control(timeline_id, frame, kind, name)
            .map_err(show_edit_error)
    }

    /// Prepares the setlist `setlist_id` to run, with no window listening: for the OSC API.
    pub fn show_prepare(&self, setlist_id: &str) -> Result<(), String> {
        let project = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .document()
            .ok_or("no project is open")?
            .project;
        if transport::is_playing(&self.output) {
            return Err("stop the show first".into());
        }
        self.output_start(
            project,
            false,
            false,
            Some(setlist_id.into()),
            OutputSinks::silent(),
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Makes `timeline_id` the active one and starts the output on it with no window listening, as
    /// the OSC API selects a timeline. The windows hear [`crate::Event::TimelineAdvanced`].
    pub fn show_prepare_timeline(&self, timeline_id: &str) -> Result<(), String> {
        let state = {
            let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
            session.ensure_editable().map_err(show_edit_error)?;
            session
                .select_timeline(timeline_id)
                .map_err(|e| e.to_string())?
        };
        self.output_start(
            state.project.clone(),
            false,
            false,
            None,
            OutputSinks::silent(),
        )
        .map_err(|e| e.to_string())?;
        self.events
            .emit(crate::Event::TimelineAdvanced(Box::new(state)));
        Ok(())
    }

    /// Moves the gain or the mute of a track of the running show (`mute`: `value` is 0 or 1).
    pub fn show_track_level(&self, id: &str, value: f32, mute: bool) -> Result<(), String> {
        track_level(&self.output, id, value, mute)
    }

    /// Sends a transport command to the running output, as the remote control does.
    pub fn send_transport(
        &self,
        command: xhape_engine::transport::Command,
    ) -> Result<(), OutputError> {
        self.voice.send_transport(&self.output, command)
    }

    fn send_show(&self, command: ShowCommand) -> Result<(), OutputError> {
        self.voice.send_show(&self.output, command)
    }
}

fn track_level(output: &SharedOutput, id: &str, value: f32, mute: bool) -> Result<(), String> {
    if !value.is_finite()
        || (!mute && !(-60.0..=6.0).contains(&value))
        || (mute && value != 0.0 && value != 1.0)
    {
        return Err("invalidTrackLevel".into());
    }
    let reader = transport::show_reader(output).ok_or("outputNotRunning")?;
    if let Some((plan, tick)) = reader.show() {
        let timeline = &plan.entries[tick.entry].timeline;
        let track = timeline
            .tracks
            .iter()
            .find(|t| t.id == id)
            .ok_or("unknownTrack")?;
        if !matches!(
            track.kind,
            xhape_project::TrackKind::Audio { .. }
                | xhape_project::TrackKind::Operator { .. }
                | xhape_project::TrackKind::Video { .. }
        ) {
            return Err("trackHasNoAudioLevel".into());
        }
        let mut levels = plan.mix.lock().unwrap_or_else(PoisonError::into_inner);
        let level = levels
            .entry(id.into())
            .or_insert((track.gain_db.unwrap_or(0.0), !timeline.plays(track)));
        if mute {
            level.1 = value != 0.0;
        } else {
            level.0 = value;
        }
        for entry in &plan.entries {
            entry
                .clips
                .levels()
                .set_gain_db(id, if level.1 { -60.0 } else { level.0 });
        }
        Ok(())
    } else {
        Err("prepareSetlistFirst".into())
    }
}

fn show_edit_error(error: xhape_project::ProjectError) -> String {
    match error {
        xhape_project::ProjectError::Invalid(code) if code.starts_with("show.error.") => code,
        other => other.to_string(),
    }
}
