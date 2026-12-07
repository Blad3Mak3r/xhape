//! State the window used to ask for on a timer, pushed instead: a thread reads the state at a pace
//! and sends it down a [`Channel`] only when it differs from what it sent last. The window opens a
//! watch with a `*_watch` command and closes it with [`watch_stop`], by the id of its channel.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use tauri::State;
use tauri::ipc::{Channel, IpcResponse};

/// The watches that run, by the id of the channel each sends on.
#[derive(Default)]
pub struct Watches(Mutex<HashMap<u32, Arc<AtomicBool>>>);

impl Watches {
    /// Calls `next` every `every` on a thread of its own and sends what it answers, until
    /// [`Self::stop`] or the channel cannot send any more.
    pub fn start<T: IpcResponse + Send + 'static>(
        &self,
        channel: Channel<T>,
        every: Duration,
        mut next: impl FnMut() -> Option<T> + Send + 'static,
    ) {
        let stop = Arc::new(AtomicBool::new(false));
        let id = channel.id();
        let flag = Arc::clone(&stop);
        let spawned = thread::Builder::new()
            .name("xhape-watch".into())
            .spawn(move || {
                while !flag.load(Ordering::Relaxed) {
                    if let Some(value) = next()
                        && channel.send(value).is_err()
                    {
                        break;
                    }
                    thread::sleep(every);
                }
            });
        if spawned.is_ok() {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(id, stop);
        }
    }

    /// Ends the watch that sends on channel `id`.
    pub fn stop(&self, id: u32) {
        if let Some(stop) = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id)
        {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

pub use xhape_app::watch::Changes;

/// Ends a watch the window opened.
#[tauri::command]
pub fn watch_stop(watches: State<'_, Watches>, id: u32) {
    watches.stop(id);
}
