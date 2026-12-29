//! The project being edited and the operations that change it: creating, opening, saving,
//! the timelines, the items, the marks, the cues and the VJ grid. Each method takes the project the
//! window shows, makes it the document first, and answers with the project after the edit.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use xhape_core::{Clock, ENGINE_RATE, Timecode};
use xhape_project::{
    AudioAsset, BeatSegment, ClipOp, CueEdited, CueOp, Document, Extent, FrameRate, ItemOp,
    ItemsOp, Lengths, MarksOp, Project, ProjectError, ProjectMode, ProjectState, Result, Session,
    TempoMap, VideoAsset, marker_step,
};

use xhape_project::media::reach;
use xhape_project::vj_mapfile::{Controller, MapFile};

use crate::video::files::VideoProbe;
use crate::{App, Event, transport, vj_media_tempos};

pub type SharedSession = Arc<Mutex<Session>>;

/// Identifies an open document and the revision the operator agreed to leave.
pub type ProjectRevision = (String, u64);

/// What importing a mappings file answers: the project with them and how many were taken.
#[derive(Serialize)]
pub struct MappingsImported {
    #[serde(flatten)]
    pub state: ProjectState,
    pub imported: usize,
    pub skipped: usize,
    pub kept: usize,
}

/// Where mappings are read from.
#[derive(Debug, Clone, PartialEq)]
pub enum MapSource {
    /// A `.xhapemap` file, by its path.
    File(String),
    /// The preset of a controller Xhape knows.
    Controller(Controller),
}

impl MapSource {
    fn read(&self) -> Result<MapFile> {
        Ok(match self {
            Self::File(path) => xhape_project::vj_mapfile::parse(
                &xhape_project::limits::read_text(Path::new(path))?,
            )?,
            Self::Controller(controller) => controller.map_file(),
        })
    }
}

impl App {
    /// Runs `op` on the session, locked, and logs why it failed.
    pub(crate) fn run<T>(&self, op: impl FnOnce(&mut Session) -> Result<T>) -> Result<T> {
        let result = op(&mut self.session.lock().unwrap_or_else(PoisonError::into_inner));
        if let Err(err) = &result {
            log::warn!("project command failed: {err}");
        }
        result
    }

    /// The document being edited, or `None` before one was started. A window that was reloaded
    /// asks for it, because the project lives here as much as in the window.
    pub fn project_document(&self) -> Result<Option<Document>> {
        self.run(|s| Ok(s.document()))
    }

    /// Keeps the latest state of the project being edited, for `project_document` to give back.
    /// Answers with the active timeline, which an undo in the window can have changed.
    pub fn project_sync(&self, project: Project) -> Result<String> {
        self.run(move |s| {
            let active = s.sync(project)?;
            self.vj_moves
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .replay(s);
            Ok(active)
        })
    }

    /// Whether the project can be replaced: a locked show cannot.
    pub fn project_ensure_editable(&self) -> Result<()> {
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ensure_editable()
    }

    pub(crate) fn replace_project<T>(
        &self,
        expected: Option<&ProjectRevision>,
        replace: impl FnOnce(&mut Session) -> Result<T>,
    ) -> Result<T> {
        // Recording starts by locking this slot before inspecting the session.
        let recording = self
            .recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if recording.is_some() {
            return Err(ProjectError::Invalid("project.recordingActive".into()));
        }
        let result = self.recovery_transition(|session| {
            if let Some((id, revision)) = expected
                && session.recovery_revision() != (id.as_str(), *revision)
            {
                return Err(ProjectError::Invalid("project.transitionChanged".into()));
            }
            replace(session)
        })?;
        transport::release(&self.output);
        self.audio.clear();
        self.grid
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .reset_project();
        self.vj_learn_set(None);
        self.modulation.reset_project();
        self.video_output.reset_project();
        crate::vj::live_sound::keep(&[]);
        Ok(result)
    }

    /// Closes the session and releases its runtime. The caller holds the voice transition.
    pub(crate) fn close_project_session(&self, expected: Option<&ProjectRevision>) -> Result<()> {
        self.replace_project(expected, |session| {
            session.ensure_editable()?;
            session.clear();
            Ok(())
        })
    }

    /// Stops the output and replaces the project with a new one. Fails while voice work is unsaved.
    pub fn project_new(
        &self,
        name: String,
        frame_rate: FrameRate,
        mode: Option<ProjectMode>,
    ) -> Result<ProjectState> {
        self.project_new_at(name, frame_rate, mode, None)
    }

