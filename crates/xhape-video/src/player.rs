use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::decode::{Decoding, Frame, VideoError, VideoFile, VideoInfo};
use crate::reverse::Reverse;

/// What the decoding thread did, counted for the `xhape-log` lane to write: the thread never logs.
#[derive(Debug, Default)]
pub struct PlayerStats {
    /// Frames handed to `latest`.
    pub decoded: AtomicU64,
    /// Requests dropped because a newer one arrived before they were decoded.
    pub skipped: AtomicU64,
    /// Requests that failed to decode (past the end, a damaged file).
    pub errors: AtomicU64,
    /// Where the frames are decoded now: it changes to the CPU when the GPU fails.
    pub decoding: Mutex<Decoding>,
    /// Time spent in `VideoFile::frame` (decode and conversion) by the frames that decoded.
    timing: TimingCounters,
}

/// How long the frames decoded since the last [`PlayerStats::take_timing`] took.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DecodeTiming {
    pub frames: u64,
    pub total_nanos: u64,
    pub max_nanos: u64,
    /// Of `total_nanos`, the GPU-to-memory copy of hardware-decoded frames.
    pub transfer_nanos: u64,
    pub transfer_max_nanos: u64,
    /// Seek attempts and source pictures consumed (DXV: packets visited).
    pub seeks: u64,
    pub source_pictures: u64,
    /// Requests queued, superseded before decoding, and failed during this interval.
    pub requests: u64,
    pub coalesced: u64,
    pub errors: u64,
    /// Observations at deck reads, not unique frames or presentation refreshes.
    pub exact: u64,
    pub stale: u64,
    pub missing: u64,
    /// Absolute source-index difference, including intentional seeks and loop boundaries.
    pub max_distance: u64,
}

#[derive(Debug, Default)]
struct TimingCounters {
    frames: AtomicU64,
    total_nanos: AtomicU64,
    max_nanos: AtomicU64,
    transfer_nanos: AtomicU64,
    transfer_max_nanos: AtomicU64,
    seeks: AtomicU64,
    source_pictures: AtomicU64,
    requests: AtomicU64,
    coalesced: AtomicU64,
    errors: AtomicU64,
    exact: AtomicU64,
    stale: AtomicU64,
    missing: AtomicU64,
    max_distance: AtomicU64,
}

impl PlayerStats {
    /// Counts a frame that took `nanos` to decode, `transfer` of them copying it from the GPU.
    fn record_decode(&self, nanos: u64, transfer: u64) {
        self.timing
            .transfer_nanos
            .fetch_add(transfer, Ordering::Relaxed);
        self.timing
            .transfer_max_nanos
            .fetch_max(transfer, Ordering::Relaxed);
        self.timing.frames.fetch_add(1, Ordering::Relaxed);
        self.timing.total_nanos.fetch_add(nanos, Ordering::Relaxed);
        self.timing.max_nanos.fetch_max(nanos, Ordering::Relaxed);
    }

    fn record_delivery(&self, requested: u64, delivered: Option<u64>) {
        match delivered {
            None => {
                self.timing.missing.fetch_add(1, Ordering::Relaxed);
            }
            Some(index) if index == requested => {
                self.timing.exact.fetch_add(1, Ordering::Relaxed);
            }
            Some(index) => {
                self.timing.stale.fetch_add(1, Ordering::Relaxed);
                self.timing
                    .max_distance
                    .fetch_max(index.abs_diff(requested), Ordering::Relaxed);
            }
        }
    }

