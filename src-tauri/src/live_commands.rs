//! Tauri commands of the Live view: the cues of the open project and where the show stands. The
//! logic is `xhape_app::live`; decoding belongs on the blocking pool, so these run there.

use std::io;
use std::sync::Arc;

use xhape_audio::AudioError;
use xhape_engine::cues::{Cue, LiveState};
use xhape_engine::midi_panic::PanicReport;
use xhape_project::Project;

async fn blocking<T: Send + 'static>(
    core: &crate::Core<'_>,
    work: impl FnOnce(&xhape_app::App) -> T + Send + 'static,
) -> Result<T, AudioError> {
    let core = Arc::clone(core);
    tauri::async_runtime::spawn_blocking(move || work(&core))
        .await
        .map_err(|err| AudioError::Worker(io::Error::other(err).to_string()))
}

/// The cues of the active timeline, in the order the show reaches them.
#[tauri::command]
pub async fn live_cues(core: crate::Core<'_>, project: Project) -> Result<Vec<Cue>, AudioError> {
    blocking(&core, move |app| app.live_cues(&project)).await?
}

/// Where the show stands with the transport at `frame`, for when no output runs to say so.
#[tauri::command]
pub async fn live_state(
    core: crate::Core<'_>,
    project: Project,
    frame: u64,
) -> Result<LiveState, AudioError> {
    blocking(&core, move |app| app.live_state(&project, frame)).await?
}

/// The ids of the cues of the active timeline that match what the operator typed, best first.
#[tauri::command]
pub async fn live_search(
    core: crate::Core<'_>,
    project: Project,
    query: String,
) -> Result<Vec<String>, AudioError> {
    blocking(&core, move |app| app.live_search(&project, &query)).await?
}

/// Whether the operator has locked the show.
#[tauri::command]
pub fn show_lock_get(core: crate::Core<'_>) -> bool {
    core.show_lock_get()
}

/// Locks the show or unlocks it; the answer is the state it is in.
#[tauri::command]
pub fn show_lock_set(core: crate::Core<'_>, locked: bool) -> bool {
    core.show_lock_set(locked)
}

/// Silences the MIDI gear of the project (see `App::midi_panic`).
#[tauri::command]
pub async fn midi_panic(core: crate::Core<'_>, project: Project) -> Result<PanicReport, String> {
    let core = Arc::clone(&core);
    tauri::async_runtime::spawn_blocking(move || core.midi_panic(&project))
        .await
        .map_err(|err| err.to_string())?
}
