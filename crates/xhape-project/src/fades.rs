//! Fades are points of the curves of a clip like any other: one of silence (or clear) on the clip's edge and one where
//! the curve is whole again. What is here makes them, keeps them on the edge when it is trimmed, and turns the fades
//! older projects kept apart into them.

use xhape_core::FrameRate;

use super::model::{
    AudioAsset, AudioClip, Bezier, ClipCurve, CurvePoint, ENVELOPE_MIN_DB,
    ENVELOPE_TICKS_PER_FRAME, EnvCurve, EnvPoint, FadeCurve, MAX_ENVELOPE_POINTS, Project,
    TrackKind, VideoAsset, VideoClip, db_at, gain_height, opacity_at,
};

/// How far from the edge the first point of a fade can be: the window and the backend can round the end of a clip to
/// different frames.
const EDGE_TICKS: u64 = ENVELOPE_TICKS_PER_FRAME;

/// Points a fade of an older project is measured at when the curve is not flat under it.
const SAMPLES: u64 = 16;

fn floor(of: ClipCurve) -> f32 {
    match of {
        ClipCurve::Volume => ENVELOPE_MIN_DB,
        ClipCurve::Opacity => 0.0,
    }
}

fn value_at(points: &[CurvePoint], of: ClipCurve, tick: u64) -> f32 {
    match of {
        ClipCurve::Volume => db_at(points, tick as f64),
        ClipCurve::Opacity => opacity_at(points, tick as f64),
    }
}

fn height(of: ClipCurve, value: f32) -> f64 {
    f64::from(match of {
        ClipCurve::Volume => gain_height(value),
        ClipCurve::Opacity => value,
    })
}

/// The curve that draws a straight line between two values. To or from silence `Linear` is a line in amplitude, which
/// bends on the fader's scale, so there it takes a pair of handles.
pub fn straight(of: ClipCurve, from: f32, to: f32) -> EnvCurve {
    if of == ClipCurve::Volume && from.min(to) <= ENVELOPE_MIN_DB {
        EnvCurve::Bezier(Bezier::straight(height(of, from), height(of, to)))
    } else {
        EnvCurve::Linear
    }
}

/// The points of the fade at the edge `edge` (in ticks of the file) of a clip, as the one on the edge and the one where
/// the curve is whole; none when the curve does not fade there.
pub fn fade_at(points: &[CurvePoint], of: ClipCurve, out: bool, edge: u64) -> Option<[usize; 2]> {
    let silent = |index: usize| points[index].value <= floor(of);
    let first = points
        .iter()
        .position(|point| point.at.abs_diff(edge) <= EDGE_TICKS && point.value <= floor(of))?;
    let whole = if out {
        first.checked_sub(1)?
    } else {
        first + 1
    };
    (whole < points.len() && !silent(whole)).then_some([first, whole])
}

/// `points` with a fade between the edge `edge` and `to`, where the curve keeps the value it had. The points in between
/// and past the edge go. Nothing changes when there is a fade already, or no room for one.
pub fn faded(
    points: &[CurvePoint],
    of: ClipCurve,
    out: bool,
    edge: u64,
    to: u64,
) -> Vec<CurvePoint> {
    let value = value_at(points, of, to);
    if (out && to >= edge)
        || (!out && to <= edge)
        || value <= floor(of)
        || fade_at(points, of, out, edge).is_some()
    {
        return points.to_vec();
    }
    let ends = if out {
        (value, floor(of))
    } else {
        (floor(of), value)
    };
    let stretch = [(edge.min(to), ends.0), (edge.max(to), ends.1)].map(|(at, value)| CurvePoint {
        at,
        value,
        curve: straight(of, ends.0, ends.1),
    });
    replaced(points, out, to, stretch.to_vec())
}

