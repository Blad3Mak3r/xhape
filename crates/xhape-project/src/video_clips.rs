//! What the user can do to a video clip: move it, trim its edges, split it in two and remove it.
//! The window says which edit and at which frame of the timeline; the rules live here. Like an audio
//! clip, its `offset` and `length` count frames at the timeline's rate.

use serde::Deserialize;

use super::clips::points_within;
use super::error::{ProjectError, Result};
use super::fades;
use super::generator::TextEntrance;
use super::model::{ClipCurve, ENVELOPE_TICKS_PER_FRAME, VideoClip, VideoFit};
use super::speed::{self, Change, Speed, Timing};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoClipOp {
    /// The clip starts at the frame.
    Move,
    /// Moves the start edge to the frame; the picture stays where it was on the timeline. An edge
    /// dragged too far stops at the other edge, or at the start of the video.
    TrimStart,
    /// Moves the end edge to the frame, no further than the end of the video.
    TrimEnd,
    /// Cuts the clip in two at the frame.
    Split,
    /// Plays the same stretch of the file at this speed, from where the clip starts; the frame is not used.
    Speed(Speed),
    /// Plays the same stretch of the file slower or faster, so that the clip starts at the frame and ends where it did.
    StretchStart,
    /// The same, so that it ends at the frame.
    StretchEnd,
    /// Takes the clip off its track.
    Remove,
    /// Sizes the video into the composition this way; the frame is not used.
    Fit(VideoFit),
    /// Fades the curve in from the clip's start to the frame; a fade that is there takes that length. The sound goes with the
    /// picture while it has no fade of its own.
    FadeIn(ClipCurve),
    /// The same, out from the frame to the clip's end.
    FadeOut(ClipCurve),
}

fn refused(clip: &VideoClip, why: &str) -> ProjectError {
    ProjectError::Invalid(format!("clip {}: {why}", clip.id))
}

/// Frames a text could last: more than any timeline.
const TEXT_FRAMES: u64 = u32::MAX as u64;

/// Applies `op` at `frame` (counted like `start`) to `clip`, whose video lasts `video_frames`
/// frames at the timeline's rate; a text has no end, so they mean nothing to it. Gives the clips that replace it: none
/// for a removal, one, or two for a split, whose new half is called `new_id`.
pub fn apply(
    clip: &VideoClip,
    op: VideoClipOp,
    frame: u64,
    video_frames: u64,
    new_id: impl FnOnce() -> String,
) -> Result<Vec<VideoClip>> {
    if clip.text.is_none() {
        return edited(clip, op, frame, video_frames, new_id);
    }
    // A text has no speed: stretching it is only making it longer or shorter.
    let op = match op {
        VideoClipOp::Speed(_) => return Err(refused(clip, "a text has no speed")),
        VideoClipOp::StretchStart => VideoClipOp::TrimStart,
        VideoClipOp::StretchEnd => VideoClipOp::TrimEnd,
        op => op,
    };
    let mut clip = clip.clone();
    if op == VideoClipOp::TrimStart {
        make_room(&mut clip, frame);
    }
    let mut clips = edited(&clip, op, frame, TEXT_FRAMES, new_id)?;
    // It comes in and leaves once, not at the cut too.
    if let [first, second] = &mut clips[..] {
        if let Some(text) = &mut first.text {
            text.exit = TextEntrance::None;
        }
        if let Some(text) = &mut second.text {
            text.enter = TextEntrance::None;
        }
    }
    Ok(clips)
}

/// Counts `clip` from further back, so that its start edge can go to `frame`.
fn make_room(clip: &mut VideoClip, frame: u64) {
    let short = clip.start.saturating_sub(frame).saturating_sub(clip.offset);
    clip.offset += short;
    let ticks = short * ENVELOPE_TICKS_PER_FRAME;
    for of in ClipCurve::PICTURE {
        let points = clip.picture_mut(of).into_iter().flatten();
        points.for_each(|point| point.at += ticks);
    }
    clip.envelope.iter_mut().for_each(|point| point.at += ticks);
}

