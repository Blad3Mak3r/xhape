//! Where a monitor thread's time goes, counted on the thread that renders (each stream renders
//! synchronously on its own), so `vj_frames_watch` can log it. Diagnostics only.

use std::cell::RefCell;
use std::time::Duration;

/// What one monitor thread did since [`take`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MonitorTrace {
    /// Time spent waiting for the monitor or preview lock.
    pub lock_wait: Duration,
    /// Time in the GPU capture and its readback (the wait included when the caller asked for it).
    pub readback: Duration,
    /// Pictures served from the fresh-picture cache.
    pub cached: u32,
    /// Pictures that came from the GPU readback.
    pub gpu: u32,
    /// Pictures from the CPU composite.
    pub cpu: u32,
    /// Decoded pictures the monitors' GPU read in place from the decoder's texture.
    pub shared: u32,
    /// Decoded pictures the monitors' GPU could not open, which were copied to memory.
    pub copied: u32,
}

thread_local! {
    static TRACE: RefCell<MonitorTrace> = RefCell::new(MonitorTrace::default());
}

/// Adds the time spent acquiring a lock.
pub(super) fn lock_waited(wait: Duration) {
    TRACE.with_borrow_mut(|trace| trace.lock_wait += wait);
}

/// Adds the time spent drawing on the GPU and reading the picture back.
pub(super) fn read_back(time: Duration) {
    TRACE.with_borrow_mut(|trace| trace.readback += time);
}

/// Counts a picture served from the cache.
pub(super) fn cached() {
    TRACE.with_borrow_mut(|trace| trace.cached += 1);
}

/// Counts a picture drawn on the GPU.
pub(super) fn gpu() {
    TRACE.with_borrow_mut(|trace| trace.gpu += 1);
}

/// Counts a picture drawn on the CPU.
pub(super) fn cpu() {
    TRACE.with_borrow_mut(|trace| trace.cpu += 1);
}

/// Counts the shared pictures a monitor's GPU opened in place and the ones it had to copy.
pub(super) fn shared(opened: u32, copied: u32) {
    TRACE.with_borrow_mut(|trace| {
        trace.shared += opened;
        trace.copied += copied;
    });
}

/// Returns this thread's counters and resets them.
pub(crate) fn take() -> MonitorTrace {
    TRACE.with_borrow_mut(std::mem::take)
}
