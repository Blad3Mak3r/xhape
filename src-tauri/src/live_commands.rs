//! Tauri commands of the Live view: the cues of the open project and where the show stands.
//!
//! The cue list is derived from the project (see [`xhape_engine::cues`]) and the length of each
//! clip comes from its decoded audio, so these commands run on the blocking pool, where decoding
//! belongs. While an output runs, the same state streams from its live lane
//! (`xhape_app::transport`); these commands serve the time before the first Play, when the playhead
//! is parked in the window and no output reports it.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};

use crate::commands::SharedSession;
use xhape_audio::AudioError;
use xhape_engine::cues::{Cue, LiveState};
use xhape_engine::midi_panic::{self, PanicReport};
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
    blocking(&core, move |app| {
        let timeline = app.active_timeline(&project)?;
        Ok(app.cue_list(&project, timeline).cues().to_vec())
    })
    .await?
}

/// Where the show stands with the transport at `frame`, for when no output runs to say so.
#[tauri::command]
pub async fn live_state(
    core: crate::Core<'_>,
    project: Project,
    frame: u64,
) -> Result<LiveState, AudioError> {
    blocking(&core, move |app| {
        let timeline = app.active_timeline(&project)?;
        Ok(app.cue_list(&project, timeline).state_at(frame))
    })
    .await?
}

/// The ids of the cues of the active timeline that match what the operator typed, best first. The
/// window shows the list and goes to the one picked with the seek of a click on its row.
#[tauri::command]
pub async fn live_search(
    core: crate::Core<'_>,
    project: Project,
    query: String,
) -> Result<Vec<String>, AudioError> {
    blocking(&core, move |app| {
        let timeline = app.active_timeline(&project)?;
        let list = app.cue_list(&project, timeline);
        Ok(xhape_engine::cue_search::search(list.cues(), &query))
    })
    .await?
}

/// Whether the operator has locked the show.
#[tauri::command]
pub fn show_lock_get(core: crate::Core<'_>) -> bool {
    let session = core.session().clone();
    show_lock(&session).load(Ordering::Acquire)
}

/// Locks the show or unlocks it; the answer is the state it is in. Locked, the session refuses to
/// change, open or close the project (see `Session::ensure_editable`), so the shortcuts and the
/// remote control are held back too. The lock is session state: it is not saved and starts off.
#[tauri::command]
pub fn show_lock_set(core: crate::Core<'_>, locked: bool) -> bool {
    let session = core.session().clone();
    show_lock(&session).store(locked, Ordering::Release);
    log::info!("show {}", if locked { "locked" } else { "unlocked" });
    locked
}

fn show_lock(session: &SharedSession) -> Arc<AtomicBool> {
    Arc::clone(
        &session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .show_lock,
    )
}

/// Silences the MIDI gear of the project: All Sound Off, Reset All Controllers and All Notes Off
/// on every channel of every MIDI port it uses. Works with the output stopped; the ports are opened
/// for the burst.
#[tauri::command]
pub async fn midi_panic(app: tauri::AppHandle, project: Project) -> Result<PanicReport, String> {
    let prefs = crate::preferences::get(&app)?;
    tauri::async_runtime::spawn_blocking(move || panic_now(&prefs, &project))
        .await
        .map_err(|err| err.to_string())
}

/// The panic of the open project, for the remote control and the OSC API.
pub(crate) fn panic_from_app(app: &tauri::AppHandle) -> Result<PanicReport, String> {
    let project = crate::core(app)
        .session()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .document()
        .map(|document| document.project)
        .ok_or_else(|| "noProject".to_string())?;
    let prefs = crate::preferences::get(app)?;
    Ok(panic_now(&prefs, &project))
}

/// Sends the panic to the ports `project` uses and logs how it went. Shared by the window's button
/// and the remote control (MIDI, OSC), which has no window to ask.
pub(crate) fn panic_now(prefs: &crate::preferences::Preferences, project: &Project) -> PanicReport {
    let mtc = prefs.resolve(&project.output, false).mtc;
    let report = midi_panic::send(&midi_panic::ports(project, &mtc));
    log::info!(
        "MIDI panic: {} ports silenced ({} through the output), {} failed",
        report.sent,
        report.via_output,
        report.failed.len()
    );
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_show_lock_should_start_off_and_follow_the_flag_of_the_session() {
        let session = SharedSession::default();
        let lock = show_lock(&session);
        assert!(!lock.load(Ordering::Acquire));
        lock.store(true, Ordering::Release);
        assert!(session.lock().unwrap().ensure_editable().is_err());
        assert!(session.lock().unwrap().ensure_not_running().is_ok());
    }
}
