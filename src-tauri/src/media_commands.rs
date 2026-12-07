//! Tauri commands for the project's media: which files it links, which are offline, and how to find,
//! relink or gather them. The logic is `xhape_app::media`; these only reach it, then forget what
//! was learned of the media while it was offline.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::{AppHandle, State};

use crate::Core;
use crate::commands::on_core;
use crate::video_output::SharedVideoOutput;
use xhape_app::media::{Collected, Relinked};
use xhape_audio::SharedAudio;
use xhape_project::media::MediaList;
use xhape_project::{Project, ProjectError, Result};

/// Drops the cached thumbnails of the videos whose link differs between two states of the project,
/// so a different file under the same id does not show the old pictures. (S1.9: the video cache.)
fn forget_thumbnails(app: &AppHandle, before: &Project, after: &Project) {
    let Ok(cache) = crate::video_commands::video_cache(app) else {
        return;
    };
    let dir = cache.join("thumbs");
    for video in &after.videos {
        if before
            .videos
            .iter()
            .any(|old| old.id == video.id && old.link == video.link)
        {
            continue;
        }
        for name in ["jpg", "json", "first.jpg", "first.json"] {
            let _ = std::fs::remove_file(dir.join(format!("{}.{name}", video.id)));
        }
    }
}

/// What was learned of media while it was offline is wrong now: decode, read and draw it again.
fn media_changed(audio: &SharedAudio, output: &SharedVideoOutput) {
    audio.clear();
    crate::video_commands::media_changed();
    output.retry_media();
}

#[tauri::command]
pub async fn media_list(core: Core<'_>, project: Project) -> Result<MediaList> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.media_list(&project))
        .await
        .map_err(|err| ProjectError::Io(std::io::Error::other(err)))
}

#[tauri::command]
pub async fn media_relink(
    app: AppHandle,
    core: Core<'_>,
    audio: State<'_, SharedAudio>,
    output: State<'_, SharedVideoOutput>,
    project: Project,
    id: String,
    path: PathBuf,
) -> Result<Relinked> {
    let before = project.clone();
    let relinked = on_core(&core, move |app| app.media_relink(project, &id, &path)).await?;
    forget_thumbnails(&app, &before, &relinked.state.project);
    media_changed(&audio, &output);
    Ok(relinked)
}

#[tauri::command]
pub async fn media_search_folder(
    app: AppHandle,
    core: Core<'_>,
    audio: State<'_, SharedAudio>,
    output: State<'_, SharedVideoOutput>,
    project: Project,
    folder: PathBuf,
) -> Result<Relinked> {
    let before = project.clone();
    let relinked = on_core(&core, move |app| app.media_search_folder(project, &folder)).await?;
    forget_thumbnails(&app, &before, &relinked.state.project);
    media_changed(&audio, &output);
    Ok(relinked)
}

/// Reports its progress as `media-collect-progress` events.
#[tauri::command]
pub async fn media_collect(
    app: AppHandle,
    core: Core<'_>,
    audio: State<'_, SharedAudio>,
    output: State<'_, SharedVideoOutput>,
    project: Project,
) -> Result<Collected> {
    let before = project.clone();
    let collected = on_core(&core, move |app| app.media_collect(project)).await;
    if let Ok(done) = &collected {
        forget_thumbnails(&app, &before, &done.state.project);
    }
    media_changed(&audio, &output);
    collected
}
