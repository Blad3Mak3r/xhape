//! What is drawn over the box of a clip (plan item C3): the curves drawn over it (volume, opacity) with their points,
//! and where the handles are that a press can take. A fade is two points of a curve; a curve without one has a grip at
//! that end of its line that makes it.
//!
//! Positions here are in the pixels of the box: (0, 0) is its top left corner.

use xhape_project::{
    Bezier, ClipCurve, CurvePoint, ENVELOPE_TICKS_PER_FRAME, EnvCurve, db_at, fade_at,
    gain_at_height, gain_height, opacity_at,
};

use super::lanes::Item;
use super::meter::{fader_to_db, format_db};

/// The envelope's lowest and highest gain, in dB (the lowest is silence).
pub const ENVELOPE_MIN_DB: f32 = -60.0;
pub const ENVELOPE_MAX_DB: f32 = 6.0;
/// How far a press still takes the grip that makes a fade.
const FADE_REACH_PX: f64 = 10.0;
/// Side of the square of an envelope point, and how far a press still takes it.
pub const POINT_PX: f64 = 10.0;
const POINT_REACH_PX: f64 = 7.0;
/// The narrowest stretch of a curve whose handles are shown: in less they would cover its points.
const MIN_BEND_PX: f64 = 24.0;
/// Segments a stretch bent by hand and one with another curve are drawn with.
const BEZIER_STEPS: usize = 24;
const SEGMENT_STEPS: usize = 12;

/// A grip of a clip that a press can take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    /// The end of the line of a curve that does not fade there: it is dragged to make the fade (out when `out`).
    Fade { of: ClipCurve, out: bool },
    /// A point of a curve, by its index.
    Point(ClipCurve, usize),
    /// One of the two handles that bend the stretch from the point `from` to the next: that of its second end when
    /// `second`.
    Bend {
        of: ClipCurve,
        from: usize,
        second: bool,
    },
}

/// A stretch of a curve as it is drawn: the pixels between its two ends, and the height of each (0 to 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch {
    pub x0: f64,
    pub x1: f64,
    pub from: f64,
    pub to: f64,
    /// The pixels from the top of the box to the greatest height, and from there to the least.
    pub top: f64,
    pub travel: f64,
}

impl Stretch {
    /// Where the point `along` (0 to 1) the stretch and at `height` is.
    fn at(&self, (along, height): (f64, f64)) -> (f64, f64) {
        (
            self.x0 + (self.x1 - self.x0) * along,
            self.top + (1.0 - height) * self.travel,
        )
    }

    pub fn ends(&self) -> [(f64, f64); 2] {
        [self.at((0.0, self.from)), self.at((1.0, self.to))]
    }

    /// Where the two handles of `bezier` are.
    pub fn handles(&self, bezier: &Bezier) -> [(f64, f64); 2] {
        let [y1, y2] = bezier.heights(self.from, self.to);
        [self.at((bezier.x1, y1)), self.at((bezier.x2, y2))]
    }

    /// `bezier` with one of its handles dragged to (`x`, `y`): over the stretch, and inside the range of the curve.
    pub fn pulled(&self, bezier: Bezier, second: bool, (x, y): (f64, f64)) -> Bezier {
        let along = ((x - self.x0) / (self.x1 - self.x0)).clamp(0.0, 1.0);
        let height = (1.0 - (y - self.top) / self.travel).clamp(0.0, 1.0);
        if second {
            Bezier {
                x2: along,
                y2: height - self.to,
                ..bezier
            }
        } else {
            Bezier {
                x1: along,
                y1: height - self.from,
                ..bezier
            }
        }
    }

    pub fn wide_enough(&self) -> bool {
        self.x1 - self.x0 >= MIN_BEND_PX
    }
}

/// The size of a clip's box and the zoom, for placing what is drawn over it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub width: f64,
    pub height: f64,
    /// Pixels a frame is wide.
    pub px: f64,
    /// Frames of the audio file before the clip's first frame.
    pub offset: f64,
}

