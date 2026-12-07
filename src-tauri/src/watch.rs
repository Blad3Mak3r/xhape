//! The Tauri side of the state watches (`xhape_app::watch`): a `Channel` becomes the sink one
//! sends into, and a watch is closed with [`watch_stop`], by the id of its channel.

use std::time::Duration;

use tauri::ipc::{Channel, IpcResponse};

pub use xhape_app::watch::{Changes, Watches};

/// The id of `channel` and a sink that sends into it, which says so when the window is gone.
pub(crate) fn sink<T: IpcResponse + Send + 'static>(
    channel: Channel<T>,
) -> (u32, impl FnMut(T) -> bool + Send + 'static) {
    (channel.id(), move |value| channel.send(value).is_ok())
}

/// Starts a watch that sends down a `Channel`.
pub(crate) trait StartOnChannel {
    /// Calls `poll` every `every` and sends what it answers down `channel`, until [`watch_stop`] or
    /// the channel cannot send any more.
    fn start_on<T: IpcResponse + Send + 'static>(
        &self,
        channel: Channel<T>,
        every: Duration,
        poll: impl FnMut() -> Option<T> + Send + 'static,
    );
}

impl StartOnChannel for Watches {
    fn start_on<T: IpcResponse + Send + 'static>(
        &self,
        channel: Channel<T>,
        every: Duration,
        poll: impl FnMut() -> Option<T> + Send + 'static,
    ) {
        let (id, send) = sink(channel);
        self.start(id, every, poll, send);
    }
}

/// Ends a watch the window opened.
#[tauri::command]
pub fn watch_stop(core: crate::Core<'_>, id: u32) {
    core.watches().stop(id);
}
