//! Tauri commands for the project's media: which files it links, which are offline, and how to find,
//! relink or gather them. The logic is `xhape_app::media`; these only reach it.

use std::path::PathBuf;
use std::sync::Arc;

use crate::Core;
use crate::commands::on_core;
use xhape_app::media::{Collected, Relinked};
use xhape_project::media::MediaList;
use xhape_project::{Project, ProjectError, Result};

#[tauri::command]
pub async fn media_list(core: Core<'_>, project: Project) -> Result<MediaList> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.media_list(&project))
        .await
        .map_err(|err| ProjectError::Io(std::io::Error::other(err)))
}

#[tauri::command]
pub async fn media_relink(
    core: Core<'_>,
    project: Project,
    id: String,
    path: PathBuf,
) -> Result<Relinked> {
    on_core(&core, move |app| app.media_relink(project, &id, &path)).await
}

#[tauri::command]
pub async fn media_search_folder(
    core: Core<'_>,
    project: Project,
    folder: PathBuf,
) -> Result<Relinked> {
    on_core(&core, move |app| app.media_search_folder(project, &folder)).await
}

/// Reports its progress as `media-collect-progress` events.
#[tauri::command]
pub async fn media_collect(core: Core<'_>, project: Project) -> Result<Collected> {
    on_core(&core, move |app| app.media_collect(project)).await
}
