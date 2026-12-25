//! What the user can do to an audio clip besides moving it: trim its edges, fade it in and out, and
//! split it in two. The window only says which edit and at which frame of the timeline; the rules
//! (what stays in place, what is clamped, what is refused) live here.

use serde::Deserialize;

use super::error::{ProjectError, Result};
use super::fades;
use super::model::{AudioClip, ClipCurve, ENVELOPE_TICKS_PER_FRAME};
use super::speed::{self, Change, Speed, Timing};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipOp {
    /// Moves the start edge to the frame; the audio stays where it was on the timeline. An edge
    /// dragged too far stops at the other edge, or at the start of the asset.
    TrimStart,
    /// Moves the end edge to the frame.
    TrimEnd,
    /// Fades the volume in from the clip's start to the frame; a fade that is there takes that length.
    FadeIn,
    /// Fades the volume out from the frame to the clip's end, as [`ClipOp::FadeIn`].
    FadeOut,
    /// Cuts the clip in two at the frame.
    Split,
    /// Plays the same stretch of the file at this speed, from where the clip starts; the frame is not used.
    Speed(Speed),
    /// Plays the same stretch of the file slower or faster, so that the clip starts at the frame and ends where it did.
    StretchStart,
    /// The same, so that it ends at the frame.
    StretchEnd,
}

fn refused(clip: &AudioClip, why: &str) -> ProjectError {
    ProjectError::Invalid(format!("clip {}: {why}", clip.id))
}

/// Applies `op` at `frame` (a position of the timeline, counted like `start`) to `clip`, whose
/// asset lasts `asset_frames`. Gives the clips that replace it: one, or two for a split, whose new
/// half is called `new_id`.
pub fn apply(
    clip: &AudioClip,
    op: ClipOp,
    frame: u64,
    asset_frames: u64,
    new_id: impl FnOnce() -> String,
) -> Result<Vec<AudioClip>> {
    let rest = clip.speed.lasts(asset_frames).saturating_sub(clip.offset);
    let length = clip.played_frames(asset_frames);
    let end = clip.start + length;
    let mut edited = clip.clone();
    fades::settle_audio(&mut edited, length);
    let was = fades::edges(clip.offset, length);
    let fade = |edited: &mut AudioClip, out, edge| {
        // A frame before the clip is no fade.
        let to = (clip.offset + frame.max(clip.start) - clip.start) * ENVELOPE_TICKS_PER_FRAME;
        fades::with_volume(&mut edited.envelope, |points| {
            *points = fades::faded(points, ClipCurve::Volume, out, edge, to.min(was.1));
        });
    };
    let change = match op {
        ClipOp::Speed(speed) => Some(Change::To(speed)),
        ClipOp::StretchStart => Some(Change::Start(frame)),
        ClipOp::StretchEnd => Some(Change::End(frame)),
        _ => None,
    };
    if let Some(change) = change {
        speed::change(
            Timing {
                speed: &mut edited.speed,
                start: &mut edited.start,
                offset: &mut edited.offset,
                length: &mut edited.length,
                envelope: &mut edited.envelope,
                picture: Vec::new(),
            },
            change,
            length,
            asset_frames,
        );
        return Ok(vec![edited]);
    }
    match op {
        ClipOp::TrimStart => {
            if length == 0 {
                return Err(refused(clip, "there is no audio left to trim"));
            }
            // The audio cannot begin before the asset does, and at least a frame must remain.
            let start = frame
                .max(clip.start.saturating_sub(clip.offset))
                .min(end - 1);
            edited.offset = clip.offset + start - clip.start;
            edited.start = start;
            // An offset needs a length, so that the clip reads as it sounds without the asset.
            edited.length = (clip.length.is_some() || edited.offset > 0).then_some(end - start);
        }
        ClipOp::TrimEnd => {
            if length == 0 {
                return Err(refused(clip, "there is no audio left to trim"));
            }
            // At least a frame must remain, and no more than the asset has.
            let length = frame.saturating_sub(clip.start).max(1).min(rest);
            edited.length = (length < rest || clip.offset > 0).then_some(length);
        }
        ClipOp::FadeIn => fade(&mut edited, false, was.0),
        ClipOp::FadeOut => fade(&mut edited, true, was.1),
        ClipOp::Split => {
            if frame <= clip.start || frame >= end {
                return Err(refused(clip, "the cut must fall inside the clip"));
            }
            edited.length = Some(frame - clip.start);
            let mut second = AudioClip::new(new_id(), clip.asset.clone(), frame);
            second.gain_db = clip.gain_db;
            second.name = clip.name.clone();
            second.speed = clip.speed;
            second.offset = clip.offset + frame - clip.start;
            second.length = Some(end - frame);
            // The points are counted from the file, so both halves read them where they were.
            let cut = clip.offset + frame - clip.start;
            let envelope = std::mem::take(&mut edited.envelope);
            let within = |from: u64, to: u64| {
                points_within(
                    &envelope,
                    |point| point.at,
                    from * ENVELOPE_TICKS_PER_FRAME,
                    to * ENVELOPE_TICKS_PER_FRAME,
                )
            };
            edited.envelope = within(clip.offset, cut);
            second.envelope = within(cut, clip.offset + length);
            return Ok(vec![edited, second]);
        }
        // Done above.
        ClipOp::Speed(_) | ClipOp::StretchStart | ClipOp::StretchEnd => {}
    }
    let now = fades::edges(edited.offset, edited.played_frames(asset_frames));
    fades::with_volume(&mut edited.envelope, |points| {
        fades::follow_edges(points, ClipCurve::Volume, was, now);
    });
    Ok(vec![edited])
}