    pub fn project_new_at(
        &self,
        name: String,
        frame_rate: FrameRate,
        mode: Option<ProjectMode>,
        expected: Option<&ProjectRevision>,
    ) -> Result<ProjectState> {
        self.project_ensure_editable()?;
        let _voice = self.voice_transition()?;
        let mode = mode.unwrap_or_default();
        log::info!("new {mode:?} project {name:?}");
        self.replace_project(expected, move |s| {
            s.ensure_editable()?;
            let project = s.new_project_of(&name, frame_rate, mode);
            Ok(ProjectState {
                project,
                active: s.active(),
            })
        })
    }

    /// Stops the output and replaces the project with the one in `path`. Fails while voice work is
    /// unsaved. The videos embedded in the project are unpacked in the background.
    pub fn project_open(&self, path: PathBuf) -> Result<ProjectState> {
        self.project_open_at(path, None)
    }

    /// As [`Self::project_open`], but the values of the file this version cannot read fall back to their defaults
    /// (the error that asks for this says when they can).
    pub fn project_open_repaired(&self, path: PathBuf) -> Result<ProjectState> {
        self.project_open_with(path, None, true)
    }

    pub fn project_open_at(
        &self,
        path: PathBuf,
        expected: Option<&ProjectRevision>,
    ) -> Result<ProjectState> {
        self.project_open_with(path, expected, false)
    }

    fn project_open_with(
        &self,
        path: PathBuf,
        expected: Option<&ProjectRevision>,
        repair: bool,
    ) -> Result<ProjectState> {
        self.project_ensure_editable()?;
        let _voice = self.voice_transition()?;
        let opened = path.clone();
        let voice_directory = self.paths.data.join("generated-voice");
        let mut state = self.replace_project(expected, move |s| {
            let (project, reset) = s.open_prepared_with(&path, repair, |next, project| {
                for generation in project
                    .timelines
                    .iter()
                    .flat_map(|t| &t.tracks)
                    .filter_map(|t| match &t.kind {
                        xhape_project::TrackKind::Operator { orders, .. } => Some(orders),
                        _ => None,
                    })
                    .flatten()
                    .filter_map(|o| o.generated.as_ref())
                {
                    if let Some(asset) = project.assets.iter().find(|a| a.id == generation.asset) {
                        next.retain_voice_asset(asset, &voice_directory)?;
                    }
                }
                Ok(())
            })?;
            for at in &reset {
                log::warn!(
                    "{} had an incompatible value at {at}: its default is used",
                    path.display()
                );
            }
            Ok(ProjectState {
                project,
                active: s.active(),
            })
        })?;
        if let Some(project) = self.settle_fades() {
            state.project = project;
        }
        log::info!("opened {}", opened.display());
        self.recents_remember(&opened);
        self.video_extract_embedded();
        Ok(state)
    }

    pub fn project_save(&self, project: Project, path: PathBuf) -> Result<Project> {
        let saved = path.clone();
        let project = self.recovery_save(project, path)?;
        log::info!("saved {}", saved.display());
        self.recents_remember(&saved);
        Ok(project)
    }

    pub fn project_set_autosave(
        &self,
        project: Project,
        enabled: bool,
        interval_seconds: String,
    ) -> Result<ProjectState> {
        let interval_seconds = interval_seconds
            .parse()
            .map_err(|_| ProjectError::Invalid("invalid autosave interval".into()))?;
        self.run(move |s| {
            s.update(project)?;
            s.set_autosave(xhape_project::Autosave {
                enabled,
                interval_seconds,
            })
        })
    }

    /// Permanently deletes a project from disk. The caller must have the user's confirmation.
    pub fn project_delete(&self, path: PathBuf) -> Result<()> {
        delete_show(&path)?;
        log::info!("deleted {}", path.display());
        self.recents_forget(&path);
        Ok(())
    }

    // The timeline operations take the project the window shows and make it the document first, so
    // they act on what the user sees even when the window's last edit has not been synced yet. The
    // caller makes sure the show is not playing where it must not.

    /// The timelines cannot be changed while the show plays, as the view cannot change either.
    pub fn project_ensure_stopped(&self) -> Result<()> {
        if transport::is_playing(self.output()) {
            return Err(ProjectError::Invalid(
                "the show is playing: stop it before changing the timelines".into(),
            ));
        }
        Ok(())
    }

    /// Runs a change of the active timeline or of its timecode. The show cannot be playing: the
    /// output was opened with the old timecode, so it is released and the window opens it again.
    pub fn project_retime<T>(&self, op: impl FnOnce(&App) -> Result<T>) -> Result<T> {
        self.project_ensure_stopped()?;
        let value = op(self)?;
        transport::release(self.output());
        Ok(value)
    }

