//! How fast a clip plays its file. Everything a clip says about its file (its offset, its length, the places of the points
//! of its curves) is in frames as the clip plays them, so only what reads the file has to know the speed.

use serde::{Deserialize, Serialize};

use super::fades;
use super::model::{ClipCurve, CurvePoint, EnvPoint};

/// How many times faster than recorded a clip plays, in millionths: precise enough that an hour stretched to a frame
/// ends on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Speed(u32);

impl Default for Speed {
    fn default() -> Self {
        Self(Self::ONE)
    }
}

impl From<Speed> for f64 {
    fn from(speed: Speed) -> Self {
        speed.ratio()
    }
}

impl TryFrom<f64> for Speed {
    type Error = String;

    fn try_from(ratio: f64) -> Result<Self, String> {
        if (Self::MIN..=Self::MAX).contains(&ratio) {
            Ok(Self::near(ratio))
        } else {
            Err(format!(
                "a clip plays at {} to {} times its speed",
                Self::MIN,
                Self::MAX
            ))
        }
    }
}

impl Speed {
    const ONE: u32 = 1_000_000;
    pub const MIN: f64 = 0.25;
    pub const MAX: f64 = 4.0;

    /// The speed nearest to `ratio` that a clip can have.
    pub fn near(ratio: f64) -> Self {
        Self((ratio.clamp(Self::MIN, Self::MAX) * f64::from(Self::ONE)).round() as u32)
    }

    pub fn ratio(self) -> f64 {
        f64::from(self.0) / f64::from(Self::ONE)
    }

    /// The same as whole numbers, for exact arithmetic.
    pub fn fraction(self) -> (u32, u32) {
        (self.0, Self::ONE)
    }

    /// How many frames (or samples) `count` of the file last at this speed.
    pub fn lasts(self, count: u64) -> u64 {
        Self::default().rescale(count, self)
    }

    /// What was counted at this speed, counted at the speed `now`.
    pub(crate) fn rescale(self, count: u64, now: Self) -> u64 {
        let (was, now) = (u128::from(self.0), u128::from(now.0));
        let scaled = (u128::from(count) * was + now / 2) / now;
        u64::try_from(scaled).unwrap_or(u64::MAX)
    }
}

/// The parts of a clip, audio or video, that a change of speed counts again.
pub(crate) struct Timing<'a> {
    pub speed: &'a mut Speed,
    pub start: &'a mut u64,
    pub offset: &'a mut u64,
    pub length: &'a mut Option<u64>,
    pub envelope: &'a mut Vec<EnvPoint>,
    /// The curves of the picture.
    pub picture: Vec<(ClipCurve, &'a mut Vec<CurvePoint>)>,
}

/// An edit of the speed of a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    To(Speed),
    /// The one that makes the clip last until the frame.
    End(u64),
    /// The one that makes it last from the frame to where it ends.
    Start(u64),
}

