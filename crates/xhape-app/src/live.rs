//! The Live view: the cues of the open project and where the show stands, the show lock and the
//! MIDI panic.
//!
//! The cue list is derived from the project (see [`xhape_engine::cues`]) and the length of each
//! clip comes from its decoded audio, so these methods can block on decoding. While an output runs,
//! the same state streams from its live lane (`crate::transport`); these serve the time before the
//! first Play, when the playhead is parked in the window and no output reports it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};

use xhape_audio::AudioError;
use xhape_engine::cues::{Cue, LiveMark, LiveState};
use xhape_engine::midi_panic::{self, PanicReport};
use xhape_project::Project;

use crate::preferences::Preferences;
use crate::{App, SharedSession};

impl App {
    /// The cues of the active timeline, in the order the show reaches them.
    pub fn live_cues(&self, project: &Project) -> Result<Vec<Cue>, AudioError> {
        let timeline = self.active_timeline(project)?;
        Ok(self.cue_list(project, timeline).cues().to_vec())
    }

    /// The markers and regions of the active timeline, for the map of the Live view.
    pub fn live_marks(&self, project: &Project) -> Result<Vec<LiveMark>, AudioError> {
        let timeline = self.active_timeline(project)?;
        Ok(self.cue_list(project, timeline).marks().to_vec())
    }

    /// Where the show stands with the transport at `frame`, for when no output runs to say so.
    pub fn live_state(&self, project: &Project, frame: u64) -> Result<LiveState, AudioError> {
        let timeline = self.active_timeline(project)?;
        Ok(self.cue_list(project, timeline).state_at(frame))
    }

    /// The ids of the cues of the active timeline that match what the operator typed, best first.
    /// The window shows the list and goes to the one picked with the seek of a click on its row.
    pub fn live_search(&self, project: &Project, query: &str) -> Result<Vec<String>, AudioError> {
        let timeline = self.active_timeline(project)?;
        let list = self.cue_list(project, timeline);
        Ok(xhape_engine::cue_search::search(list.cues(), query))
    }

    /// Whether the operator has locked the show.
    pub fn show_lock_get(&self) -> bool {
        show_lock(&self.session).load(Ordering::Acquire)
    }

    /// Locks the show or unlocks it; the answer is the state it is in. Locked, the session refuses to
    /// change, open or close the project (see `Session::ensure_editable`), so the shortcuts and the
    /// remote control are held back too. The lock is session state: it is not saved and starts off.
    pub fn show_lock_set(&self, locked: bool) -> bool {
        show_lock(&self.session).store(locked, Ordering::Release);
        log::info!("show {}", if locked { "locked" } else { "unlocked" });
        locked
    }

    /// Silences the MIDI gear of `project`: All Sound Off, Reset All Controllers and All Notes Off
    /// on every channel of every MIDI port it uses. Works with the output stopped; the ports are
    /// opened for the burst.
    pub fn midi_panic(&self, project: &Project) -> Result<PanicReport, String> {
        Ok(panic_now(&self.preferences_get()?, project))
    }

    /// The panic of the open project, for the remote control and the OSC API.
    pub fn panic_from_open_project(&self) -> Result<PanicReport, String> {
        let project = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .document()
            .map(|document| document.project)
            .ok_or_else(|| "noProject".to_string())?;
        self.midi_panic(&project)
    }
}

fn show_lock(session: &SharedSession) -> Arc<AtomicBool> {
    Arc::clone(
        &session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .show_lock,
    )
}

/// Sends the panic to the ports `project` uses and logs how it went.
fn panic_now(prefs: &Preferences, project: &Project) -> PanicReport {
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
