//! What of the grid's modulation still needs the VJ grid (S1.7): the composition's clock and the
//! watch of the modulated values. The modulator itself and the sound timer are
//! `xhape_app::modulation`.

use std::sync::{Arc, PoisonError};
use std::time::Duration;

use tauri::ipc::Channel;
use xhape_project::vj_modulation::{Clock, Values};

use crate::commands::SharedSession;
use crate::vj_commands::SharedGrid;
use crate::watch::{Changes, StartOnChannel};

pub(crate) use xhape_app::modulation::{Modulation, SharedModulation, wake};

/// The composition's clock now: its seconds and the beats it has counted.
pub fn clock(session: &SharedSession, grid: &SharedGrid) -> Clock {
    let bpm = session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .tempo_bpm();
    let mut grid = grid.lock().unwrap_or_else(PoisonError::into_inner);
    let seconds = grid.now().as_secs_f64();
    Clock {
        seconds,
        beats: grid.beats(bpm),
    }
}

/// The modulated values of the grid now, for the inspector to mark on its controls; empty outside
/// a VJ project or when nothing is modulated.
#[tauri::command]
pub fn vj_modulation_watch(
    core: crate::Core<'_>,
    grid: tauri::State<'_, SharedGrid>,
    on_state: Channel<Values>,
) {
    let session = Arc::clone(core.session());
    let (grid, modulation) = (Arc::clone(&grid), Arc::clone(core.modulation()));
    let mut changes = Changes::default();
    core.watches()
        .start_on(on_state, Duration::from_millis(33), move || {
            changes.next(values(&session, &grid, &modulation))
        });
}

fn values(session: &SharedSession, grid: &SharedGrid, modulation: &Modulation) -> Values {
    let Some(vj) = session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .grid_shared()
    else {
        return Values::default();
    };
    if !vj.is_modulated() {
        return Values::default();
    }
    modulation.values(&vj, clock(session, grid))
}