/// The part of a clip's box a curve is drawn and edited in: all of an audio clip; the picture of a video clip for its
/// opacity and its sound for its volume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveStrip {
    pub of: ClipCurve,
    /// Pixels from the top of the box.
    pub top: f64,
    /// As the box, with the height of the strip.
    pub g: Geometry,
}

/// A value of a curve as it is read: "-6.0 dB" or "40 %".
pub fn value_text(of: ClipCurve, value: f32) -> String {
    match of {
        ClipCurve::Volume => format!("{} dB", format_db(value)),
        ClipCurve::Opacity => format!("{:.0} %", value * 100.0),
    }
}

/// The value typed for a point, with or without its unit; what is past an end of the curve is that end.
pub fn typed_value(of: ClipCurve, text: &str) -> Option<f32> {
    let text = text.trim().to_lowercase().replace(',', ".");
    let number = |unit: &str| {
        let value: f32 = text.trim_end_matches(unit).trim_end().parse().ok()?;
        (!value.is_nan()).then_some(value)
    };
    Some(match of {
        ClipCurve::Volume => number("db")?.clamp(ENVELOPE_MIN_DB, ENVELOPE_MAX_DB),
        ClipCurve::Opacity => (number("%")? / 100.0).clamp(0.0, 1.0),
    })
}

impl CurveStrip {
    /// How far up the strip `value` is, 0 to 1: a gain as on the fader, an opacity as it is.
    fn position(&self, value: f32) -> f64 {
        f64::from(match self.of {
            ClipCurve::Volume => gain_height(value),
            ClipCurve::Opacity => value,
        })
    }

    fn value(&self, position: f64) -> f32 {
        let position = position.clamp(0.0, 1.0) as f32;
        match self.of {
            ClipCurve::Volume => fader_to_db(position),
            ClipCurve::Opacity => position,
        }
    }

    fn range(&self) -> (f32, f32) {
        match self.of {
            ClipCurve::Volume => (ENVELOPE_MIN_DB, ENVELOPE_MAX_DB),
            ClipCurve::Opacity => (0.0, 1.0),
        }
    }

    /// The value of a clip with no points: as it is, neither turned down nor see-through.
    fn untouched(&self) -> f32 {
        match self.of {
            ClipCurve::Volume => 0.0,
            ClipCurve::Opacity => 1.0,
        }
    }

    /// The pixels between the highest and the lowest value: half a point is left on each side, so that a point on either
    /// is whole and its line is not under the border of the clip.
    fn travel(&self) -> f64 {
        (self.g.height - POINT_PX).max(1.0)
    }

    /// The stretch of a curve from the point `index` to the next one, if there is one.
    pub fn stretch(&self, points: &[CurvePoint], index: usize) -> Option<Stretch> {
        let (from, to) = (points.get(index)?, points.get(index + 1)?);
        Some(Stretch {
            x0: env_x(from.at as f64, &self.g),
            x1: env_x(to.at as f64, &self.g),
            from: self.position(from.value),
            to: self.position(to.value),
            top: self.top + POINT_PX / 2.0,
            travel: self.travel(),
        })
    }

    /// The handles that bend the stretch from the point `index` to the next one, where the line runs now.
    pub fn handles(&self, points: &[CurvePoint], index: usize) -> Option<Bezier> {
        let stretch = self.stretch(points, index)?;
        let curve = points[index].curve;
        let silent = stretch.from.min(stretch.to) <= 0.0;
        if self.of == ClipCurve::Volume && curve == EnvCurve::Linear && silent {
            // A line in amplitude leaves silence steeply on the fader's scale: these handles nearly draw it.
            let (from, to) = (stretch.from, stretch.to);
            let rises = Bezier {
                x1: 0.0,
                y1: 0.62 * to,
                x2: 0.33,
                y2: -0.22 * to,
            };
            return Some(if to > 0.0 {
                rises
            } else {
                Bezier {
                    x1: 0.67,
                    y1: -0.22 * from,
                    x2: 1.0,
                    y2: 0.62 * from,
                }
            });
        }
        curve.handles(stretch.from, stretch.to)
    }

