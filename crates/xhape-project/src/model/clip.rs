//! Clips: audio with its envelope and fades, and video or text.

use serde::{Deserialize, Serialize};

use crate::clip_text::ClipText;
use crate::serde_util::is_zero;
use crate::speed::Speed;
use crate::vj_effects::Effect;

/// The two handles that bend a stretch of a curve, as a cubic Bézier. Each one belongs to the end it leaves from, so it
/// goes with that end when it moves.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bezier {
    /// How far along the stretch the handle of its first end is, 0 to 1.
    pub x1: f64,
    /// How far above that end it is, as a part of the height the curve moves in (below it when negative).
    pub y1: f64,
    /// The same for the handle of the second end: along the stretch from its start, and above the second end.
    pub x2: f64,
    pub y2: f64,
}

impl Bezier {
    /// The handles that leave a stretch between the heights `from` and `to` (0 to 1) straight.
    pub(crate) fn straight(from: f64, to: f64) -> Self {
        let third = (to - from) / 3.0;
        Self {
            x1: 1.0 / 3.0,
            y1: third,
            x2: 2.0 / 3.0,
            y2: -third,
        }
    }

    pub(super) fn is_valid(&self) -> bool {
        [self.x1, self.x2].iter().all(|x| (0.0..=1.0).contains(x))
            && [self.y1, self.y2].iter().all(|y| (-1.0..=1.0).contains(y))
    }

    /// The heights of the two handles over a stretch between `from` and `to`. They never leave the range of the curve,
    /// and so neither does the curve.
    pub fn heights(&self, from: f64, to: f64) -> [f64; 2] {
        [
            (from + self.y1).clamp(0.0, 1.0),
            (to + self.y2).clamp(0.0, 1.0),
        ]
    }

    /// The point `s` (0 to 1) of the way through the curve: how far along the stretch it is, and its height.
    pub fn point(&self, s: f64, from: f64, to: f64) -> (f64, f64) {
        let [y1, y2] = self.heights(from, to);
        let r = 1.0 - s;
        let mix = |a: f64, b: f64, c: f64, d: f64| {
            r * r * r * a + 3.0 * r * r * s * b + 3.0 * r * s * s * c + s * s * s * d
        };
        (mix(0.0, self.x1, self.x2, 1.0), mix(from, y1, y2, to))
    }

    /// The height of the curve `t` (0 to 1) of the way along the stretch. The handles stay within it, so there is only
    /// one, found by halving.
    pub fn height(&self, t: f64, from: f64, to: f64) -> f64 {
        if t <= 0.0 {
            return from;
        }
        if t >= 1.0 {
            return to;
        }
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..24 {
            let middle = (low + high) / 2.0;
            if self.point(middle, from, to).0 < t {
                low = middle;
            } else {
                high = middle;
            }
        }
        self.point((low + high) / 2.0, from, to).1
    }
}

/// The shape of a fade of a project from before format 19, between silence and full level (the level of the picture for
/// a video clip).
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FadeCurve {
    /// Amplitude rises in a straight line.
    #[default]
    Linear,
    /// A quarter of a sine: keeps the power even when it crosses another clip that fades the other way.
    EqualPower,
    /// Slow at both ends and quick in the middle.
    SCurve,
    /// The square of the line: quiet for longer, which sounds even for a fade out.
    Exponential,
    /// Bent by hand, from silence (the first end) to full level.
    Bezier(Bezier),
}

impl FadeCurve {
    /// The level of a fade `x` of the way up from silence (0 is silent, 1 is full): the same shape whether the clip
    /// is rising or falling, because a fade out is read from its end. The mixer, the video layers and the timeline
    /// all draw it from here.
    pub fn shape(self, x: f32) -> f32 {
        match self {
            Self::Linear => x,
            Self::EqualPower => (x * std::f32::consts::FRAC_PI_2).sin(),
            Self::SCurve => 0.5 - 0.5 * (x * std::f32::consts::PI).cos(),
            Self::Exponential => x * x,
            Self::Bezier(bezier) => bezier.height(f64::from(x), 0.0, 1.0) as f32,
        }
    }
}

