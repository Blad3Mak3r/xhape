//! State the UI used to ask for on a timer, pushed instead: a thread reads the state at a pace and
//! hands it to a sink only when it differs from what it sent last. A watch is opened with the id of
//! the stream it sends on and closed with [`Watches::stop`] by that id.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

/// The watches that run, by the id of the stream each sends on.
#[derive(Default)]
pub struct Watches(Mutex<HashMap<u32, Arc<AtomicBool>>>);

impl Watches {
    /// Calls `poll` every `every` on a thread of its own and hands what it answers to `sink`, until
    /// [`Self::stop`] or `sink` says the receiver is gone by answering `false`.
    pub fn start<T: Send + 'static>(
        &self,
        id: u32,
        every: Duration,
        mut poll: impl FnMut() -> Option<T> + Send + 'static,
        mut sink: impl FnMut(T) -> bool + Send + 'static,
    ) {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let spawned = thread::Builder::new()
            .name("xhape-watch".into())
            .spawn(move || {
                while !flag.load(Ordering::Relaxed) {
                    if let Some(value) = poll()
                        && !sink(value)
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

    /// Ends the watch that sends on stream `id`.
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

/// A place to send what a lane or a stream produces; answers `false` when nobody receives any more.
pub type Sink<T> = Arc<dyn Fn(T) -> bool + Send + Sync>;

/// Remembers what was sent last, so that a state that did not change is not sent again.
pub struct Changes<T>(Option<T>);

impl<T> Default for Changes<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: PartialEq + Clone> Changes<T> {
    /// `state` when it is the first or differs from the last one given.
    pub fn next(&mut self, state: T) -> Option<T> {
        if self.0.as_ref() == Some(&state) {
            return None;
        }
        self.0 = Some(state.clone());
        Some(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_watch_should_send_what_changed_until_stopped() {
        let watches = Watches::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut n = 0;
        watches.start(
            7,
            Duration::from_millis(1),
            move || {
                n += 1;
                Some(n)
            },
            move |v| tx.send(v).is_ok(),
        );
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)), Ok(1));
        watches.stop(7);
        while rx.recv_timeout(Duration::from_millis(50)).is_ok() {}
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn a_watch_should_end_when_the_receiver_is_gone() {
        let watches = Watches::default();
        let (tx, rx) = std::sync::mpsc::channel::<u8>();
        drop(rx);
        let polled = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&polled);
        // Goes away with the thread of the watch, however late that starts.
        let (running, ended) = std::sync::mpsc::channel::<()>();
        watches.start(
            8,
            Duration::from_millis(1),
            move || {
                let _alive = &running;
                counted.fetch_add(1, Ordering::SeqCst);
                Some(1)
            },
            move |v| tx.send(v).is_ok(),
        );
        assert_eq!(
            ended.recv_timeout(Duration::from_secs(10)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
        assert_eq!(polled.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn changes_should_send_the_first_state() {
        assert_eq!(Changes::default().next(1), Some(1));
    }

    #[test]
    fn changes_should_not_repeat_a_state_that_did_not_change() {
        let mut changes = Changes::default();
        changes.next(1);
        assert_eq!(changes.next(1), None);
        assert_eq!(changes.next(2), Some(2));
        assert_eq!(changes.next(2), None);
        assert_eq!(changes.next(1), Some(1));
    }
}