/// `points` with all from `to` to the edge of the clip, and past it, changed for `stretch`.
fn replaced(
    points: &[CurvePoint],
    out: bool,
    to: u64,
    mut stretch: Vec<CurvePoint>,
) -> Vec<CurvePoint> {
    if out {
        if let Some(last) = stretch.last_mut() {
            last.curve = EnvCurve::Linear;
        }
        let kept = points.partition_point(|point| point.at < to);
        return points[..kept].iter().cloned().chain(stretch).collect();
    }
    // The line goes on from the fade with the curve it had there.
    let next = points.partition_point(|point| point.at <= to);
    if let Some(last) = stretch.last_mut() {
        last.curve = next
            .checked_sub(1)
            .map_or(EnvCurve::Linear, |from| points[from].curve);
    }
    stretch.extend_from_slice(&points[next..]);
    stretch
}

/// Takes the fade on an edge that was trimmed from `was` to `edge` along with it, as long as it was. `other` is the
/// other edge of the clip, which it cannot pass.
fn follow(points: &mut Vec<CurvePoint>, of: ClipCurve, out: bool, [was, edge, other]: [u64; 3]) {
    if was == edge {
        return;
    }
    let Some([first, whole]) = fade_at(points, of, out, was) else {
        return;
    };
    let length = points[first].at.abs_diff(points[whole].at);
    let mut pair = [
        points[first.min(whole)].clone(),
        points[first.max(whole)].clone(),
    ];
    if out {
        let to = edge.saturating_sub(length).max(other);
        pair[0].at = to;
        pair[1].at = edge;
        points.truncate(whole);
        points.retain(|point| point.at < to);
        points.extend(pair);
    } else {
        let to = (edge + length).min(other);
        pair[0].at = edge;
        pair[1].at = to;
        points.drain(..=whole);
        points.retain(|point| point.at > to);
        points.splice(0..0, pair);
    }
}

/// The two edges of a clip, in ticks of its file.
pub(crate) type Edges = (u64, u64);

pub(crate) fn edges(offset: u64, length: u64) -> Edges {
    (
        offset * ENVELOPE_TICKS_PER_FRAME,
        (offset + length) * ENVELOPE_TICKS_PER_FRAME,
    )
}

/// Keeps the fades of a curve on the edges of a clip trimmed from `was` to `now`.
pub(crate) fn follow_edges(points: &mut Vec<CurvePoint>, of: ClipCurve, was: Edges, now: Edges) {
    follow(points, of, false, [was.0, now.0, now.1]);
    follow(points, of, true, [was.1, now.1, now.0]);
}

/// Edits an envelope of a clip as the curve it is.
pub(crate) fn with_volume(envelope: &mut Vec<EnvPoint>, edit: impl FnOnce(&mut Vec<CurvePoint>)) {
    let mut points = envelope.iter().map(CurvePoint::from).collect();
    edit(&mut points);
    *envelope = points.into_iter().map(EnvPoint::from).collect();
}

// ---- The fades of projects before format 19 ----

/// A fade as those projects kept it: how many frames it takes and its shape.
type Old = (u64, FadeCurve);

/// The curve of the stretch that has the shape of an old fade up to the height `to` (nearly, for an equal power one).
fn shape(curve: FadeCurve, out: bool, to: f64) -> EnvCurve {
    match (curve, out) {
        (FadeCurve::Linear, _) => EnvCurve::Linear,
        (FadeCurve::SCurve, _) => EnvCurve::Smooth,
        (FadeCurve::EqualPower, false) | (FadeCurve::Exponential, true) => EnvCurve::Fast,
        (FadeCurve::EqualPower, true) | (FadeCurve::Exponential, false) => EnvCurve::Slow,
        (FadeCurve::Bezier(b), false) => EnvCurve::Bezier(Bezier {
            y1: b.y1 * to,
            y2: b.y2 * to,
            ..b
        }),
        (FadeCurve::Bezier(b), true) => EnvCurve::Bezier(Bezier {
            x1: 1.0 - b.x2,
            y1: b.y2 * to,
            x2: 1.0 - b.x1,
            y2: b.y1 * to,
        }),
    }
}