    /// The decode timing since the last call, which starts counting again from zero.
    pub fn take_timing(&self) -> DecodeTiming {
        DecodeTiming {
            frames: self.timing.frames.swap(0, Ordering::Relaxed),
            total_nanos: self.timing.total_nanos.swap(0, Ordering::Relaxed),
            max_nanos: self.timing.max_nanos.swap(0, Ordering::Relaxed),
            transfer_nanos: self.timing.transfer_nanos.swap(0, Ordering::Relaxed),
            transfer_max_nanos: self.timing.transfer_max_nanos.swap(0, Ordering::Relaxed),
            seeks: self.timing.seeks.swap(0, Ordering::Relaxed),
            source_pictures: self.timing.source_pictures.swap(0, Ordering::Relaxed),
            requests: self.timing.requests.swap(0, Ordering::Relaxed),
            coalesced: self.timing.coalesced.swap(0, Ordering::Relaxed),
            errors: self.timing.errors.swap(0, Ordering::Relaxed),
            exact: self.timing.exact.swap(0, Ordering::Relaxed),
            stale: self.timing.stale.swap(0, Ordering::Relaxed),
            missing: self.timing.missing.swap(0, Ordering::Relaxed),
            max_distance: self.timing.max_distance.swap(0, Ordering::Relaxed),
        }
    }
}

/// How far a player has got opening its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerState {
    /// FFmpeg is still opening the file.
    Pending,
    /// The file is open: [`VideoPlayer::info`] answers and frames are decoded.
    Ready,
    /// The file could not be opened, or decoding it broke down for good.
    Failed,
}

// Tests always unwind, so only this notices a profile that would close the app instead of reopening the file.
#[cfg(not(panic = "unwind"))]
compile_error!("a decoder that panics must not close the app: build with panic = \"unwind\"");

/// How many times a file is opened again after decoding it panicked.
const REOPENS: usize = 3;

/// How long a player that is dropped waits for the frame its thread is on: a file on a drive that does not answer never
/// gives it, and the thread then ends by itself.
const LAST_FRAME: Duration = Duration::from_millis(200);

/// Runs `work`; `false` when it panicked, which counts as a decoding error.
fn survive(stats: &PlayerStats, work: impl FnOnce()) -> bool {
    // What is shared is atomics and locks whose poison is ignored; the file is dropped with the panic.
    let fine = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_ok();
    if !fine {
        stats.errors.fetch_add(1, Ordering::Relaxed);
        stats.timing.errors.fetch_add(1, Ordering::Relaxed);
    }
    fine
}

/// What a player's thread is asked.
enum Request {
    Frame(u64),
    /// Let go of the pictures kept for reverse play.
    Clear,
}

/// Decodes one video file on a thread of its own. The caller asks for the frame the clock is at
/// ([`VideoPlayer::request`]) and reads the newest decoded one ([`VideoPlayer::latest`]); only the
/// newest request is decoded, so a slow decode drops frames instead of falling behind the clock.
pub struct VideoPlayer {
    requests: Option<Sender<Request>>,
    latest: Arc<Mutex<Option<Arc<Frame>>>>,
    stats: Arc<PlayerStats>,
    /// What the thread found when it opened the file; empty while it is still opening.
    opened: Arc<OnceLock<Result<VideoInfo, VideoError>>>,
    path: PathBuf,
    asset: String,
    thread: Option<JoinHandle<()>>,
}