    /// The middle of the grips that make a fade at either end of the line of a clip `frames` long, for the ends (the
    /// second when `true`) where the curve does not fade.
    pub fn fade_grips(&self, points: &[CurvePoint], frames: f64) -> Vec<(bool, (f64, f64))> {
        [false, true]
            .into_iter()
            .zip(edges(self.g.offset, frames))
            .filter(|&(out, edge)| fade_at(points, self.of, out, edge).is_none())
            .map(|(out, edge)| {
                let value = match self.of {
                    ClipCurve::Volume => db_at(points, edge as f64),
                    ClipCurve::Opacity => opacity_at(points, edge as f64),
                };
                // Whole inside the box, beside the notch that trims the edge.
                let inset = POINT_PX.min(self.g.width / 2.0);
                let x = if out { self.g.width - inset } else { inset };
                (out, (x, self.y(value)))
            })
            .collect()
    }

    /// Where a value is, in pixels from the box's top: the highest is at the strip's top, silence or clear at its bottom.
    pub fn y(&self, value: f32) -> f64 {
        self.top + POINT_PX / 2.0 + (1.0 - self.position(value)) * self.travel()
    }
}

/// The diagonal bands over a clip whose media is offline, as segments from `x0` to `x1` of the box: 16 px apart, going
/// down to the left like the 135 degree stripes of the React clip. Each segment is a line the width of a band.
pub fn stripes(x0: f64, x1: f64, height: f64) -> Vec<[(f64, f64); 2]> {
    const STEP: f64 = 16.0 * std::f64::consts::SQRT_2;
    let first = ((x0 / STEP).floor() as i64).max(0);
    let last = ((x1 + height) / STEP).ceil() as i64;
    (first..=last)
        .map(|n| {
            let x = n as f64 * STEP;
            [(x, 0.0), (x - height, height)]
        })
        .collect()
}

// ---- The envelope ----

/// The vertices of the line over a clip, as (tick, value): every point, and more inside the segments that bend.
fn vertices(points: &[CurvePoint], of: ClipCurve) -> Vec<(f64, f32)> {
    let mut line = Vec::new();
    for (index, point) in points.iter().enumerate() {
        line.push((point.at as f64, point.value));
        let Some(next) = points.get(index + 1) else {
            continue;
        };
        let bent = point.curve != EnvCurve::Linear;
        let silent = of == ClipCurve::Volume
            && (point.value <= ENVELOPE_MIN_DB || next.value <= ENVELOPE_MIN_DB);
        if point.curve == EnvCurve::Hold {
            line.push((next.at as f64, point.value));
        } else if let EnvCurve::Bezier(bezier) = point.curve {
            // Evenly along the curve and not along the time: where it is steep it has more vertices.
            let height = |value: f32| match of {
                ClipCurve::Volume => f64::from(gain_height(value)),
                ClipCurve::Opacity => f64::from(value),
            };
            line.extend((1..BEZIER_STEPS).map(|step| {
                let s = step as f64 / BEZIER_STEPS as f64;
                let (along, height) = bezier.point(s, height(point.value), height(next.value));
                let value = match of {
                    ClipCurve::Volume => gain_at_height(height as f32),
                    ClipCurve::Opacity => height as f32,
                };
                (point.at as f64 + (next.at - point.at) as f64 * along, value)
            }));
        } else if bent || silent {
            // Next to silence the line is steep, so more of its vertices are there.
            let steps = if silent { BEZIER_STEPS } else { SEGMENT_STEPS };
            for step in 1..steps {
                let along = step as f64 / steps as f64;
                let along = match (silent, point.value <= next.value) {
                    (false, _) => along,
                    (true, true) => along.powi(3),
                    (true, false) => 1.0 - (1.0 - along).powi(3),
                };
                let at = point.at as f64 + (next.at - point.at) as f64 * along;
                line.push((
                    at,
                    match of {
                        ClipCurve::Volume => db_at(points, at),
                        ClipCurve::Opacity => opacity_at(points, at),
                    },
                ));
            }
        }
    }
    line
}

