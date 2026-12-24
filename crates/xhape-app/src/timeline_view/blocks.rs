//! What is drawn over the box of a clip (plan item C3): the curve of its fades, the curves drawn over it (volume,
//! opacity) with their points, and where the handles are that a press can take. The maths of `src/audio/fade.ts`,
//! `src/audio/envelope.ts` and `ClipHandle`; the fade shape is the mixer's, so the line drawn is the curve heard.
//!
//! Positions here are in the pixels of the box: (0, 0) is its top left corner.

use xhape_engine::mixer::fade_shape;
use xhape_project::{
    ClipCurve, CurvePoint, ENVELOPE_TICKS_PER_FRAME, EnvCurve, FadeCurve, opacity_at,
};

use super::meter::{db_to_fader, fader_to_db};

/// The envelope's lowest and highest gain, in dB (the lowest is silence).
pub const ENVELOPE_MIN_DB: f32 = -60.0;
pub const ENVELOPE_MAX_DB: f32 = 6.0;
/// Side of a fade handle, and how far a press still takes it (the click area of React is much larger).
pub const HANDLE_PX: f64 = 10.0;
const HANDLE_REACH_PX: f64 = 9.0;
/// Side of the square of an envelope point, and how far a press still takes it.
pub const POINT_PX: f64 = 8.0;
const POINT_REACH_PX: f64 = 7.0;
/// Segments a fade or a curved envelope segment is drawn with.
const FADE_STEPS: usize = 24;
const SEGMENT_STEPS: usize = 12;

/// Which of the two fades.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fade {
    In,
    Out,
}

/// A grip of a clip that a press can take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    Fade(Fade),
    /// A point of a curve, by its index.
    Point(ClipCurve, usize),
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

