//! Time to pixels, and which ticks the ruler and the graticule draw: the maths of `src/timeline/scale.ts`.

use xhape_project::BeatSegment;

pub const MIN_PX_PER_FRAME: f64 = 0.003;
pub const MAX_PX_PER_FRAME: f64 = 40.0;
pub const DEFAULT_PX_PER_FRAME: f64 = 1.6;

/// Smallest gap between labelled ticks, in pixels.
const MIN_MAJOR_PX: f64 = 96.0;
const MIN_MINOR_PX: f64 = 12.0;
/// Pixels the visible range moves in: ticks are made again once per chunk, not at every pixel.
const RANGE_CHUNK: f64 = 1024.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticks {
    /// Frames between labelled ticks.
    pub major: u64,
    /// Frames between unlabelled ticks, when they are not too close.
    pub minor: Option<u64>,
    /// The major interval is a whole number of seconds, so labels can drop the frames.
    pub whole_seconds: bool,
}

fn candidates(fps: u64) -> Vec<u64> {
    let mut all: Vec<u64> = vec![1, 2, 5, 10];
    for seconds in [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1_800, 3_600] {
        let frames = seconds * fps;
        if all.last().is_none_or(|last| frames > *last) {
            all.push(frames);
        }
    }
    all
}

/// Tick spacing for the zoom level, so labels never crowd each other.
pub fn pick_ticks(px_per_frame: f64, fps: u64) -> Ticks {
    let all = candidates(fps);
    let major = all
        .iter()
        .copied()
        .find(|frames| *frames as f64 * px_per_frame >= MIN_MAJOR_PX)
        .unwrap_or(all[all.len() - 1]);
    let minor = [5, 4, 2]
        .into_iter()
        .find(|d| major % d == 0 && (major / d) as f64 * px_per_frame >= MIN_MINOR_PX)
        .map(|d| major / d);
    Ticks {
        major,
        minor,
        whole_seconds: major >= fps && major % fps == 0,
    }
}

pub fn clamp_zoom(px_per_frame: f64) -> f64 {
    px_per_frame.clamp(MIN_PX_PER_FRAME, MAX_PX_PER_FRAME)
}

/// Pixel column of a frame: the ruler, graticule, clips and playhead all use this rounding.
pub fn frame_x(frame: f64, px_per_frame: f64) -> f64 {
    (frame * px_per_frame).round()
}

/// A stretch of the timeline, in pixels from its origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PixelRange {
    pub from: f64,
    pub to: f64,
}