/// How the gain moves from one envelope point to the next.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EnvCurve {
    /// A straight line between the two points, in dB.
    #[default]
    Linear,
    /// Eases out of the first point and into the second.
    Smooth,
    /// Moves quickly at first and settles into the second point.
    Fast,
    /// Stays near the first point and moves late.
    Slow,
    /// Keeps the first point's gain, then steps to the second just before it (a few ms of ramp, never a click).
    Hold,
    /// Bent by hand.
    Bezier(Bezier),
}

impl EnvCurve {
    /// The curve between two points at `from` and `to`, `t` (0 to 1) of the way along. The mixer gives `Hold` a few ms of
    /// ramp of its own; anywhere else it is a step at the end. The handles of a `Bezier` are heights (0 to 1) of the
    /// curve, so for it `from` and `to` have to be too.
    pub fn between(self, t: f64, from: f64, to: f64) -> f64 {
        let shape = match self {
            Self::Linear => t,
            Self::Smooth => t * t * (3.0 - 2.0 * t),
            Self::Fast => 1.0 - (1.0 - t) * (1.0 - t),
            Self::Slow => t * t,
            Self::Hold => f64::from(u8::from(t >= 1.0)),
            Self::Bezier(bezier) => return bezier.height(t, from, to),
        };
        from + (to - from) * shape
    }

    /// The handles that draw this curve between points at the heights `from` and `to` (0 to 1), to bend it from there;
    /// none for a step.
    pub fn handles(self, from: f64, to: f64) -> Option<Bezier> {
        let straight = Bezier::straight(from, to);
        let rise = to - from;
        let (y1, y2) = match self {
            Self::Linear => (straight.y1, straight.y2),
            Self::Smooth => (0.0, 0.0),
            Self::Fast => (rise * 2.0 / 3.0, 0.0),
            Self::Slow => (0.0, -rise * 2.0 / 3.0),
            Self::Hold => return None,
            Self::Bezier(bezier) => return Some(bezier),
        };
        Some(Bezier { y1, y2, ..straight })
    }
}

/// One breakpoint of a clip's volume envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvPoint {
    /// Where the point is, in 1/1000 of a frame from the start of the clip's audio file. Counted
    /// from the file and not from the clip, so moving or trimming the clip leaves it where it is.
    pub at: u64,
    /// Gain at the point; [`ENVELOPE_MIN_DB`] is silence.
    pub gain_db: f32,
    /// How the gain gets from this point to the next; absent is a straight line.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub curve: EnvCurve,
}

/// Which of the curves drawn over a clip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipCurve {
    /// The gain of the sound, in dB: of an audio clip, or of the sound of a video clip.
    Volume,
    /// How much of the picture of a video clip shows, 0 to 1.
    #[default]
    Opacity,
    /// How far right of its place the picture is, in widths of the composition.
    X,
    /// How far above its place the picture is, in heights of the composition.
    Y,
    /// How large the picture is, 1 as its fit sizes it.
    Scale,
    /// How far the picture is turned about its centre, in degrees clockwise.
    Rotation,
}

impl ClipCurve {
    /// Those of the picture of a video clip.
    pub const PICTURE: [Self; 5] = [Self::Opacity, Self::X, Self::Y, Self::Scale, Self::Rotation];

    /// The lowest and highest value.
    pub fn range(self) -> (f32, f32) {
        match self {
            Self::Volume => (ENVELOPE_MIN_DB, ENVELOPE_MAX_DB),
            Self::Opacity => (0.0, 1.0),
            Self::X | Self::Y => (-1.5, 1.5),
            Self::Scale => (0.0, 3.0),
            Self::Rotation => (-360.0, 360.0),
        }
    }

    /// The value a curve with no points has.
    pub fn untouched(self) -> f32 {
        match self {
            Self::Opacity | Self::Scale => 1.0,
            Self::Volume | Self::X | Self::Y | Self::Rotation => 0.0,
        }
    }

    /// Whether a clip fades with it: its lowest value is nothing.
    pub fn fades(self) -> bool {
        matches!(self, Self::Volume | Self::Opacity)
    }

    /// How high a value is drawn, 0 (the lowest) to 1: a gain as on the faders.
    pub fn height(self, value: f32) -> f32 {
        let (low, high) = self.range();
        match self {
            Self::Volume => gain_height(value),
            _ => (value - low) / (high - low),
        }
    }