    /// Adds a timeline named `"{label} N"` and makes it the active one.
    pub fn timeline_add(&self, project: Project, label: &str) -> Result<ProjectState> {
        self.run(|s| {
            s.update(project)?;
            s.add_timeline(label)
        })
    }

    pub fn project_rename(&self, project: Project, name: &str) -> Result<ProjectState> {
        self.run(|s| {
            s.update(project)?;
            s.rename_project(name)
        })
    }

    pub fn timeline_rename(&self, project: Project, id: &str, name: &str) -> Result<ProjectState> {
        self.run(|s| {
            s.update(project)?;
            s.rename_timeline(id, name)
        })
    }

    pub fn timeline_remove(&self, project: Project, id: &str) -> Result<ProjectState> {
        self.run(|s| {
            s.update(project)?;
            s.remove_timeline(id)
        })
    }

    pub fn timeline_select(&self, project: Project, id: &str) -> Result<ProjectState> {
        self.run(|s| {
            s.update(project)?;
            s.select_timeline(id)
        })
    }

    /// Moves a timeline to index `to` of the order.
    pub fn timeline_move(&self, project: Project, id: &str, to: usize) -> Result<ProjectState> {
        self.run(|s| {
            s.update(project)?;
            s.move_timeline(id, to)
        })
    }

    /// Makes the ruler count bars and beats, or time. Live state of the show: it enters no undo history.
    pub fn timeline_set_ruler(&self, project: Project, bars: bool) -> Result<ProjectState> {
        self.run(|s| {
            s.update(project)?;
            s.set_ruler(bars)
        })
    }

    /// Sets the frame rate and the start of the active timeline.
    pub fn timeline_set_timecode(
        &self,
        project: Project,
        frame_rate: FrameRate,
        start: u64,
    ) -> Result<ProjectState> {
        self.run(|s| {
            s.update(project)?;
            s.set_timecode(frame_rate, start)
        })
    }

    /// Makes the active timeline count at `rate`. Its start goes on reading the same, or the nearest there is.
    pub fn timeline_set_rate(&self, project: Project, rate: FrameRate) -> Result<ProjectState> {
        let timecode = self.active_timeline(&project)?.timecode.clone();
        let start = Timecode::from_frames(timecode.start, timecode.frame_rate).nearest_frames(rate);
        self.timeline_set_timecode(project, rate, start)
    }

    /// Trims, fades or splits a clip of the active timeline at a frame of it; the answer is the
    /// project with the edit made. The length of the clip's asset comes from its decoded audio.
    pub fn clip_edit(
        &self,
        project: Project,
        id: &str,
        op: ClipOp,
        frame: u64,
    ) -> Result<ProjectState> {
        let (asset, rate) = {
            let mut s = self.session.lock().unwrap_or_else(PoisonError::into_inner);
            s.update(project)?;
            s.clip_asset(id)?
        };
        let samples = self.samples_of(&asset).ok_or_else(|| {
            ProjectError::Invalid(format!("the audio of {} cannot be read", asset.name))
        })?;
        let asset_frames = Clock::new(ENGINE_RATE, rate).samples_to_frames(samples);
        let mut s = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        s.edit_clip(id, op, frame, asset_frames)
    }

    /// Edits the tracks, clips and notes of the active timeline, and the project's audio files and
    /// name (see [`ItemOp`]); the answer is the project with the edit made and the id of what it
    /// created, or the reason it was refused.
    pub fn item_edit(&self, project: Project, op: ItemOp) -> Result<CueEdited> {
        self.run(move |s| {
            s.update(project)?;
            s.item_edit(op)
        })
    }

    /// Turns the fades of a project from before format 19 into points of the curves of its clips. Answers with the
    /// project when there were any.
    pub(crate) fn settle_fades(&self) -> Option<Project> {
        let lock = || self.session.lock().unwrap_or_else(PoisonError::into_inner);
        let (before, mut baseline) = lock().old_fades()?;
        let mut project = before.clone();
        for project in [&mut project, &mut baseline] {
            xhape_project::settle_fades(
                project,
                |asset, rate| {
                    let samples = self.samples_of(asset)?;
                    Some(Clock::new(ENGINE_RATE, rate).samples_to_frames(samples))
                },
                |asset, rate| {
                    self.video_probes
                        .timeline_frames(&self.session, asset, rate)
                },
            );
        }
        lock().set_settled_fades(&before, project.clone(), baseline);
        Some(project)
    }

    /// How long the media of the clips of the active timeline lasts, in frames of it, for those
    /// that play all of their media. What cannot be read counts as lasting nothing.
    pub(crate) fn clip_lengths(&self) -> Result<Lengths> {
        self.lengths_by(
            |asset| self.samples_of(asset),
            |video| self.video_probes.probe(&self.session, video, false).ok(),
        )
    }

