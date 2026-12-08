//! The Tauri side of the state watches (`xhape_app::watch`): a `Channel` becomes the sink one
//! sends into, and a watch is closed with [`watch_stop`], by the id of its channel.

use tauri::ipc::{Channel, IpcResponse};

/// The id of `channel` and a sink that sends into it, which says so when the window is gone.
pub(crate) fn sink<T: IpcResponse + Send + 'static>(
    channel: Channel<T>,
) -> (u32, impl FnMut(T) -> bool + Send + 'static) {
    (channel.id(), move |value| channel.send(value).is_ok())
}

/// Ends a watch the window opened.
#[tauri::command]
pub fn watch_stop(core: crate::Core<'_>, id: u32) {
    core.watches().stop(id);
}
