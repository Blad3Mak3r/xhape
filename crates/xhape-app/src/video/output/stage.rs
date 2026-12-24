//! The frames of the show that are drawn once for every screen, NDI or Spout source and recording
//! that shares a GPU device (see [`Screen::show_frame`]). The first that needs a frame makes it, and
//! the others show it when that does not disturb their own pace (see [`Pace`]).

use super::*;
use xhape_render::FrameId;

/// The oldest a frame made for another screen is shown: less than a refresh at 60 Hz.
const OLDEST: Duration = Duration::from_millis(12);
/// A frame this young is shown whatever its pace: how much it moves in time is not seen as a stutter.
const JITTER: Duration = Duration::from_millis(4);
/// How many refreshes in a row the frames of the others must come at one distance before a screen
/// moves to it, which it does in one step.
const STEADY: u32 = 30;
/// How much that distance may change meanwhile, and from one refresh to the next afterwards.
const DRIFT: Duration = Duration::from_millis(2);

/// How a screen follows the frames that others make. It takes them only at a steady age: two displays
/// at one rate are a fixed distance apart and end up showing the same frames, while a screen at
/// another rate goes on making its own, with those of the others that happen to fall on its time.
#[derive(Default)]
pub(crate) struct Pace {
    /// The last frame shown.
    shown: u64,
    /// The age the frames of the others come at, and for how many refreshes they have.
    offered: Duration,
    steady: u32,
}

impl Pace {
    /// Whether to show the frame `count`, made `age` ago; if not, the screen makes its own now.
    fn takes(&mut self, count: u64, age: Duration) -> bool {
        if count == self.shown || age > OLDEST {
            self.steady = 0;
        } else {
            if age.abs_diff(self.offered) > DRIFT {
                (self.offered, self.steady) = (age, 0);
            } else if self.steady < STEADY {
                self.steady += 1;
            } else {
                // Two clocks are never quite the same: the distance is followed as it drifts.
                self.offered = age;
            }
            if age <= JITTER || self.steady >= STEADY {
                self.shown = count;
                return true;
            }
        }
        false
    }
}

/// The last frame made.
struct Made {
    at: Instant,
    id: FrameId,
    size: (u32, u32),
    frame: Arc<GridFrame>,
}

#[derive(Default)]
pub(crate) struct Stage(Mutex<Option<Made>>);

impl Stage {
    /// The frame to show now of `show` (see [`show_of`]) in a composition of `size`: the last one
    /// made, when `pace` takes it, or what `make` gives, told how many seconds have passed since the
    /// frame before. That is of any screen: the effects with a history have one for all of them.
    pub(crate) fn frame(
        &self,
        pace: &mut Pace,
        show: u64,
        size: (u32, u32),
        make: impl FnOnce(f32) -> Arc<GridFrame>,
    ) -> (FrameId, Arc<GridFrame>) {
        // Held while a frame is made, so a screen that comes meanwhile waits for it.
        let mut last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if let Some(last) = last.as_ref()
            && (last.id.show, last.size) == (show, size)
            && pace.takes(last.id.count, now.duration_since(last.at))
        {
            return (last.id, Arc::clone(&last.frame));
        }
        let dt = last
            .as_ref()
            .map_or(1.0 / 60.0, |last| now.duration_since(last.at).as_secs_f32());
        let count = last.as_ref().map_or(0, |last| last.id.count) + 1;
        let id = FrameId { show, count };
        let frame = make(dt);
        pace.shown = count;
        *last = Some(Made {
            at: now,
            id,
            size,
            frame: Arc::clone(&frame),
        });
        (id, frame)
    }
}

/// What tells the frames of one state of the project from those of another.
pub(crate) fn show_of(session: &xhape_project::Session) -> u64 {
    let mut hasher = DefaultHasher::new();
    (session.document_id(), session.revision()).hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Screens that refresh each `period` ms from `phase` ms for `seconds`: how many frames were
    /// made, and how many times in the last half the age of what a screen shows changed from one
    /// refresh to the next by more than [`JITTER`].
    fn simulate(screens: &[(f64, f64)], seconds: f64) -> (u64, u32) {
        let mut refreshes: Vec<(f64, usize)> = screens
            .iter()
            .enumerate()
            .flat_map(|(at, &(period, phase))| {
                (0..(seconds * 1000.0 / period) as u32)
                    .map(move |n| (phase + period * f64::from(n), at))
            })
            .collect();
        refreshes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut paces: Vec<Pace> = screens.iter().map(|_| Pace::default()).collect();
        let mut ages = vec![0.0; screens.len()];
        let (mut count, mut made_at, mut stutters) = (0, f64::MIN, 0);
        for (now, at) in refreshes {
            let age = now - made_at;
            let taken = count > 0
                && age < 1000.0
                && paces[at].takes(count, Duration::from_secs_f64(age / 1000.0));
            if !taken {
                count += 1;
                made_at = now;
                paces[at].shown = count;
            }
            let age = now - made_at;
            let changed = (age - ages[at]).abs() > JITTER.as_secs_f64() * 1000.0 + 0.01;
            stutters += u32::from(changed && now > seconds * 500.0);
            ages[at] = age;
        }
        (count, stutters)
    }

    #[test]
    fn screens_at_one_rate_should_end_up_on_the_same_frames() {
        let period = 1000.0 / 60.0;
        for phase in [0.1, 3.0, 8.0, 11.0, 15.0] {
            let (made, stutters) = simulate(&[(period, 0.0), (period, phase)], 10.0);
            assert!(
                made < 600 + 70,
                "{phase} ms apart: {made} for 600 refreshes"
            );
            assert_eq!(stutters, 0, "{phase} ms apart");
        }
        let (made, _) = simulate(&[(period, 0.0), (period, 5.0), (period, 11.0)], 10.0);
        assert!(made < 600 + 140, "three screens: {made}");
    }

    #[test]
    fn a_screen_at_another_rate_should_keep_its_pace() {
        for other in [1000.0 / 144.0, 20.0, 40.0] {
            let (_, stutters) = simulate(&[(1000.0 / 60.0, 0.0), (other, 1.0)], 10.0);
            assert_eq!(stutters, 0, "with one of {other} ms");
        }
        // Two clocks that drift apart pass each other every 16.7 s.
        let drifting = [(1000.0 / 60.0, 0.0), (1000.0 / 59.94, 1.0)];
        let (made, stutters) = simulate(&drifting, 60.0);
        assert!(made < 3600 + 300 && stutters <= 6, "{made}, {stutters}");
    }

    #[test]
    fn a_frame_should_be_made_again_for_another_project_state_size_or_the_same_screen() {
        let stage = Stage::default();
        let (mut one, mut two) = (Pace::default(), Pace::default());
        let size = (1920, 1080);
        let show =
            |pace: &mut Pace, show, size| stage.frame(pace, show, size, |_| Arc::default()).0;
        let first = show(&mut one, 1, size);
        assert_eq!(show(&mut two, 1, size), first, "just made");
        let second = show(&mut one, 1, size);
        assert!(
            second.count > first.count,
            "a screen never shows a frame twice"
        );
        assert!(show(&mut two, 2, size).count > second.count);
        let third = show(&mut one, 2, size);
        assert!(show(&mut two, 2, (1280, 720)).count > third.count);
    }
}