    /// The value at a height, the inverse of [`Self::height`].
    pub fn at_height(self, height: f32) -> f32 {
        let (low, high) = self.range();
        match self {
            Self::Volume => gain_at_height(height),
            _ => low + height * (high - low),
        }
    }

    /// The value of `points` at `tick` (thousandths of a frame of the file): that of the nearest one before the first and
    /// after the last.
    pub fn at(self, points: &[CurvePoint], tick: f64) -> f32 {
        if self == Self::Volume {
            return db_at(points, tick);
        }
        let next = points.partition_point(|point| point.at as f64 <= tick);
        let (from, to) = match (next.checked_sub(1).map(|i| &points[i]), points.get(next)) {
            (None, None) => return self.untouched(),
            (Some(only), None) | (None, Some(only)) => return only.value,
            (Some(from), Some(to)) => (from, to),
        };
        let t = (tick - from.at as f64) / (to.at - from.at) as f64;
        // The handles of a stretch bent by hand are heights.
        if let EnvCurve::Bezier(_) = from.curve {
            let height = |value| f64::from(self.height(value));
            let height = from.curve.between(t, height(from.value), height(to.value));
            return self.at_height(height as f32);
        }
        let between = from.curve.between(t, from.value.into(), to.value.into());
        between as f32
    }
}

/// One breakpoint of a curve of a clip's picture, and what the editing of any curve works on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurvePoint {
    /// As [`EnvPoint::at`], from the start of the video.
    pub at: u64,
    /// In the unit of its [`ClipCurve`].
    pub value: f32,
    /// How the value gets from this point to the next; absent is a straight line.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub curve: EnvCurve,
}

impl From<&EnvPoint> for CurvePoint {
    fn from(point: &EnvPoint) -> Self {
        Self {
            at: point.at,
            value: point.gain_db,
            curve: point.curve,
        }
    }
}

impl From<CurvePoint> for EnvPoint {
    fn from(point: CurvePoint) -> Self {
        Self {
            at: point.at,
            gain_db: point.value,
            curve: point.curve,
        }
    }
}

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
    if let EnvCurve::Bezier(_) = from.curve {
        let height = |value| f64::from(gain_height(value));
        let height = from.curve.between(t, height(from.value), height(to.value));
        return gain_at_height(height as f32);
    }
    let u = from.curve.between(t, 0.0, 1.0);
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

/// Height (0 to 1) against dB, as straight pieces: more travel around 0 dB than near silence. The faders and the volume
/// curves share it.
const TAPER: [(f32, f32); 5] = [
    (0.0, ENVELOPE_MIN_DB),
    (0.25, -30.0),
    (0.5, -12.0),
    (0.8, 0.0),
    (1.0, ENVELOPE_MAX_DB),
];

/// How high a gain is on a fader or a volume curve, 0 (silence) to 1.
pub fn gain_height(db: f32) -> f32 {
    let db = db.clamp(ENVELOPE_MIN_DB, ENVELOPE_MAX_DB);
    for pair in TAPER.windows(2) {
        let ((h0, d0), (h1, d1)) = (pair[0], pair[1]);
        if db <= d1 {
            return h0 + (db - d0) / (d1 - d0) * (h1 - h0);
        }
    }
    1.0
}

/// The gain in dB at a height, the inverse of [`gain_height`].
pub fn gain_at_height(height: f32) -> f32 {
    let height = height.clamp(0.0, 1.0);
    for pair in TAPER.windows(2) {
        let ((h0, d0), (h1, d1)) = (pair[0], pair[1]);
        if height <= h1 {
            return d0 + (height - h0) / (h1 - h0) * (d1 - d0);
        }
    }
    ENVELOPE_MAX_DB
}

/// Straight pieces a stretch bent by hand is played as.
const BEZIER_PIECES: u64 = 64;

