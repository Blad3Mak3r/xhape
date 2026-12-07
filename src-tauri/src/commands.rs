//! Tauri commands for creating, opening, importing audio into, saving and deleting `.xhape` projects.
//!
//! The logic is `xhape_app`'s (`session`, `recovery`); these only reach it. The work is blocking
//! file I/O on possibly large archives, so every command runs it on the blocking thread pool
//! instead of the main thread. What the commands do around it, stopping the output, clearing the
//! audio cache or refreshing the grid's sound, belongs to parts that are not moved yet.

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError};

use tauri::{AppHandle, State};

use crate::Core;
use crate::live_commands::samples_of;
use crate::transport_commands::{SharedOutput, is_playing, release};
use xhape_app::App;
use xhape_app::session::MediaLengths;
use xhape_audio::SharedAudio;
use xhape_project::{
    BeatSegment, ClipOp, CueEdited, CueOp, Document, Extent, FrameRate, ItemOp, ItemsOp, MarksOp,
    Project, ProjectError, ProjectState, Result,
};

pub(crate) use xhape_app::SharedSession;
pub(crate) use xhape_app::session::MappingsImported;

/// Runs `op` on the blocking pool, so a command that waits on a lock or a device leaves the main thread free.
pub(crate) async fn blocking<T, F>(op: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(op)
        .await
        .map_err(|err| ProjectError::Io(io::Error::other(err)))?
}

