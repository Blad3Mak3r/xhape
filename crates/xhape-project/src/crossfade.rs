//! The crossfade of two clips of one track that overlap: ordinary fades (see [`fades`](super::fades)) as long as the
//! overlap, made when an edit makes the clips overlap and changed or taken away when it changes the overlap. The sound
//! of one falls while the other rises; a picture only rises over the one under it, which stays whole. A curve that has a
//! fade of the user's or points of its own there is left alone.

use std::collections::HashMap;

use super::bulk_ops::{Lengths, slots};
use super::fades::{self, fade_at, faded, unfaded};
use super::model::{
    ClipCurve, CurvePoint, ENVELOPE_TICKS_PER_FRAME, EnvCurve, MAX_ENVELOPE_POINTS, Timeline,
    TrackKind,
};

/// The clips that overlap, the earlier and the later one, and by how many frames.
type Overlaps = HashMap<(String, String), u64>;

/// The pairs of clips of `timeline` that lead from one into the other. A clip inside another is no pair, nor is one that
/// starts before the clip under it has ended its own crossfade.
fn overlaps(timeline: &mut Timeline, lengths: &Lengths) -> Overlaps {
    let mut found = Overlaps::new();
    for track in &mut timeline.tracks {
        if !matches!(
            track.kind,
            TrackKind::Audio { .. } | TrackKind::Video { .. }
        ) {
            continue;
        }
        let texts: Vec<String> = match &track.kind {
            TrackKind::Video { clips } => {
                let texts = clips.iter().filter(|clip| clip.text.is_some());
                texts.map(|clip| clip.id.clone()).collect()
            }
            _ => Vec::new(),
        };
        let mut clips: Vec<(u64, u64, String)> = slots(&mut track.kind, lengths)
            .into_iter()
            .filter_map(|slot| Some((*slot.at, *slot.at + slot.len, slot.id?.clone())))
            // A text is over what is under it, not in its place.
            .filter(|(_, _, id)| !texts.contains(id))
            .collect();
        clips.sort();
        let mut free = 0;
        for pair in clips.windows(2) {
            let ((start, end, earlier), (from, to, later)) = (&pair[0], &pair[1]);
            if start < from && from < end && end < to && free <= *from {
                found.insert((earlier.clone(), later.clone()), end - from);
                free = *end;
            }
        }
    }
    found
}

/// Edits the curves of a clip that fade over one of its edges, given that edge in ticks of its file: the end when it is
/// the earlier clip (`out`), whose picture stays whole.
fn edit(
    timeline: &mut Timeline,
    lengths: &Lengths,
    (id, out): (&str, bool),
    mut change: impl FnMut(ClipCurve, &mut Vec<CurvePoint>, u64),
) {
    fades::clip_curves(timeline, id, lengths, |of, points, (start, end)| {
        if of.fades() && !(out && of == ClipCurve::Opacity) {
            change(of, points, if out { end } else { start });
        }
    });
}

/// Where a fade `frames` long from the edge `edge` is whole.
fn inside(edge: u64, out: bool, frames: u64) -> u64 {
    let ticks = frames * ENVELOPE_TICKS_PER_FRAME;
    if out {
        edge.saturating_sub(ticks)
    } else {
        edge + ticks
    }
}

