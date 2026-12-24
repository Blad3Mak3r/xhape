//! The envelope: a curve of keyframes that runs from the launch of a clip, once or over and over, or along the clip.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::Clock;
use crate::vj_effects::Sync;
use crate::{ProjectError, Result};

/// The most keyframes of a curve.
pub const MAX_POINTS: usize = 8;
/// How long an envelope in seconds lasts.
pub const MIN_ENVELOPE: f32 = 0.05;
pub const MAX_ENVELOPE: f32 = 60.0;

/// A keyframe: where it is in the curve and the value there, both 0 to 1.
pub type Point = [f32; 2];

/// Keyframes in order, two to [`MAX_POINTS`]. The value holds before the first and after the last.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Point>", into = "Vec<Point>")]
pub struct Curve {
    points: [Point; MAX_POINTS],
    len: usize,
}

impl TryFrom<Vec<Point>> for Curve {
    type Error = ProjectError;

    fn try_from(points: Vec<Point>) -> Result<Self> {
        Self::new(&points)
    }
}

impl From<Curve> for Vec<Point> {
    fn from(curve: Curve) -> Self {
        curve.points().to_vec()
    }
}

impl Curve {
    /// The curve through `points`, put in order and brought into 0 to 1.
    pub fn new(points: &[Point]) -> Result<Self> {
        if !(2..=MAX_POINTS).contains(&points.len())
            || !points.iter().flatten().all(|v| v.is_finite())
        {
            return Err(ProjectError::Invalid(format!(
                "an envelope has 2 to {MAX_POINTS} points made of numbers"
            )));
        }
        let mut kept = [[0.0; 2]; MAX_POINTS];
        for (to, [x, y]) in kept.iter_mut().zip(points) {
            *to = [x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)];
        }
        kept[..points.len()].sort_by(|a, b| a[0].total_cmp(&b[0]));
        Ok(Self {
            points: kept,
            len: points.len(),
        })
    }

    pub fn points(&self) -> &[Point] {
        &self.points[..self.len]
    }

    /// The value at `x`, in a straight line between two keyframes, or easing in and out of each when `smooth`.
    pub fn at(&self, x: f32, smooth: bool) -> f32 {
        let points = self.points();
        // Of keyframes at the same place the last wins: that is a jump.
        let next = points.partition_point(|p| p[0] <= x);
        let (Some(a), Some(b)) = (points[..next].last(), points.get(next)) else {
            return points[next.min(points.len() - 1)][1];
        };
        let t = (x - a[0]) / (b[0] - a[0]);
        let t = if smooth { t * t * (3.0 - 2.0 * t) } else { t };
        a[1] + (b[1] - a[1]) * t
    }

    /// The curve with one more keyframe, in the middle of its widest gap and on the line; `None` when it is full.
    pub fn with_point(&self) -> Option<Self> {
        let gap = self
            .points()
            .windows(2)
            .max_by(|a, b| (a[1][0] - a[0][0]).total_cmp(&(b[1][0] - b[0][0])))?;
        let x = (gap[0][0] + gap[1][0]) / 2.0;
        self.with_point_at([x, self.at(x, false)])
    }

    /// The curve with one more keyframe, at `point`; `None` when it is full.
    pub fn with_point_at(&self, point: Point) -> Option<Self> {
        Self::new(&[self.points(), &[point]].concat()).ok()
    }

    /// The curve without its keyframe `at`; `None` when only two are left.
    pub fn without_point(&self, at: usize) -> Option<Self> {
        let mut points = self.points().to_vec();
        (at < points.len()).then(|| points.remove(at))?;
        Self::new(&points).ok()
    }

    /// The curve with its keyframe `at` moved to `point`, kept between its neighbours.
    pub fn moved(&self, at: usize, [x, y]: Point) -> Option<Self> {
        let mut points = self.points().to_vec();
        let before = at.checked_sub(1).map_or(0.0, |i| points[i][0]);
        let after = points.get(at + 1).map_or(1.0, |p| p[0]);
        *points.get_mut(at)? = [x.max(before).min(after), y];
        Self::new(&points).ok()
    }
}

/// How an envelope runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Run {
    /// Once from the launch, then it holds its last value.
    Once,
    /// Over and over from the launch.
    Loop,
    /// Along the clip: the curve spans its region, wherever the playhead goes.
    Clip,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub run: Run,
    /// Whether it lasts `seconds` or `beats`; a run along the clip uses neither.
    pub sync: Sync,
    pub seconds: f32,
    pub beats: f32,
    pub smooth: bool,
    pub points: Curve,
}

impl Default for Envelope {
    /// A hit: up at once and down over a bar, from each launch.
    fn default() -> Self {
        let mut points = [[0.0; 2]; MAX_POINTS];
        (points[1], points[2]) = ([0.1, 1.0], [1.0, 0.0]);
        Self {
            run: Run::Once,
            sync: Sync::Beats,
            seconds: 1.0,
            beats: 4.0,
            smooth: false,
            points: Curve { points, len: 3 },
        }
    }
}

impl Envelope {
    pub(super) fn tidy(self) -> Result<Self> {
        if !self.seconds.is_finite() || !self.beats.is_finite() {
            return Err(ProjectError::Invalid(
                "an envelope is made of numbers".into(),
            ));
        }
        Ok(Self {
            seconds: self.seconds.clamp(MIN_ENVELOPE, MAX_ENVELOPE),
            beats: super::types::nearest_cycle(self.beats),
            ..self
        })
    }

    /// The value at `clock`, 0 to 1, for something that belongs to a clip launched at `launch`; without one it waits
    /// at its first keyframe.
    pub(super) fn value(&self, clock: Clock, launch: Option<Launch>) -> f32 {
        let x = launch.map_or(0.0, |launch| {
            let gone = match (self.run, self.sync) {
                (Run::Clip, _) => return launch.place.unwrap_or(0.0),
                (_, Sync::Free) => (clock.seconds - launch.seconds) / f64::from(self.seconds),
                (_, Sync::Beats) => (clock.beats - launch.beats) / f64::from(self.beats),
            }
            .max(0.0);
            (if self.run == Run::Loop {
                gone.fract()
            } else {
                gone.min(1.0)
            }) as f32
        });
        self.points.at(x, self.smooth)
    }
}

/// The launch an envelope runs from: when it was on the grid's clock, and where the clip is in its region, 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Launch {
    pub seconds: f64,
    pub beats: f64,
    pub place: Option<f32>,
}

/// The launches of what plays, by the id of the clip, the layer or the group it is on. A layer has the launch of its
/// clip, a group the last one among its layers, and the composition, under the empty id, the last of all.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Launches(HashMap<String, Launch>);

impl Launches {
    /// Notes that `owner` belongs to `launch`, unless it has a later one.
    pub fn note(&mut self, owner: &str, launch: Launch) {
        let last = self.0.entry(owner.to_owned()).or_insert(launch);
        if launch.seconds >= last.seconds {
            *last = launch;
        }
    }

    pub fn get(&self, owner: &str) -> Option<Launch> {
        self.0.get(owner).copied()
    }
}