/// The points of an envelope with the stretches bent by hand cut into straight pieces, so that the audio callback has
/// no curve to solve.
pub fn straightened(points: &[EnvPoint]) -> Vec<EnvPoint> {
    let mut straight = Vec::with_capacity(points.len());
    for (index, point) in points.iter().enumerate() {
        let (EnvCurve::Bezier(bezier), Some(next)) = (point.curve, points.get(index + 1)) else {
            straight.push(point.clone());
            continue;
        };
        let length = next.at - point.at;
        let (from, to) = (gain_height(point.gain_db), gain_height(next.gain_db));
        let pieces = BEZIER_PIECES.min(length);
        straight.extend((0..pieces).map(|piece| {
            let along = length * piece / pieces;
            let t = along as f64 / length as f64;
            let height = bezier.height(t, f64::from(from), f64::from(to));
            EnvPoint {
                at: point.at + along,
                gain_db: gain_at_height(height as f32),
                curve: EnvCurve::Linear,
            }
        }));
    }
    straight
}

/// Envelope points per frame: positions are finer than a frame.
pub const ENVELOPE_TICKS_PER_FRAME: u64 = 1000;

/// The most points a clip's envelope can have.
pub const MAX_ENVELOPE_POINTS: usize = 256;

/// The lowest and highest gain an envelope point can have, in dB. The lowest is silence.
pub const ENVELOPE_MIN_DB: f32 = -60.0;
pub const ENVELOPE_MAX_DB: f32 = 6.0;

/// The gains a clip can be given, in dB. The top is over the curve's so that a quiet recording can still be brought up.
/// Only edits keep to them: a project saved with another gain opens and sounds as it did.
pub const CLIP_MIN_DB: f32 = -60.0;
pub const CLIP_MAX_DB: f32 = 24.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioClip {
    pub id: String,
    /// Id of an entry in `Project::assets`.
    pub asset: String,
    pub start: u64,
    pub gain_db: f32,
    /// The name the clip goes by in the timeline and in Live; absent means the asset's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Frames of the asset skipped at the start of the clip (trim in); absent is 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: u64,
    /// Frames of the asset the clip plays (trim out); absent means up to the end of the asset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u64>,
    /// How fast it plays its file: what the clip says of the file (`offset`, `length`, the points of its curves) is in
    /// frames as it plays them. Absent is as recorded.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub speed: Speed,
    /// The fades of a project from before format 19, which are now points of the envelope: they stay only while the file
    /// cannot be read to know where the clip ends. Frames to rise from silence at the start; absent is 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_in: u64,
    /// Frames to fall to silence at the end; absent is 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_out: u64,
    /// Shape of the fade in; absent is a straight line.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_in_curve: FadeCurve,
    /// Shape of the fade out; absent is a straight line.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_out_curve: FadeCurve,
    /// The volume drawn over the clip, from the first point to the last; absent is none. It
    /// multiplies `gain_db` and the fades. Before the first point and after the last the gain is
    /// that of the nearest point.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub envelope: Vec<EnvPoint>,
}

impl AudioClip {
    /// A clip that plays the whole asset from `start`, at 0 dB.
    pub fn new(id: impl Into<String>, asset: impl Into<String>, start: u64) -> Self {
        Self {
            id: id.into(),
            asset: asset.into(),
            start,
            gain_db: 0.0,
            name: None,
            offset: 0,
            length: None,
            speed: Speed::default(),
            fade_in: 0,
            fade_out: 0,
            fade_in_curve: FadeCurve::Linear,
            fade_out_curve: FadeCurve::Linear,
            envelope: Vec::new(),
        }
    }

    /// How many frames of an asset of `asset_frames` the clip plays: its length, but never past
    /// the end of the asset.
    pub fn played_frames(&self, asset_frames: u64) -> u64 {
        let rest = self.speed.lasts(asset_frames).saturating_sub(self.offset);
        self.length.map_or(rest, |length| length.min(rest))
    }
}