/// Where a point at `tick` (thousandths of a frame of the audio file) is, in pixels from the box's left edge.
pub fn env_x(tick: f64, g: &Geometry) -> f64 {
    (tick / ENVELOPE_TICKS_PER_FRAME as f64 - g.offset) * g.px
}

/// The line of a curve over the box, flat to both edges (before the first point and after the last the value stays at
/// theirs). Empty without points.
pub fn env_line(points: &[CurvePoint], strip: &CurveStrip) -> Vec<(f64, f64)> {
    let mut line: Vec<(f64, f64)> = vertices(points, strip.of)
        .into_iter()
        .map(|(tick, value)| (env_x(tick, &strip.g), strip.y(value)))
        .collect();
    if let (Some(&(_, first)), Some(&(_, last))) = (line.first(), line.last()) {
        line.insert(0, (0.0, first));
        line.push((strip.g.width, last));
    }
    line
}

/// The part of the strip under a curve's line, as a closed shape: it is darkened so that the line stands out.
pub fn env_shade(line: &[(f64, f64)], strip: &CurveStrip) -> Vec<(f64, f64)> {
    let bottom = strip.top + strip.g.height;
    let mut shape = line.to_vec();
    shape.extend([(strip.g.width, bottom), (0.0, bottom)]);
    shape
}

/// The flat line of a curve with no points yet, which shows where a double click adds the first.
pub fn idle_line(strip: &CurveStrip) -> Vec<(f64, f64)> {
    let y = strip.y(strip.untouched());
    vec![(0.0, y), (strip.g.width, y)]
}

/// The centres of the squares of the points that are inside the box (or touch it).
pub fn env_squares(points: &[CurvePoint], strip: &CurveStrip) -> Vec<(usize, f64, f64)> {
    points
        .iter()
        .enumerate()
        .filter_map(|(index, point)| {
            let x = env_x(point.at as f64, &strip.g);
            if x < -POINT_PX || x > strip.g.width + POINT_PX {
                return None;
            }
            // A point on an edge of the clip is drawn whole inside its box, which would cut it in half.
            let inset = (POINT_PX / 2.0).min(strip.g.width / 2.0);
            let on_edge = (0.0..=strip.g.width).contains(&x);
            let x = if on_edge {
                x.clamp(inset, strip.g.width - inset)
            } else {
                x
            };
            Some((index, x, strip.y(point.value)))
        })
        .collect()
}

/// The grip of the curves of a clip `frames` long nearest to (`x`, `y`) of the box and how far it is, if one is within
/// reach. A point is over the grip that makes a fade.
pub fn handle_at(
    curves: &[(CurveStrip, &[CurvePoint])],
    frames: f64,
    (x, y): (f64, f64),
) -> Option<(Handle, f64)> {
    let far = |(px, py): (f64, f64)| (x - px).hypot(y - py);
    let point = curves.iter().find_map(|(strip, points)| {
        env_squares(points, strip)
            .into_iter()
            .rev()
            .find(|&(_, px, py)| {
                (x - px).abs() <= POINT_REACH_PX && (y - py).abs() <= POINT_REACH_PX
            })
            .map(|(index, px, py)| (Handle::Point(strip.of, index), far((px, py))))
    });
    point.or_else(|| {
        curves
            .iter()
            .flat_map(|(strip, points)| {
                let grips = strip.fade_grips(points, frames).into_iter();
                grips.map(|(out, at)| (Handle::Fade { of: strip.of, out }, far(at)))
            })
            .filter(|(_, far)| *far <= FADE_REACH_PX)
            .min_by(|a, b| a.1.total_cmp(&b.1))
    })
}

/// The ticks of the file at the two edges of a clip `frames` long that skips `offset` of them.
fn edges(offset: f64, frames: f64) -> [u64; 2] {
    [offset, offset + frames]
        .map(|frame| (frame * ENVELOPE_TICKS_PER_FRAME as f64).round().max(0.0) as u64)
}