    fn lengths_by(
        &self,
        samples_of: impl Fn(&AudioAsset) -> Option<u64>,
        probe: impl Fn(&VideoAsset) -> Option<VideoProbe>,
    ) -> Result<Lengths> {
        let (audio_assets, videos, rate) = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .length_assets()?;
        let clock = Clock::new(ENGINE_RATE, rate);
        let mut lengths = Lengths::default();
        for asset in audio_assets {
            if let Some(samples) = samples_of(&asset) {
                lengths
                    .audio
                    .insert(asset.id, clock.samples_to_frames(samples));
            }
        }
        for video in videos {
            if let Some(probe) = probe(&video) {
                lengths.video.insert(video.id, probe.timeline_frames(rate));
            }
        }
        Ok(lengths)
    }

    /// Makes `edit`, which can move clips of the active timeline of `project` over each other, and gives those the crossfade
    /// they need. A song or video whose length is not known yet lasts nothing here: an edit never waits for a file.
    pub(crate) fn crossfaded(
        &self,
        project: Project,
        edit: impl FnOnce(Project) -> Result<ProjectState>,
    ) -> Result<ProjectState> {
        let known = || {
            self.lengths_by(
                |asset| self.audio.frames(&asset.id),
                |video| self.video_probes.probed(&video.id),
            )
        };
        let before = self.run(|s| {
            s.update(project.clone())?;
            Ok(s.active_timeline_copy())
        })?;
        let mut lengths = known()?;
        let state = edit(project)?;
        let Some(before) = before else {
            return Ok(state);
        };
        let after = known()?;
        lengths.audio.extend(after.audio);
        lengths.video.extend(after.video);
        self.run(|s| s.crossfade(&before, &lengths))
    }

    /// Moves or removes many items of the active timeline at once, with ripple if asked (see
    /// [`ItemsOp`]); the answer is the project with the edit made.
    pub fn items_edit(&self, project: Project, op: ItemsOp) -> Result<ProjectState> {
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .update(project)?;
        let lengths = if op.needs_lengths() {
            self.clip_lengths()?
        } else {
            Lengths::default()
        };
        self.run(|s| s.items_edit(op, &lengths))
    }

    /// Edits the markers, regions and tempo changes of the active timeline (see [`MarksOp`]); the
    /// answer is the project with the edit made, or the reason it was refused.
    pub fn marks_edit(&self, project: Project, op: MarksOp) -> Result<CueEdited> {
        self.run(move |s| {
            s.update(project)?;
            s.marks_edit(op)
        })
    }

    /// Sets or removes a wait or a loop of a timeline (`PutControl`, `RemoveControl`).
    pub fn control_edit(
        &self,
        project: Project,
        op: xhape_project::ShowEdit,
    ) -> Result<ProjectState> {
        self.run(move |s| {
            s.update(project)?;
            s.show_edit(op)
        })
    }

    /// Adds a wait or a loop at the absolute `frame` of a timeline.
    pub fn control_add(
        &self,
        project: Project,
        timeline: &str,
        frame: u64,
        kind: xhape_project::show::ShowControlKind,
        name: String,
    ) -> Result<ProjectState> {
        self.run(move |s| {
            s.update(project)?;
            s.add_show_control(timeline, frame, kind, name)
                .map(|edited| edited.state)
        })
    }

    /// The segments of a timeline's tempo map, in frames, for the ruler and the grid to draw.
    pub fn tempo_segments(&self, project: &Project, timeline: &str) -> Vec<BeatSegment> {
        project
            .timeline(timeline)
            .map_or_else(Vec::new, |timeline| {
                let (num, den) = timeline.timecode.frame_rate.fraction();
                TempoMap::of(timeline).beat_segments(num as f64 / den as f64)
            })
    }

    /// The frame count that typed timecode text means at `rate`, `None` when it is not a timecode.
    pub fn parse_timecode(&self, text: &str, rate: xhape_core::FrameRate) -> Option<u64> {
        xhape_core::Timecode::parse_frames(text, rate)
    }

    /// The frame of the marker before or after `from` on a timeline, `None` when there is none
    /// that way.
    pub fn marker_step_at(
        &self,
        project: &Project,
        timeline: &str,
        from: u64,
        forward: bool,
    ) -> Option<u64> {
        marker_step(project.timeline(timeline)?, from, forward)
    }

    /// The stretch of the active timeline that the items `ids` cover, or all its content when none
    /// are given; `None` when there is nothing. The window turns it into a zoom.
    pub fn items_extent(&self, project: Project, ids: &[String]) -> Result<Option<Extent>> {
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .update(project)?;
        let lengths = self.clip_lengths()?;
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .items_extent(ids, &lengths)
    }

