use super::*;
use crate::Event;

/// How long a lost device is left alone before it is looked for. It outlives the outputs, so that a
/// device that opens and fails at once, over and over, is tried less and less often. A video output
/// whose drawing fails is started again at the same pace.
#[derive(Default)]
pub(crate) struct ReopenPace {
    wait: Duration,
}

impl ReopenPace {
    /// The wait for a device lost after working for `lived`.
    pub(crate) fn lost_after(&mut self, lived: Duration) -> Duration {
        self.wait = if lived >= DEVICE_STEADY {
            Duration::ZERO
        } else {
            (self.wait * 2).clamp(DEVICE_CHECK_INTERVAL, DEVICE_WAIT_MAX)
        };
        self.wait
    }
}

/// The device lane: says once when the programme's device is back after it was lost.
pub(super) struct DeviceLane {
    opened: Instant,
    pace: Arc<Mutex<ReopenPace>>,
    next_check: Option<Instant>,
    announced: bool,
}

impl DeviceLane {
    pub(super) fn new(opened: Instant, pace: Arc<Mutex<ReopenPace>>) -> Self {
        Self {
            opened,
            pace,
            next_check: None,
            announced: false,
        }
    }

    /// Whether to tell the window now. `present` looks for the device, which is not cheap, so it
    /// only runs while the device is lost, at most once an interval.
    pub(super) fn back(
        &mut self,
        lost: bool,
        now: Instant,
        present: impl FnOnce() -> bool,
    ) -> bool {
        if !lost || self.announced {
            return false;
        }
        let next_check = *self.next_check.get_or_insert_with(|| {
            now + self
                .pace
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .lost_after(now.duration_since(self.opened))
        });
        if now < next_check {
            return false;
        }
        self.next_check = Some(now + DEVICE_CHECK_INTERVAL);
        self.announced = present();
        self.announced
    }
}

/// The position lane: a position that did not move is not sent again.
#[derive(Default)]
pub(super) struct PositionLane {
    last: Option<Position>,
}

impl PositionLane {
    pub(super) fn next(&mut self, position: Position) -> Option<Position> {
        (self.last.replace(position) != Some(position)).then_some(position)
    }
}

/// The live lane: a state of the show that did not change is not sent again.
#[derive(Default)]
pub(super) struct LiveLane {
    last: Option<LiveState>,
}

impl LiveLane {
    pub(super) fn next(&mut self, state: LiveState) -> Option<LiveState> {
        if self.last.as_ref() == Some(&state) {
            return None;
        }
        self.last = Some(state.clone());
        Some(state)
    }
}

/// The end lane: tells when the show ran to its end, from the count the output keeps.
pub(super) struct EndLane {
    seen: u64,
}

impl EndLane {
    pub(super) fn new(seen: u64) -> Self {
        Self { seen }
    }

    /// Whether the show ended since the last call.
    pub(super) fn ended(&mut self, count: u64) -> bool {
        std::mem::replace(&mut self.seen, count) != count
    }
}

/// What the end lane does when the show ends: the next timeline becomes the active one, stopped at
/// its start, and the window is told.
#[derive(Clone)]
pub(super) struct Advance {
    pub(super) events: Events,
    pub(super) session: SharedSession,
}

impl Advance {
    pub(super) fn run(&self) {
        let next = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .next_timeline();
        match next {
            Ok(Some(state)) => {
                log::info!("show ended, the next timeline is the active one");
                self.events.emit(Event::TimelineAdvanced(Box::new(state)));
            }
            Ok(None) => log::info!("show ended"),
            Err(err) => log::warn!("show ended, the next timeline could not be selected: {err}"),
        }
    }
}

/// The levels lane: silence is sent once, so the meters know to fall, and then not again.
pub(super) struct LevelsLane {
    /// The previous levels were all silence, which was already sent.
    silent: bool,
}

impl Default for LevelsLane {
    fn default() -> Self {
        Self { silent: true }
    }
}

impl LevelsLane {
    pub(super) fn next(&mut self, peaks: Vec<TrackPeak>) -> Option<Vec<TrackPeak>> {
        let quiet = peaks.iter().all(|track| track.peak == 0.0);
        let due = !(quiet && self.silent);
        self.silent = quiet;
        due.then_some(peaks)
    }
}

#[derive(Default)]
pub(super) struct AudioRoutingLane {
    last: Option<AudioRoutingState>,
}

impl AudioRoutingLane {
    pub(super) fn next(&mut self, state: AudioRoutingState) -> Option<AudioRoutingState> {
        if self.last.as_ref() == Some(&state) {
            return None;
        }
        self.last = Some(state.clone());
        Some(state)
    }
}
