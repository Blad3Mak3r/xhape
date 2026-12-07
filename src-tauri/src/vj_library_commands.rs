//! Tauri commands of the VJ media library. The logic is `xhape_app::vj` (`App::vj_media_library`).

use std::path::PathBuf;

use xhape_project::vj_library::{LibraryKind, LibraryOp, LibraryView};
use xhape_project::{Result, VideoAsset};

use crate::commands::on_core;
use crate::video_commands::{VideoThumbs, hover_thumbs};

#[tauri::command]
pub async fn vj_media_library(
    core: crate::Core<'_>,
    op: LibraryOp,
    query: String,
    kind: LibraryKind,
    favorites: bool,
    scope: Option<PathBuf>,
    legacy: Option<Vec<VideoAsset>>,
) -> Result<LibraryView> {
    on_core(&core, move |app| {
        app.vj_media_library(op, &query, kind, favorites, scope.as_deref(), legacy)
    })
    .await
}

#[tauri::command]
pub async fn vj_library_hover(
    core: crate::Core<'_>,
    path: PathBuf,
    moving: bool,
) -> Result<VideoThumbs> {
    on_core(&core, move |app| {
        app.vj_library_hover(&path, || hover_thumbs(&path, moving))
    })
    .await
}