impl CurveStrip {
    /// How far up the strip `value` is, 0 to 1: a gain as on the fader, an opacity as it is.
    fn position(&self, value: f32) -> f64 {
        f64::from(match self.of {
            ClipCurve::Volume => db_to_fader(value),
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

    /// Where a value is, in pixels from the box's top: the highest is at the strip's top, silence or clear at its bottom.
    pub fn y(&self, value: f32) -> f64 {
        self.top + POINT_PX / 2.0 + (1.0 - self.position(value)) * self.travel()
    }
}

/// The points of the line of a fade `width` pixels wide in a box `height` tall: a fade in rises from the bottom left,
/// a fade out falls from the top left (so it is drawn from its own left edge).
pub fn fade_line(curve: FadeCurve, fade: Fade, width: f64, height: f64) -> Vec<(f64, f64)> {
    (0..=FADE_STEPS)
        .map(|step| {
            let along = step as f64 / FADE_STEPS as f64;
            let x = if fade == Fade::In { along } else { 1.0 - along };
            let gain = f64::from(fade_shape(curve, x as f32));
            // The line stays half a pixel inside the box's top and bottom, so its 1 px stroke is not cut.
            (along * width, (1.0 - gain) * (height - 1.0).max(0.0) + 0.5)
        })
        .collect()
}

/// The curve a double click on a fade handle sets after `curve`, in the order the inspector lists them.
pub fn next_fade_curve(curve: FadeCurve) -> FadeCurve {
    match curve {
        FadeCurve::Linear => FadeCurve::EqualPower,
        FadeCurve::EqualPower => FadeCurve::SCurve,
        FadeCurve::SCurve => FadeCurve::Exponential,
        FadeCurve::Exponential => FadeCurve::Linear,
    }
}

/// The left edge of the square of a fade handle whose fade ends at `end` pixels: centred on it, inside the box.
pub fn handle_left(end: f64, width: f64) -> f64 {
    (end - HANDLE_PX / 2.0).clamp(0.0, (width - 2.0 - HANDLE_PX).max(0.0))
}

/// How wide each fade is drawn, in pixels, held inside the box.
pub fn fade_px(fade_in: u64, fade_out: u64, g: &Geometry) -> (f64, f64) {
    (
        (fade_in as f64 * g.px).clamp(0.0, g.width),
        (fade_out as f64 * g.px).clamp(0.0, g.width),
    )
}

/// The fades after the handle of `fade` was dragged to `frame` frames from the clip's start, for a clip `length`
/// frames long: a fade is never longer than the clip, and the second gives way to the first (as `clips.rs` keeps them).
pub fn fades_after(fade_in: u64, fade_out: u64, length: u64, fade: Fade, frame: i64) -> (u64, u64) {
    let frame = frame.clamp(0, length as i64) as u64;
    match fade {
        Fade::In => (frame, fade_out.min(length - frame)),
        Fade::Out => {
            let fade_in = fade_in.min(length);
            (fade_in, (length - frame).min(length - fade_in))
        }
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

fn linear(db: f32) -> f64 {
    if db <= ENVELOPE_MIN_DB {
        0.0
    } else {
        10f64.powf(f64::from(db) / 20.0)
    }
}

/// The gain of `points` at `tick` in dB, as the mixer's `gain_at` has it: in dB between two points unless one is
/// silence. Never below silence.
pub fn db_at(points: &[CurvePoint], tick: f64) -> f32 {
    let Some(first) = points.first() else {
        return 0.0;
    };
    let next = points.partition_point(|p| p.at as f64 <= tick);
    if next == 0 {
        return first.value;
    }
    let from = &points[next - 1];
    let Some(to) = points.get(next) else {
        return from.value;
    };
    let t = (tick - from.at as f64) / (to.at as f64 - from.at as f64);
    let u = from.curve.shape(t);
    let (a, b) = (linear(from.value), linear(to.value));
    let gain = if a > 0.0 && b > 0.0 {
        linear(from.value + ((to.value - from.value) as f64 * u) as f32)
    } else {
        a + (b - a) * u
    };
    if gain <= 0.0 {
        ENVELOPE_MIN_DB
    } else {
        ((20.0 * gain.log10()) as f32).max(ENVELOPE_MIN_DB)
    }
}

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
        } else if bent || silent {
            for step in 1..SEGMENT_STEPS {
                let at = point.at as f64
                    + (next.at - point.at) as f64 * step as f64 / SEGMENT_STEPS as f64;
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
            (x >= -POINT_PX && x <= strip.g.width + POINT_PX)
                .then(|| (index, x, strip.y(point.value)))
        })
        .collect()
}

/// The grip under (`x`, `y`) of the box, if any. The corners' fade handles are above the points, as in React.
pub fn handle_at(
    curves: &[(CurveStrip, &[CurvePoint])],
    fade_in: u64,
    fade_out: u64,
    fades: bool,
    g: &Geometry,
    (x, y): (f64, f64),
) -> Option<Handle> {
    if fades && (-HANDLE_REACH_PX..=HANDLE_PX + HANDLE_REACH_PX).contains(&y) {
        let (fin, fout) = fade_px(fade_in, fade_out, g);
        for (which, end) in [(Fade::In, fin), (Fade::Out, g.width - fout)] {
            let left = handle_left(end, g.width);
            if x >= left - HANDLE_REACH_PX && x <= left + HANDLE_PX + HANDLE_REACH_PX {
                return Some(Handle::Fade(which));
            }
        }
    }
    curves.iter().find_map(|(strip, points)| {
        env_squares(points, strip)
            .into_iter()
            .rev()
            .find(|&(_, px, py)| {
                (x - px).abs() <= POINT_REACH_PX && (y - py).abs() <= POINT_REACH_PX
            })
            .map(|(index, ..)| Handle::Point(strip.of, index))
    })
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
    fn a_fade_in_should_rise_and_a_fade_out_fall_over_its_width() {
        let up = fade_line(FadeCurve::Linear, Fade::In, 80.0, 100.0);
        // Both ends sit half a pixel inside the box, on its bottom and top edges.
        assert_eq!(up.first(), Some(&(0.0, 99.5)));
        assert_eq!(up.last(), Some(&(80.0, 0.5)));
        let down = fade_line(FadeCurve::EqualPower, Fade::Out, 80.0, 100.0);
        assert!(
            (down.first().unwrap().1 - 0.5).abs() < 1e-6,
            "full at its start"
        );
        assert!(
            (down.last().unwrap().1 - 99.5).abs() < 1e-6,
            "silent at its end"
        );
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
    fn a_fade_handle_should_stay_inside_the_box() {
        assert_eq!(handle_left(0.0, 200.0), 0.0);
        assert_eq!(handle_left(100.0, 200.0), 95.0);
        assert_eq!(handle_left(200.0, 200.0), 188.0);
        assert_eq!(
            handle_left(5.0, 8.0),
            0.0,
            "a tiny box keeps it at its edge"
        );
    }

    #[test]
    fn the_fade_curves_should_cycle_through_all_four() {
        let mut curve = FadeCurve::Linear;
        let mut seen = vec![curve];
        for _ in 0..3 {
            curve = next_fade_curve(curve);
            assert!(!seen.contains(&curve));
            seen.push(curve);
        }
        assert_eq!(next_fade_curve(curve), FadeCurve::Linear);
    }

    #[test]
    fn the_second_fade_should_give_way_to_the_first() {
        assert_eq!(fades_after(0, 40, 100, Fade::In, 70), (70, 30));
        assert_eq!(fades_after(60, 0, 100, Fade::Out, 20), (60, 40));
        assert_eq!(fades_after(0, 0, 100, Fade::In, -5), (0, 0));
        assert_eq!(fades_after(0, 0, 100, Fade::In, 500), (100, 0));
    }

    #[test]
    fn the_line_should_follow_the_points_and_run_flat_to_the_edges() {
        let points = [point(50_000, 0.0), point(150_000, -60.0)];
        let line = env_line(&points, &volume(g()));
        // 0 dB is 80% up the fader, a fifth of the 92 px between the highest and silence, which end 4 px from the edges.
        let (first, last) = (line.first().unwrap(), line.last().unwrap());
        assert!(first.0 == 0.0 && (first.1 - 22.4).abs() < 1e-3);
        assert_eq!(*last, (400.0, 96.0));
        assert!(
            line.iter()
                .any(|&(x, y)| x == 100.0 && (y - 22.4).abs() < 1e-3)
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
    fn a_press_should_take_the_fade_handles_before_the_points() {
        let points = [point(0, 6.0)];
        let g = g();
        let curves = [(volume(g), &points[..])];
        // The point is at the top left, where the fade in handle is: the handle wins.
        assert_eq!(
            handle_at(&curves, 0, 0, true, &g, (2.0, 2.0)),
            Some(Handle::Fade(Fade::In))
        );
        assert_eq!(
            handle_at(&curves, 0, 0, true, &g, (396.0, 3.0)),
            Some(Handle::Fade(Fade::Out))
        );
        assert_eq!(handle_at(&curves, 0, 0, true, &g, (200.0, 60.0)), None);
        // A video clip has no points; with the fades off nothing is taken at the corner but the point.
        assert_eq!(
            handle_at(&curves, 0, 0, false, &g, (2.0, 4.0)),
            Some(Handle::Point(ClipCurve::Volume, 0))
        );
    }

    #[test]
    fn a_press_should_take_the_point_it_is_over() {
        let points = [point(10_000, 0.0), point(100_000, -12.0)];
        let g = g();
        let curves = [(volume(g), &points[..])];
        assert_eq!(
            handle_at(&curves, 0, 0, true, &g, (200.0, 50.0 + 1.0)),
            Some(Handle::Point(ClipCurve::Volume, 1)),
            "-12 dB is half way up the fader"
        );
        assert_eq!(handle_at(&curves, 0, 0, true, &g, (200.0, 70.0)), None);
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
        // 20 px right at 2 px a frame is 10 frames; 9.2 px down is a tenth of the fader.
        let (tick, db) = dragged(20_000, 0.0, 20.0, 9.2, &g);
        assert_eq!(tick, 30_000.0);
        assert!((db - fader_to_db(0.7)).abs() < 1e-3);
        // x = 0 is the clip's first frame, `offset` frames into the file.
        let (tick, db) = new_point(0.0, 22.4, &g);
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
        let at = |y| handle_at(&curves, 0, 0, true, &box_, (200.0, y));
        assert_eq!(at(30.0), Some(Handle::Point(ClipCurve::Opacity, 0)));
        assert_eq!(at(68.0), Some(Handle::Point(ClipCurve::Volume, 0)));
        assert_eq!(new_point(200.0, 17.0, &picture), (100_000, 0.75));
        assert!(new_point(200.0, sound.y(0.0), &sound).1.abs() < 1e-3);
        // 13 px of the 52 are a quarter; past the edge it stops.
        assert_eq!(dragged(0, 0.5, 0.0, 13.0, &picture).1, 0.25);
        assert_eq!(dragged(0, 0.5, 0.0, 99.0, &picture).1, 0.0);
        assert_eq!(idle_line(&picture), [(0.0, 4.0), (400.0, 4.0)]);
    }
}