    /// Edits the MIDI and OSC tracks and the OSC destinations (see [`CueOp`]); the answer is the
    /// project with the edit made, and the id of what it created.
    pub fn cue_edit(&self, project: Project, op: CueOp) -> Result<CueEdited> {
        self.run(move |s| {
            s.update(project)?;
            s.cue_edit(op)
        })
    }

    /// Edits the DMX tracks and destinations (see [`xhape_project::DmxOp`]); the answer is the
    /// project with the edit made, and the id of what it created.
    pub fn dmx_edit(&self, project: Project, op: xhape_project::DmxOp) -> Result<CueEdited> {
        self.run(move |s| {
            s.update(project)?;
            s.dmx_edit(op)
        })
    }

    pub fn output_signal_edit(
        &self,
        project: Project,
        op: xhape_project::SignalOp,
    ) -> Result<ProjectState> {
        self.run(move |s| {
            s.update(project)?;
            s.edit_signal(op)
        })
    }

    pub fn audio_routing_edit(
        &self,
        project: Project,
        op: xhape_project::routing::AudioRoutingOp,
    ) -> std::result::Result<ProjectState, xhape_project::routing::RoutingError> {
        self.run(move |s| {
            s.update(project)?;
            s.edit_audio_routing(op)
        })
        .map_err(|error| match error {
            ProjectError::AudioRouting(code) => code,
            _ => xhape_project::routing::RoutingError::InvalidProject,
        })
    }

    /// Registers an audio file; the returned asset is for the frontend to add to its project.
    pub fn project_import_audio(&self, path: &Path) -> Result<AudioAsset> {
        log::info!("importing audio {}", path.display());
        reach(path)?;
        self.run(|s| s.import_audio(path))
    }

    /// Adds a video file to the active timeline: a new video track with a clip at `at` (frames from
    /// the timeline start). FFmpeg reads it first, so a file it cannot decode is refused with the
    /// reason.
    pub fn project_import_video(
        &self,
        project: Project,
        path: &Path,
        at: u64,
    ) -> Result<ProjectState> {
        log::info!("importing video {}", path.display());
        check_video(path)?;
        self.run(|s| {
            s.update(project)?;
            s.import_video(path, at)
        })
    }

    /// Adds a video file to the cell of the VJ grid at `layer` and `column`, in place of its clip,
    /// or to the layer's first empty cell in the deck shown with no `column`. It is placed at once:
    /// the background probe marks a file FFmpeg cannot read.
    pub fn project_import_vj_video(
        &self,
        project: Project,
        path: &Path,
        layer: &str,
        column: Option<&str>,
    ) -> Result<ProjectState> {
        log::info!("importing video {} into the grid", path.display());
        reach(path)?;
        self.run(|s| {
            let tempos = vj_media_tempos::load(&self.paths)?;
            s.update(project.clone())?;
            let state = s.import_vj_video(path, layer, column)?;
            vj_media_tempos::restore(&tempos, &project, s, state)
        })
    }

    /// Adds an image to the project's media without putting it on the grid or the timeline, for
    /// the test card's logo. FFmpeg reads it first, like [`Self::project_import_video`].
    pub fn project_import_image(&self, project: Project, path: &Path) -> Result<ProjectState> {
        log::info!("importing image {}", path.display());
        check_video(path)?;
        self.run(|s| {
            s.sync(project)?;
            s.import_media(path)
        })
    }

    /// Edits the VJ grid of a VJ project (see [`xhape_project::vj`]); the answer is the project
    /// with the edit made. `project` is `None` when the window knows the backend already holds its
    /// project, which spares sending it. A level, a side, a bypass or a solo changes how loud the
    /// playing clips are, so the sound of the grid is rebuilt.
    pub fn vj_edit(
        &self,
        project: Option<Project>,
        op: xhape_project::VjOp,
    ) -> Result<ProjectState> {
        self.vj_edit_all(project, vec![op])
    }

    /// As [`Self::vj_edit`] with several ops, which are made all or none.
    pub fn vj_edit_all(
        &self,
        project: Option<Project>,
        ops: Vec<xhape_project::VjOp>,
    ) -> Result<ProjectState> {
        let graph = ops
            .iter()
            .any(|op| matches!(op, xhape_project::VjOp::SetGraphParameter { .. }));
        let tempos: Vec<String> = ops
            .iter()
            .filter_map(|op| match op {
                xhape_project::VjOp::SetVideoBpm { asset, .. } => Some(asset.clone()),
                _ => None,
            })
            .collect();
        let state = self.run(|s| {
            if let Some(project) = project {
                s.update(project)?;
                self.vj_moves
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .replay(s);
            }
            s.edit_vj_all(ops)
        })?;
        let timed = state
            .project
            .videos
            .iter()
            .filter(|v| tempos.contains(&v.id));
        vj_media_tempos::remember(&self.paths, timed.cloned().collect());
        crate::modulation::wake();
        self.vj_refresh_sound();
        if graph {
            self.events.emit(Event::GraphPatchesChanged(
                state.project.vj.graphs.patches.clone(),
            ));
        }
        Ok(state)
    }

