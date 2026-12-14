//! Tauri commands of the video backend: the project's videos, the video output and its windows, the
//! monitors' frame streams and the recording. The work is `xhape_app::video`, on the blocking pool;
//! the pictures go to the webview as raw bytes.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::ipc::{Channel, Response};
use xhape_app::video::files::{
    video_hap_available as hap_available, video_mapping_preview as mapping_preview,
    video_output_preset_export as preset_export,
};
use xhape_app::video::{
    Control, FrameSource, MediaKind, OutputState, RecordState, RecordStop, Snapshot,
    VideoOutputStatus, VideoProbe, VideoSound, VideoThumbs,
};
use xhape_audio::AudioError;
use xhape_project::{Project, ProjectState, Result, VideoAsset, VideoClipOp};

use crate::commands::{blocking, on_core};

/// Opens a video of the project with FFmpeg and answers with its length, rate and size.
#[tauri::command]
pub async fn video_probe(core: crate::Core<'_>, asset: VideoAsset) -> Result<VideoProbe> {
    on_core(&core, move |app| app.video_probe(&asset)).await
}

/// Moves, trims, splits or removes a video clip of the active timeline at `frame` of it (see
/// [`VideoClipOp`]); the answer is the project with the edit made. The length of the video comes
/// from FFmpeg.
#[tauri::command]
pub async fn video_clip_edit(
    core: crate::Core<'_>,
    project: Project,
    id: String,
    op: VideoClipOp,
    frame: u64,
) -> Result<ProjectState> {
    on_core(&core, move |app| {
        app.video_clip_edit(project, &id, op, frame)
    })
    .await
}

/// Answers with the thumbnails of a video of the project (see [`VideoThumbs`]).
#[tauri::command]
pub async fn video_thumbnails(core: crate::Core<'_>, asset: VideoAsset) -> Result<VideoThumbs> {
    on_core(&core, move |app| app.video_thumbnails(&asset)).await
}

/// Finds imported media by display name, with the same order as in the project.
#[tauri::command]
pub fn vj_find_media(
    core: crate::Core<'_>,
    videos: Vec<VideoAsset>,
    query: String,
    kind: MediaKind,
    favorites: bool,
) -> Vec<String> {
    core.vj_find_media(videos, &query, kind, favorites)
}

/// A separate lightweight preview from the start of the source; does not touch the grid.
#[tauri::command]
pub async fn vj_media_hover(core: crate::Core<'_>, asset: String) -> Result<VideoThumbs> {
    on_core(&core, move |app| app.vj_media_hover(&asset)).await
}

/// Decodes the sound of a video (or takes it from the audio cache, where playback finds it too)
/// and answers with its waveform and tempo; `None` for a video without sound.
#[tauri::command]
pub async fn video_sound(
    core: crate::Core<'_>,
    asset: VideoAsset,
) -> std::result::Result<Option<VideoSound>, AudioError> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.video_sound(&asset))
        .await
        .map_err(|err| AudioError::Worker(err.to_string()))?
}

/// Adds, moves or removes a slice of the video output (see [`xhape_project::mapping`]); the answer
/// is the project with the edit made.
#[tauri::command]
pub async fn video_mapping_edit(
    core: crate::Core<'_>,
    project: Project,
    screen: String,
    op: xhape_project::mapping::MappingOp,
) -> Result<ProjectState> {
    on_core(&core, move |app| {
        app.video_mapping_edit(project, &screen, op)
    })
    .await
}

/// Adds, moves or removes a mask of a screen of the video output.
#[tauri::command]
pub async fn video_mask_edit(
    core: crate::Core<'_>,
    project: Project,
    screen: String,
    op: xhape_project::mapping::MaskOp,
) -> Result<ProjectState> {
    on_core(&core, move |app| app.video_mask_edit(project, &screen, op)).await
}

/// Previews a mapping gesture without changing the project.
#[tauri::command]
pub fn video_mapping_preview(
    screen: xhape_project::mapping::VideoScreen,
    transform: xhape_project::mapping::MappingTransform,
) -> Result<xhape_project::mapping::MappingPreview> {
    mapping_preview(&screen, &transform)
}

/// Commits the mapping gesture as one project edit.
#[tauri::command]
pub async fn video_mapping_transform(
    core: crate::Core<'_>,
    project: Project,
    screen: String,
    transform: xhape_project::mapping::MappingTransform,
) -> Result<ProjectState> {
    on_core(&core, move |app| {
        app.video_mapping_transform(project, &screen, &transform)
    })
    .await
}

/// Sets the size of the composition the clips are sized into; both sides empty go back to the
/// first video's size.
#[tauri::command]
pub async fn video_composition_set(
    core: crate::Core<'_>,
    project: Project,
    width: String,
    height: String,
) -> Result<ProjectState> {
    on_core(&core, move |app| {
        app.video_composition_set(project, &width, &height)
    })
    .await
}

/// Edits a screen of the video output; its window follows the project.
#[tauri::command]
pub async fn video_screen_edit(
    core: crate::Core<'_>,
    project: Project,
    op: xhape_project::mapping::ScreenOp,
) -> Result<ProjectState> {
    on_core(&core, move |app| app.video_screen_edit(project, op)).await
}

/// Saves just the video output as a reusable preset.
#[tauri::command]
pub async fn video_output_preset_export(project: Project, path: PathBuf) -> Result<()> {
    blocking(move || preset_export(&project, &path)).await
}

/// Replaces the open project's video output with the preset as one project edit.
#[tauri::command]
pub async fn video_output_preset_import(
    core: crate::Core<'_>,
    project: Project,
    path: PathBuf,
) -> Result<ProjectState> {
    on_core(&core, move |app| {
        app.video_output_preset_import(project, &path)
    })
    .await
}