/// The clip with a curve that fades between its edge and the frame `to` of the timeline, as the backend will answer:
/// the sound goes with the picture while it has no fade of its own, and a fade that is there takes that length.
pub fn with_fade(item: &Item, of: ClipCurve, out: bool, to: f64) -> Item {
    let offset = item.offset_frames as f64;
    let [start, end] = edges(offset, item.len);
    let to = edges(to - item.start + offset, 0.0)[0].clamp(start, end);
    let edge = if out { end } else { start };
    let mut faded = item.clone();
    let along = of == ClipCurve::Opacity
        && xhape_project::sound_follows(&item.opacity, &item.envelope, out, edge);
    let sound = along.then_some(ClipCurve::Volume);
    for curve in [of].into_iter().chain(sound) {
        *faded.points_mut(curve) = xhape_project::faded(item.points(curve), curve, out, edge, to);
    }
    faded
}

/// The point where a curve of the clip that fades in (or out) is whole.
pub fn fade_of(item: &Item, of: ClipCurve, out: bool) -> Option<usize> {
    let edge = edges(item.offset_frames as f64, item.len)[usize::from(out)];
    fade_at(item.points(of), of, out, edge).map(|[_, whole]| whole)
}

/// A stretch that can be bent: its curve, the point it starts at, where it is drawn and its handles.
pub type Bend = (ClipCurve, usize, Stretch, Bezier);

