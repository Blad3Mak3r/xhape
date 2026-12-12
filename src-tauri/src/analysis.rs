//! Tauri command of the audio analysis the VJ grid's modulation listens to. The analysis is
//! `xhape_app::analysis`.

use tauri::ipc::Channel;
use xhape_app::analysis::Levels;

/// Sends the analysis levels and source state when they change, up to 15 times a second.
#[tauri::command]
pub fn vj_analysis_watch(core: crate::Core<'_>, on_state: Channel<Levels>) {
    let (id, sink) = crate::watch::sink(on_state);
    core.vj_analysis_watch(id, sink);
}