    /// Adds an image to the project's media and shows it in the Media node `node` of the graph that
    /// the clip `clip` draws. FFmpeg reads it first, like [`Self::project_import_video`].
    pub fn vj_import_graph_image(
        &self,
        project: Project,
        path: &Path,
        clip: &str,
        node: &str,
    ) -> Result<ProjectState> {
        log::info!("importing image {} into a graph", path.display());
        check_video(path)?;
        self.run(|s| {
            s.update(project)?;
            let added = s.import_media(path)?.project;
            let generator = added
                .vj
                .find_clip(clip)
                .and_then(|(_, clip)| clip.generator.clone())
                .zip(added.videos.last())
                .map(|(generator, image)| generator.showing(node, &image.id))
                .ok_or_else(|| ProjectError::Invalid("the clip is no longer there".into()))?;
            s.edit_vj_all(vec![xhape_project::VjOp::ClipGenerator {
                clip: clip.to_owned(),
                generator,
            }])
        })
    }

    /// Whether editing of the VJ grid is locked, and locking it or not (see [`Session::vj_lock`]).
    pub fn vj_lock_get(&self) -> bool {
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .vj_lock
    }

    pub fn vj_lock_set(&self, locked: bool) {
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .vj_lock = locked;
        log::info!("VJ editing {}", if locked { "locked" } else { "unlocked" });
    }

    /// The table of the `.cube` file at `path`, named after it, for `VjOp::EffectLut`.
    pub fn vj_lut_read(&self, path: &std::path::Path) -> Result<xhape_project::lut::Lut> {
        let bytes = xhape_project::limits::read_document(path)?;
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        // A comment can be in any encoding; the numbers are plain letters.
        xhape_project::lut::Lut::parse(&name, &String::from_utf8_lossy(&bytes))
    }

    /// The folder of the LUT library, made when it is not there.
    pub fn vj_lut_folder(&self) -> Result<std::path::PathBuf> {
        Ok(crate::luts::folder(&self.paths.data)?)
    }

    /// The files of the LUT library, for the LUT effect to pick from.
    pub fn vj_lut_library(&self) -> Vec<crate::luts::LutFile> {
        match self.vj_lut_folder() {
            Ok(folder) => crate::luts::list(&folder),
            Err(err) => {
                log::warn!("the LUT library is not there: {err}");
                Vec::new()
            }
        }
    }

    /// Moves a level or a transform as a fader or a drag goes, without the project going back and
    /// forth; `vj_edit` keeps the value when the hand lets go.
    pub fn vj_preview(&self, op: xhape_project::VjOp) -> Result<()> {
        // A look-only move cannot change what is heard, so the audio mix is not rebuilt for it.
        let look_only = op.is_look_only();
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .preview_vj(op)?;
        if !look_only {
            self.vj_refresh_sound();
        }
        Ok(())
    }

    /// Writes the mappings and dashboard links of the VJ grid to a `.xhapemap` file.
    pub fn vj_mappings_export(&self, project: Project, path: &str) -> Result<()> {
        self.run(|s| {
            s.update(project)?;
            s.export_vj_mappings()
        })
        .and_then(|text| Ok(fs::write(path, text)?))
        .inspect(|()| log::info!("mappings exported to {path}"))
    }

    /// What reading a `.xhapemap` file or a controller preset would do to the VJ grid: how much resolves and which
    /// mappings it would overwrite. Nothing is changed.
    pub fn vj_mappings_import_preview(
        &self,
        project: Project,
        from: &MapSource,
    ) -> Result<xhape_project::vj_mapfile::ImportPlan> {
        let file = from.read()?;
        self.run(|s| {
            s.sync(project)?;
            s.plan_vj_mappings(&file)
        })
    }