impl VideoPlayer {
    /// Starts the thread that opens the file (FFmpeg's state stays there) and returns at once:
    /// the open can take long, and this is called on the render path. See [`state`](Self::state).
    pub fn start(path: impl Into<PathBuf>) -> std::io::Result<Self> {
        let path = path.into();
        let (requests, inbox) = mpsc::channel();
        let opened = Arc::new(OnceLock::new());
        let latest = Arc::new(Mutex::new(None));
        let stats = Arc::new(PlayerStats::default());
        let thread = thread::Builder::new().name("xhape-video".into()).spawn({
            let latest = Arc::clone(&latest);
            let stats = Arc::clone(&stats);
            let opened = Arc::clone(&opened);
            let path = path.clone();
            move || {
                // A panic (it is in the log, by the hook of the app) must not leave a frozen picture for the rest of
                // the show: the file is opened again, a few times at most.
                for _ in 0..=REOPENS {
                    match VideoFile::open_accelerated(&path) {
                        Ok(file) => {
                            *stats
                                .decoding
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner) = file.decoding();
                            let _ = opened.set(Ok(file.info().clone()));
                            if survive(&stats, || run(file, &inbox, &latest, &stats)) {
                                return;
                            }
                        }
                        Err(err) => {
                            let _ = opened.set(Err(err));
                            return;
                        }
                    }
                }
            }
        })?;
        Ok(Self {
            requests: Some(requests),
            latest,
            stats,
            opened,
            path,
            asset: String::new(),
            thread: Some(thread),
        })
    }

    /// Whether the file is open yet. Never blocks.
    pub fn state(&self) -> PlayerState {
        // Read before the result: a thread that ended has left its result behind.
        let ended = self.thread.as_ref().is_some_and(JoinHandle::is_finished);
        match self.opened.get() {
            // The thread only ends before the player when decoding failed for good.
            Some(Ok(_)) if ended => PlayerState::Failed,
            Some(Ok(_)) => PlayerState::Ready,
            Some(Err(_)) => PlayerState::Failed,
            // The thread ended without a word: it panicked while opening.
            None if ended => PlayerState::Failed,
            None => PlayerState::Pending,
        }
    }

    /// What the file holds, `None` until it is open (or if it never opens).
    pub fn info(&self) -> Option<&VideoInfo> {
        self.opened.get()?.as_ref().ok()
    }

    /// The file this player opens.
    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    /// Drops the newest decoded frame, so a player taken back after a while does not show the
    /// place it stopped at before the frame asked for is decoded.
    pub fn forget(&self) {
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner) = None;
        if let Some(requests) = &self.requests {
            let _ = requests.send(Request::Clear);
        }
    }

    /// Labels the player with the video asset id it plays, for [`crate::VideoDeck`].
    pub fn for_asset(mut self, asset: &str) -> Self {
        asset.clone_into(&mut self.asset);
        self
    }

    /// The asset id given with [`for_asset`](Self::for_asset); empty otherwise.
    pub fn asset(&self) -> &str {
        &self.asset
    }

    /// Asks for the frame at `index` (see [`crate::source_frame`]). Never blocks.
    pub fn request(&self, index: u64) {
        // The thread only stops when this player is dropped.
        if let Some(requests) = &self.requests
            && requests.send(Request::Frame(index)).is_ok()
        {
            self.stats.timing.requests.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The newest frame decoded, `None` until the first one is ready.
    pub fn latest(&self) -> Option<Arc<Frame>> {
        self.latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Ask for the clock's frame and sample what is actually available to the deck.
    pub(crate) fn request_latest(&self, index: u64) -> Option<Arc<Frame>> {
        self.request(index);
        let frame = self.latest();
        self.stats
            .record_delivery(index, frame.as_ref().map(|frame| frame.index));
        frame
    }

    pub fn stats(&self) -> &PlayerStats {
        &self.stats
    }

    /// Where its frames are decoded now.
    pub fn decoding(&self) -> Decoding {
        *self
            .stats
            .decoding
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        // Closing the channel ends the thread's loop.
        self.requests = None;
        if let Some(thread) = self.thread.take() {
            xhape_core::patience::join_within(thread, LAST_FRAME);
        }
    }
}

fn run(
    mut file: VideoFile,
    inbox: &Receiver<Request>,
    latest: &Mutex<Option<Arc<Frame>>>,
    stats: &PlayerStats,
) {
    let rate = file.info().rate;
    let mut reverse = Reverse::new(f64::from(rate.num) / f64::from(rate.den.max(1)));
    let backwards = crate::reverse::interframe(&file.info().codec) && !file.is_direct();
    loop {
        let request = match inbox.try_recv() {
            Ok(request) => request,
            Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {
                // Nothing asked: fill the pictures a reverse play will want next.
                if backwards && reverse.prefetch(&mut file) {
                    record_work(&mut file, stats);
                    continue;
                }
                match inbox.recv() {
                    Ok(request) => request,
                    Err(_) => break,
                }
            }
        };
        let Request::Frame(mut index) = request else {
            reverse.clear();
            continue;
        };
        // Only the newest request matters: the clock has moved past the others.
        for newer in inbox.try_iter() {
            match newer {
                Request::Frame(newer) => {
                    index = newer;
                    stats.skipped.fetch_add(1, Ordering::Relaxed);
                    stats.timing.coalesced.fetch_add(1, Ordering::Relaxed);
                }
                Request::Clear => reverse.clear(),
            }
        }
        let shown = latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|frame| frame.index);
        if shown == Some(index) {
            continue;
        }
        let started = Instant::now();
        let kept = if backwards {
            reverse.read(&mut file, index)
        } else {
            None
        };
        let decoded = kept.unwrap_or_else(|| file.frame(index));
        record_work(&mut file, stats);
        let nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        *stats
            .decoding
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = file.decoding();
        match decoded {
            Ok(frame) => {
                *latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(frame));
                stats.decoded.fetch_add(1, Ordering::Relaxed);
                stats.record_decode(nanos, file.transfer_nanos());
            }
            Err(_) => {
                stats.errors.fetch_add(1, Ordering::Relaxed);
                stats.timing.errors.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// Counts the seeks and pictures the file went through since the last call.
fn record_work(file: &mut VideoFile, stats: &PlayerStats) {
    let (seeks, pictures) = file.take_decode_work();
    stats.timing.seeks.fetch_add(seeks, Ordering::Relaxed);
    stats
        .timing
        .source_pictures
        .fetch_add(pictures, Ordering::Relaxed);
}

#[cfg(test)]
impl VideoPlayer {
    /// A player whose file never finishes opening, for tests that must not need FFmpeg.
    pub(crate) fn pending(asset: &str) -> Self {
        Self {
            requests: None,
            latest: Arc::default(),
            stats: Arc::default(),
            opened: Arc::default(),
            path: PathBuf::new(),
            asset: asset.to_owned(),
            thread: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_while_decoding_should_be_counted_and_leave_the_thread_alive() {
        let stats = PlayerStats::default();
        assert!(survive(&stats, || ()));
        assert!(!survive(&stats, || panic!("a broken packet")));
        assert_eq!(stats.errors.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_player_whose_thread_gave_up_should_have_failed() {
        let info = VideoFile::open(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/gray25.mp4"
        )))
        .unwrap()
        .info()
        .clone();
        let mut player = VideoPlayer::pending("v1");
        let _ = player.opened.set(Ok(info));
        assert_eq!(player.state(), PlayerState::Ready);
        let thread = thread::spawn(|| ());
        while !thread.is_finished() {
            thread::yield_now();
        }
        player.thread = Some(thread);
        assert_eq!(player.state(), PlayerState::Failed);
    }

    #[test]
    fn delivery_observations_distinguish_exact_stale_and_missing() {
        let stats = PlayerStats::default();
        stats.record_delivery(20, None);
        stats.record_delivery(20, Some(20));
        stats.record_delivery(24, Some(20));
        stats.record_delivery(12, Some(20));
        assert_eq!(
            stats.take_timing(),
            DecodeTiming {
                exact: 1,
                stale: 2,
                missing: 1,
                max_distance: 8,
                ..Default::default()
            }
        );
        assert_eq!(stats.take_timing(), DecodeTiming::default());
    }

    #[test]
    fn timing_is_read_and_reset() {
        let stats = PlayerStats::default();
        stats.record_decode(4_000_000, 1_000_000);
        stats.record_decode(10_000_000, 3_000_000);
        assert_eq!(
            stats.take_timing(),
            DecodeTiming {
                frames: 2,
                total_nanos: 14_000_000,
                max_nanos: 10_000_000,
                transfer_nanos: 4_000_000,
                transfer_max_nanos: 3_000_000,
                ..Default::default()
            }
        );
        assert_eq!(stats.take_timing(), DecodeTiming::default());
    }
}