fn edited(
    clip: &VideoClip,
    op: VideoClipOp,
    frame: u64,
    video_frames: u64,
    new_id: impl FnOnce() -> String,
) -> Result<Vec<VideoClip>> {
    let rest = clip.speed.lasts(video_frames).saturating_sub(clip.offset);
    let length = clip.played_frames(video_frames);
    let end = clip.start + length;
    let mut edited = clip.clone();
    fades::settle_video(&mut edited, length);
    let was = fades::edges(clip.offset, length);
    let fade = |edited: &mut VideoClip, of, out, edge| {
        // A frame before the clip is no fade.
        let to = (clip.offset + frame.max(clip.start) - clip.start) * ENVELOPE_TICKS_PER_FRAME;
        let to = to.min(was.1);
        if of == ClipCurve::Opacity {
            let volume: Vec<_> = edited.envelope.iter().map(Into::into).collect();
            let along = fades::sound_follows(&edited.opacity, &volume, out, edge);
            edited.opacity = fades::faded(&edited.opacity, of, out, edge, to);
            if !along {
                return;
            }
        }
        fades::with_volume(&mut edited.envelope, |points| {
            *points = fades::faded(points, ClipCurve::Volume, out, edge, to);
        });
    };
    let change = match op {
        VideoClipOp::Speed(speed) => Some(Change::To(speed)),
        VideoClipOp::StretchStart => Some(Change::Start(frame)),
        VideoClipOp::StretchEnd => Some(Change::End(frame)),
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
                picture: vec![
                    (ClipCurve::Opacity, &mut edited.opacity),
                    (ClipCurve::X, &mut edited.motion.x),
                    (ClipCurve::Y, &mut edited.motion.y),
                    (ClipCurve::Scale, &mut edited.motion.scale),
                    (ClipCurve::Rotation, &mut edited.motion.rotation),
                ],
            },
            change,
            length,
            video_frames,
        );
        return Ok(vec![edited]);
    }
    match op {
        VideoClipOp::Move => edited.start = frame,
        VideoClipOp::Remove => return Ok(Vec::new()),
        VideoClipOp::Fit(fit) => edited.fit = fit,
        VideoClipOp::FadeIn(of) => fade(&mut edited, of, false, was.0),
        VideoClipOp::FadeOut(of) => fade(&mut edited, of, true, was.1),
        VideoClipOp::TrimStart => {
            if length == 0 {
                return Err(refused(clip, "there is no video left to trim"));
            }
            let start = frame
                .max(clip.start.saturating_sub(clip.offset))
                .min(end - 1);
            edited.offset = clip.offset + start - clip.start;
            edited.start = start;
            edited.length = (clip.length.is_some() || edited.offset > 0).then_some(end - start);
        }
        VideoClipOp::TrimEnd => {
            if length == 0 {
                return Err(refused(clip, "there is no video left to trim"));
            }
            let length = frame.saturating_sub(clip.start).max(1).min(rest);
            edited.length = (length < rest || clip.offset > 0).then_some(length);
        }
        VideoClipOp::Split => {
            if frame <= clip.start || frame >= end {
                return Err(refused(clip, "the cut must fall inside the clip"));
            }
            edited.length = Some(frame - clip.start);
            let mut second = VideoClip {
                id: new_id(),
                start: frame,
                offset: clip.offset + frame - clip.start,
                length: Some(end - frame),
                fade_in: 0,
                fade_out: 0,
                fade_in_curve: Default::default(),
                fade_out_curve: Default::default(),
                ..clip.clone()
            };
            // The points are counted from the file, so both halves read them where they were.
            let cut = second.offset;
            for (half, from, to) in [
                (&mut edited, clip.offset, cut),
                (&mut second, cut, clip.offset + length),
            ] {
                let (from, to) = (
                    from * ENVELOPE_TICKS_PER_FRAME,
                    to * ENVELOPE_TICKS_PER_FRAME,
                );
                half.envelope = points_within(&clip.envelope, |point| point.at, from, to);
                for of in ClipCurve::PICTURE {
                    if let Some(points) = half.picture_mut(of) {
                        *points = points_within(clip.picture(of), |point| point.at, from, to);
                    }
                }
            }
            return Ok(vec![edited, second]);
        }
        // Done above.
        VideoClipOp::Speed(_) | VideoClipOp::StretchStart | VideoClipOp::StretchEnd => {}
    }
    let now = fades::edges(edited.offset, edited.played_frames(video_frames));
    fades::follow_edges(&mut edited.opacity, ClipCurve::Opacity, was, now);
    fades::with_volume(&mut edited.envelope, |points| {
        fades::follow_edges(points, ClipCurve::Volume, was, now);
    });
    Ok(vec![edited])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::CurvePoint;

    const VIDEO: u64 = 1000;

    fn clip() -> VideoClip {
        VideoClip {
            id: "c1".into(),
            asset: "v1".into(),
            start: 100,
            name: None,
            offset: 0,
            length: None,
            fit: VideoFit::Fit,
            fade_in: 0,
            fade_out: 0,
            fade_in_curve: Default::default(),
            fade_out_curve: Default::default(),
            envelope: Vec::new(),
            opacity: Vec::new(),
            ..Default::default()
        }
    }

    #[test]
    fn a_fade_of_the_picture_should_take_the_sound_along_until_it_has_its_own() {
        let quiet = edit(&clip(), VideoClipOp::FadeIn(ClipCurve::Volume), 150);
        assert!(quiet.opacity.is_empty());
        let faded = edit(&quiet, VideoClipOp::FadeIn(ClipCurve::Opacity), 200);
        assert_eq!(
            (faded.opacity[1].at, faded.envelope[1].at),
            (100_000, 50_000)
        );
        let faded = edit(&faded, VideoClipOp::FadeOut(ClipCurve::Opacity), 1000);
        let ends = |clip: &VideoClip| {
            let at = clip.opacity.iter().map(|point| point.at / 1000);
            (at.collect::<Vec<_>>(), clip.envelope.len())
        };
        assert_eq!(ends(&faded), (vec![0, 100, 900, 1000], 4));
        let trimmed = edit(&faded, VideoClipOp::TrimEnd, 600);
        assert_eq!(ends(&trimmed), (vec![0, 100, 400, 500], 4));
    }

    #[test]
    fn fit_should_change_only_how_the_video_is_sized() {
        let fitted = edit(&clip(), VideoClipOp::Fit(VideoFit::Fill), 0);
        assert_eq!(fitted.fit, VideoFit::Fill);
        assert_eq!((fitted.start, fitted.offset, fitted.length), (100, 0, None));
    }

    #[test]
    fn a_split_should_keep_the_fit_on_both_halves() {
        let mut filled = clip();
        filled.fit = VideoFit::None;
        let halves = apply(&filled, VideoClipOp::Split, 300, VIDEO, || "c2".into()).unwrap();
        assert!(halves.iter().all(|half| half.fit == VideoFit::None));
    }

    #[test]
    fn the_fit_should_be_written_only_when_it_is_not_fit() {
        let json = serde_json::to_value(clip()).unwrap();
        assert!(json.get("fit").is_none());
        let mut stretched = clip();
        stretched.fit = VideoFit::Stretch;
        let json = serde_json::to_value(&stretched).unwrap();
        assert_eq!(json["fit"], "stretch");
        let op: VideoClipOp = serde_json::from_str(r#"{"fit":"none"}"#).unwrap();
        assert_eq!(op, VideoClipOp::Fit(VideoFit::None));
        let op: VideoClipOp = serde_json::from_str(r#""move""#).unwrap();
        assert_eq!(op, VideoClipOp::Move);
    }

    fn edit(clip: &VideoClip, op: VideoClipOp, frame: u64) -> VideoClip {
        let mut result = apply(clip, op, frame, VIDEO, || "c2".into()).unwrap();
        assert_eq!(result.len(), 1);
        result.remove(0)
    }

    #[test]
    fn move_should_change_only_the_start() {
        let moved = edit(&clip(), VideoClipOp::Move, 40);
        assert_eq!((moved.start, moved.offset, moved.length), (40, 0, None));
    }

    #[test]
    fn trim_start_should_keep_the_picture_in_place() {
        let trimmed = edit(&clip(), VideoClipOp::TrimStart, 150);
        assert_eq!(
            (trimmed.start, trimmed.offset, trimmed.length),
            (150, 50, Some(950))
        );
        // Not before the video starts, and never past the end.
        let back = edit(&trimmed, VideoClipOp::TrimStart, 0);
        assert_eq!((back.start, back.offset), (100, 0));
        let far = edit(&clip(), VideoClipOp::TrimStart, 5000);
        assert_eq!((far.start, far.length), (1099, Some(1)));
    }

    #[test]
    fn trim_end_should_stop_at_the_end_of_the_video() {
        assert_eq!(edit(&clip(), VideoClipOp::TrimEnd, 600).length, Some(500));
        assert_eq!(edit(&clip(), VideoClipOp::TrimEnd, 9000).length, None);
        assert_eq!(edit(&clip(), VideoClipOp::TrimEnd, 0).length, Some(1));
    }

    #[test]
    fn split_should_give_two_halves_that_show_the_same_frames() {
        let halves = apply(&clip(), VideoClipOp::Split, 400, VIDEO, || "c2".into()).unwrap();
        let first = (halves[0].start, halves[0].offset, halves[0].length);
        let second = (halves[1].start, halves[1].offset, halves[1].length);
        assert_eq!(first, (100, 0, Some(300)));
        assert_eq!(second, (400, 300, Some(700)));
        assert_eq!(halves[1].id, "c2");
        assert!(apply(&clip(), VideoClipOp::Split, 100, VIDEO, || "c2".into()).is_err());
        assert!(apply(&clip(), VideoClipOp::Split, 1100, VIDEO, || "c2".into()).is_err());
    }

    #[test]
    fn a_split_should_keep_the_curves_over_both_halves() {
        let mut curved = clip();
        curved.opacity = [(0, 1.0), (200_000, 0.0), (400_000, 1.0), (600_000, 0.5)]
            .map(|(at, value)| CurvePoint {
                at,
                value,
                curve: Default::default(),
            })
            .to_vec();
        let halves = apply(&curved, VideoClipOp::Split, 400, VIDEO, || "c2".into()).unwrap();
        // The cut is 300 frames into the video, between the second and the third point.
        assert_eq!(halves[0].opacity, curved.opacity[..3]);
        assert_eq!(halves[1].opacity, curved.opacity[1..]);
        for tick in [299_000.0, 300_000.0, 301_000.0] {
            let whole = ClipCurve::Opacity.at(&curved.opacity, tick);
            assert!(
                halves
                    .iter()
                    .all(|half| ClipCurve::Opacity.at(&half.opacity, tick) == whole)
            );
        }
    }

    fn text() -> VideoClip {
        VideoClip {
            asset: String::new(),
            length: Some(100),
            text: Some(crate::ClipText {
                text: "Hello".into(),
                enter: TextEntrance::Up,
                exit: TextEntrance::Fade,
                ..Default::default()
            }),
            ..clip()
        }
    }

    #[test]
    fn a_text_should_be_as_long_as_it_is_made() {
        let longer = edit(&text(), VideoClipOp::TrimEnd, 5000);
        assert_eq!(longer.length, Some(4900));
        let stretched = edit(&text(), VideoClipOp::StretchEnd, 300);
        assert_eq!(
            (stretched.length, stretched.speed),
            (Some(200), Speed::default())
        );
        assert!(
            apply(&text(), VideoClipOp::Speed(Speed::near(2.0)), 0, 0, || "c2"
                .into())
            .is_err()
        );
    }

    #[test]
    fn a_text_should_start_earlier_with_its_curves_in_place() {
        let mut faded = edit(&text(), VideoClipOp::FadeIn(ClipCurve::Opacity), 110);
        faded.motion.x = vec![CurvePoint {
            at: 50_000,
            value: 0.5,
            curve: Default::default(),
        }];
        let earlier = edit(&faded, VideoClipOp::TrimStart, 60);
        assert_eq!(
            (earlier.start, earlier.offset, earlier.length),
            (60, 0, Some(140))
        );
        // Still at the frame 150 of the timeline; the fade goes with the edge.
        assert_eq!(earlier.motion.x[0].at, 90_000);
        assert_eq!(earlier.opacity[0].at, 0);
    }

    #[test]
    fn a_split_text_should_come_in_and_leave_once() {
        let halves = apply(&text(), VideoClipOp::Split, 150, 0, || "c2".into()).unwrap();
        let ends: Vec<_> = halves
            .iter()
            .filter_map(|half| half.text.as_ref())
            .map(|text| (text.enter, text.exit))
            .collect();
        assert_eq!(
            ends,
            [
                (TextEntrance::Up, TextEntrance::None),
                (TextEntrance::None, TextEntrance::Fade)
            ]
        );
    }

    #[test]
    fn remove_should_leave_nothing() {
        assert!(
            apply(&clip(), VideoClipOp::Remove, 0, VIDEO, || "c2".into())
                .unwrap()
                .is_empty()
        );
    }
}