/// The points that shape a curve between `from` and `to` ticks of the file: those inside, and
/// the nearest one on each side, which the line to the first and from the last still leans on.
pub(crate) fn points_within<P: Clone>(
    points: &[P],
    at: impl Fn(&P) -> u64,
    from: u64,
    to: u64,
) -> Vec<P> {
    let first = points
        .partition_point(|point| at(point) <= from)
        .saturating_sub(1);
    let last = points
        .partition_point(|point| at(point) < to)
        .min(points.len().saturating_sub(1));
    points.get(first..=last).unwrap_or_default().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EnvPoint;

    const ASSET: u64 = 1000;

    fn clip() -> AudioClip {
        AudioClip::new("c1", "a1", 100)
    }

    fn edit(clip: &AudioClip, op: ClipOp, frame: u64) -> AudioClip {
        let mut result = apply(clip, op, frame, ASSET, || "c2".into()).unwrap();
        assert_eq!(result.len(), 1);
        result.remove(0)
    }

    #[test]
    fn trim_start_should_keep_the_audio_in_place_and_fix_the_length() {
        let trimmed = edit(&clip(), ClipOp::TrimStart, 150);
        assert_eq!(
            (trimmed.start, trimmed.offset, trimmed.length),
            (150, 50, Some(950))
        );
    }

    #[test]
    fn trim_start_should_stop_at_the_start_of_the_asset() {
        let trimmed = edit(&edit(&clip(), ClipOp::TrimStart, 150), ClipOp::TrimStart, 0);
        assert_eq!(
            (trimmed.start, trimmed.offset, trimmed.length),
            (100, 0, Some(1000))
        );
    }

    #[test]
    fn trim_start_should_leave_a_frame_when_dragged_past_the_end() {
        let trimmed = edit(&clip(), ClipOp::TrimStart, 5000);
        assert_eq!(trimmed.length, Some(1));
    }

    #[test]
    fn trim_end_should_set_the_length_and_drop_it_at_the_end_of_the_asset() {
        let trimmed = edit(&clip(), ClipOp::TrimEnd, 400);
        assert_eq!(trimmed.length, Some(300));
        assert_eq!(edit(&trimmed, ClipOp::TrimEnd, 5000).length, None);
    }

    #[test]
    fn trim_end_should_leave_a_frame_when_dragged_before_the_start() {
        assert_eq!(edit(&clip(), ClipOp::TrimEnd, 10).length, Some(1));
    }

    fn frames(clip: &AudioClip) -> Vec<(u64, f32)> {
        let points = clip.envelope.iter();
        points
            .map(|p| (p.at / ENVELOPE_TICKS_PER_FRAME, p.gain_db))
            .collect()
    }

    #[test]
    fn a_fade_should_be_points_that_go_with_the_edge() {
        let faded = edit(&edit(&clip(), ClipOp::FadeIn, 150), ClipOp::FadeOut, 1000);
        assert_eq!(
            frames(&faded),
            [(0, -60.0), (50, 0.0), (900, 0.0), (1000, -60.0)]
        );
        let trimmed = edit(&faded, ClipOp::TrimStart, 200);
        let trimmed = edit(&trimmed, ClipOp::TrimEnd, 600);
        assert_eq!(
            frames(&trimmed),
            [(100, -60.0), (150, 0.0), (400, 0.0), (500, -60.0)]
        );
        // Dragged no further than the edge there is none.
        assert_eq!(edit(&clip(), ClipOp::FadeIn, 100), clip());
        assert_eq!(edit(&clip(), ClipOp::FadeOut, 5000), clip());
    }

    #[test]
    fn split_should_cut_the_clip_in_two_that_continue_each_other() {
        let faded = edit(&edit(&clip(), ClipOp::FadeIn, 120), ClipOp::FadeOut, 1000);
        let halves = apply(&faded, ClipOp::Split, 400, ASSET, || "c2".into()).unwrap();
        let [first, second] = &halves[..] else {
            panic!("expected two clips")
        };
        assert_eq!(
            (first.start, first.offset, first.length),
            (100, 0, Some(300))
        );
        assert_eq!(
            (second.start, second.offset, second.length),
            (400, 300, Some(700))
        );
        assert_eq!(frames(first), [(0, -60.0), (20, 0.0), (900, 0.0)]);
        assert_eq!(frames(second), [(20, 0.0), (900, 0.0), (1000, -60.0)]);
        assert_eq!(second.id, "c2");
        // Both halves measure the asset from the same frame.
        assert_eq!(first.start - first.offset, second.start - second.offset);
    }

    #[test]
    fn split_should_give_both_halves_the_name_of_the_clip() {
        let named = AudioClip {
            name: Some("Intro".into()),
            ..clip()
        };
        let halves = apply(&named, ClipOp::Split, 400, ASSET, || "c2".into()).unwrap();
        assert!(
            halves
                .iter()
                .all(|half| half.name.as_deref() == Some("Intro"))
        );
    }

    fn point(frames: u64, gain_db: f32) -> EnvPoint {
        EnvPoint {
            at: frames * ENVELOPE_TICKS_PER_FRAME,
            gain_db,
            curve: Default::default(),
        }
    }

    #[test]
    fn split_should_give_each_half_the_envelope_points_that_shape_it() {
        // The file starts at frame 100 (the clip is untrimmed); the cut is at frame 400, 300 frames in.
        let shaped = AudioClip {
            envelope: vec![
                point(0, -60.0),
                point(100, 0.0),
                point(500, -6.0),
                point(900, 0.0),
            ],
            ..clip()
        };
        let halves = apply(&shaped, ClipOp::Split, 400, ASSET, || "c2".into()).unwrap();
        let [first, second] = &halves[..] else {
            panic!("expected two clips")
        };
        let at = |clip: &AudioClip| -> Vec<u64> {
            clip.envelope
                .iter()
                .map(|p| p.at / ENVELOPE_TICKS_PER_FRAME)
                .collect()
        };
        // First half: 0..300 of the file, plus the point after it that the line runs to.
        assert_eq!(at(first), [0, 100, 500]);
        // Second half: from 300, with the point before it that the line starts from.
        assert_eq!(at(second), [100, 500, 900]);
    }

    #[test]
    fn split_should_leave_a_clip_without_an_envelope_without_one() {
        let halves = apply(&clip(), ClipOp::Split, 400, ASSET, || "c2".into()).unwrap();
        assert!(halves.iter().all(|half| half.envelope.is_empty()));
    }

    #[test]
    fn split_should_refuse_a_cut_outside_the_clip() {
        for frame in [100, 1100, 50, 2000] {
            assert!(apply(&clip(), ClipOp::Split, frame, ASSET, || "x".into()).is_err());
        }
    }
}
