//! Tauri commands of the remote control (MIDI, OSC, Art-Net). The logic is `xhape_app::control`.
//! Opening a MIDI port can block, so those commands run off the main thread.

use std::sync::Arc;

use tauri::ipc::Channel;
use xhape_app::control::{ControlPrefs, ControlView};
use xhape_engine::control::KeyMsg;

async fn blocking<T: Send + 'static>(op: impl FnOnce() -> T + Send + 'static) -> T {
    tauri::async_runtime::spawn_blocking(op)
        .await
        .expect("the remote control task panicked")
}

#[tauri::command]
pub async fn control_get(core: crate::Core<'_>) -> Result<ControlView, String> {
    let core = Arc::clone(&core);
    Ok(blocking(move || core.control_view()).await)
}

/// Sends the view down `on_view` whenever it changes, until [`crate::watch::watch_stop`].
#[tauri::command]
pub fn control_watch(core: crate::Core<'_>, on_view: Channel<ControlView>) {
    let (id, send) = crate::watch::sink(on_view);
    core.control_watch(id, send);
}

/// Keeps `prefs`, opens the inputs they ask for and answers with how that went.
#[tauri::command]
pub async fn control_set(
    core: crate::Core<'_>,
    prefs: ControlPrefs,
) -> Result<ControlView, String> {
    let core = Arc::clone(&core);
    Ok(blocking(move || core.control_set(prefs)).await)
}

/// A key the window heard in a VJ show, pressed or let go, for the mappings (or to learn).
#[tauri::command]
pub fn control_key(core: crate::Core<'_>, key: KeyMsg) {
    core.control_key(key);
}

/// Starts or cancels waiting for a trigger to learn.
#[tauri::command]
pub fn control_learn(core: crate::Core<'_>, on: bool) {
    core.control_learn(on);
}