/// Runs a method of the application on the blocking pool.
pub(crate) async fn on_core<T, F>(core: &Core<'_>, op: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(&App) -> Result<T> + Send + 'static,
{
    let core = Arc::clone(core);
    blocking(move || op(&core)).await
}

/// Runs `op` on the session for the parts of the app that are not moved yet (S1.4 to S1.9).
pub(crate) async fn run<T, F>(session: &SharedSession, op: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(&mut xhape_project::Session) -> Result<T> + Send + 'static,
{
    let session = Arc::clone(session);
    let result =
        blocking(move || op(&mut session.lock().unwrap_or_else(PoisonError::into_inner))).await;
    if let Err(err) = &result {
        log::warn!("project command failed: {err}");
    }
    result
}

#[tauri::command]
pub async fn project_document(core: Core<'_>) -> Result<Option<Document>> {
    on_core(&core, |app| app.project_document()).await
}

#[tauri::command]
pub async fn project_sync(core: Core<'_>, project: Project) -> Result<String> {
    on_core(&core, move |app| app.project_sync(project)).await
}

#[tauri::command]
pub async fn project_new(
    core: Core<'_>,
    audio: State<'_, SharedAudio>,
    output: State<'_, SharedOutput>,
    name: String,
    frame_rate: FrameRate,
    mode: Option<xhape_project::ProjectMode>,
    voice: State<'_, Arc<crate::voice_commands::VoiceState>>,
) -> Result<ProjectState> {
    core.project_ensure_editable()?;
    // S1.6: the voice transition. S1.4: the output and the audio cache.
    let _voice_transition = voice.begin_transition()?;
    release(&output).await;
    audio.clear();
    on_core(&core, move |app| app.project_new(name, frame_rate, mode)).await
}

#[tauri::command]
pub async fn project_open(
    app: AppHandle,
    core: Core<'_>,
    audio: State<'_, SharedAudio>,
    output: State<'_, SharedOutput>,
    path: PathBuf,
    voice: State<'_, Arc<crate::voice_commands::VoiceState>>,
) -> Result<ProjectState> {
    core.project_ensure_editable()?;
    // S1.6: the voice transition. S1.4: the output and the audio cache.
    let _voice_transition = voice.begin_transition()?;
    release(&output).await;
    audio.clear();
    let state = on_core(&core, move |app| app.project_open(path)).await?;
    // S1.9: the video cache.
    crate::video_commands::extract_embedded_videos(&app, core.session());
    Ok(state)
}

/// The timelines cannot be changed while the show plays, as the view cannot change either.
fn ensure_stopped(output: &SharedOutput) -> Result<()> {
    if is_playing(output) {
        return Err(ProjectError::Invalid(
            "the show is playing: stop it before changing the timelines".into(),
        ));
    }
    Ok(())
}

/// Runs a change of the active timeline or of its timecode. The show cannot be playing: the output
/// was opened with the old timecode, so it is released and the window opens it again (S1.4).
async fn retime<T, F>(core: &Core<'_>, output: &SharedOutput, op: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce(&App) -> Result<T> + Send + 'static,
{
    ensure_stopped(output)?;
    let value = on_core(core, op).await?;
    release(output).await;
    Ok(value)
}

#[tauri::command]
pub async fn timeline_add(
    core: Core<'_>,
    output: State<'_, SharedOutput>,
    project: Project,
    label: String,
) -> Result<ProjectState> {
    retime(&core, &output, move |app| app.timeline_add(project, &label)).await
}

#[tauri::command]
pub async fn timeline_rename(
    core: Core<'_>,
    project: Project,
    id: String,
    name: String,
) -> Result<ProjectState> {
    on_core(&core, move |app| app.timeline_rename(project, &id, &name)).await
}

#[tauri::command]
pub async fn timeline_remove(
    core: Core<'_>,
    output: State<'_, SharedOutput>,
    project: Project,
    id: String,
) -> Result<ProjectState> {
    retime(&core, &output, move |app| app.timeline_remove(project, &id)).await
}

#[tauri::command]
pub async fn timeline_select(
    core: Core<'_>,
    output: State<'_, SharedOutput>,
    project: Project,
    id: String,
) -> Result<ProjectState> {
    retime(&core, &output, move |app| app.timeline_select(project, &id)).await
}

/// Moving a timeline changes neither the active timeline nor any timecode, so the output stays
/// open, but not while the show plays.
#[tauri::command]
pub async fn timeline_move(
    core: Core<'_>,
    output: State<'_, SharedOutput>,
    project: Project,
    id: String,
    to: usize,
) -> Result<ProjectState> {
    ensure_stopped(&output)?;
    on_core(&core, move |app| app.timeline_move(project, &id, to)).await
}

#[tauri::command]
pub async fn timeline_set_timecode(
    core: Core<'_>,
    output: State<'_, SharedOutput>,
    project: Project,
    frame_rate: FrameRate,
    start: u64,
) -> Result<ProjectState> {
    retime(&core, &output, move |app| {
        app.timeline_set_timecode(project, frame_rate, start)
    })
    .await
}

#[tauri::command]
pub async fn clip_edit(
    core: Core<'_>,
    audio: State<'_, SharedAudio>,
    project: Project,
    id: String,
    op: ClipOp,
    frame: u64,
) -> Result<ProjectState> {
    let audio = Arc::clone(&audio);
    // S1.4: the decoded audio gives the length of an asset.
    on_core(&core, move |app| {
        app.clip_edit(project, &id, op, frame, &|asset| {
            samples_of(app.session(), &audio, asset)
        })
    })
    .await
}

#[tauri::command]
pub async fn item_edit(core: Core<'_>, project: Project, op: ItemOp) -> Result<CueEdited> {
    on_core(&core, move |app| app.item_edit(project, op)).await
}

/// The lengths of media come from the decoded audio and the video probes (S1.4, S1.9).
fn lengths_with<T>(
    app: &App,
    audio: &SharedAudio,
    with: impl FnOnce(&MediaLengths) -> Result<T>,
) -> Result<T> {
    let session = app.session();
    with(&MediaLengths {
        audio_samples: &|asset| samples_of(session, audio, asset),
        video_frames: &|video, rate| {
            crate::video_commands::timeline_frames_of(session, video, rate)
        },
    })
}

#[tauri::command]
pub async fn items_edit(
    core: Core<'_>,
    audio: State<'_, SharedAudio>,
    project: Project,
    op: ItemsOp,
) -> Result<ProjectState> {
    let audio = Arc::clone(&audio);
    on_core(&core, move |app| {
        lengths_with(app, &audio, |media| app.items_edit(project, op, media))
    })
    .await
}

#[tauri::command]
pub async fn marks_edit(core: Core<'_>, project: Project, op: MarksOp) -> Result<CueEdited> {
    on_core(&core, move |app| app.marks_edit(project, op)).await
}

#[tauri::command]
pub fn tempo_segments(core: Core<'_>, project: Project, timeline: String) -> Vec<BeatSegment> {
    core.tempo_segments(&project, &timeline)
}

#[tauri::command]
pub fn parse_timecode(core: Core<'_>, text: String, rate: xhape_core::FrameRate) -> Option<u64> {
    core.parse_timecode(&text, rate)
}

#[tauri::command]
pub fn marker_step_at(
    core: Core<'_>,
    project: Project,
    timeline: String,
    from: u64,
    forward: bool,
) -> Option<u64> {
    core.marker_step_at(&project, &timeline, from, forward)
}

#[tauri::command]
pub async fn items_extent(
    core: Core<'_>,
    audio: State<'_, SharedAudio>,
    project: Project,
    ids: Vec<String>,
) -> Result<Option<Extent>> {
    let audio = Arc::clone(&audio);
    on_core(&core, move |app| {
        lengths_with(app, &audio, |media| app.items_extent(project, &ids, media))
    })
    .await
}

#[tauri::command]
pub async fn cue_edit(core: Core<'_>, project: Project, op: CueOp) -> Result<CueEdited> {
    on_core(&core, move |app| app.cue_edit(project, op)).await
}

#[tauri::command]
pub async fn dmx_edit(
    core: Core<'_>,
    project: Project,
    op: xhape_project::DmxOp,
) -> Result<CueEdited> {
    on_core(&core, move |app| app.dmx_edit(project, op)).await
}

#[tauri::command]
pub async fn output_signal_edit(
    core: Core<'_>,
    project: Project,
    op: xhape_project::SignalOp,
) -> Result<ProjectState> {
    on_core(&core, move |app| app.output_signal_edit(project, op)).await
}

#[tauri::command]
pub async fn audio_routing_edit(
    core: Core<'_>,
    project: Project,
    op: xhape_project::routing::AudioRoutingOp,
) -> std::result::Result<ProjectState, xhape_project::routing::RoutingError> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.audio_routing_edit(project, op))
        .await
        .map_err(|_| xhape_project::routing::RoutingError::InvalidProject)?
}

#[tauri::command]
pub async fn project_import_audio(
    core: Core<'_>,
    path: PathBuf,
) -> Result<xhape_project::AudioAsset> {
    on_core(&core, move |app| app.project_import_audio(&path)).await
}

#[tauri::command]
pub async fn project_import_video(
    core: Core<'_>,
    project: Project,
    path: PathBuf,
    at: u64,
) -> Result<ProjectState> {
    on_core(&core, move |app| {
        app.project_import_video(project, &path, at)
    })
    .await
}

#[tauri::command]
pub async fn project_import_vj_video(
    core: Core<'_>,
    project: Project,
    path: PathBuf,
    layer: String,
    column: Option<String>,
) -> Result<ProjectState> {
    on_core(&core, move |app| {
        app.project_import_vj_video(project, &path, &layer, column.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn project_import_image(
    core: Core<'_>,
    project: Project,
    path: PathBuf,
) -> Result<ProjectState> {
    on_core(&core, move |app| app.project_import_image(project, &path)).await
}

#[tauri::command]
pub async fn vj_edit(
    app: AppHandle,
    core: Core<'_>,
    project: Option<Project>,
    op: xhape_project::VjOp,
) -> Result<ProjectState> {
    let state = on_core(&core, move |app| app.vj_edit(project, op)).await?;
    // S1.7: a level, a side, a bypass or a solo changes how loud the playing clips are.
    crate::modulation::wake();
    crate::vj_audio::refresh(&app);
    Ok(state)
}

#[tauri::command]
pub async fn vj_mappings_export(core: Core<'_>, project: Project, path: String) -> Result<()> {
    on_core(&core, move |app| app.vj_mappings_export(project, &path)).await
}

#[tauri::command]
pub async fn vj_mappings_import_preview(
    core: Core<'_>,
    project: Project,
    path: String,
) -> Result<xhape_project::vj_mapfile::ImportPlan> {
    on_core(&core, move |app| {
        app.vj_mappings_import_preview(project, &path)
    })
    .await
}

#[tauri::command]
pub async fn vj_mappings_import(
    core: Core<'_>,
    project: Project,
    path: String,
    choice: xhape_project::vj_mapfile::ImportChoice,
) -> Result<MappingsImported> {
    on_core(&core, move |app| {
        app.vj_mappings_import(project, &path, &choice)
    })
    .await
}

#[tauri::command]
pub async fn vj_preview(app: AppHandle, core: Core<'_>, op: xhape_project::VjOp) -> Result<()> {
    // A look-only move cannot change what is heard, so the audio mix is not rebuilt for it.
    let look_only = op.is_look_only();
    on_core(&core, move |core| core.vj_preview(op)).await?;
    if !look_only {
        crate::vj_audio::refresh(&app);
    }
    Ok(())
}

#[tauri::command]
pub fn vj_effect_catalog(core: Core<'_>) -> serde_json::Value {
    core.vj_effect_catalog()
}

#[tauri::command]
pub async fn vj_fonts(app: AppHandle) -> Vec<serde_json::Value> {
    let core = crate::core(&app);
    tauri::async_runtime::spawn_blocking(move || core.vj_fonts())
        .await
        .unwrap_or_default()
}

#[tauri::command]
pub async fn vj_capture_devices(app: AppHandle) -> Vec<serde_json::Value> {
    let core = crate::core(&app);
    tauri::async_runtime::spawn_blocking(move || core.vj_capture_devices())
        .await
        .unwrap_or_default()
}

/// Sends the open capture's state whenever it changes, including format fallback.
#[tauri::command]
pub fn vj_capture_watch(
    core: Core<'_>,
    device: String,
    watches: State<'_, crate::watch::Watches>,
    on_state: tauri::ipc::Channel<serde_json::Value>,
) {
    // S1.x: the thread of a watch moves with the other commands that use `Watches`.
    watches.start(
        on_state,
        std::time::Duration::from_millis(1500),
        core.vj_capture_poll(device),
    );
}

#[tauri::command]
pub async fn project_save(core: Core<'_>, project: Project, path: PathBuf) -> Result<Project> {
    on_core(&core, move |app| app.project_save(project, path)).await
}

#[tauri::command]
pub async fn project_set_autosave(
    core: Core<'_>,
    project: Project,
    enabled: bool,
    interval_seconds: String,
) -> Result<ProjectState> {
    on_core(&core, move |app| {
        app.project_set_autosave(project, enabled, interval_seconds)
    })
    .await
}

/// Permanently deletes a project from disk. The frontend must have the user's confirmation first.
#[tauri::command]
pub async fn project_delete(core: Core<'_>, path: PathBuf) -> Result<()> {
    on_core(&core, move |app| app.project_delete(path)).await
}

#[tauri::command]
pub async fn recovery_list(core: Core<'_>) -> Result<Vec<xhape_project::recovery::Summary>> {
    on_core(&core, |app| app.recovery_list()).await
}

#[tauri::command]
pub async fn recovery_discard(core: Core<'_>, id: String) -> Result<()> {
    on_core(&core, move |app| app.recovery_discard(&id)).await
}

#[tauri::command]
pub async fn project_close(
    core: Core<'_>,
    voice: State<'_, Arc<crate::voice_commands::VoiceState>>,
) -> Result<()> {
    // S1.6: the voice transition.
    let _voice_transition = voice.begin_transition()?;
    on_core(&core, |app| app.project_close()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_stopped_should_allow_a_change_when_no_output_runs() {
        assert!(ensure_stopped(&SharedOutput::default()).is_ok());
    }
}
