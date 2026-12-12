//! How the timeline scrolls to keep the playhead in view while the show plays (`src/timeline/follow.ts`).
//!
//! The playhead moves freely until it reaches an anchor a third of the way across the view, then stays
//! there and the timeline flows under it. When it leaves the view for another reason (a seek, Stop, a
//! resize) the scroll does not jump: it slides in.

/// Where the playhead rests while the timeline flows, as a fraction of the view's width.
const ANCHOR: f64 = 0.35;
/// The playhead is brought back before it gets this close to the left edge.
const EDGE: f64 = 24.0;
/// How long a slide takes to settle (time constant, ms).
const GLIDE_MS: f64 = 140.0;
/// A slide starts at most this many view widths away, so a seek across the whole show is quick.
const MAX_SLIDE: f64 = 1.5;

#[derive(Debug, Default, Clone)]
pub struct Follower {
    base: f64,
    offset: f64,
    at: Option<f64>,
}

impl Follower {
    /// Takes the scroll the view really has, after the user moved it or the view was zoomed.
    pub fn sync(&mut self, scroll: f64) {
        self.base = scroll;
        self.offset = 0.0;
    }

    /// A slide is still settling, so another frame is due even if nothing moves.
    pub fn sliding(&self) -> bool {
        self.offset != 0.0
    }

    /// The scroll to give the view for a playhead at `x`, `now` in ms. `width` is the view's, `max` the
    /// largest scroll.
    pub fn step(&mut self, x: f64, now: f64, width: f64, max: f64) -> f64 {
        let anchor = width * ANCHOR;
        let dt = self.at.map_or(0.0, |at| (now - at).max(0.0));
        self.at = Some(now);
        let clamp = |value: f64| value.clamp(0.0, max.max(0.0));
        let from = x - self.base;
        let wanted = if (EDGE..=anchor).contains(&from) {
            self.base
        } else {
            clamp(x - anchor)
        };
        if (wanted - self.base).abs() > 160f64.max(width * 0.2) {
            let limit = width * MAX_SLIDE;
            self.offset = (self.offset + self.base - wanted).clamp(-limit, limit);
        }
        self.base = wanted;
        self.offset = if self.offset.abs() < 0.25 {
            0.0
        } else {
            self.offset * (-dt / GLIDE_MS).exp()
        };
        clamp(self.base + self.offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_playhead_should_move_freely_before_the_anchor() {
        let mut f = Follower::default();
        assert_eq!(f.step(100.0, 0.0, 1000.0, 5000.0), 0.0);
    }

    #[test]
    fn the_timeline_should_flow_once_the_playhead_passes_the_anchor() {
        let mut f = Follower::default();
        f.step(100.0, 0.0, 1000.0, 5000.0);
        let scroll = f.step(400.0, 16.0, 1000.0, 5000.0);
        assert_eq!(scroll, 50.0, "the playhead rests at 35% of the view");
    }

    #[test]
    fn a_seek_far_away_should_slide_in_not_jump() {
        let mut f = Follower::default();
        f.step(100.0, 0.0, 1000.0, 50_000.0);
        let first = f.step(20_000.0, 16.0, 1000.0, 50_000.0);
        assert!(first < 19_000.0 - 350.0 && f.sliding());
        for i in 2..400 {
            f.step(20_000.0, i as f64 * 16.0, 1000.0, 50_000.0);
        }
        assert!(!f.sliding());
    }
}