/// Whether this build of FFmpeg can write HAP, for the inspector to offer the conversion.
#[tauri::command]
pub fn video_hap_available() -> bool {
    hap_available()
}

/// Writes a HAP copy of a video of the project and answers with where it is. The project does not
/// change: [`project_replace_video`] puts the copy in.
#[tauri::command]
pub async fn video_convert_hap(core: crate::Core<'_>, asset: VideoAsset) -> Result<PathBuf> {
    on_core(&core, move |app| app.video_convert_hap(&asset, None)).await
}

/// Stops the conversion running, if any; its command answers with the error.
#[tauri::command]
pub fn video_convert_cancel() {
    xhape_app::video::files::video_convert_cancel();
}

/// Puts the video file at `path` (the HAP copy [`video_convert_hap`] wrote) in place of the video
/// `asset` in every clip that shows it. FFmpeg reads it first.
#[tauri::command]
pub async fn project_replace_video(
    core: crate::Core<'_>,
    project: Project,
    asset: String,
    path: PathBuf,
) -> Result<ProjectState> {
    on_core(&core, move |app| {
        app.project_replace_video(project, &asset, &path)
    })
    .await
}

/// The test cards laid out on the composition for Advanced Output. Empty clears the overlay.
/// A little-endian u32 revision alone keeps the current overlay. When it changes, the revision
/// is followed by two little-endian u16 dimensions and RGBA, clear where no card is shown.
#[tauri::command]
pub async fn video_card_preview(
    core: crate::Core<'_>,
    screen: String,
    revision: u32,
) -> std::result::Result<Response, String> {
    let core = Arc::clone(&core);
    let bytes =
        tauri::async_runtime::spawn_blocking(move || core.video_card_preview(&screen, revision))
            .await
            .map_err(|err| err.to_string())?;
    Ok(Response::new(bytes))
}

/// The colour (`#rrggbb`) the test card of the slice at `index` takes when it names none.
#[tauri::command]
pub fn video_card_base(index: usize) -> String {
    xhape_app::video::video_card_base(index)
}

/// Shows or hides the test pattern where there is no picture.
#[tauri::command]
pub fn video_output_pattern(core: crate::Core<'_>, on: bool) {
    core.video_output_pattern(on);
}

/// Sends whether the output is disabled or showing the test card, and where it is full screen,
/// down `on_state` whenever it changes (a display can be plugged in or out), until
/// [`crate::watch::watch_stop`].
#[tauri::command]
pub fn video_output_watch(core: crate::Core<'_>, on_state: Channel<OutputState>) {
    let (id, send) = crate::watch::sink(on_state);
    core.video_output_watch(id, send);
}

/// Flips Disable Output or Show Test Card, and answers the state.
#[tauri::command]
pub fn video_output_toggle(core: crate::Core<'_>, control: Control) -> OutputState {
    core.video_output_toggle(control)
}

/// Sets the main screen's display and fullscreen mode in the project.
#[tauri::command]
pub async fn video_output_fullscreen(
    core: crate::Core<'_>,
    project: Project,
    display: Option<u32>,
) -> Result<ProjectState> {
    on_core(&core, move |app| {
        app.video_output_fullscreen(project, display)
    })
    .await
}

/// Saves a PNG of the composition in the snapshot folder of the preferences.
#[tauri::command]
pub async fn video_output_snapshot(core: crate::Core<'_>) -> std::result::Result<Snapshot, String> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.video_output_snapshot())
        .await
        .map_err(|err| err.to_string())?
}

/// Sends the displays and the state of each output screen whenever they change.
#[tauri::command]
pub fn video_output_status_watch(core: crate::Core<'_>, on_state: Channel<VideoOutputStatus>) {
    let (id, send) = crate::watch::sink(on_state);
    core.video_output_status_watch(id, send);
}

/// Sends one binary picture at a time, with the canvas acknowledging each before we render again.
#[tauri::command]
pub fn vj_frames_watch(
    core: crate::Core<'_>,
    source: FrameSource,
    on_frame: Channel<Response>,
) -> std::result::Result<(), String> {
    let id = on_frame.id();
    core.vj_frames_watch(id, source, move |bytes| {
        on_frame.send(Response::new(bytes)).is_ok()
    })
}

#[tauri::command]
pub fn vj_frames_ready(core: crate::Core<'_>, id: u32) {
    core.vj_frames_ready(id);
}

#[tauri::command]
pub fn vj_frames_stop(core: crate::Core<'_>, id: u32) {
    core.vj_frames_stop(id);
}

/// Starts recording the composition of the VJ project to a HAP file in the recordings folder.
#[tauri::command]
pub async fn vj_record_start(core: crate::Core<'_>) -> std::result::Result<RecordState, String> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.vj_record_start())
        .await
        .map_err(|err| err.to_string())?
}

/// Finishes the recording and adds the file to the project's media, linked, as the project
/// `project` has it.
#[tauri::command]
pub async fn vj_record_stop(
    core: crate::Core<'_>,
    project: Project,
) -> std::result::Result<RecordStop, String> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.vj_record_stop(project))
        .await
        .map_err(|err| err.to_string())?
}

/// Sends what the recording is doing down `on_state` whenever it changes, until
/// [`crate::watch::watch_stop`].
#[tauri::command]
pub fn vj_record_watch(core: crate::Core<'_>, on_state: Channel<RecordState>) {
    let (id, send) = crate::watch::sink(on_state);
    core.vj_record_watch(id, send);
}