/// The handle of `bends` nearest to (`x`, `y`) of the box and how far it is, if one is within reach.
pub fn bend_at(bends: &[Bend], (x, y): (f64, f64)) -> Option<(Handle, f64)> {
    bends
        .iter()
        .flat_map(|&(of, from, stretch, bezier)| {
            let [first, second] = stretch.handles(&bezier);
            [(false, first), (true, second)].map(|(second, (hx, hy))| {
                (Handle::Bend { of, from, second }, (hx - x).hypot(hy - y))
            })
        })
        .filter(|(_, far)| *far <= POINT_REACH_PX)
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// `points` with the point `index` at `tick` and `value` while it is dragged: between its neighbours and inside the
/// range of the curve, so the line does not cross itself. Only what is drawn until the button is released; the backend
/// decides where the point lands.
pub fn preview_move(
    points: &[CurvePoint],
    index: usize,
    tick: f64,
    value: f32,
    strip: &CurveStrip,
) -> Vec<CurvePoint> {
    let mut moved = points.to_vec();
    let Some(point) = moved.get_mut(index) else {
        return moved;
    };
    let low = index
        .checked_sub(1)
        .map_or(0, |i| points[i].at.saturating_add(1)) as f64;
    let high = points
        .get(index + 1)
        .map_or(f64::INFINITY, |p| p.at.saturating_sub(1) as f64);
    point.at = tick.round().max(low).min(high).max(0.0) as u64;
    let (min, max) = strip.range();
    point.value = value.clamp(min, max);
    moved
}

/// Where a point dragged from (`tick`, `value`) by (`dx`, `dy`) pixels lands: the new tick and value, before the magnet.
pub fn dragged(tick: u64, value: f32, dx: f64, dy: f64, strip: &CurveStrip) -> (f64, f32) {
    let ticks = dx / strip.g.px * ENVELOPE_TICKS_PER_FRAME as f64;
    let position = strip.position(value) - dy / strip.travel();
    (tick as f64 + ticks, strip.value(position))
}

/// The point a double click at (`x`, `y`) of the box adds: its tick (thousandths of a frame of the file, never before
/// it) and value. `x` may be moved by the magnet first.
pub fn new_point(x: f64, y: f64, strip: &CurveStrip) -> (i64, f32) {
    let frames = x / strip.g.px + strip.g.offset;
    (
        (frames * ENVELOPE_TICKS_PER_FRAME as f64).round().max(0.0) as i64,
        strip.value(1.0 - (y - strip.top - POINT_PX / 2.0) / strip.travel()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g() -> Geometry {
        Geometry {
            width: 400.0,
            height: 100.0,
            px: 2.0,
            offset: 0.0,
        }
    }

    /// An audio clip's: its whole box.
    fn volume(g: Geometry) -> CurveStrip {
        CurveStrip {
            of: ClipCurve::Volume,
            top: 0.0,
            g,
        }
    }

    fn point(at: u64, value: f32) -> CurvePoint {
        CurvePoint {
            at,
            value,
            curve: EnvCurve::Linear,
        }
    }

    #[test]
    fn a_handle_should_be_taken_where_it_is_drawn_and_bend_the_line_there() {
        let mut points = [point(0, -12.0), point(100_000, 0.0)];
        let strip = volume(g());
        let stretch = strip.stretch(&points, 0).unwrap();
        assert!(
            strip.stretch(&points, 1).is_none(),
            "nothing after the last"
        );
        let straight = EnvCurve::Linear.handles(stretch.from, stretch.to).unwrap();
        // Pulled down and to the right of the first point, as far as the bottom of the strip.
        let bent = stretch.pulled(straight, false, (80.0, 500.0));
        let of = ClipCurve::Volume;
        let [first, second] = stretch.handles(&bent);
        assert_eq!(first, (80.0, 95.0));
        assert_eq!(second, stretch.handles(&straight)[1]);
        let at = |at| bend_at(&[(of, 0, stretch, bent)], at).map(|(handle, _)| handle);
        assert_eq!(
            at((82.0, 93.0)),
            Some(Handle::Bend {
                of,
                from: 0,
                second: false
            })
        );
        assert_eq!(
            at(second),
            Some(Handle::Bend {
                of,
                from: 0,
                second: true
            })
        );
        assert_eq!(at((120.0, 60.0)), None);
        points[0].curve = EnvCurve::Bezier(bent);
        let line = env_line(&points, &strip);
        let lowest = line.iter().map(|p| p.1).fold(0.0, f64::max);
        assert!(lowest > 55.0, "it dips below its first point: {lowest}");
        // The line is the gain that is heard.
        let (x, y) = line[10];
        assert!((strip.y(db_at(&points, x * 500.0)) - y).abs() < 0.05);
    }

    #[test]
    fn the_stripes_of_an_offline_clip_should_cover_the_part_in_view_only() {
        let all = stripes(0.0, 200.0, 100.0);
        assert!(all.len() > 8 && all.len() < 20, "{}", all.len());
        let far = stripes(10_000.0, 10_200.0, 100.0);
        assert!(
            far.first().unwrap()[0].0 > 9_000.0,
            "none are made for the part before"
        );
        assert!(far.len() < 20);
    }

    #[test]
    fn the_line_should_follow_the_points_and_run_flat_to_the_edges() {
        let points = [point(50_000, 0.0), point(150_000, -60.0)];
        let line = env_line(&points, &volume(g()));
        // 0 dB is 80% up the fader, a fifth of the 90 px between the highest and silence, which end 5 px from the edges.
        let (first, last) = (line.first().unwrap(), line.last().unwrap());
        assert!(first.0 == 0.0 && (first.1 - 23.0).abs() < 1e-3);
        assert_eq!(*last, (400.0, 95.0));
        assert!(
            line.iter()
                .any(|&(x, y)| x == 100.0 && (y - 23.0).abs() < 1e-3)
        );
        assert!(env_line(&[], &volume(g())).is_empty());
    }

    #[test]
    fn a_curved_segment_should_be_drawn_with_more_vertices_than_a_straight_one() {
        let mut points = [point(0, 0.0), point(100_000, -12.0)];
        assert_eq!(env_line(&points, &volume(g())).len(), 4);
        points[0].curve = EnvCurve::Smooth;
        assert_eq!(
            env_line(&points, &volume(g())).len(),
            2 + 2 + SEGMENT_STEPS - 1
        );
        points[0].curve = EnvCurve::Hold;
        let hold = env_line(&points, &volume(g()));
        assert_eq!(
            hold.len(),
            5,
            "a step: the next point at the first one's level"
        );
    }

    #[test]
    fn the_gain_between_points_should_be_in_db_and_never_below_silence() {
        let points = [point(0, 0.0), point(1000, -12.0)];
        assert!((db_at(&points, 500.0) + 6.0).abs() < 1e-3);
        assert_eq!(db_at(&points, -5.0), 0.0);
        assert_eq!(db_at(&points, 5000.0), -12.0);
        let to_silence = [point(0, 0.0), point(1000, ENVELOPE_MIN_DB)];
        assert!(db_at(&to_silence, 500.0) > ENVELOPE_MIN_DB);
        assert_eq!(db_at(&to_silence, 1000.0), ENVELOPE_MIN_DB);
    }

    #[test]
    fn a_press_should_take_the_grip_of_a_fade_until_there_is_one() {
        let strip = volume(g());
        let take = |points: &[CurvePoint], at| {
            handle_at(&[(strip, points)], 200.0, at).map(|(handle, _)| handle)
        };
        let of = ClipCurve::Volume;
        // The line of a clip with no points is at 0 dB, 80% of the way up.
        assert_eq!(
            take(&[], (8.0, 25.0)),
            Some(Handle::Fade { of, out: false })
        );
        assert_eq!(
            take(&[], (392.0, 21.0)),
            Some(Handle::Fade { of, out: true })
        );
        assert_eq!(take(&[], (200.0, 23.0)), None);
        let faded = xhape_project::faded(&[], of, false, 0, 50_000);
        assert_eq!(take(&faded, (10.0, 23.0)), None);
        assert_eq!(take(&faded, (0.0, 95.0)), Some(Handle::Point(of, 0)));
        assert_eq!(take(&faded, (100.0, 23.0)), Some(Handle::Point(of, 1)));
        assert_eq!(
            take(&faded, (392.0, 23.0)),
            Some(Handle::Fade { of, out: true })
        );
    }

    #[test]
    fn the_handles_of_a_line_from_silence_should_lie_along_it() {
        let strip = volume(g());
        for (a, b) in [(-60.0, 0.0), (0.0, -60.0)] {
            let mut points = [point(0, a), point(100_000, b)];
            let bezier = strip.handles(&points, 0).unwrap();
            let gains = |points: &[CurvePoint]| {
                [20.0, 50.0, 80.0].map(|frame| gain_height(db_at(points, frame * 1000.0)))
            };
            let line = gains(&points);
            points[0].curve = EnvCurve::Bezier(bezier);
            for (drawn, line) in gains(&points).iter().zip(line) {
                assert!((drawn - line).abs() < 0.06, "{drawn} {line}");
            }
        }
    }

    #[test]
    fn a_point_on_an_edge_should_be_drawn_whole_inside_the_clip() {
        let points = [point(0, 0.0), point(100_000, 0.0), point(200_000, 0.0)];
        let xs: Vec<f64> = env_squares(&points, &volume(g()))
            .iter()
            .map(|s| s.1)
            .collect();
        assert_eq!(xs, [5.0, 200.0, 395.0]);
    }

    #[test]
    fn a_value_should_be_read_in_the_unit_of_its_curve() {
        assert_eq!(value_text(ClipCurve::Volume, -6.0), "-6.0 dB");
        assert_eq!(value_text(ClipCurve::Volume, ENVELOPE_MIN_DB), "-inf dB");
        assert_eq!(value_text(ClipCurve::Opacity, 0.4), "40 %");
    }

    #[test]
    fn a_typed_value_should_be_taken_with_or_without_its_unit() {
        let volume = |text| typed_value(ClipCurve::Volume, text);
        assert_eq!(volume("-6.0 dB"), Some(-6.0));
        assert_eq!(volume(" -4,5 "), Some(-4.5));
        assert_eq!(volume("-inf dB"), Some(ENVELOPE_MIN_DB));
        assert_eq!(volume("99"), Some(ENVELOPE_MAX_DB));
        assert_eq!(volume("loud"), None);
        assert_eq!(volume("nan"), None);
        assert_eq!(volume(""), None);
        assert_eq!(typed_value(ClipCurve::Opacity, "40 %"), Some(0.4));
        assert_eq!(typed_value(ClipCurve::Opacity, "250"), Some(1.0));
    }

    #[test]
    fn a_press_should_take_the_point_it_is_over() {
        let points = [point(10_000, 0.0), point(100_000, -12.0)];
        let curves = [(volume(g()), &points[..])];
        let take = |at| handle_at(&curves, 200.0, at).map(|(handle, _)| handle);
        assert_eq!(
            take((200.0, 50.0 + 1.0)),
            Some(Handle::Point(ClipCurve::Volume, 1)),
            "-12 dB is half way up the fader"
        );
        assert_eq!(take((200.0, 70.0)), None);
    }

    #[test]
    fn a_point_dragged_should_stay_between_its_neighbours() {
        let points = [point(1000, 0.0), point(5000, -6.0), point(9000, -6.0)];
        let moved = preview_move(&points, 1, 99_999.0, 40.0, &volume(g()));
        assert_eq!((moved[1].at, moved[1].value), (8999, ENVELOPE_MAX_DB));
        let moved = preview_move(&points, 1, -5.0, -90.0, &volume(g()));
        assert_eq!((moved[1].at, moved[1].value), (1001, ENVELOPE_MIN_DB));
        assert_eq!(points[1].at, 5000, "the stored points are not touched");
    }

    #[test]
    fn dragging_and_adding_a_point_should_map_pixels_to_ticks_and_gain() {
        let g = Geometry {
            offset: 10.0,
            ..g()
        };
        let g = volume(g);
        // 20 px right at 2 px a frame is 10 frames; 9.0 px down is a tenth of the fader.
        let (tick, db) = dragged(20_000, 0.0, 20.0, 9.0, &g);
        assert_eq!(tick, 30_000.0);
        assert!((db - fader_to_db(0.7)).abs() < 1e-3);
        // x = 0 is the clip's first frame, `offset` frames into the file.
        let (tick, db) = new_point(0.0, 23.0, &g);
        assert_eq!(tick, 10_000);
        assert!(db.abs() < 1e-3);
        assert_eq!(new_point(-100.0, 100.0, &g).0, 0, "never before the file");
        assert_eq!(new_point(0.0, 100.0, &g).1, ENVELOPE_MIN_DB);
    }

    #[test]
    fn the_opacity_of_a_video_clip_should_be_edited_over_its_picture_and_the_volume_over_its_sound()
    {
        let box_ = g();
        let picture = CurveStrip {
            of: ClipCurve::Opacity,
            top: 0.0,
            g: Geometry {
                height: 60.0,
                ..box_
            },
        };
        let sound = CurveStrip {
            of: ClipCurve::Volume,
            top: 60.0,
            g: Geometry {
                height: 40.0,
                ..box_
            },
        };
        let (opacity, gain) = ([point(100_000, 0.5)], [point(100_000, 0.0)]);
        let curves = [(picture, &opacity[..]), (sound, &gain[..])];
        let at = |y| handle_at(&curves, 200.0, (200.0, y)).map(|(handle, _)| handle);
        assert_eq!(at(30.0), Some(Handle::Point(ClipCurve::Opacity, 0)));
        assert_eq!(at(68.0), Some(Handle::Point(ClipCurve::Volume, 0)));
        assert_eq!(new_point(200.0, 17.5, &picture), (100_000, 0.75));
        assert!(new_point(200.0, sound.y(0.0), &sound).1.abs() < 1e-3);
        // 12.5 px of the 50 are a quarter; past the edge it stops.
        assert_eq!(dragged(0, 0.5, 0.0, 12.5, &picture).1, 0.25);
        assert_eq!(dragged(0, 0.5, 0.0, 99.0, &picture).1, 0.0);
        assert_eq!(idle_line(&picture), [(0.0, 5.0), (400.0, 5.0)]);
    }
}