/// A stretch of a video file, or a text, placed on the timeline. Positions are frames at the timeline's rate.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoClip {
    pub id: String,
    /// Id of an entry in `Project::videos`; absent when the clip shows a text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub asset: String,
    /// The text the clip shows in place of a video; it always has a `length`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<ClipText>,
    pub start: u64,
    /// The name the clip goes by in the timeline and in Live; absent means the asset's name, or the first line of the
    /// text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Frames skipped at the start of the video (trim in), at the timeline's rate like `start`;
    /// absent is 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: u64,
    /// Frames of the video the clip shows (trim out); absent means up to the end of the video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u64>,
    /// How fast it plays its file: what the clip says of the file (`offset`, `length`, the points of its curves) is in
    /// frames as it plays them. Absent is as recorded.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub speed: Speed,
    /// How the video is sized into the composition; absent is [`VideoFit::Fit`].
    #[serde(default, skip_serializing_if = "VideoFit::is_fit")]
    pub fit: VideoFit,
    /// The fades of a project from before format 19, as [`AudioClip::fade_in`]; now they are points of the two curves.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_in: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_out: u64,
    /// Shape of the fade in; absent is a straight line.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_in_curve: FadeCurve,
    /// Shape of the fade out; absent is a straight line.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_out_curve: FadeCurve,
    /// The volume of its sound in dB, as [`AudioClip::gain_db`]; absent is 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gain_db: f32,
    /// The volume drawn over the sound of the clip, as [`AudioClip::envelope`]; absent is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub envelope: Vec<EnvPoint>,
    /// The opacity drawn over the picture, which multiplies the fades; absent is full.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opacity: Vec<CurvePoint>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub motion: Motion,
    /// The effects on its picture, the first applied first (see [`clip_effects`](crate::clip_effects())).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
}

/// Where the picture of a video clip is, how large and how turned, over the place its fit gives it: each a curve as
/// [`VideoClip::opacity`] (see [`ClipCurve`] for the units), of one point when it does not move, and absent when it is
/// untouched.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Motion {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub x: Vec<CurvePoint>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub y: Vec<CurvePoint>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scale: Vec<CurvePoint>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rotation: Vec<CurvePoint>,
}

impl VideoClip {
    /// The points of a curve of its picture; none for the volume, which is no list of these.
    pub fn picture(&self, of: ClipCurve) -> &[CurvePoint] {
        match of {
            ClipCurve::Volume => &[],
            ClipCurve::Opacity => &self.opacity,
            ClipCurve::X => &self.motion.x,
            ClipCurve::Y => &self.motion.y,
            ClipCurve::Scale => &self.motion.scale,
            ClipCurve::Rotation => &self.motion.rotation,
        }
    }

    pub fn picture_mut(&mut self, of: ClipCurve) -> Option<&mut Vec<CurvePoint>> {
        Some(match of {
            ClipCurve::Volume => return None,
            ClipCurve::Opacity => &mut self.opacity,
            ClipCurve::X => &mut self.motion.x,
            ClipCurve::Y => &mut self.motion.y,
            ClipCurve::Scale => &mut self.motion.scale,
            ClipCurve::Rotation => &mut self.motion.rotation,
        })
    }

    /// How many frames of a video of `video_frames` the clip shows, as [`AudioClip::played_frames`]. A text lasts its
    /// length.
    pub fn played_frames(&self, video_frames: u64) -> u64 {
        if self.text.is_some() {
            return self.length.unwrap_or(0);
        }
        let rest = self.speed.lasts(video_frames).saturating_sub(self.offset);
        self.length.map_or(rest, |length| length.min(rest))
    }
}

/// How a clip's video is sized into the composition, as a media server sizes a clip into its
/// layer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoFit {
    /// As large as it fits with its shape kept, centred: black bars where the shapes differ.
    #[default]
    Fit,
    /// As small as it covers the composition with its shape kept, centred: the edges are cut.
    Fill,
    /// Exactly the composition, its shape changed to it.
    Stretch,
    /// At its own size in pixels, centred.
    None,
}