/// The part of a timeline `total` pixels wide that needs ticks: what is on screen and a screenful each
/// side, in whole chunks.
pub fn visible_range(left: f64, view_width: f64, total: f64) -> PixelRange {
    let margin = view_width.max(RANGE_CHUNK);
    let clamp = |x: f64| x.clamp(0.0, total);
    PixelRange {
        from: clamp(((left - margin) / RANGE_CHUNK).floor() * RANGE_CHUNK),
        to: clamp(((left + view_width + margin) / RANGE_CHUNK).ceil() * RANGE_CHUNK),
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TickPositions {
    /// Frames of the labelled ticks, with their label text when the ruler counts bars.
    pub major: Vec<(f64, Option<String>)>,
    /// Frames of the unlabelled ticks, without the ones that coincide with a major tick.
    pub minor: Vec<f64>,
}

/// Every tick up to `width` pixels, or only those inside `range`.
pub fn tick_positions(
    px_per_frame: f64,
    fps: u64,
    width: f64,
    range: Option<PixelRange>,
) -> TickPositions {
    let ticks = pick_ticks(px_per_frame, fps);
    let frames = (width.min(range.map_or(width, |r| r.to)) / px_per_frame).ceil() as u64;
    let first = (range.map_or(0.0, |r| r.from) / px_per_frame)
        .floor()
        .max(0.0) as u64;
    let mut out = TickPositions::default();
    let mut f = first.div_ceil(ticks.major) * ticks.major;
    while f <= frames {
        out.major.push((f as f64, None));
        f += ticks.major;
    }
    if let Some(step) = ticks.minor {
        let mut f = first.div_ceil(step) * step;
        while f <= frames {
            if f % ticks.major != 0 {
                out.minor.push(f as f64);
            }
            f += step;
        }
    }
    out
}

/// Beats between labelled ticks and between unlabelled ones (`None` for none): every beat when there is
/// room, else whole bars, doubling until labels cannot crowd.
pub(super) fn bar_steps(px_per_frame: f64, beat: f64, per_bar: u64) -> (u64, Option<u64>) {
    let beat_px = beat * px_per_frame;
    let mut step = 1;
    if beat_px < MIN_MAJOR_PX {
        step = per_bar.max(1);
        while (step as f64) * beat_px < MIN_MAJOR_PX {
            step *= 2;
        }
    }
    let mut minor = None;
    if step > 1 {
        if beat_px >= MIN_MINOR_PX {
            minor = Some(1);
        } else if step > per_bar && per_bar as f64 * beat_px >= MIN_MINOR_PX {
            minor = Some(per_bar);
        }
    }
    (step, minor)
}

/// Every bar line and beat up to `width` pixels (or inside `range`): bar numbers (`3`) and, zoomed in,
/// beats (`3.2`).
pub fn bar_tick_positions(
    px_per_frame: f64,
    segments: &[BeatSegment],
    width: f64,
    range: Option<PixelRange>,
) -> TickPositions {
    let last = (width.min(range.map_or(width, |r| r.to)) / px_per_frame).ceil();
    let first = (range.map_or(0.0, |r| r.from) / px_per_frame)
        .floor()
        .max(0.0);
    let mut out = TickPositions::default();
    for (at, segment) in segments.iter().enumerate() {
        let end = segments
            .get(at + 1)
            .map_or(f64::INFINITY, |s| s.start_frame);
        if end < first || segment.start_frame > last {
            continue;
        }
        let beat = segment.beat_frames;
        let per_bar = u64::from(segment.beats_per_bar).max(1);
        let (step, minor_step) = bar_steps(px_per_frame, beat, per_bar);
        let from = ((first - segment.start_frame) / beat).floor().max(0.0) as u64;
        let to = ((last.min(end) - segment.start_frame) / beat)
            .ceil()
            .max(0.0) as u64;
        for n in from..=to {
            let frame = segment.start_frame + n as f64 * beat;
            // The next segment starts its own beat here.
            if at + 1 < segments.len() && frame >= end {
                break;
            }
            let bar = segment.first_bar + n / per_bar;
            let in_bar = n % per_bar;
            if n % step == 0 {
                let label = if in_bar == 0 {
                    bar.to_string()
                } else {
                    format!("{bar}.{}", in_bar + 1)
                };
                out.major.push((frame, Some(label)));
            } else if minor_step.is_some_and(|m| n % m == 0) {
                out.minor.push(frame);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_ticks_should_label_whole_seconds_at_the_default_zoom() {
        let ticks = pick_ticks(DEFAULT_PX_PER_FRAME, 25);
        assert_eq!(ticks.major, 125, "5 s is 200 px, 2 s only 80 px");
        assert!(ticks.whole_seconds);
        assert_eq!(ticks.minor, Some(25));
    }

    #[test]
    fn pick_ticks_should_use_frames_when_zoomed_in_far() {
        let ticks = pick_ticks(MAX_PX_PER_FRAME, 25);
        assert_eq!(ticks.major, 5);
        assert!(!ticks.whole_seconds);
    }

    #[test]
    fn tick_positions_should_stay_inside_the_range() {
        let range = visible_range(5_000.0, 1_000.0, 100_000.0);
        let ticks = tick_positions(1.6, 25, 100_000.0, Some(range));
        assert!(ticks.major.iter().all(|(f, _)| {
            let x = f * 1.6;
            x >= range.from - 200.0 && x <= range.to + 200.0
        }));
        assert!(ticks.minor.iter().all(|f| f % 125.0 != 0.0));
    }

    #[test]
    fn bar_ticks_should_number_the_bars_and_the_beats_when_there_is_room() {
        let segment = BeatSegment {
            start_frame: 0.0,
            beat_frames: 12.096,
            beats_per_bar: 4,
            beat_unit: 4,
            bpm: 124.0,
            first_bar: 1,
        };
        let far = bar_tick_positions(10.0, &[segment], 3_000.0, None);
        assert_eq!(far.major[0].1.as_deref(), Some("1"));
        assert_eq!(far.major[1].1.as_deref(), Some("1.2"));
        let near = bar_tick_positions(0.5, &[segment], 3_000.0, None);
        assert!(
            near.major
                .iter()
                .all(|(_, l)| l.as_deref().is_some_and(|l| !l.contains('.')))
        );
    }

    #[test]
    fn clamp_zoom_should_keep_inside_the_limits() {
        assert_eq!(clamp_zoom(0.0), MIN_PX_PER_FRAME);
        assert_eq!(clamp_zoom(1e9), MAX_PX_PER_FRAME);
    }
}