    /// Reads a `.xhapemap` file or a controller preset into the VJ grid as the user decided about what it overwrites; the
    /// answer is the project to show (one undo step) and how many mappings were taken, skipped and
    /// kept.
    pub fn vj_mappings_import(
        &self,
        project: Project,
        from: &MapSource,
        choice: &xhape_project::vj_mapfile::ImportChoice,
    ) -> Result<MappingsImported> {
        let file = from.read()?;
        self.run(|s| {
            s.sync(project)?;
            let (state, report) = s.import_vj_mappings(&file, choice)?;
            log::info!(
                "mappings imported from {from:?}: {} taken, {} skipped",
                report.imported,
                report.skipped
            );
            Ok(MappingsImported {
                state,
                imported: report.imported,
                skipped: report.skipped,
                kept: report.kept,
            })
        })
    }

    /// What the inspector and the effects browser are drawn from: how many effects a stack holds,
    /// the categories effects are listed in, and every kind with its category and each setting's
    /// range, unit and default; and what a modulation is made of (shapes, bands, limits and the
    /// fields of a layer and a clip that can be modulated); and how each kind of mapping target is
    /// driven.
    pub fn vj_effect_catalog(&self) -> serde_json::Value {
        serde_json::json!({
            "max": xhape_project::vj_effects::MAX_EFFECTS,
            "categories": xhape_project::vj_effects::CATEGORIES,
            "effects": xhape_project::vj_effects::catalog(),
            "modulation": xhape_project::vj_modulation::catalog(),
            "targets": xhape_project::vj_mapping::target_kinds(),
        })
    }

    /// The font families a text block can use, each with the names of its faces: those the machine
    /// has, and the bundled one. Reading the system's fonts takes a moment the first time.
    pub fn vj_fonts(&self) -> Vec<serde_json::Value> {
        xhape_text::families()
            .into_iter()
            .map(|f| serde_json::json!({ "name": f.name, "styles": f.styles }))
            .collect()
    }

    /// The cameras, capture cards, NDI and Spout sources and cameras of the web remote a Live input clip can show, each as `(name,
    /// label)`: `name` is what the clip stores, `label` what to show. Empty when there are none.
    /// Listing asks the system and the network, which can take a moment.
    pub fn vj_capture_devices(&self) -> Vec<(String, String)> {
        use xhape_project::generator::{LiveSource, NDI_PREFIX, SPOUT_PREFIX, WEB_PREFIX};

        let shared = [
            (SPOUT_PREFIX, xhape_spout::sources()),
            (NDI_PREFIX, xhape_ndi::sources()),
            (WEB_PREFIX, xhape_camera::sources()),
        ]
        .into_iter()
        .flat_map(|(prefix, names)| names.into_iter().map(move |name| format!("{prefix}{name}")));
        xhape_capture::devices()
            .into_iter()
            .map(|d| (d.name, d.label))
            .chain(shared.map(|device| {
                let label = LiveSource::of(&device).label();
                (device, label)
            }))
            .collect()
    }

    /// Sends the state of the capture `device` to `sink` whenever it changes, including a format
    /// fallback, until the watch `id` is stopped.
    pub fn vj_capture_watch(
        &self,
        id: u32,
        device: String,
        sink: impl FnMut(serde_json::Value) -> bool + Send + 'static,
    ) {
        use xhape_capture::State;
        let mut changes = crate::watch::Changes::default();
        let poll = move || {
            changes
                .next(xhape_capture::status(&device))
                .map(|status| match status {
                    None => serde_json::json!({ "state": "idle", "refused": false }),
                    Some(status) => {
                        let state = match status.state {
                            State::NotConnected => "notConnected",
                            State::Connected => "connected",
                            State::Busy => "busy",
                        };
                        serde_json::json!({ "state": state, "refused": status.refused })
                    }
                })
        };
        self.watches
            .start(id, std::time::Duration::from_millis(1500), poll, sink);
    }
}

/// Opens a video with FFmpeg and logs what it is; a file it cannot decode is refused with the
/// reason.
pub fn check_video(path: &Path) -> Result<()> {
    reach(path)?;
    let info = xhape_video::info(path)
        .map_err(|err| ProjectError::Invalid(format!("{}: {err}", path.display())))?;
    log::info!(
        "video {}x{} {} at {}/{} fps, {} frames",
        info.width,
        info.height,
        info.codec,
        info.rate.num,
        info.rate.den,
        info.frames
    );
    Ok(())
}

