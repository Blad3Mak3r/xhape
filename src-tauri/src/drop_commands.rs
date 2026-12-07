//! Tauri commands for files dragged in from the file explorer. The logic is `xhape_app::dropped`.

use std::path::PathBuf;
use std::sync::Arc;

use tauri::State;

use crate::Core;
use crate::commands::on_core;
use crate::live_commands::samples_of;
use xhape_app::dropped::DropPlaced;
use xhape_audio::SharedAudio;
use xhape_project::{DropAt, Project, Result};

#[tauri::command]
pub async fn project_drop_timeline(
    core: Core<'_>,
    audio: State<'_, SharedAudio>,
    project: Project,
    paths: Vec<PathBuf>,
    track: Option<String>,
    at: u64,
) -> Result<DropPlaced> {
    let audio = Arc::clone(&audio);
    // S1.4: the decoded audio gives the length of a file.
    on_core(&core, move |app| {
        app.project_drop_timeline(project, &paths, track.as_deref(), at, &|asset| {
            samples_of(app.session(), &audio, asset)
        })
    })
    .await
}

#[tauri::command]
pub async fn project_drop_vj(
    core: Core<'_>,
    project: Project,
    paths: Vec<PathBuf>,
    layer: String,
    at: DropAt,
) -> Result<DropPlaced> {
    on_core(&core, move |app| {
        app.project_drop_vj(project, &paths, &layer, at)
    })
    .await
}

#[tauri::command]
pub async fn project_add_vj_media(
    core: Core<'_>,
    project: Project,
    paths: Vec<PathBuf>,
) -> Result<DropPlaced> {
    on_core(&core, move |app| app.project_add_vj_media(project, &paths)).await
}