fn settle(points: &mut Vec<CurvePoint>, of: ClipCurve, out: bool, fade: Old, edge: u64) {
    let length = fade.0 * ENVELOPE_TICKS_PER_FRAME;
    if length == 0 {
        return;
    }
    let to = if out { edge - length } else { edge + length };
    let (low, high) = (edge.min(to), edge.max(to));
    let flat = value_at(points, of, low) == value_at(points, of, high)
        && !points.iter().any(|point| low < point.at && point.at < high);
    let level = value_at(points, of, to);
    if flat && level <= floor(of) {
        return;
    }
    if flat {
        let ends = if out {
            [level, floor(of)]
        } else {
            [floor(of), level]
        };
        let curve = shape(fade.1, out, height(of, level));
        let stretch = vec![
            CurvePoint {
                at: low,
                value: ends[0],
                curve,
            },
            CurvePoint {
                at: high,
                value: ends[1],
                curve,
            },
        ];
        *points = replaced(points, out, to, stretch);
        return;
    }
    // The curve moves under the fade: both together are measured along it.
    let stretch = (0..=SAMPLES)
        .map(|sample| {
            let at = low + length * sample / SAMPLES;
            let gain = fade.1.shape(at.abs_diff(edge) as f32 / length as f32);
            let value = value_at(points, of, at);
            let value = match of {
                ClipCurve::Volume => (value + 20.0 * gain.log10()).max(ENVELOPE_MIN_DB),
                ClipCurve::Opacity => value * gain,
            };
            CurvePoint {
                at,
                value,
                curve: EnvCurve::Linear,
            }
        })
        .collect();
    *points = replaced(points, out, to, stretch);
}

/// The curve with the two old fades of a clip in it, or none when it does not fit in one.
fn with_old(
    points: &[CurvePoint],
    of: ClipCurve,
    fades: [Old; 2],
    (start, end): Edges,
) -> Option<Vec<CurvePoint>> {
    let mut points = points.to_vec();
    settle(&mut points, of, false, fades[0], start);
    settle(&mut points, of, true, fades[1], end);
    (points.len() <= MAX_ENVELOPE_POINTS).then_some(points)
}

/// The old fades of a clip that lasts `length` frames, held inside it.
fn old(fade_in: u64, fade_out: u64, curves: [FadeCurve; 2], length: u64) -> [Old; 2] {
    let fade_in = fade_in.min(length);
    [
        (fade_in, curves[0]),
        (fade_out.min(length - fade_in), curves[1]),
    ]
}

/// Turns the old fades of a clip that plays `length` frames into points of its volume.
pub(crate) fn settle_audio(clip: &mut AudioClip, length: u64) {
    if clip.fade_in == 0 && clip.fade_out == 0 {
        return;
    }
    let curves = [clip.fade_in_curve, clip.fade_out_curve];
    let fades = old(clip.fade_in, clip.fade_out, curves, length);
    let volume: Vec<CurvePoint> = clip.envelope.iter().map(Into::into).collect();
    let edges = edges(clip.offset, length);
    if let Some(volume) = with_old(&volume, ClipCurve::Volume, fades, edges) {
        clip.envelope = volume.into_iter().map(Into::into).collect();
        (clip.fade_in, clip.fade_out) = (0, 0);
        clip.fade_in_curve = FadeCurve::Linear;
        clip.fade_out_curve = FadeCurve::Linear;
    }
}