/// Only a regular `.xhape` file is removed, so a wrong path cannot take anything else.
fn delete_show(path: &Path) -> Result<()> {
    if !xhape_project::is_project_path(path) {
        return Err(ProjectError::Invalid("not a project file".into()));
    }
    if !fs::metadata(path)?.is_file() {
        return Err(ProjectError::Invalid("not a file".into()));
    }
    Ok(fs::remove_file(path)?)
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    #[test]
    fn failed_open_preserves_the_document_and_running_grid() {
        let dir = TempDir::new().unwrap();
        let app = App::new(crate::Paths {
            data: dir.path().to_path_buf(),
            logs: dir.path().to_path_buf(),
            cache: dir.path().to_path_buf(),
        });
        let old = app
            .project_new("old".into(), FrameRate::Fps25, Some(ProjectMode::Vj))
            .unwrap();
        app.grid().lock().unwrap().set_paused(true, 120.0);
        let path = dir.path().join("broken.xhape");
        fs::write(&path, "invalid archive").unwrap();

        assert!(app.project_open(path).is_err());
        assert_eq!(
            app.project_document().unwrap().unwrap().project,
            old.project
        );
        assert!(app.grid().lock().unwrap().paused());

        app.project_close().unwrap();
        assert!(app.project_document().unwrap().is_none());
        assert!(!app.grid().lock().unwrap().paused());
    }

    #[test]
    fn an_image_imported_into_a_graph_should_be_shown_by_its_clip() {
        let dir = TempDir::new().unwrap();
        let app = App::new(crate::Paths {
            data: dir.path().to_path_buf(),
            logs: dir.path().to_path_buf(),
            cache: dir.path().to_path_buf(),
        });
        let project = app
            .project_new("logos".into(), FrameRate::Fps25, Some(ProjectMode::Vj))
            .unwrap()
            .project;
        let place = xhape_project::VjOp::PlaceGenerator {
            generator: serde_json::from_value(
                serde_json::json!({ "kind": "graph", "patch": "builtin/logo-rain" }),
            )
            .unwrap(),
            layer: project.vj.layers[0].id.clone(),
            column: project.vj.decks[0].columns[0].id.clone(),
        };
        let project = app.vj_edit(Some(project), place).unwrap().project;
        let clip = project.vj.layers[0].clips[0].id.clone();
        let logo = dir.path().join("logo.svg");
        fs::write(
            &logo,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="9" height="9"/></svg>"#,
        )
        .unwrap();

        let import = |clip: &str| app.vj_import_graph_image(project.clone(), &logo, clip, "logo");
        assert!(import("gone").is_err());
        let project = import(&clip).unwrap().project;
        let image = project.videos.last().unwrap();
        assert_eq!(image.name, "logo");
        let shown: Vec<_> = project.vj.layers[0].clips[0].graph_media().collect();
        assert_eq!(shown, [image.id.as_str()]);
    }

    #[test]
    fn replacing_a_project_should_refuse_changes_made_after_confirmation() {
        let dir = TempDir::new().unwrap();
        let app = App::new(crate::Paths {
            data: dir.path().to_path_buf(),
            logs: dir.path().to_path_buf(),
            cache: dir.path().to_path_buf(),
        });
        let old = app
            .project_new("old".into(), FrameRate::Fps25, Some(ProjectMode::Vj))
            .unwrap();
        let accepted = {
            let session = app.session().lock().unwrap();
            let (id, revision) = session.recovery_revision();
            (id.to_owned(), revision)
        };
        let mut edited = old.project;
        edited.name = "changed after confirmation".into();
        app.project_sync(edited.clone()).unwrap();

        let error = app.project_new_at("another".into(), FrameRate::Fps25, None, Some(&accepted));
        assert!(
            matches!(error, Err(ProjectError::Invalid(key)) if key == "project.transitionChanged")
        );
        assert_eq!(app.project_document().unwrap().unwrap().project, edited);
    }

    #[test]
    fn delete_show_should_remove_the_file() {
        let dir = TempDir::new().unwrap();
        for name in ["show.xhape", "show.XHAPE"] {
            let path = dir.path().join(name);
            fs::write(&path, b"x").unwrap();

            delete_show(&path).unwrap();

            assert!(!path.exists());
        }
    }

    #[test]
    fn delete_show_should_refuse_anything_that_is_not_a_project() {
        let dir = TempDir::new().unwrap();
        let other = dir.path().join("notes.txt");
        fs::write(&other, b"x").unwrap();

        assert!(matches!(delete_show(&other), Err(ProjectError::Invalid(_))));
        assert!(other.exists());
    }

    #[test]
    fn delete_show_should_refuse_a_directory_named_like_a_project() {
        let dir = TempDir::new().unwrap();
        let folder = dir.path().join("show.xhape");
        fs::create_dir(&folder).unwrap();

        assert!(matches!(
            delete_show(&folder),
            Err(ProjectError::Invalid(_))
        ));
        assert!(folder.is_dir());
    }

    #[test]
    fn delete_show_should_fail_for_a_file_that_is_already_gone() {
        let dir = TempDir::new().unwrap();

        assert!(matches!(
            delete_show(&dir.path().join("gone.xhape")),
            Err(ProjectError::Io(_))
        ));
    }
}
