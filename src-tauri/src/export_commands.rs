//! Tauri commands that write the project out as files for other people: the cue sheet and the LTC
//! of a timeline as a WAV file. The work is `xhape_app::export`, on the blocking pool.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use tauri::ipc::Channel;
use xhape_app::export::{LtcOptions, SheetScope};
use xhape_audio::AudioError;
use xhape_engine::cue_sheet::SheetLabels;
use xhape_project::{Project, ProjectError};

#[tauri::command]
pub async fn cue_sheet_export(
    core: crate::Core<'_>,
    project: Project,
    scope: SheetScope,
    labels: SheetLabels,
    path: PathBuf,
) -> Result<(), AudioError> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || {
        core.cue_sheet_export(&project, scope, &labels, &path)
    })
    .await
    .map_err(|err| AudioError::Worker(io::Error::other(err).to_string()))?
}

/// Writes the LTC of the active timeline to a WAV file at `path` (see `App::ltc_export`).
/// `on_progress` hears the fraction done, only for a render that takes over a second. Answers with
/// the frames written.
#[tauri::command]
pub async fn ltc_export(
    core: crate::Core<'_>,
    project: Project,
    path: PathBuf,
    options: Option<LtcOptions>,
    on_progress: Channel<f32>,
) -> Result<u64, ProjectError> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || {
        core.ltc_export(&project, &path, options, |fraction| {
            let _ = on_progress.send(fraction);
        })
    })
    .await
    .map_err(|err| ProjectError::Io(io::Error::other(err)))?
}
