//! Tauri commands for the external timecode the VJ clock shows. The logic is
//! `xhape_app::timecode_in`.

use tauri::ipc::Channel;
use xhape_app::timecode_in::{InputStatus, Source};

/// Sends changes in the reading or input state, opening devices on the watch thread.
#[tauri::command]
pub fn timecode_in_watch(core: crate::Core<'_>, source: Source, on_state: Channel<InputStatus>) {
    let (id, sink) = crate::watch::sink(on_state);
    core.timecode_in_watch(source, id, sink);
}

/// The MIDI inputs MTC can come in on.
#[tauri::command]
pub fn timecode_midi_inputs(core: crate::Core<'_>) -> Result<Vec<String>, String> {
    core.timecode_midi_inputs()
}