/// The same for a video clip, whose picture and sound faded together.
pub(crate) fn settle_video(clip: &mut VideoClip, length: u64) {
    if clip.fade_in == 0 && clip.fade_out == 0 {
        return;
    }
    let curves = [clip.fade_in_curve, clip.fade_out_curve];
    let fades = old(clip.fade_in, clip.fade_out, curves, length);
    let volume: Vec<CurvePoint> = clip.envelope.iter().map(Into::into).collect();
    let edges = edges(clip.offset, length);
    if let (Some(opacity), Some(volume)) = (
        with_old(&clip.opacity, ClipCurve::Opacity, fades, edges),
        with_old(&volume, ClipCurve::Volume, fades, edges),
    ) {
        clip.opacity = opacity;
        clip.envelope = volume.into_iter().map(Into::into).collect();
        (clip.fade_in, clip.fade_out) = (0, 0);
        clip.fade_in_curve = FadeCurve::Linear;
        clip.fade_out_curve = FadeCurve::Linear;
    }
}

/// Whether a clip of `project` still has the fades of an older project.
pub(crate) fn has_old(project: &Project) -> bool {
    project
        .timelines
        .iter()
        .flat_map(|timeline| &timeline.tracks)
        .any(|track| match &track.kind {
            TrackKind::Audio { clips } => clips.iter().any(|c| c.fade_in + c.fade_out > 0),
            TrackKind::Video { clips } => clips.iter().any(|c| c.fade_in + c.fade_out > 0),
            _ => false,
        })
}

