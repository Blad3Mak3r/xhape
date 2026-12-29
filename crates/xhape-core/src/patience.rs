//! Asking the system for what may never answer: a drive that is gone, a driver or a service that hangs. The question runs
//! on a thread of its own, which is left behind when it takes too long.

use std::collections::BTreeSet;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// How long the system is waited for: a disk that was asleep or a service that starts takes some seconds.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// How long a thread that was told to end is waited for: closing a device takes less than opening it.
pub const CLOSING: Duration = Duration::from_secs(3);

/// What did not answer in time and still has not, so the next question to it is not waited for.
static SILENT: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn silent() -> MutexGuard<'static, BTreeSet<String>> {
    SILENT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What `work` answers, or `None` when it takes longer than `limit` or could not run. `whom` names what is asked: after a
/// silence, nothing is asked of it again until it answers.
pub fn ask<T: Send + 'static>(
    whom: &str,
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    if silent().contains(whom) {
        return None;
    }
    let (tell, answer) = mpsc::channel();
    thread::Builder::new()
        .name("xhape-ask".into())
        .spawn({
            let whom = whom.to_owned();
            move || {
                let _ = tell.send(work());
                // After the answer: whoever gives up looks for it once more with the lock held.
                silent().remove(&whom);
            }
        })
        .ok()?;
    match answer.recv_timeout(limit) {
        Ok(answer) => Some(answer),
        Err(RecvTimeoutError::Disconnected) => None,
        Err(RecvTimeoutError::Timeout) => {
            let mut silent = silent();
            let late = answer.try_recv().ok();
            if late.is_none() {
                silent.insert(whom.to_owned());
            }
            late
        }
    }
}

/// Waits for `thread` to end, for `limit` at most: one stuck in a driver is left behind, so that closing what it served
/// ends. `None` when it did not.
pub fn join_within<T>(thread: JoinHandle<T>, limit: Duration) -> Option<thread::Result<T>> {
    let end = Instant::now() + limit;
    while !thread.is_finished() {
        if Instant::now() >= end {
            return None;
        }
        thread::sleep(Duration::from_millis(1));
    }
    Some(thread.join())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(50);

    #[test]
    fn a_silence_is_waited_for_once_and_asked_again_after_an_answer() {
        let (answer, stuck) = mpsc::channel::<()>();
        assert_eq!(ask("a drive", SHORT, move || stuck.recv().is_ok()), None);

        let started = Instant::now();
        assert_eq!(ask("a drive", PATIENCE * 3, || true), None);
        assert!(started.elapsed() < PATIENCE, "it was waited for again");
        assert_eq!(ask("another drive", PATIENCE, || true), Some(true));

        answer.send(()).unwrap();
        while silent().contains("a drive") {
            assert!(started.elapsed() < PATIENCE);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(ask("a drive", PATIENCE, || true), Some(true));
    }

    #[test]
    fn a_question_that_panics_should_be_no_answer_and_no_silence() {
        assert_eq!(
            ask("a broken one", PATIENCE, || -> bool { panic!("broken") }),
            None
        );
        assert_eq!(ask("a broken one", PATIENCE, || true), Some(true));
    }

    #[test]
    fn a_thread_that_does_not_end_should_be_left_behind() {
        let (release, held) = mpsc::channel::<()>();
        let thread = thread::spawn(move || {
            let _ = held.recv();
        });
        assert!(join_within(thread, SHORT).is_none());
        drop(release);
        assert!(join_within(thread::spawn(|| {}), PATIENCE).is_some());
    }
}