/// Gives the clips of `after` that an edit of `before` made overlap, or overlap by another length, their crossfade, and
/// takes away the one of those that no longer do. `lengths` are of the media of both.
pub(crate) fn update(before: &Timeline, after: &mut Timeline, lengths: &Lengths) {
    let mut before = before.clone();
    let was = overlaps(&mut before, lengths);
    let now = overlaps(after, lengths);
    if was == now {
        return;
    }
    for ((earlier, later), &frames) in &was {
        if now.get(&(earlier.clone(), later.clone())) == Some(&frames) {
            continue;
        }
        for side in [(earlier.as_str(), true), (later.as_str(), false)] {
            // Only the fades that were as long as the overlap: another length is one the user chose.
            let mut ours = Vec::new();
            edit(&mut before, lengths, side, |of, points, edge| {
                let fade = fade_at(points, of, side.1, edge);
                if fade.is_some_and(|[_, whole]| points[whole].at == inside(edge, side.1, frames)) {
                    ours.push(of);
                }
            });
            edit(after, lengths, side, |of, points, edge| {
                if ours.contains(&of) {
                    *points = unfaded(points, of, side.1, edge);
                }
            });
        }
    }
    for ((earlier, later), &frames) in &now {
        if was.get(&(earlier.clone(), later.clone())) == Some(&frames) {
            continue;
        }
        for (id, out) in [(earlier.as_str(), true), (later.as_str(), false)] {
            edit(after, lengths, (id, out), |of, points, edge| {
                let to = inside(edge, out, frames);
                let (low, high) = (edge.min(to), edge.max(to));
                let drawn = points.iter().any(|p| low < p.at && p.at < high);
                if drawn
                    || fade_at(points, of, out, edge).is_some()
                    || points.len() + 2 > MAX_ENVELOPE_POINTS
                {
                    return;
                }
                *points = faded(points, of, out, edge, to);
                // Two sounds that cross in a straight line dip in the middle; these keep the power of both nearly level.
                if of == ClipCurve::Volume
                    && let Some(ends) = fade_at(points, of, out, edge)
                {
                    points[ends[0].min(ends[1])].curve =
                        if out { EnvCurve::Slow } else { EnvCurve::Fast };
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::{video_clip, video_project};
    use crate::model::{AudioClip, Project, db_at};

    /// The show with two song clips and two video clips of 100 frames, each pair starting at `at`.
    fn show(at: [u64; 2]) -> Project {
        let mut project = video_project();
        let mut first = video_clip(&mut project).clone();
        first.start = at[0];
        let mut second = first.clone();
        (second.id, second.start) = ("cv2".into(), at[1]);
        let tracks = &mut project.timelines[0].tracks;
        tracks.last_mut().unwrap().kind = TrackKind::Video {
            clips: vec![first, second],
        };
        tracks[0].kind = TrackKind::Audio {
            clips: ["c1", "c2"]
                .into_iter()
                .zip(at)
                .map(|(id, at)| {
                    let mut clip = AudioClip::new(id, "a1", at);
                    clip.length = Some(100);
                    clip
                })
                .collect(),
        };
        project
    }

    /// The show after the second clips go from one start to another.
    fn moved(project: &Project, to: u64) -> Project {
        let mut after = project.clone();
        for track in &mut after.timelines[0].tracks {
            match &mut track.kind {
                TrackKind::Audio { clips } => clips[1].start = to,
                TrackKind::Video { clips } => clips[1].start = to,
                _ => {}
            }
        }
        update(
            &project.timelines[0],
            &mut after.timelines[0],
            &Lengths::default(),
        );
        after.validate().unwrap();
        after
    }

    fn songs(project: &Project) -> [&AudioClip; 2] {
        let TrackKind::Audio { clips } = &project.timelines[0].tracks[0].kind else {
            panic!("a song");
        };
        [&clips[0], &clips[1]]
    }

    fn places(clip: &AudioClip) -> Vec<(u64, f32)> {
        let points = clip.envelope.iter();
        points.map(|p| (p.at / 1000, p.gain_db)).collect()
    }

    #[test]
    fn clips_that_come_to_overlap_should_cross() {
        let after = moved(&show([0, 200]), 80);
        let [first, second] = songs(&after);
        assert_eq!(places(first), [(80, 0.0), (100, -60.0)]);
        assert_eq!(places(second), [(0, -60.0), (20, 0.0)]);
        // As loud in the middle as each alone, within a dB.
        let gain = |clip: &AudioClip, frame: f64| {
            let points: Vec<CurvePoint> = clip.envelope.iter().map(Into::into).collect();
            10f64.powf(f64::from(db_at(&points, frame * 1000.0)) / 10.0)
        };
        let power = gain(first, 90.0) + gain(second, 10.0);
        assert!((10.0 * power.log10()).abs() < 1.0);
    }

    #[test]
    fn a_picture_should_rise_over_the_one_under_it() {
        let after = moved(&show([0, 200]), 80);
        let TrackKind::Video { clips } = &after.timelines[0].tracks.last().unwrap().kind else {
            panic!("videos");
        };
        assert!(clips[0].opacity.is_empty());
        // The files are read from their frame 5 on.
        let points: Vec<_> = clips[1].opacity.iter().map(|p| (p.at, p.value)).collect();
        assert_eq!(points, [(5_000, 0.0), (25_000, 1.0)]);
        assert_eq!(clips[0].envelope.len(), 2);
    }

    #[test]
    fn a_crossfade_should_follow_the_overlap_and_go_with_it() {
        let apart = show([0, 200]);
        let crossed = moved(&apart, 80);
        assert_eq!(moved(&crossed, 80), crossed);
        let longer = moved(&crossed, 50);
        assert_eq!(places(songs(&longer)[1]), [(0, -60.0), (50, 0.0)]);
        assert_eq!(places(songs(&longer)[0]), [(50, 0.0), (100, -60.0)]);
        assert_eq!(moved(&longer, 200), apart);
    }

    #[test]
    fn a_fade_of_the_user_should_stay() {
        let mut apart = show([0, 200]);
        let own = |project: &mut Project| {
            let TrackKind::Audio { clips } = &mut project.timelines[0].tracks[0].kind else {
                panic!("a song");
            };
            fades::with_volume(&mut clips[1].envelope, |points| {
                *points = faded(points, ClipCurve::Volume, false, 0, 7_000);
            });
        };
        own(&mut apart);
        let crossed = moved(&apart, 80);
        assert_eq!(places(songs(&crossed)[1]), [(0, -60.0), (7, 0.0)]);
        assert_eq!(moved(&crossed, 200), apart);
    }

    #[test]
    fn a_clip_inside_another_should_not_cross() {
        let mut project = show([0, 200]);
        let TrackKind::Audio { clips } = &mut project.timelines[0].tracks[0].kind else {
            panic!("a song");
        };
        clips[1].length = Some(10);
        let after = moved(&project, 30);
        assert!(songs(&after).iter().all(|clip| clip.envelope.is_empty()));
    }
}