/// Turns the old fades of every clip into points of its curves. `audio` and `video` tell how many frames an asset lasts
/// at a rate; a clip that plays all of a file that cannot be read keeps its fades, which still sound and show, until it
/// can.
pub fn settle_fades(
    project: &mut Project,
    audio: impl Fn(&AudioAsset, FrameRate) -> Option<u64>,
    video: impl Fn(&VideoAsset, FrameRate) -> Option<u64>,
) {
    let (assets, videos) = (&project.assets, &project.videos);
    for timeline in &mut project.timelines {
        let rate = timeline.timecode.frame_rate;
        for track in &mut timeline.tracks {
            match &mut track.kind {
                TrackKind::Audio { clips } => {
                    for clip in clips.iter_mut().filter(|c| c.fade_in + c.fade_out > 0) {
                        let asset = assets.iter().find(|asset| asset.id == clip.asset);
                        let length = asset
                            .and_then(|asset| audio(asset, rate))
                            .map(|frames| clip.played_frames(frames));
                        if let Some(length) = length.or(clip.length) {
                            settle_audio(clip, length);
                        }
                    }
                }
                TrackKind::Video { clips } => {
                    for clip in clips.iter_mut().filter(|c| c.fade_in + c.fade_out > 0) {
                        let asset = videos.iter().find(|asset| asset.id == clip.asset);
                        let length = asset
                            .and_then(|asset| video(asset, rate))
                            .map(|frames| clip.played_frames(frames));
                        if let Some(length) = length.or(clip.length) {
                            settle_video(clip, length);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(frames: u64, value: f32) -> CurvePoint {
        CurvePoint {
            at: frames * ENVELOPE_TICKS_PER_FRAME,
            value,
            curve: EnvCurve::Linear,
        }
    }

    fn places(points: &[CurvePoint]) -> Vec<(u64, f32)> {
        points
            .iter()
            .map(|point| (point.at / ENVELOPE_TICKS_PER_FRAME, point.value))
            .collect()
    }

    #[test]
    fn a_fade_should_be_two_points_that_reach_the_value_the_curve_had() {
        let opacity = [point(0, 0.5), point(20, 0.5), point(80, 1.0)];
        let up = faded(&opacity, ClipCurve::Opacity, false, 0, 50_000);
        assert_eq!(places(&up), [(0, 0.0), (50, 0.75), (80, 1.0)]);
        let both = faded(&up, ClipCurve::Opacity, true, 100_000, 90_000);
        assert_eq!(
            places(&both),
            [(0, 0.0), (50, 0.75), (80, 1.0), (90, 1.0), (100, 0.0)]
        );
        assert_eq!(fade_at(&both, ClipCurve::Opacity, false, 0), Some([0, 1]));
        assert_eq!(
            fade_at(&both, ClipCurve::Opacity, true, 100_000),
            Some([4, 3])
        );
        // It fades there already, and a fade of no length is none.
        assert_eq!(faded(&both, ClipCurve::Opacity, false, 0, 10_000), both);
        assert_eq!(faded(&[], ClipCurve::Opacity, false, 5_000, 5_000), []);
    }

    #[test]
    fn a_fade_of_the_volume_should_be_straight_as_it_is_drawn() {
        let points = faded(&[], ClipCurve::Volume, false, 0, 100_000);
        for tick in [25_000.0, 50_000.0, 75_000.0] {
            let height = gain_height(db_at(&points, tick));
            assert!((height - 0.8 * tick as f32 / 100_000.0).abs() < 1e-4);
        }
    }

    #[test]
    fn a_fade_should_follow_the_edge_that_is_trimmed() {
        let mut points = faded(&[point(60, 0.5)], ClipCurve::Opacity, false, 0, 20_000);
        points = faded(&points, ClipCurve::Opacity, true, 100_000, 90_000);
        assert_eq!(
            places(&points),
            [(0, 0.0), (20, 0.5), (60, 0.5), (90, 0.5), (100, 0.0)]
        );
        follow_edges(
            &mut points,
            ClipCurve::Opacity,
            edges(0, 100),
            edges(10, 50),
        );
        assert_eq!(
            places(&points),
            [(10, 0.0), (30, 0.5), (50, 0.5), (60, 0.0)]
        );
    }

    #[test]
    fn the_fades_of_an_older_project_should_sound_the_same() {
        let mut clip = AudioClip::new("c", "a", 0);
        clip.offset = 10;
        clip.fade_in = 40;
        clip.fade_out = 20;
        clip.fade_out_curve = FadeCurve::Exponential;
        let gain = |clip: &AudioClip, frame: f64| {
            let points: Vec<CurvePoint> = clip.envelope.iter().map(Into::into).collect();
            10f32.powf(db_at(&points, frame * 1000.0) / 20.0)
        };
        let mut plain = clip.clone();
        settle_audio(&mut plain, 100);
        assert_eq!((plain.fade_in, plain.fade_out), (0, 0));
        assert!((gain(&plain, 20.0) - 0.25).abs() < 1e-3);
        assert!((gain(&plain, 60.0) - 1.0).abs() < 1e-3);
        assert!((gain(&plain, 100.0) - 0.25).abs() < 1e-3);
        // Over a curve that moves, both together.
        clip.envelope = vec![point(10, 0.0).into(), point(110, -20.0).into()];
        let drawn = clip.clone();
        settle_audio(&mut clip, 100);
        for (frame, fade) in [(30.0, 0.5), (60.0, 1.0), (100.0, 0.25)] {
            assert!((gain(&clip, frame) - gain(&drawn, frame) * fade).abs() < 0.01);
        }
    }

    #[test]
    fn a_clip_whose_file_cannot_be_read_should_keep_its_old_fades() {
        let mut project = Project::new("Show", FrameRate::Fps25);
        let mut whole = AudioClip::new("whole", "a", 0);
        whole.fade_out = 10;
        let mut cut = whole.clone();
        (cut.id, cut.length) = ("cut".into(), Some(100));
        project.timelines[0].tracks.push(crate::model::Track {
            collapsed: false,
            audio_output: Default::default(),
            id: "t".into(),
            name: "Audio".into(),
            muted: false,
            gain_db: None,
            color: None,
            kind: TrackKind::Audio {
                clips: vec![whole, cut],
            },
        });
        settle_fades(&mut project, |_, _| None, |_, _| None);
        let TrackKind::Audio { clips } = &project.timelines[0].tracks[0].kind else {
            unreachable!()
        };
        assert_eq!((clips[0].fade_out, clips[0].envelope.len()), (10, 0));
        assert_eq!((clips[1].fade_out, clips[1].envelope.len()), (0, 2));
        assert!(has_old(&project));
    }
}
