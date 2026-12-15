//! What is drawn over the box of a clip (plan item C3): the curve of its fades, the line of its volume envelope with
//! its points, and where the handles are that a press can take. The maths of `src/audio/fade.ts`,
//! `src/audio/envelope.ts` and `ClipHandle`; the fade shape is the mixer's, so the line drawn is the curve heard.
//!
//! Positions here are in the pixels of the box: (0, 0) is its top left corner.

use xhape_engine::mixer::fade_shape;
use xhape_project::{ENVELOPE_TICKS_PER_FRAME, EnvCurve, EnvPoint, FadeCurve};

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
    /// The point `index` of the envelope.
    Point(usize),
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

/// How far along the line the curve of a segment is when it is `t` (0 to 1) through it.
pub fn curve_shape(curve: EnvCurve, t: f64) -> f64 {
    match curve {
        EnvCurve::Linear => t,
        EnvCurve::Smooth => t * t * (3.0 - 2.0 * t),
        EnvCurve::Fast => 1.0 - (1.0 - t) * (1.0 - t),
        EnvCurve::Slow => t * t,
        // The engine ramps to the next point over a few ms: at this scale that is a step at the end.
        EnvCurve::Hold => {
            if t < 1.0 {
                0.0
            } else {
                1.0
            }
        }
    }
}

/// The gain of `points` at `tick` in dB, as the mixer's `gain_at` has it: in dB between two points unless one is
/// silence. Never below silence.
pub fn db_at(points: &[EnvPoint], tick: f64) -> f32 {
    let Some(first) = points.first() else {
        return 0.0;
    };
    let next = points.partition_point(|p| p.at as f64 <= tick);
    if next == 0 {
        return first.gain_db;
    }
    let from = &points[next - 1];
    let Some(to) = points.get(next) else {
        return from.gain_db;
    };
    let t = (tick - from.at as f64) / (to.at as f64 - from.at as f64);
    let u = curve_shape(from.curve, t);
    let (a, b) = (linear(from.gain_db), linear(to.gain_db));
    let gain = if a > 0.0 && b > 0.0 {
        linear(from.gain_db + ((to.gain_db - from.gain_db) as f64 * u) as f32)
    } else {
        a + (b - a) * u
    };
    if gain <= 0.0 {
        ENVELOPE_MIN_DB
    } else {
        ((20.0 * gain.log10()) as f32).max(ENVELOPE_MIN_DB)
    }
}

/// The vertices of the line over a clip, as (tick, dB): every point, and more inside the segments that bend.
fn vertices(points: &[EnvPoint]) -> Vec<(f64, f32)> {
    let mut line = Vec::new();
    for (index, point) in points.iter().enumerate() {
        line.push((point.at as f64, point.gain_db));
        let Some(next) = points.get(index + 1) else {
            continue;
        };
        let bent = point.curve != EnvCurve::Linear;
        let silent = point.gain_db <= ENVELOPE_MIN_DB || next.gain_db <= ENVELOPE_MIN_DB;
        if point.curve == EnvCurve::Hold {
            line.push((next.at as f64, point.gain_db));
        } else if bent || silent {
            for step in 1..SEGMENT_STEPS {
                let at = point.at as f64
                    + (next.at - point.at) as f64 * step as f64 / SEGMENT_STEPS as f64;
                line.push((at, db_at(points, at)));
            }
        }
    }
    line
}

/// Where a point at `tick` (thousandths of a frame of the audio file) is, in pixels from the box's left edge.
pub fn env_x(tick: f64, g: &Geometry) -> f64 {
    (tick / ENVELOPE_TICKS_PER_FRAME as f64 - g.offset) * g.px
}

/// Where a gain is, in pixels from the box's top: the top is the highest on the fader, the bottom is silence.
pub fn env_y(db: f32, g: &Geometry) -> f64 {
    (1.0 - f64::from(db_to_fader(db))) * g.height
}

/// The line of the envelope over the box, flat to both edges (before the first point and after the last the gain
/// stays at theirs). Empty without points.
pub fn env_line(points: &[EnvPoint], g: &Geometry) -> Vec<(f64, f64)> {
    let mut line: Vec<(f64, f64)> = vertices(points)
        .into_iter()
        .map(|(tick, db)| (env_x(tick, g), env_y(db, g)))
        .collect();
    if let (Some(&(_, first)), Some(&(_, last))) = (line.first(), line.last()) {
        line.insert(0, (0.0, first));
        line.push((g.width, last));
    }
    line
}

/// The centres of the squares of the points that are inside the box (or touch it), y held inside it.
pub fn env_squares(points: &[EnvPoint], g: &Geometry) -> Vec<(usize, f64, f64)> {
    let half = POINT_PX / 2.0;
    points
        .iter()
        .enumerate()
        .filter_map(|(index, point)| {
            let x = env_x(point.at as f64, g);
            (x >= -POINT_PX && x <= g.width + POINT_PX).then(|| {
                let y = env_y(point.gain_db, g).clamp(half, (g.height - half).max(half));
                (index, x, y)
            })
        })
        .collect()
}

/// The grip under (`x`, `y`) of the box, if any. The corners' fade handles are above the points, as in React.
pub fn handle_at(
    points: &[EnvPoint],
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
    env_squares(points, g)
        .into_iter()
        .rev()
        .find(|&(_, px, py)| (x - px).abs() <= POINT_REACH_PX && (y - py).abs() <= POINT_REACH_PX)
        .map(|(index, ..)| Handle::Point(index))
}

