//! The recent-shows commands: the list is `xhape_app`'s, these only reach it.
use std::{path::PathBuf, sync::Arc};

use xhape_app::recents::RecentShow;
use xhape_project::ProjectError;

#[tauri::command]
pub async fn recents_list(
    core: tauri::State<'_, Arc<xhape_app::App>>,
) -> Result<Vec<RecentShow>, ProjectError> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.recents_list())
        .await
        .map_err(|err| ProjectError::Io(std::io::Error::other(err)))
}

#[tauri::command]
pub fn recents_forget(core: tauri::State<'_, Arc<xhape_app::App>>, path: PathBuf) {
    core.recents_forget(&path);
}