/// Changes the speed of a clip that lasts `lasts` frames, of the `file` frames of its file: it goes on playing the same
/// stretch of it, with its curves over the same places.
pub(crate) fn change(clip: Timing, change: Change, lasts: u64, file: u64) {
    let was = *clip.speed;
    let end = *clip.start + lasts;
    let for_length = |length: u64| Speed::near(was.ratio() * lasts as f64 / length.max(1) as f64);
    let now = match change {
        Change::To(speed) => speed,
        Change::End(frame) => for_length(frame.saturating_sub(*clip.start)),
        Change::Start(frame) => for_length(end.saturating_sub(frame)),
    };
    if now == was || lasts == 0 {
        return;
    }
    let edges_were = fades::edges(*clip.offset, lasts);
    *clip.speed = now;
    *clip.offset = was.rescale(*clip.offset, now);
    let length = clip.length.map(|length| was.rescale(length, now).max(1));
    *clip.length = length;
    let rest = now.lasts(file).saturating_sub(*clip.offset);
    let lasts = length.map_or(rest, |length| length.min(rest));
    if let Change::Start(_) = change {
        *clip.start = end.saturating_sub(lasts);
    }
    // The frames were rounded and the points were not: a fade ends where the clip does.
    let edges = fades::edges(*clip.offset, lasts);
    let scaled = (
        was.rescale(edges_were.0, now),
        was.rescale(edges_were.1, now),
    );
    let respace = |points: &mut Vec<CurvePoint>, of| {
        let mut free = 0;
        for point in points.iter_mut() {
            point.at = was.rescale(point.at, now).max(free);
            free = point.at + 1;
        }
        fades::follow_edges(points, of, scaled, edges);
    };
    for (of, points) in clip.picture {
        respace(points, of);
    }
    fades::with_volume(clip.envelope, |points| respace(points, ClipCurve::Volume));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clips::{self, ClipOp};
    use crate::model::{AudioClip, ENVELOPE_TICKS_PER_FRAME, VideoClip};
    use crate::video_clips::{self, VideoClipOp};

    fn point(frame: u64, gain_db: f32) -> EnvPoint {
        EnvPoint {
            at: frame * ENVELOPE_TICKS_PER_FRAME,
            gain_db,
            curve: Default::default(),
        }
    }

    fn edit(clip: &AudioClip, op: ClipOp, frame: u64) -> AudioClip {
        clips::apply(clip, op, frame, 1000, || unreachable!())
            .unwrap()
            .remove(0)
    }

    #[test]
    fn a_clip_should_play_the_same_stretch_with_its_points_in_place() {
        let clip = AudioClip {
            offset: 100,
            length: Some(400),
            envelope: vec![point(100, -60.0), point(200, 0.0), point(300, -6.0)],
            ..AudioClip::new("c", "a", 50)
        };
        let fast = edit(&clip, ClipOp::Speed(Speed::near(2.0)), 0);
        assert_eq!((fast.start, fast.offset, fast.length), (50, 50, Some(200)));
        assert_eq!(fast.envelope[1], point(100, 0.0));
        assert_eq!(fast.played_frames(1000), 200);
        assert_eq!(edit(&fast, ClipOp::Speed(Speed::default()), 0), clip);
    }

    #[test]
    fn stretching_an_edge_should_end_there_and_leave_the_other() {
        let clip = AudioClip::new("c", "a", 500);
        let longer = edit(&clip, ClipOp::StretchEnd, 1750);
        assert_eq!(longer.speed.ratio(), 0.8);
        assert_eq!((longer.start, longer.played_frames(1000)), (500, 1250));
        let odd = edit(&clip, ClipOp::StretchEnd, 1237);
        assert_eq!(odd.played_frames(1000), 737);
        let shorter = edit(&clip, ClipOp::StretchStart, 1000);
        assert_eq!((shorter.start, shorter.played_frames(1000)), (1000, 500));
        let most = edit(&clip, ClipOp::StretchEnd, 501);
        assert_eq!(
            (most.speed.ratio(), most.played_frames(1000)),
            (Speed::MAX, 250)
        );
    }

    #[test]
    fn a_stretched_clip_should_be_trimmed_and_cut_like_any_other() {
        let slow = edit(
            &AudioClip::new("c", "a", 0),
            ClipOp::Speed(Speed::near(0.5)),
            0,
        );
        assert_eq!(edit(&slow, ClipOp::TrimEnd, 5000).played_frames(1000), 2000);
        let halves = clips::apply(&slow, ClipOp::Split, 1500, 1000, || "d".into()).unwrap();
        assert_eq!((halves[1].offset, halves[1].length), (1500, Some(500)));
        assert_eq!(halves[1].speed, slow.speed);
    }

    #[test]
    fn the_curves_of_a_picture_should_follow_and_a_fade_stay_on_the_edge() {
        let mut clip = VideoClip {
            id: "v".into(),
            length: Some(301),
            ..Default::default()
        };
        let edit = |clip: &VideoClip, op, frame| {
            video_clips::apply(clip, op, frame, 1000, || unreachable!())
                .unwrap()
                .remove(0)
        };
        clip.motion.x = vec![CurvePoint {
            at: 30_000,
            value: 0.5,
            curve: Default::default(),
        }];
        let clip = edit(&clip, VideoClipOp::FadeOut(ClipCurve::Opacity), 200);
        let fast = edit(&clip, VideoClipOp::Speed(Speed::near(1.5)), 0);
        assert_eq!(fast.length, Some(201));
        assert_eq!(fast.motion.x[0].at, 20_000);
        assert_eq!(fast.opacity.last().unwrap().at, 201_000);
    }

    #[test]
    fn a_speed_should_be_saved_as_a_number_only_when_it_is_not_one() {
        let clip = AudioClip::new("c", "a", 0);
        assert!(serde_json::to_value(&clip).unwrap().get("speed").is_none());
        let fast = edit(&clip, ClipOp::Speed(Speed::near(1.25)), 0);
        let mut json = serde_json::to_value(&fast).unwrap();
        assert_eq!(json["speed"], 1.25);
        assert_eq!(
            serde_json::from_value::<AudioClip>(json.clone()).unwrap(),
            fast
        );
        json["speed"] = 0.0.into();
        assert!(serde_json::from_value::<AudioClip>(json).is_err());
    }
}