/// `points` with the point `index` at `tick` and `gain_db` while it is dragged: between its neighbours and inside the
/// range of gains, so the line does not cross itself. Only what is drawn until the button is released; the backend
/// decides where the point lands.
pub fn preview_move(points: &[EnvPoint], index: usize, tick: f64, gain_db: f32) -> Vec<EnvPoint> {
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
    point.gain_db = gain_db.clamp(ENVELOPE_MIN_DB, ENVELOPE_MAX_DB);
    moved
}

/// Where a point dragged from (`tick`, `db`) by (`dx`, `dy`) pixels lands: the new tick and gain, before the magnet.
pub fn dragged(tick: u64, db: f32, dx: f64, dy: f64, g: &Geometry) -> (f64, f32) {
    let ticks = dx / g.px * ENVELOPE_TICKS_PER_FRAME as f64;
    let position = f64::from(db_to_fader(db)) - dy / g.height;
    (
        tick as f64 + ticks,
        fader_to_db(position.clamp(0.0, 1.0) as f32),
    )
}

/// The point a double click at (`x`, `y`) of the box adds: its tick (thousandths of a frame of the audio file, never
/// before the file) and gain. `x` may be moved by the magnet first.
pub fn new_point(x: f64, y: f64, g: &Geometry) -> (i64, f32) {
    let frames = x / g.px + g.offset;
    let position = (1.0 - y / g.height).clamp(0.0, 1.0);
    (
        (frames * ENVELOPE_TICKS_PER_FRAME as f64).round().max(0.0) as i64,
        fader_to_db(position as f32),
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

    fn point(at: u64, gain_db: f32) -> EnvPoint {
        EnvPoint {
            at,
            gain_db,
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
        let line = env_line(&points, &g());
        // 0 dB is 80% up the fader, so 20 px from the top; silence is the bottom.
        let (first, last) = (line.first().unwrap(), line.last().unwrap());
        assert!(first.0 == 0.0 && (first.1 - 20.0).abs() < 1e-3);
        assert_eq!(*last, (400.0, 100.0));
        assert!(
            line.iter()
                .any(|&(x, y)| x == 100.0 && (y - 20.0).abs() < 1e-3)
        );
        assert!(env_line(&[], &g()).is_empty());
    }

    #[test]
    fn a_curved_segment_should_be_drawn_with_more_vertices_than_a_straight_one() {
        let mut points = [point(0, 0.0), point(100_000, -12.0)];
        assert_eq!(env_line(&points, &g()).len(), 4);
        points[0].curve = EnvCurve::Smooth;
        assert_eq!(env_line(&points, &g()).len(), 2 + 2 + SEGMENT_STEPS - 1);
        points[0].curve = EnvCurve::Hold;
        let hold = env_line(&points, &g());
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
        // The point is at the top left, where the fade in handle is: the handle wins.
        assert_eq!(
            handle_at(&points, 0, 0, true, &g, (2.0, 2.0)),
            Some(Handle::Fade(Fade::In))
        );
        assert_eq!(
            handle_at(&points, 0, 0, true, &g, (396.0, 3.0)),
            Some(Handle::Fade(Fade::Out))
        );
        assert_eq!(handle_at(&points, 0, 0, true, &g, (200.0, 60.0)), None);
        // A video clip has no points; with the fades off nothing is taken at the corner but the point.
        assert_eq!(
            handle_at(&points, 0, 0, false, &g, (2.0, 4.0)),
            Some(Handle::Point(0))
        );
    }

    #[test]
    fn a_press_should_take_the_point_it_is_over() {
        let points = [point(10_000, 0.0), point(100_000, -12.0)];
        let g = g();
        assert_eq!(
            handle_at(&points, 0, 0, true, &g, (200.0, 50.0 + 1.0)),
            Some(Handle::Point(1)),
            "-12 dB is half way up the fader"
        );
        assert_eq!(handle_at(&points, 0, 0, true, &g, (200.0, 70.0)), None);
    }

    #[test]
    fn a_point_dragged_should_stay_between_its_neighbours() {
        let points = [point(1000, 0.0), point(5000, -6.0), point(9000, -6.0)];
        let moved = preview_move(&points, 1, 99_999.0, 40.0);
        assert_eq!((moved[1].at, moved[1].gain_db), (8999, ENVELOPE_MAX_DB));
        let moved = preview_move(&points, 1, -5.0, -90.0);
        assert_eq!((moved[1].at, moved[1].gain_db), (1001, ENVELOPE_MIN_DB));
        assert_eq!(points[1].at, 5000, "the stored points are not touched");
    }

    #[test]
    fn dragging_and_adding_a_point_should_map_pixels_to_ticks_and_gain() {
        let g = Geometry {
            offset: 10.0,
            ..g()
        };
        // 20 px right at 2 px a frame is 10 frames; 10 px down is a tenth of the fader.
        let (tick, db) = dragged(20_000, 0.0, 20.0, 10.0, &g);
        assert_eq!(tick, 30_000.0);
        assert_eq!(db, fader_to_db(0.7));
        // x = 0 is the clip's first frame, `offset` frames into the file.
        assert_eq!(new_point(0.0, 20.0, &g), (10_000, 0.0));
        assert_eq!(new_point(-100.0, 100.0, &g).0, 0, "never before the file");
        assert_eq!(new_point(0.0, 100.0, &g).1, ENVELOPE_MIN_DB);
    }
}