impl VideoFit {
    fn is_fit(&self) -> bool {
        *self == Self::Fit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ProjectError;

    use crate::model::tests::*;

    use crate::model::*;

    #[test]
    fn clip_without_a_trim_or_fades_should_serialize_without_them() {
        let json = serde_json::to_value(AudioClip::new("c1", "a1", 0)).unwrap();
        for field in ["offset", "length", "fadeIn", "fadeOut"] {
            assert!(json.get(field).is_none(), "{field} should be left out");
        }
    }

    #[test]
    fn trimmed_and_faded_clip_should_round_trip() {
        let clip = AudioClip {
            offset: 30,
            length: Some(200),
            fade_in: 5,
            fade_out: 10,
            ..AudioClip::new("c1", "a1", 120)
        };
        let json = serde_json::to_value(&clip).unwrap();
        assert_eq!(json["offset"], 30);
        assert_eq!(json["fadeIn"], 5);
        assert_eq!(serde_json::from_value::<AudioClip>(json).unwrap(), clip);
    }

    #[test]
    fn clip_without_a_name_should_serialize_without_one() {
        let json = serde_json::to_value(AudioClip::new("c1", "a1", 0)).unwrap();
        assert!(json.get("name").is_none());
    }

    #[test]
    fn clip_without_fade_curves_should_serialize_without_them() {
        let clip = AudioClip {
            fade_in: 5,
            ..AudioClip::new("c1", "a1", 0)
        };
        let json = serde_json::to_value(&clip).unwrap();
        for field in ["fadeInCurve", "fadeOutCurve"] {
            assert!(json.get(field).is_none(), "{field} should be left out");
        }
    }

    #[test]
    fn fade_curves_should_round_trip_under_their_camel_case_names() {
        let clip = AudioClip {
            fade_in: 5,
            fade_out: 8,
            fade_in_curve: FadeCurve::SCurve,
            fade_out_curve: FadeCurve::EqualPower,
            ..AudioClip::new("c1", "a1", 0)
        };
        let json = serde_json::to_value(&clip).unwrap();
        assert_eq!(json["fadeInCurve"], "sCurve");
        assert_eq!(json["fadeOutCurve"], "equalPower");
        assert_eq!(serde_json::from_value::<AudioClip>(json).unwrap(), clip);
    }

    #[test]
    fn clip_without_an_envelope_should_serialize_without_one() {
        let json = serde_json::to_value(AudioClip::new("c1", "a1", 0)).unwrap();
        assert!(json.get("envelope").is_none());
    }

    #[test]
    fn envelope_should_round_trip_and_leave_a_straight_line_unnamed() {
        let mut clip = envelope_clip(&[(0, -60.0), (2000, 0.0)]);
        clip.envelope[1].curve = EnvCurve::Smooth;
        let json = serde_json::to_value(&clip).unwrap();
        assert!(json["envelope"][0].get("curve").is_none());
        assert_eq!(json["envelope"][1]["curve"], "smooth");
        assert_eq!(json["envelope"][1]["gainDb"], 0.0);
        assert_eq!(serde_json::from_value::<AudioClip>(json).unwrap(), clip);
    }

    #[test]
    fn validate_should_accept_an_envelope_in_order_and_in_range() {
        let clip = envelope_clip(&[(0, ENVELOPE_MIN_DB), (500, 0.0), (900, ENVELOPE_MAX_DB)]);
        assert!(project_with(clip).validate().is_ok());
    }

    #[test]
    fn validate_should_reject_an_envelope_out_of_order_or_out_of_range() {
        for points in [
            vec![(500, 0.0), (500, -3.0)],
            vec![(900, 0.0), (500, -3.0)],
            vec![(0, ENVELOPE_MIN_DB - 1.0)],
            vec![(0, ENVELOPE_MAX_DB + 1.0)],
            vec![(0, f32::NAN)],
        ] {
            let shown = format!("{points:?}");
            assert!(
                project_with(envelope_clip(&points)).validate().is_err(),
                "{shown} should be refused"
            );
        }
    }

    #[test]
    fn validate_should_reject_an_envelope_with_too_many_points() {
        let points: Vec<(u64, f32)> = (0..=MAX_ENVELOPE_POINTS as u64)
            .map(|at| (at, 0.0))
            .collect();
        assert!(project_with(envelope_clip(&points)).validate().is_err());
        assert!(
            project_with(envelope_clip(&points[..MAX_ENVELOPE_POINTS]))
                .validate()
                .is_ok()
        );
    }

    fn opacity_point(at: u64, value: f32, curve: EnvCurve) -> CurvePoint {
        CurvePoint { at, value, curve }
    }

    #[test]
    fn opacity_should_run_between_its_points_and_hold_the_nearest_outside_them() {
        assert_eq!(ClipCurve::Opacity.at(&[], 5.0), 1.0);
        let points = [
            opacity_point(1000, 1.0, EnvCurve::Linear),
            opacity_point(2000, 0.0, EnvCurve::Hold),
            opacity_point(3000, 0.5, EnvCurve::Linear),
        ];
        let at = |tick| ClipCurve::Opacity.at(&points, tick);
        assert_eq!(
            [
                at(0.0),
                at(1000.0),
                at(1500.0),
                at(2999.0),
                at(3000.0),
                at(9000.0)
            ],
            [1.0, 1.0, 0.5, 0.0, 0.5, 0.5]
        );
    }

    const BENT: Bezier = Bezier {
        x1: 0.4,
        y1: -0.4,
        x2: 0.5,
        y2: 0.0,
    };

    #[test]
    fn a_curve_bent_by_hand_should_follow_its_handles_and_stay_in_range() {
        let mut points = [
            opacity_point(0, 0.5, EnvCurve::Bezier(BENT)),
            opacity_point(1000, 1.0, EnvCurve::Linear),
        ];
        assert_eq!(ClipCurve::Opacity.at(&points, 0.0), 0.5);
        assert_eq!(ClipCurve::Opacity.at(&points, 1000.0), 1.0);
        // The handle pulls it below its start before it rises.
        assert!(ClipCurve::Opacity.at(&points, 200.0) < 0.45);
        let pulled = Bezier { y1: -1.0, ..BENT };
        points[0].curve = EnvCurve::Bezier(pulled);
        assert!((0..=100).all(|n| (0.0..=1.0).contains(&ClipCurve::Opacity.at(&points, f64::from(n) * 10.0))));
        // Between two points as high it bends too.
        points[1].value = 0.5;
        assert!(ClipCurve::Opacity.at(&points, 300.0) < 0.5);
    }

    #[test]
    fn the_handles_of_a_named_shape_should_draw_it() {
        for curve in [
            EnvCurve::Linear,
            EnvCurve::Smooth,
            EnvCurve::Fast,
            EnvCurve::Slow,
        ] {
            let bezier = curve.handles(0.2, 0.9).unwrap();
            for t in [0.1, 0.35, 0.5, 0.8] {
                let (drawn, named) = (bezier.height(t, 0.2, 0.9), curve.between(t, 0.2, 0.9));
                assert!((drawn - named).abs() < 1e-6, "{curve:?} at {t}");
            }
        }
        assert!(EnvCurve::Hold.handles(0.0, 1.0).is_none());
    }

    #[test]
    fn a_straightened_envelope_should_keep_its_points_and_follow_the_bend() {
        let mut points = envelope_clip(&[(0, -12.0), (64_000, 0.0), (90_000, -6.0)]).envelope;
        assert_eq!(straightened(&points), points);
        points[0].curve = EnvCurve::Bezier(BENT);
        let straight = straightened(&points);
        assert_eq!(straight.len(), 64 + 2);
        assert_eq!((straight[0].at, straight[0].gain_db), (0, -12.0));
        assert_eq!(straight[64..], points[1..]);
        assert!(straight[16].gain_db < -13.0);
        // Shorter than its pieces: no two at the same place.
        points[1].at = 3;
        assert_eq!(straightened(&points).len(), 3 + 2);
    }

    #[test]
    fn a_bend_should_round_trip_and_be_refused_out_of_range() {
        let mut clip = envelope_clip(&[(0, -6.0), (1000, 0.0)]);
        clip.envelope[0].curve = EnvCurve::Bezier(BENT);
        clip.fade_in_curve = FadeCurve::Bezier(BENT);
        let json = serde_json::to_value(&clip).unwrap();
        assert_eq!(json["envelope"][0]["curve"]["bezier"]["x1"], 0.4);
        assert_eq!(json["fadeInCurve"]["bezier"]["y1"], -0.4);
        assert_eq!(
            serde_json::from_value::<AudioClip>(json).unwrap(),
            clip.clone()
        );
        assert!(project_with(clip.clone()).validate().is_ok());
        let wrong = Bezier { x2: 1.1, ..BENT };
        let mut faded = clip.clone();
        faded.fade_out_curve = FadeCurve::Bezier(wrong);
        assert!(project_with(faded).validate().is_err());
        clip.envelope[0].curve = EnvCurve::Bezier(wrong);
        assert!(project_with(clip).validate().is_err());
    }

    #[test]
    fn the_curves_of_a_video_clip_should_round_trip_and_be_left_out_when_empty() {
        let mut project = video_project();
        let clip = video_clip(&mut project);
        let json = serde_json::to_value(&*clip).unwrap();
        assert!(json.get("opacity").is_none() && json.get("envelope").is_none());
        clip.opacity = vec![opacity_point(0, 0.25, EnvCurve::Smooth)];
        clip.envelope = envelope_clip(&[(0, -6.0)]).envelope;
        let json = serde_json::to_value(&*clip).unwrap();
        assert_eq!(json["opacity"][0]["value"], 0.25);
        assert_eq!(&serde_json::from_value::<VideoClip>(json).unwrap(), clip);
        assert!(project.validate().is_ok());
    }

    #[test]
    fn validate_should_reject_an_opacity_curve_out_of_order_or_out_of_range() {
        for points in [
            vec![(500, 1.0), (500, 0.0)],
            vec![(0, 1.1)],
            vec![(0, -0.1)],
            vec![(0, f32::NAN)],
        ] {
            let mut project = video_project();
            video_clip(&mut project).opacity = points
                .iter()
                .map(|&(at, value)| opacity_point(at, value, EnvCurve::Linear))
                .collect();
            assert!(project.validate().is_err(), "{points:?} should be refused");
        }
    }

    #[test]
    fn named_clip_should_round_trip() {
        let clip = AudioClip {
            name: Some("Intro".into()),
            ..AudioClip::new("c1", "a1", 0)
        };
        let json = serde_json::to_value(&clip).unwrap();
        assert_eq!(json["name"], "Intro");
        assert_eq!(serde_json::from_value::<AudioClip>(json).unwrap(), clip);
    }

    #[test]
    fn validate_should_reject_a_blank_or_too_long_clip_name() {
        for name in ["", "   ", &"x".repeat(MAX_CLIP_NAME + 1)] {
            let mut project = sample_project();
            let TrackKind::Audio { clips } = &mut project.timelines[0].tracks[0].kind else {
                panic!("the first track is audio");
            };
            clips[0].name = Some(name.into());
            assert!(project.validate().is_err(), "{name:?} should be refused");
        }
        let mut project = sample_project();
        let TrackKind::Audio { clips } = &mut project.timelines[0].tracks[0].kind else {
            panic!("the first track is audio");
        };
        clips[0].name = Some("x".repeat(MAX_CLIP_NAME));
        assert!(project.validate().is_ok());
    }

    #[test]
    fn validate_should_reject_a_clip_that_plays_no_time() {
        let mut project = sample_project();
        let TrackKind::Audio { clips } = &mut project.timelines[0].tracks[0].kind else {
            panic!("the first track is audio");
        };
        clips[0].length = Some(0);
        assert!(project.validate().is_err());
    }

    #[test]
    fn validate_should_reject_a_video_clip_of_an_unknown_or_audio_asset() {
        for asset in ["nope", "a1"] {
            let mut project = video_project();
            video_clip(&mut project).asset = asset.into();
            assert!(
                matches!(project.validate(), Err(ProjectError::Invalid(_))),
                "{asset}"
            );
        }
    }

    #[test]
    fn validate_should_reject_an_audio_clip_that_plays_a_video() {
        let mut project = video_project();
        let TrackKind::Audio { clips } = &mut project.timelines[0].tracks[0].kind else {
            panic!("the first track is audio");
        };
        clips[0].asset = "v1".into();
        assert!(matches!(project.validate(), Err(ProjectError::Invalid(_))));
    }

    #[test]
    fn validate_should_reject_a_video_clip_of_no_length_or_a_blank_name() {
        let mut project = video_project();
        video_clip(&mut project).length = Some(0);
        assert!(matches!(project.validate(), Err(ProjectError::Invalid(_))));
        let mut project = video_project();
        video_clip(&mut project).name = Some("  ".into());
        assert!(matches!(project.validate(), Err(ProjectError::Invalid(_))));
    }
}
