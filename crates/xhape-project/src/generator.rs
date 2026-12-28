//! Generators: clips of the VJ grid whose picture Xhape makes itself instead of reading a video, such
//! as a solid colour or a strobe. A generator fills the composition, and its parameters are stored
//! with the clip; a parameter missing from a file takes its default, so a new clip is named by its
//! kind alone.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use xhape_core::{FrameRate, Timecode};

use crate::serde_util::full;
use crate::vj_modulation::Band;
use crate::{ProjectError, Result};

/// Fastest a strobe flashes or a noise changes, a second.
pub const MAX_RATE: f32 = 30.0;
/// The size of a text block, as fractions of the composition's height.
pub(crate) const TEXT_SIZE: (f32, f32) = (0.01, 2.0);
/// How far the centre of a text block can be, as fractions of the composition.
const TEXT_POSITION: (f32, f32) = (-1.0, 2.0);
/// The tracking and leading of a text block, in ems.
const TEXT_SPACE: (f32, f32) = (-0.5, 2.0);
/// The width of an outline's line, in composition pixels.
const OUTLINE_WIDTH: (f32, f32) = (1.0, 200.0);
/// How many beats one pass of an outline's motion takes.
pub const OUTLINE_CYCLE: (f32, f32) = (0.25, 64.0);
/// The widest an outline's corner radius is, in composition pixels.
const OUTLINE_RADIUS: f32 = 500.0;

/// The beats a chaser takes for a step.
const CHASER_BEATS: (f32, f32) = (0.0625, 16.0);
/// The most echoes a chaser leaves behind.
const CHASER_ECHOES: f32 = 8.0;

/// How many bars a spectrum has: as many points as the analysis reads at most.
pub const SPECTRUM_BARS: (f32, f32) = (4.0, crate::vj_modulation::SPECTRUM as f32);
/// The widest gap between two bars, as a share of the room of each.
const SPECTRUM_GAP: f32 = 0.9;
/// How much the spectrum and the waveform are stretched.
const SOUND_GAIN: (f32, f32) = (0.1, 4.0);
/// How many particles there are.
const PARTICLES: (f32, f32) = (1.0, 1000.0);
/// How big a particle is, as fractions of the composition's height.
const PARTICLE_SIZE: (f32, f32) = (0.002, 0.1);
/// The fastest particles move by themselves, and the most the sound adds, in compositions a second.
const PARTICLE_SPEED: f32 = 2.0;
/// The most a full sound makes a particle grow, in times its size.
pub const PARTICLE_PULSE: f32 = 2.0;

/// How long the entrance and the exit of an animated text take, in seconds.
pub(crate) const TEXT_TRANSITION: (f32, f32) = (0.05, 10.0);
/// The strongest the motion of an animated text is.
const TEXT_AMOUNT: f32 = 2.0;
/// Most characters an animated text holds.
pub const MAX_ANIMATED_TEXT: usize = 500;
/// Most bytes a QR code holds: they fit with the most correction, and more would be too fine to read off a screen.
pub const MAX_QR: usize = 1000;
/// The widest blank border of a QR code, in its squares.
const QR_MARGIN: f32 = 10.0;

/// What is behind the people of a live input that shows only them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Background {
    /// Nothing: the layers below show.
    #[default]
    Clear,
    /// The rest of the picture, out of focus.
    Blurred,
    VeryBlurred,
}

/// The size asked of a live input's device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LiveSize {
    /// Whatever the device opens with.
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "1280x720")]
    P720,
    #[serde(rename = "1920x1080")]
    P1080,
    #[serde(rename = "3840x2160")]
    P2160,
}

impl LiveSize {
    /// Width and height in pixels, `None` for `auto`.
    pub fn pixels(self) -> Option<(u32, u32)> {
        match self {
            Self::Auto => None,
            Self::P720 => Some((1280, 720)),
            Self::P1080 => Some((1920, 1080)),
            Self::P2160 => Some((3840, 2160)),
        }
    }
}

/// The frame rate asked of a live input's device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LiveRate {
    /// Whatever the device opens with.
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "25")]
    F25,
    #[serde(rename = "30")]
    F30,
    #[serde(rename = "50")]
    F50,
    #[serde(rename = "59.94")]
    F59_94,
    #[serde(rename = "60")]
    F60,
}

impl LiveRate {
    /// The rate as FFmpeg's `framerate` option writes it, `None` for `auto`.
    pub fn option(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::F25 => Some("25"),
            Self::F30 => Some("30"),
            Self::F50 => Some("50"),
            Self::F59_94 => Some("59.94"),
            Self::F60 => Some("60"),
        }
    }
}

/// The numbers of a generator that a modulation can move: its name, its range and the step a
/// modulated value is rounded to. Rounding keeps a text block's picture the same while the value
/// moves less than a step, which saves drawing it again; a step is about a pixel of the picture.
/// The `speed` and `push` of particles have their range here but are not in [`Generator::numbers`]:
/// where a particle is comes from its speed times the time since the launch, so moving either one
/// would throw them all about.
pub const NUMBERS: [(&str, f32, f32, f32); 44] = [
    ("rate", 0.01, MAX_RATE, 0.01),
    ("width", 0.01, 1.0, 0.01),
    ("angle", -360.0, 360.0, 0.1),
    ("size", TEXT_SIZE.0, TEXT_SIZE.1, 0.001),
    ("opacity", 0.0, 1.0, 1.0 / 255.0),
    ("positionX", TEXT_POSITION.0, TEXT_POSITION.1, 0.0005),
    ("positionY", TEXT_POSITION.0, TEXT_POSITION.1, 0.001),
    ("rotation", -360.0, 360.0, 0.1),
    ("tracking", TEXT_SPACE.0, TEXT_SPACE.1, 0.002),
    ("leading", TEXT_SPACE.0, TEXT_SPACE.1, 0.002),
    ("lineWidth", OUTLINE_WIDTH.0, OUTLINE_WIDTH.1, 0.1),
    ("radius", 0.0, OUTLINE_RADIUS, 0.5),
    ("fill", 0.0, 1.0, 1.0 / 255.0),
    ("length", 0.0, 1.0, 0.001),
    ("offset", 0.0, 1.0, 0.001),
    ("cycle", OUTLINE_CYCLE.0, OUTLINE_CYCLE.1, 0.01),
    ("beats", CHASER_BEATS.0, CHASER_BEATS.1, 0.01),
    ("flash", 0.01, 1.0, 0.01),
    ("fade", 0.0, 1.0, 0.01),
    ("echoes", 0.0, CHASER_ECHOES, 1.0),
    ("bars", SPECTRUM_BARS.0, SPECTRUM_BARS.1, 1.0),
    ("gap", 0.0, SPECTRUM_GAP, 0.01),
    ("gain", SOUND_GAIN.0, SOUND_GAIN.1, 0.01),
    ("count", PARTICLES.0, PARTICLES.1, 1.0),
    ("particleSize", PARTICLE_SIZE.0, PARTICLE_SIZE.1, 0.0005),
    ("softness", 0.0, 1.0, 0.01),
    ("pulse", 0.0, PARTICLE_PULSE, 0.01),
    ("speed", 0.0, PARTICLE_SPEED, 0.01),
    ("push", 0.0, PARTICLE_SPEED, 0.01),
    ("transition", TEXT_TRANSITION.0, TEXT_TRANSITION.1, 0.01),
    ("stagger", 0.0, 1.0, 0.01),
    ("amount", 0.0, TEXT_AMOUNT, 0.01),
    ("margin", 0.0, QR_MARGIN, 1.0),
    ("density", 0.0, 1.0, 0.01),
    ("depth", 0.0, 1.0, 0.01),
    ("tilt", 0.0, 180.0, 0.1),
    ("sway", 0.0, 1.0, 0.01),
    ("turnsX", 0.0, TEXT_TURNS, 1.0),
    ("turnsY", 0.0, TEXT_TURNS, 1.0),
    ("turnsZ", 0.0, TEXT_TURNS, 1.0),
    ("rockX", 0.0, 1.0, 0.01),
    ("rockY", 0.0, 1.0, 0.01),
    ("thickness", 0.0, 1.0, 0.01),
    ("light", 0.0, 1.0, 0.01),
];

/// The most whole turns round an axis of a copy of a text that rains, in each loop of the rain.
const TEXT_TURNS: f32 = 20.0;

/// Whether the generator number `name` is a whole one.
pub fn is_whole(name: &str) -> bool {
    matches!(
        name,
        "echoes" | "bars" | "count" | "margin" | "turnsX" | "turnsY" | "turnsZ"
    )
}

/// The range of the generator number `name`, whichever generator has it.
pub fn number_range(name: &str) -> Option<(f32, f32)> {
    NUMBERS
        .iter()
        .find(|n| n.0 == name)
        .map(|&(_, lo, hi, _)| (lo, hi))
}

/// Most characters a text block holds.
pub const MAX_TEXT: usize = 4000;
/// Longest a font family or style name is.
const MAX_NAME: usize = 128;
/// The most characters of a live input's device: an NDI source's name, the longest, has up to 253.
pub(crate) const MAX_DEVICE: usize = 260;
/// What the `device` of a live input starts with when it is an NDI source of the network and not a
/// device of this computer; the source's name, `COMPUTER (source)`, follows it.
pub const NDI_PREFIX: &str = "ndi:";

/// As [`NDI_PREFIX`], for what another program of a Windows computer shares through Spout.
pub const SPOUT_PREFIX: &str = "spout:";

/// As [`NDI_PREFIX`], for the camera of a device of the web remote, by the name the device gave itself.
pub const WEB_PREFIX: &str = "web:";

/// Where the picture of a live input comes from, with its name there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveSource<'a> {
    /// A camera or capture card of this computer.
    Device(&'a str),
    Ndi(&'a str),
    Spout(&'a str),
    /// The camera of a phone, a tablet or another computer that opened the web remote.
    Web(&'a str),
}

impl<'a> LiveSource<'a> {
    /// The source the `device` of a live input names.
    pub fn of(device: &'a str) -> Self {
        if let Some(name) = device.strip_prefix(NDI_PREFIX) {
            Self::Ndi(name)
        } else if let Some(name) = device.strip_prefix(SPOUT_PREFIX) {
            Self::Spout(name)
        } else if let Some(name) = device.strip_prefix(WEB_PREFIX) {
            Self::Web(name)
        } else {
            Self::Device(device)
        }
    }

    /// How it is shown to the user.
    pub fn label(self) -> String {
        match self {
            Self::Device(name) => name.to_owned(),
            Self::Ndi(name) => format!("NDI · {name}"),
            Self::Spout(name) => format!("Spout · {name}"),
            Self::Web(name) => format!("Web · {name}"),
        }
    }
}
/// What a text block's advance can be, in beats; 0 is by hand.
pub const ADVANCES: [u32; 6] = [0, 1, 2, 4, 8, 16];

/// How the lines of a text block sit against each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

/// Whether a text block shows all its lines or one at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextLines {
    #[default]
    All,
    One,
}

/// How an animated text comes in. It leaves the same way, going on in the direction it came in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextEntrance {
    #[default]
    None,
    /// Each part shows at once, as if typed.
    Type,
    Fade,
    Up,
    Down,
    Left,
    Right,
    /// From nothing to its size.
    Grow,
    /// From larger than its size.
    Shrink,
    /// Grows past its size and back.
    Pop,
    /// Falls and bounces.
    Bounce,
    Spin,
    /// Turns about its upright axis, as a card.
    Flip,
    /// From anywhere around.
    Scatter,
    /// Runs through other letters of the text before its own.
    Scramble,
}

/// How an animated text moves while it is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextMotion {
    #[default]
    None,
    /// Up and down, each part a little after the one before.
    Wave,
    Bounce,
    /// Grows at the start of each pass.
    Pulse,
    Swing,
    Shake,
    Spin,
    Flip,
    Float,
    Blink,
    /// A light that runs through the parts.
    Shimmer,
    Rainbow,
    /// The whole text crosses the composition, once in the length of the clip.
    ScrollLeft,
    ScrollRight,
    ScrollUp,
    ScrollDown,
    /// Copies of the parts of the text fall all over the composition, with no end (see [`TextRain`]).
    Rain,
}

impl TextMotion {
    /// Whether the text crosses the composition in the length of the clip, instead of following the beats.
    pub fn crosses(self) -> bool {
        matches!(
            self,
            Self::ScrollLeft | Self::ScrollRight | Self::ScrollUp | Self::ScrollDown
        )
    }
}

/// How the copies of a text that rains look, as the inputs of the Rain node of a graph with the same names. How big they
/// are is the size of the text.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextRain {
    pub density: f32,
    pub depth: f32,
    pub tilt: f32,
    pub sway: f32,
    pub turns_x: f32,
    pub turns_y: f32,
    pub turns_z: f32,
    pub rock_x: f32,
    pub rock_y: f32,
    pub thickness: f32,
    pub light: f32,
}

impl TextRain {
    /// Each number with the name it has in a file and in a graph.
    pub fn numbers(mut self) -> [(&'static str, f32); 11] {
        const NAMES: [&str; 11] = [
            "density",
            "depth",
            "tilt",
            "sway",
            "turnsX",
            "turnsY",
            "turnsZ",
            "rockX",
            "rockY",
            "thickness",
            "light",
        ];
        NAMES.map(|name| (name, self.number_mut(name).copied().unwrap_or_default()))
    }

    fn number_mut(&mut self, name: &str) -> Option<&mut f32> {
        Some(match name {
            "density" => &mut self.density,
            "depth" => &mut self.depth,
            "tilt" => &mut self.tilt,
            "sway" => &mut self.sway,
            "turnsX" => &mut self.turns_x,
            "turnsY" => &mut self.turns_y,
            "turnsZ" => &mut self.turns_z,
            "rockX" => &mut self.rock_x,
            "rockY" => &mut self.rock_y,
            "thickness" => &mut self.thickness,
            "light" => &mut self.light,
            _ => return None,
        })
    }
}

impl Default for TextRain {
    /// As Logo Rain.
    fn default() -> Self {
        Self {
            density: 0.35,
            depth: 0.6,
            tilt: 12.0,
            sway: 0.3,
            turns_x: 0.0,
            turns_y: 6.0,
            turns_z: 0.0,
            rock_x: 0.0,
            rock_y: 0.0,
            thickness: 0.3,
            light: 0.6,
        }
    }
}

/// The parts of an animated text that are animated one by one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextPart {
    #[default]
    Letter,
    Word,
    Line,
    Block,
}

/// The order the parts of an animated text come in and leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextOrder {
    #[default]
    Forward,
    Backward,
    /// From the middle to the ends.
    Outwards,
    Inwards,
    Random,
}

/// How much of a QR code can be hidden or dirty and still be read: about 7, 15, 25 and 30% of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QrCorrection {
    Low,
    #[default]
    Medium,
    Quartile,
    High,
}

/// What a clock shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClockTime {
    /// The time of day of the computer.
    #[default]
    Day,
    /// How long ago the clip was launched.
    Elapsed,
    /// The show's timecode.
    Timecode,
}

/// The clocks outside the grid that a clock can show.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Clocks {
    /// The time of day, since midnight.
    pub day: Duration,
    /// The frame the show's timecode is at and its rate; `None` while none has come in.
    pub timecode: Option<(u64, FrameRate)>,
}

/// Where an outline's line sits against the edge of its slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutlinePosition {
    #[default]
    Inside,
    Center,
    Outside,
}

/// How an outline moves over time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutlineMotion {
    /// Nothing moves: the line is drawn where `offset` puts it.
    #[default]
    Static,
    /// The drawn part runs clockwise round each slice.
    Clockwise,
    Anticlockwise,
    /// A band of the line sweeps across each slice.
    LeftToRight,
    RightToLeft,
    TopToBottom,
    BottomToTop,
}

/// Whether the slices of an outline move together or one after another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutlineScope {
    #[default]
    Together,
    /// Only one slice is drawn at a time, each for one pass of the motion.
    Chase,
}

/// The order a chaser visits its slices in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChaserPattern {
    #[default]
    Forward,
    Backward,
    PingPong,
    Random,
    OddEven,
    All,
}

/// How a chaser numbers its slices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChaserOrder {
    /// The Advanced Output's: by screen, then slice.
    #[default]
    List,
    LeftToRight,
    TopToBottom,
}

/// How a spectrum is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpectrumStyle {
    #[default]
    Bars,
    /// A line through the tops of the bars.
    Line,
    /// The bars round a circle.
    Radial,
}

/// How a waveform is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WaveformStyle {
    #[default]
    Line,
    Circle,
}

/// Where particles go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ParticleFlow {
    #[default]
    Up,
    Down,
    Left,
    Right,
    /// From the middle to the edges.
    Out,
    /// From the edges to the middle.
    In,
    /// Each wanders about by itself.
    Drift,
}

/// What a generator draws, with its parameters. Colours are `#rrggbb`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Generator {
    /// One colour over the whole composition.
    Solid {
        #[serde(default = "white")]
        colour: String,
    },
    /// Flashes of `colour`, `rate` a second, each lasting `width` of the time between two (0 to 1);
    /// between flashes what is below shows.
    Strobe {
        #[serde(default = "white")]
        colour: String,
        #[serde(default = "strobe_rate")]
        rate: f32,
        #[serde(default = "half")]
        width: f32,
    },
    /// From `from` to `to` across the composition, along `angle` degrees: 0 is left to right, 90
    /// top to bottom.
    Gradient {
        #[serde(default = "black")]
        from: String,
        #[serde(default = "white")]
        to: String,
        #[serde(default)]
        angle: f32,
    },
    /// The colour bars of a video test card.
    Bars,
    /// A generator patch from this show's graph library or the bundled presets. `values` holds
    /// this clip's own value of each input the graph exposes, by [`crate::graph::ExposedInput::key`];
    /// an input it lacks takes the graph's default. `media` holds the asset this clip shows in each
    /// Media node, by the node's id; a node it lacks shows what the graph says.
    Graph {
        patch: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        values: BTreeMap<String, f32>,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        media: BTreeMap<String, String>,
    },
    /// Random snow of `colour`, new `rate` times a second.
    Noise {
        #[serde(default = "white")]
        colour: String,
        #[serde(default = "noise_rate")]
        rate: f32,
    },
    /// The picture of a camera or capture card, by the name the system gives it, or of an NDI or
    /// Spout source (see [`LiveSource`]); black while there is none (no `device` yet, or it is not connected). It
    /// is stored by name, never by position. Those send the size and rate they want.
    LiveInput {
        #[serde(default)]
        device: String,
        /// The picture size asked of the device; a device that lacks it is opened as `auto`.
        #[serde(default)]
        size: LiveSize,
        /// The frame rate asked of the device; a device that lacks it is opened as `auto`.
        #[serde(default)]
        rate: LiveRate,
        /// Of an NDI source, the small preview it makes of its picture, to spare the network.
        #[serde(default)]
        low_bandwidth: bool,
        /// Of an NDI source, whether its sound is heard while the clip plays.
        #[serde(default = "on")]
        sound: bool,
        /// Only the people in the picture show, found by `xhape-cutout`; the rest is transparent.
        #[serde(default)]
        people_only: bool,
        /// What is behind the people when only they show.
        #[serde(default)]
        background: Background,
    },
    /// A block of text over a transparent background, as Resolume's Text Block. `size` is the height
    /// of the font as a fraction of the composition's, `position_x` and `position_y` the centre of
    /// the block as fractions of its width and height, `rotation` degrees clockwise, `tracking` and
    /// `leading` extra space between glyphs and between lines in ems. With `lines` `one`, `line` is
    /// the line shown and `advance` steps it to the next every that many beats (0 is by hand), so
    /// the line shown goes round the lines that are not empty.
    #[serde(rename_all = "camelCase")]
    Text {
        #[serde(default = "text")]
        text: String,
        #[serde(default = "font")]
        font: String,
        #[serde(default = "style")]
        style: String,
        #[serde(default = "text_size")]
        size: f32,
        #[serde(default = "white")]
        colour: String,
        #[serde(default = "full")]
        opacity: f32,
        #[serde(default)]
        align: TextAlign,
        #[serde(default = "half")]
        position_x: f32,
        #[serde(default = "half")]
        position_y: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default)]
        tracking: f32,
        #[serde(default)]
        leading: f32,
        #[serde(default)]
        lines: TextLines,
        #[serde(default)]
        line: u32,
        #[serde(default)]
        advance: u32,
    },
    /// A clock that counts down `time` (`H:MM:SS`, `M:SS` or seconds, the parts it shows) to zero over a transparent background, drawn as
    /// one line of a [`Generator::Text`] with the same settings. The clip lasts `time` exactly: its
    /// transport is fixed (see `Clip::follow_time`).
    #[serde(rename_all = "camelCase")]
    Countdown {
        #[serde(default = "countdown_time")]
        time: String,
        #[serde(default = "font")]
        font: String,
        #[serde(default = "style")]
        style: String,
        #[serde(default = "countdown_size")]
        size: f32,
        #[serde(default = "white")]
        colour: String,
        #[serde(default = "full")]
        opacity: f32,
        #[serde(default = "half")]
        position_x: f32,
        #[serde(default = "half")]
        position_y: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default)]
        tracking: f32,
    },
    /// A clock over a transparent background, drawn as a [`Generator::Countdown`]. It has no length: it shows a time
    /// for as long as the clip plays. `hours12` and `seconds` are of the time of day only.
    #[serde(rename_all = "camelCase")]
    Clock {
        #[serde(default)]
        shows: ClockTime,
        /// 12 hours with AM and PM, instead of 24.
        #[serde(default)]
        hours12: bool,
        #[serde(default = "on")]
        seconds: bool,
        #[serde(default = "font")]
        font: String,
        #[serde(default = "style")]
        style: String,
        #[serde(default = "countdown_size")]
        size: f32,
        #[serde(default = "white")]
        colour: String,
        #[serde(default = "full")]
        opacity: f32,
        #[serde(default = "half")]
        position_x: f32,
        #[serde(default = "half")]
        position_y: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default)]
        tracking: f32,
    },
    /// A text whose letters, words or lines (`by`) come in, move and leave one by one, over a transparent background, set
    /// as a [`Generator::Text`]. The entrance takes the first `transition` seconds of the clip and the exit the last ones;
    /// `stagger` is how much the parts wait for one another, from all at once (0) to one after another (1). `motion` makes
    /// a pass every `cycle` beats, `amount` strong; the scrolls cross the composition in the length of the clip instead.
    /// With the motion Rain it neither comes in nor leaves: copies of its parts fall as `rain` says.
    #[serde(rename_all = "camelCase")]
    AnimatedText {
        #[serde(default = "text")]
        text: String,
        #[serde(default = "entrance")]
        enter: TextEntrance,
        #[serde(default)]
        motion: TextMotion,
        #[serde(default = "exit")]
        exit: TextEntrance,
        #[serde(default)]
        by: TextPart,
        #[serde(default)]
        order: TextOrder,
        #[serde(default = "full")]
        transition: f32,
        #[serde(default = "stagger")]
        stagger: f32,
        #[serde(default = "cycle")]
        cycle: f32,
        #[serde(default = "full")]
        amount: f32,
        #[serde(default = "font")]
        font: String,
        #[serde(default = "style")]
        style: String,
        #[serde(default = "animated_size")]
        size: f32,
        #[serde(default = "white")]
        colour: String,
        #[serde(default = "full")]
        opacity: f32,
        #[serde(default)]
        align: TextAlign,
        #[serde(default = "half")]
        position_x: f32,
        #[serde(default = "half")]
        position_y: f32,
        #[serde(default)]
        rotation: f32,
        #[serde(default)]
        tracking: f32,
        #[serde(default)]
        leading: f32,
        #[serde(flatten)]
        rain: Box<TextRain>,
    },
    /// The QR code of `text`, a link or any other text, over a transparent background: `colour` squares on a `background`
    /// that goes `margin` squares past them. `size` is its side with the margin, as a fraction of the composition's height.
    #[serde(rename_all = "camelCase")]
    QrCode {
        #[serde(default = "qr_text")]
        text: String,
        #[serde(default = "black")]
        colour: String,
        #[serde(default = "white")]
        background: String,
        #[serde(default = "qr_size")]
        size: f32,
        #[serde(default = "qr_margin")]
        margin: f32,
        /// Xhape's symbol over the middle. The code then has the most correction, whatever `correction` says.
        #[serde(default = "on")]
        icon: bool,
        #[serde(default)]
        correction: QrCorrection,
        #[serde(default = "full")]
        opacity: f32,
        #[serde(default = "half")]
        position_x: f32,
        #[serde(default = "half")]
        position_y: f32,
    },
    /// The outline of the slices of the Advanced Output, over a transparent background, as
    /// Resolume's Slice Outline and Slice Snake. It is drawn at each slice's input, the part of the
    /// composition the slice takes, so the line lands on the slice's edges at the output. `slices`
    /// are the ids to outline, all the visible ones when empty. `line_width` and `radius` are in
    /// composition pixels, `fill` the opacity of the slice's inside, `length` the fraction of each
    /// perimeter drawn and `offset` where along it the drawn part starts, clockwise from the top
    /// left corner. `motion` moves it over the beats of the grid: round the slice or
    /// as a band sweeping across it (`length` is then the band's share of the slice), one pass
    /// every `cycle` beats; `scope` runs it on every slice together or on one slice after another.
    #[serde(rename_all = "camelCase")]
    Outline {
        #[serde(default = "white")]
        colour: String,
        #[serde(default = "outline_width")]
        line_width: f32,
        #[serde(default)]
        radius: f32,
        #[serde(default)]
        fill: f32,
        #[serde(default = "full")]
        length: f32,
        #[serde(default)]
        offset: f32,
        #[serde(default)]
        position: OutlinePosition,
        #[serde(default)]
        motion: OutlineMotion,
        /// Also draws the motion mirrored: the other way round the slice, or from the other side.
        #[serde(default)]
        mirror: bool,
        #[serde(default = "cycle")]
        cycle: f32,
        #[serde(default)]
        scope: OutlineScope,
        #[serde(default)]
        slices: Vec<String>,
    },
    /// A beat-synced strobe that runs across the slices of the Advanced Output, as Hybrid
    /// Constructs' Chaser: each step lights one slice at its input, filled with `colour`, over a
    /// transparent background. A step takes `beats` of the grid's clock (the beats since the grid
    /// started counting, as a text block's lines step on); the slice is lit at full for the first
    /// `flash` of the step, then fades out over `fade` of it. `echoes` previous steps stay lit,
    /// each dimmer. `slices` are the ids chased, all the visible ones when empty.
    #[serde(rename_all = "camelCase")]
    Chaser {
        #[serde(default = "white")]
        colour: String,
        #[serde(default = "full")]
        beats: f32,
        #[serde(default = "half")]
        flash: f32,
        #[serde(default)]
        fade: f32,
        #[serde(default)]
        echoes: f32,
        #[serde(default)]
        pattern: ChaserPattern,
        #[serde(default)]
        order: ChaserOrder,
        #[serde(default)]
        slices: Vec<String>,
    },
    /// How loud each part of the sound is, from the low on the left to the high on the right, over a
    /// transparent background, coloured `from` where it is quiet `to` where it is loud. `gap` is the
    /// share of its room each bar leaves free, `line_width` that of the line in composition pixels.
    #[serde(rename_all = "camelCase")]
    Spectrum {
        #[serde(default = "spectrum_from")]
        from: String,
        #[serde(default = "spectrum_to")]
        to: String,
        #[serde(default)]
        style: SpectrumStyle,
        #[serde(default = "spectrum_bars")]
        bars: f32,
        #[serde(default = "spectrum_gap")]
        gap: f32,
        #[serde(default = "outline_width")]
        line_width: f32,
        #[serde(default = "full")]
        gain: f32,
        /// Grows from the middle both ways, or round both halves of the circle.
        #[serde(default)]
        mirror: bool,
    },
    /// The wave of the sound, as an oscilloscope draws it, over a transparent background.
    #[serde(rename_all = "camelCase")]
    Waveform {
        #[serde(default = "white")]
        colour: String,
        #[serde(default)]
        style: WaveformStyle,
        #[serde(default = "outline_width")]
        line_width: f32,
        #[serde(default = "full")]
        gain: f32,
    },
    /// Particles over a transparent background, each of a colour between `from` and `to`. They move
    /// `speed` compositions a second by themselves and up to `push` more with the `band` of the sound,
    /// which also makes them grow by up to `pulse` times their size.
    #[serde(rename_all = "camelCase")]
    Particles {
        #[serde(default = "white")]
        from: String,
        #[serde(default = "spectrum_from")]
        to: String,
        #[serde(default = "particles")]
        count: f32,
        #[serde(default = "particle_size")]
        particle_size: f32,
        #[serde(default = "half")]
        softness: f32,
        #[serde(default)]
        flow: ParticleFlow,
        #[serde(default = "particle_speed")]
        speed: f32,
        #[serde(default = "particle_band")]
        band: Band,
        #[serde(default = "half")]
        push: f32,
        #[serde(default = "full")]
        pulse: f32,
    },
}

fn entrance() -> TextEntrance {
    TextEntrance::Up
}

fn exit() -> TextEntrance {
    TextEntrance::Fade
}

fn stagger() -> f32 {
    0.7
}

fn qr_text() -> String {
    "https://xhape.app".into()
}

fn qr_size() -> f32 {
    0.6
}

fn qr_margin() -> f32 {
    4.0
}

fn spectrum_from() -> String {
    "#00b4ff".into()
}

fn spectrum_to() -> String {
    "#ff3cac".into()
}

fn spectrum_bars() -> f32 {
    48.0
}

fn spectrum_gap() -> f32 {
    0.25
}

fn particles() -> f32 {
    200.0
}

fn particle_size() -> f32 {
    0.012
}

fn particle_speed() -> f32 {
    0.1
}

fn particle_band() -> Band {
    Band::Low
}

fn cycle() -> f32 {
    4.0
}

fn outline_width() -> f32 {
    4.0
}

fn white() -> String {
    "#ffffff".into()
}

fn black() -> String {
    "#000000".into()
}

fn strobe_rate() -> f32 {
    8.0
}

fn noise_rate() -> f32 {
    MAX_RATE
}

fn on() -> bool {
    true
}

fn half() -> f32 {
    0.5
}

fn text() -> String {
    "Text".into()
}

fn font() -> String {
    "Inter".into()
}

fn style() -> String {
    "Bold".into()
}

fn text_size() -> f32 {
    0.12
}

fn animated_size() -> f32 {
    0.2
}

fn countdown_time() -> String {
    "5:00".into()
}

fn countdown_size() -> f32 {
    0.25
}

/// The longest countdown, in seconds: 99:59:59.
const MAX_COUNTDOWN: u32 = 99 * 3600 + 59 * 60 + 59;

/// A typed time as its seconds and how many parts it shows: `H:MM:SS`, `M:SS` or only seconds. The first part may
/// hold more than its unit, so `120` is two minutes and shows `2:00`; the others are two digits up to 59. `None`
/// when it is not a time from one second to 99:59:59.
fn countdown_seconds(time: &str) -> Option<(u32, usize)> {
    let parts: Vec<&str> = time.trim().split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let seconds = parts.iter().enumerate().try_fold(0u32, |sum, (i, part)| {
        let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        let value: u32 = digits.then(|| part.parse().ok())??;
        if i > 0 && (part.len() != 2 || value > 59) {
            return None;
        }
        sum.checked_mul(60)?.checked_add(value)
    })?;
    let needed = match seconds {
        0..60 => 1,
        60..3600 => 2,
        _ => 3,
    };
    (1..=MAX_COUNTDOWN)
        .contains(&seconds)
        .then_some((seconds, parts.len().max(needed)))
}

/// `seconds` in the last `parts` of `H:MM:SS`, the first of them without a zero before it.
fn clock(seconds: u64, parts: usize) -> String {
    let (minutes, s) = (seconds / 60, seconds % 60);
    match parts {
        1 => s.to_string(),
        2 => format!("{minutes}:{s:02}"),
        _ => format!("{}:{:02}:{s:02}", minutes / 60, minutes % 60),
    }
}

impl Generator {
    /// Whether it has no length: a live input shows its device, and a clock its time, for as long as the clip plays, so
    /// no duration, end action, countdown or transport applies to it.
    pub fn is_endless(&self) -> bool {
        matches!(self, Self::LiveInput { .. } | Self::Clock { .. })
    }

    /// Whether its picture follows the sound, so the sound has to be analysed.
    pub fn hears(&self) -> bool {
        matches!(
            self,
            Self::Spectrum { .. } | Self::Waveform { .. } | Self::Particles { .. }
        )
    }

    /// Whether it is a text whose copies rain, which the GPU draws.
    pub fn rains(&self) -> bool {
        matches!(
            self,
            Self::AnimatedText {
                motion: TextMotion::Rain,
                ..
            }
        )
    }

    /// The names of its numbers a modulation can move.
    pub fn numbers(&self) -> &'static [&'static str] {
        match self {
            Self::Strobe { .. } => &["rate", "width"],
            Self::Noise { .. } => &["rate"],
            Self::Gradient { .. } => &["angle"],
            Self::Text { .. } => &[
                "size",
                "opacity",
                "positionX",
                "positionY",
                "rotation",
                "tracking",
                "leading",
            ],
            Self::AnimatedText { .. } => &[
                "amount",
                "size",
                "opacity",
                "positionX",
                "positionY",
                "rotation",
                "tracking",
                "leading",
                "density",
                "depth",
                "tilt",
                "sway",
                "turnsX",
                "turnsY",
                "turnsZ",
                "rockX",
                "rockY",
                "thickness",
                "light",
            ],
            Self::QrCode { .. } => &["size", "opacity", "positionX", "positionY"],
            Self::Countdown { .. } | Self::Clock { .. } => &[
                "size",
                "opacity",
                "positionX",
                "positionY",
                "rotation",
                "tracking",
            ],
            Self::Outline { .. } => &["lineWidth", "radius", "fill", "length", "offset", "cycle"],
            Self::Chaser { .. } => &["beats", "flash", "fade", "echoes"],
            Self::Spectrum { .. } => &["bars", "gap", "lineWidth", "gain"],
            Self::Waveform { .. } => &["lineWidth", "gain"],
            Self::Particles { .. } => &["count", "particleSize", "softness", "pulse"],
            Self::Solid { .. } | Self::Bars | Self::LiveInput { .. } | Self::Graph { .. } => &[],
        }
    }

    fn number_mut(&mut self, name: &str) -> Option<&mut f32> {
        match (self, name) {
            (Self::Strobe { rate, .. } | Self::Noise { rate, .. }, "rate") => Some(rate),
            (Self::Strobe { width, .. }, "width") => Some(width),
            (Self::Gradient { angle, .. }, "angle") => Some(angle),
            (
                Self::Text { size, .. }
                | Self::AnimatedText { size, .. }
                | Self::QrCode { size, .. }
                | Self::Countdown { size, .. }
                | Self::Clock { size, .. },
                "size",
            ) => Some(size),
            (
                Self::Text { opacity, .. }
                | Self::AnimatedText { opacity, .. }
                | Self::QrCode { opacity, .. }
                | Self::Countdown { opacity, .. }
                | Self::Clock { opacity, .. },
                "opacity",
            ) => Some(opacity),
            (
                Self::Text { position_x, .. }
                | Self::AnimatedText { position_x, .. }
                | Self::QrCode { position_x, .. }
                | Self::Countdown { position_x, .. }
                | Self::Clock { position_x, .. },
                "positionX",
            ) => Some(position_x),
            (
                Self::Text { position_y, .. }
                | Self::AnimatedText { position_y, .. }
                | Self::QrCode { position_y, .. }
                | Self::Countdown { position_y, .. }
                | Self::Clock { position_y, .. },
                "positionY",
            ) => Some(position_y),
            (
                Self::Text { rotation, .. }
                | Self::AnimatedText { rotation, .. }
                | Self::Countdown { rotation, .. }
                | Self::Clock { rotation, .. },
                "rotation",
            ) => Some(rotation),
            (
                Self::Text { tracking, .. }
                | Self::AnimatedText { tracking, .. }
                | Self::Countdown { tracking, .. }
                | Self::Clock { tracking, .. },
                "tracking",
            ) => Some(tracking),
            (Self::Text { leading, .. } | Self::AnimatedText { leading, .. }, "leading") => {
                Some(leading)
            }
            (
                Self::Outline { line_width, .. }
                | Self::Spectrum { line_width, .. }
                | Self::Waveform { line_width, .. },
                "lineWidth",
            ) => Some(line_width),
            (Self::Outline { radius, .. }, "radius") => Some(radius),
            (Self::Outline { fill, .. }, "fill") => Some(fill),
            (Self::Outline { length, .. }, "length") => Some(length),
            (Self::Outline { offset, .. }, "offset") => Some(offset),
            (Self::Outline { cycle, .. } | Self::AnimatedText { cycle, .. }, "cycle") => {
                Some(cycle)
            }
            (Self::Chaser { beats, .. }, "beats") => Some(beats),
            (Self::Chaser { flash, .. }, "flash") => Some(flash),
            (Self::Chaser { fade, .. }, "fade") => Some(fade),
            (Self::Chaser { echoes, .. }, "echoes") => Some(echoes),
            (Self::Spectrum { bars, .. }, "bars") => Some(bars),
            (Self::Spectrum { gap, .. }, "gap") => Some(gap),
            (Self::Spectrum { gain, .. } | Self::Waveform { gain, .. }, "gain") => Some(gain),
            (Self::AnimatedText { transition, .. }, "transition") => Some(transition),
            (Self::AnimatedText { stagger, .. }, "stagger") => Some(stagger),
            (Self::AnimatedText { amount, .. }, "amount") => Some(amount),
            (Self::AnimatedText { rain, .. }, _) => rain.number_mut(name),
            (Self::QrCode { margin, .. }, "margin") => Some(margin),
            (Self::Particles { count, .. }, "count") => Some(count),
            (Self::Particles { particle_size, .. }, "particleSize") => Some(particle_size),
            (Self::Particles { softness, .. }, "softness") => Some(softness),
            (Self::Particles { pulse, .. }, "pulse") => Some(pulse),
            (Self::Particles { speed, .. }, "speed") => Some(speed),
            (Self::Particles { push, .. }, "push") => Some(push),
            _ => None,
        }
    }

    /// The graph control `name` of this generator in `graphs`, if it is a graph that exposes it.
    pub fn graph_control<'a>(
        &self,
        graphs: &'a crate::graph::Library,
        name: &str,
    ) -> Option<&'a crate::graph::ExposedInput> {
        match self {
            Self::Graph { patch, .. } => graphs.control(patch, name),
            _ => None,
        }
    }

    /// This graph showing `asset` in its Media node `node`; any other generator as it is.
    pub fn showing(mut self, node: &str, asset: &str) -> Self {
        if let Self::Graph { media, .. } = &mut self {
            media.insert(node.to_owned(), asset.to_owned());
        }
        self
    }

    /// Sets the number `name` to a modulated `value`, rounded to its step and kept in its range;
    /// nothing when this generator has no such number.
    pub fn set_modulated(&mut self, name: &str, value: f32) {
        // A graph's control is kept into its range when it is drawn, which knows the graph.
        if let Self::Graph { values, .. } = self {
            values.insert(name.to_owned(), value);
            return;
        }
        let Some(&(_, lo, hi, step)) = NUMBERS.iter().find(|n| n.0 == name) else {
            return;
        };
        if let Some(number) = self.number_mut(name) {
            *number = ((value / step).round() * step).clamp(lo, hi);
        }
    }

    /// Its colours, to check.
    fn colours(&self) -> Vec<&str> {
        match self {
            Self::Solid { colour }
            | Self::Strobe { colour, .. }
            | Self::Noise { colour, .. }
            | Self::Text { colour, .. }
            | Self::AnimatedText { colour, .. }
            | Self::Countdown { colour, .. }
            | Self::Clock { colour, .. }
            | Self::Outline { colour, .. }
            | Self::Chaser { colour, .. }
            | Self::Waveform { colour, .. } => vec![colour],
            Self::QrCode {
                colour, background, ..
            } => vec![colour, background],
            Self::Gradient { from, to, .. }
            | Self::Spectrum { from, to, .. }
            | Self::Particles { from, to, .. } => vec![from, to],
            Self::Bars | Self::LiveInput { .. } | Self::Graph { .. } => Vec::new(),
        }
    }

    /// Itself with each number brought into its range, as a fader stands; a number that is not one
    /// stays, for [`Generator::validate`] to refuse.
    pub(crate) fn tidy(mut self) -> Self {
        let into = |v: &mut f32, min: f32, max: f32| *v = v.clamp(min, max);
        // The smallest rate and width that still flash.
        const LEAST: f32 = 0.01;
        if let Self::Countdown { time, .. } = &mut self
            && let Some((seconds, parts)) = countdown_seconds(time)
        {
            *time = clock(seconds.into(), parts);
        }
        if let Self::AnimatedText { text, .. } | Self::QrCode { text, .. } = &mut self {
            *text = tidy_text(text);
        }
        match &mut self {
            Self::Strobe { rate, width, .. } => {
                into(rate, LEAST, MAX_RATE);
                into(width, LEAST, 1.0);
            }
            Self::Noise { rate, .. } => into(rate, LEAST, MAX_RATE),
            Self::Gradient { angle, .. } => into(angle, -360.0, 360.0),
            Self::Text {
                text,
                size,
                opacity,
                position_x,
                position_y,
                rotation,
                tracking,
                leading,
                advance,
                ..
            } => {
                *text = tidy_text(text);
                into(size, TEXT_SIZE.0, TEXT_SIZE.1);
                into(opacity, 0.0, 1.0);
                into(position_x, TEXT_POSITION.0, TEXT_POSITION.1);
                into(position_y, TEXT_POSITION.0, TEXT_POSITION.1);
                into(rotation, -360.0, 360.0);
                into(tracking, TEXT_SPACE.0, TEXT_SPACE.1);
                into(leading, TEXT_SPACE.0, TEXT_SPACE.1);
                // The nearest step that exists.
                if let Some(&nearest) = ADVANCES.iter().min_by_key(|a| a.abs_diff(*advance)) {
                    *advance = nearest;
                }
            }
            Self::Outline {
                line_width,
                radius,
                fill,
                length,
                offset,
                cycle,
                ..
            } => {
                into(cycle, OUTLINE_CYCLE.0, OUTLINE_CYCLE.1);
                into(line_width, OUTLINE_WIDTH.0, OUTLINE_WIDTH.1);
                into(radius, 0.0, OUTLINE_RADIUS);
                into(fill, 0.0, 1.0);
                into(length, 0.0, 1.0);
                into(offset, 0.0, 1.0);
            }
            Self::Chaser {
                beats,
                flash,
                fade,
                echoes,
                ..
            } => {
                into(beats, CHASER_BEATS.0, CHASER_BEATS.1);
                into(flash, LEAST, 1.0);
                into(fade, 0.0, 1.0);
                *echoes = echoes.round().clamp(0.0, CHASER_ECHOES);
            }
            Self::Countdown { .. }
            | Self::Clock { .. }
            | Self::AnimatedText { .. }
            | Self::QrCode { .. }
            | Self::Spectrum { .. }
            | Self::Waveform { .. }
            | Self::Particles { .. } => {
                for &name in self.ranged_numbers() {
                    if let Some((lo, hi)) = number_range(name)
                        && let Some(number) = self.number_mut(name)
                    {
                        *number = number.clamp(lo, hi);
                        if is_whole(name) {
                            *number = number.round();
                        }
                    }
                }
            }
            Self::Solid { .. } | Self::Bars | Self::LiveInput { .. } | Self::Graph { .. } => {}
        }
        self
    }

    /// Every number of a generator whose ranges are those of [`NUMBERS`], those no modulation can move too.
    fn ranged_numbers(&self) -> &'static [&'static str] {
        match self {
            Self::Particles { .. } => &[
                "count",
                "particleSize",
                "softness",
                "pulse",
                "speed",
                "push",
            ],
            Self::AnimatedText { .. } => &[
                "transition",
                "stagger",
                "cycle",
                "amount",
                "size",
                "opacity",
                "positionX",
                "positionY",
                "rotation",
                "tracking",
                "leading",
                "density",
                "depth",
                "tilt",
                "sway",
                "turnsX",
                "turnsY",
                "turnsZ",
                "rockX",
                "rockY",
                "thickness",
                "light",
            ],
            Self::QrCode { .. } => &["size", "margin", "opacity", "positionX", "positionY"],
            _ => self.numbers(),
        }
    }

    /// Checks its parameters: known colours, a rate above 0 up to [`MAX_RATE`], a flash width
    /// above 0 up to 1, an angle of -360 to 360 and a text block's text and numbers.
    pub(crate) fn validate(&self) -> Result<()> {
        if let Self::Graph {
            patch,
            values,
            media,
        } = self
            && (!crate::graph::valid_text(patch)
                || values.len() > crate::graph::MAX_EXPOSED_INPUTS
                || media.len() > crate::graph::MAX_NODES
                || media
                    .iter()
                    .flat_map(|(node, asset)| [node, asset])
                    .any(|id| !crate::graph::valid_text(id))
                || values
                    .iter()
                    .any(|(key, value)| !crate::graph::valid_text(key) || !value.is_finite()))
        {
            return Err(crate::graph::invalid("invalid generator graph"));
        }
        if let Some(bad) = self
            .colours()
            .into_iter()
            .find(|c| !crate::vj::is_colour(c))
        {
            return Err(ProjectError::Invalid(format!(
                "a generator colour must look like #rrggbb: {bad}"
            )));
        }
        if let Self::LiveInput { device, .. } = self
            && (device.chars().count() > MAX_DEVICE || device.chars().any(char::is_control))
        {
            return Err(ProjectError::Invalid(
                "a live input's device name is too long or holds control characters".into(),
            ));
        }
        if let Self::Text {
            text, font, style, ..
        } = self
        {
            if text.chars().count() > MAX_TEXT {
                return Err(ProjectError::Invalid(format!(
                    "a text block holds at most {MAX_TEXT} characters"
                )));
            }
            if text.chars().any(|c| c.is_control() && c != '\n')
                || bad_name(font)
                || bad_name(style)
            {
                return Err(ProjectError::Invalid(
                    "a text block's text and font cannot hold control characters".into(),
                ));
            }
        }
        if let Self::AnimatedText {
            text, font, style, ..
        } = self
            && (text.chars().count() > MAX_ANIMATED_TEXT
                || text.chars().any(|c| c.is_control() && c != '\n')
                || bad_name(font)
                || bad_name(style))
        {
            return Err(ProjectError::Invalid(format!(
                "an animated text holds at most {MAX_ANIMATED_TEXT} characters, and its text and font no control characters"
            )));
        }
        if let Self::QrCode { text, .. } = self
            && (text.len() > MAX_QR || text.chars().any(|c| c.is_control() && c != '\n'))
        {
            return Err(ProjectError::Invalid(format!(
                "a QR code holds at most {MAX_QR} bytes of text, without control characters"
            )));
        }
        if let Self::Clock { font, style, .. } = self
            && (bad_name(font) || bad_name(style))
        {
            return Err(ProjectError::Invalid(
                "a clock's font cannot hold control characters".into(),
            ));
        }
        if let Self::Countdown {
            time, font, style, ..
        } = self
            && (countdown_seconds(time).is_none() || bad_name(font) || bad_name(style))
        {
            return Err(ProjectError::Invalid(
                "a countdown needs a time such as 120, 2:00 or 2:00:00, up to 99:59:59, and a font without control characters".into(),
            ));
        }
        let fine = match *self {
            Self::Strobe { rate, width, .. } => {
                rate > 0.0 && rate <= MAX_RATE && width > 0.0 && width <= 1.0
            }
            Self::Noise { rate, .. } => rate > 0.0 && rate <= MAX_RATE,
            Self::Gradient { angle, .. } => (-360.0..=360.0).contains(&angle),
            Self::Text {
                size,
                opacity,
                position_x,
                position_y,
                rotation,
                tracking,
                leading,
                advance,
                ..
            } => {
                TEXT_SIZE.0 <= size
                    && size <= TEXT_SIZE.1
                    && (0.0..=1.0).contains(&opacity)
                    && [position_x, position_y]
                        .iter()
                        .all(|p| (TEXT_POSITION.0..=TEXT_POSITION.1).contains(p))
                    && (-360.0..=360.0).contains(&rotation)
                    && [tracking, leading]
                        .iter()
                        .all(|s| (TEXT_SPACE.0..=TEXT_SPACE.1).contains(s))
                    && ADVANCES.contains(&advance)
            }
            Self::Outline {
                line_width,
                radius,
                fill,
                length,
                offset,
                cycle,
                ..
            } => {
                (OUTLINE_CYCLE.0..=OUTLINE_CYCLE.1).contains(&cycle)
                    && (OUTLINE_WIDTH.0..=OUTLINE_WIDTH.1).contains(&line_width)
                    && (0.0..=OUTLINE_RADIUS).contains(&radius)
                    && [fill, length, offset]
                        .iter()
                        .all(|n| (0.0..=1.0).contains(n))
            }
            Self::Chaser {
                beats,
                flash,
                fade,
                echoes,
                ..
            } => {
                (CHASER_BEATS.0..=CHASER_BEATS.1).contains(&beats)
                    && (0.01..=1.0).contains(&flash)
                    && (0.0..=1.0).contains(&fade)
                    && echoes.fract() == 0.0
                    && (0.0..=CHASER_ECHOES).contains(&echoes)
            }
            Self::Countdown { .. }
            | Self::Clock { .. }
            | Self::AnimatedText { .. }
            | Self::QrCode { .. }
            | Self::Spectrum { .. }
            | Self::Waveform { .. }
            | Self::Particles { .. } => {
                let mut copy = self.clone();
                self.ranged_numbers().iter().all(|name| {
                    number_range(name).zip(copy.number_mut(name)).is_some_and(
                        |((lo, hi), number)| {
                            (lo..=hi).contains(number) && (!is_whole(name) || number.fract() == 0.0)
                        },
                    )
                })
            }
            Self::Solid { .. } | Self::Bars | Self::LiveInput { .. } | Self::Graph { .. } => true,
        };
        if fine {
            Ok(())
        } else {
            Err(ProjectError::Invalid(format!(
                "a generator needs a rate of 0 to {MAX_RATE}, a width of 0 to 1, an angle of -360 to 360, and a text block a size of {} to {}, an opacity of 0 to 1, a position of {} to {}, spacing of {} to {} and an advance of 0, 1, 2, 4, 8 or 16 beats, and an outline a line width of 1 to 200, a radius of 0 to 500, a fill, length and offset of 0 to 1, a cycle of 0.25 to 64 beats, and a chaser beats of 0.0625 to 16, a flash of 0.01 to 1, a fade of 0 to 1 and 0 to 8 echoes, and a spectrum 4 to 128 whole bars, a gap of 0 to 0.9 and a gain of 0.1 to 4, as a waveform, and 1 to 1000 particles, a size of 0.002 to 0.1, a softness of 0 to 1 and a speed, push and pulse of 0 to 2, and an animated text a transition of 0.05 to 10 s, a stagger of 0 to 1, an amount of 0 to 2 and a rain with a tilt of 0 to 180, up to {TEXT_TURNS} whole turns and the rest of 0 to 1, and a QR code a margin of 0 to 10 whole squares",
                TEXT_SIZE.0,
                TEXT_SIZE.1,
                TEXT_POSITION.0,
                TEXT_POSITION.1,
                TEXT_SPACE.0,
                TEXT_SPACE.1
            )))
        }
    }
}

/// `text` with its lines ended in `\n`, a space for each tab and no other control character.
pub(crate) fn tidy_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\r' => Some('\n'),
            '\t' => Some(' '),
            c if c.is_control() && c != '\n' => None,
            c => Some(c),
        })
        .collect()
}

/// Whether `name` cannot be that of a font or of its style.
pub(crate) fn bad_name(name: &str) -> bool {
    name.chars().count() > MAX_NAME || name.chars().any(char::is_control)
}

impl Generator {
    /// How many seconds a countdown counts, which is how long its clip lasts; `None` for another generator.
    pub fn countdown(&self) -> Option<u32> {
        match self {
            Self::Countdown { time, .. } => countdown_seconds(time).map(|(seconds, _)| seconds),
            _ => None,
        }
    }

    /// What a countdown shows `elapsed` after its start: the seconds left, the last one until it is over, and
    /// zero from then on, with the parts its time has all the way; `None` for another generator.
    pub fn time_left(&self, elapsed: Duration) -> Option<String> {
        let Self::Countdown { time, .. } = self else {
            return None;
        };
        let (seconds, parts) = countdown_seconds(time)?;
        let total = Duration::from_secs(seconds.into());
        let left = total.saturating_sub(elapsed);
        Some(clock(
            left.as_secs() + u64::from(left.subsec_nanos() > 0),
            parts,
        ))
    }
}

impl Generator {
    /// What a countdown or a clock shows `elapsed` after its launch; `None` for another generator.
    pub fn shown_time(&self, elapsed: Duration, clocks: &Clocks) -> Option<String> {
        let Self::Clock {
            shows,
            hours12,
            seconds,
            ..
        } = self
        else {
            return self.time_left(elapsed);
        };
        Some(match shows {
            ClockTime::Day => time_of_day(clocks.day, *hours12, *seconds),
            ClockTime::Elapsed => {
                let gone = elapsed.as_secs();
                clock(gone, if gone < 3600 { 2 } else { 3 })
            }
            ClockTime::Timecode => clocks.timecode.map_or_else(
                || "--:--:--:--".into(),
                |(frame, rate)| Timecode::from_frames(frame, rate).display(rate),
            ),
        })
    }
}

/// The time of day `since` midnight, as `21:05:09` or `9:05:09 PM`.
fn time_of_day(since: Duration, hours12: bool, seconds: bool) -> String {
    let all = since.as_secs();
    let (h, m, s) = (all / 3600 % 24, all / 60 % 60, all % 60);
    let mut text = if hours12 {
        format!("{}:{m:02}", (h + 11) % 12 + 1)
    } else {
        format!("{h:02}:{m:02}")
    };
    if seconds {
        text += &format!(":{s:02}");
    }
    if hours12 {
        text += if h < 12 { " AM" } else { " PM" };
    }
    text
}

impl Generator {
    /// What a text block draws `beats` into the grid's clock: all its text, or the one line its
    /// `line` and `advance` pick; `None` for another generator and when there is nothing to show.
    pub fn shown_text(&self, beats: f64) -> Option<String> {
        let Self::Text { text, lines, .. } = self else {
            return None;
        };
        if text.trim().is_empty() {
            return None;
        }
        match lines {
            TextLines::All => Some(text.clone()),
            TextLines::One => text
                .split('\n')
                .nth(self.shown_line(beats)?)
                .map(str::to_owned),
        }
    }
}

impl Generator {
    /// The line of its text a text block shows `beats` into the grid's clock, as an index into
    /// the lines split by `\n`; `None` unless it shows one line at a time and has one to show.
    pub fn shown_line(&self, beats: f64) -> Option<usize> {
        let Self::Text {
            text,
            lines: TextLines::One,
            line,
            advance,
            ..
        } = self
        else {
            return None;
        };
        let steps = if *advance == 0 || beats.is_nan() || beats <= 0.0 {
            0
        } else {
            (beats / f64::from(*advance)).floor() as u64
        };
        shown_line(text, *line, steps)
    }
}

/// The indices of the lines of `text` that are not empty.
fn filled(text: &str) -> Vec<usize> {
    text.split('\n')
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(i, _)| i)
        .collect()
}

/// Where `line` stands among the filled ones: itself, or the next one after it, wrapping.
fn place(filled: &[usize], line: u32) -> usize {
    filled.iter().position(|&i| i >= line as usize).unwrap_or(0)
}

/// The line of `text` shown `steps` lines after `line`, skipping the empty ones and wrapping round;
/// `None` when every line is empty.
pub fn shown_line(text: &str, line: u32, steps: u64) -> Option<usize> {
    let filled = filled(text);
    let len = filled.len() as u64;
    (len > 0).then(|| filled[((place(&filled, line) as u64 + steps % len) % len) as usize])
}

/// `line` moved `by` lines (backwards when negative), skipping the empty ones and wrapping round;
/// `line` itself when every line is empty.
pub fn step_line(text: &str, line: u32, by: i32) -> u32 {
    let filled = filled(text);
    let Some(len) = i64::try_from(filled.len()).ok().filter(|&n| n > 0) else {
        return line;
    };
    let to = (place(&filled, line) as i64 + i64::from(by)).rem_euclid(len);
    filled[to as usize] as u32
}

/// The red, green and blue of `#rrggbb`.
pub fn rgb(colour: &str) -> Option<[u8; 3]> {
    let digits = colour.strip_prefix('#')?;
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_input_is_stored_by_device_name() {
        let live: Generator = serde_json::from_str(r#"{"kind":"liveInput"}"#).unwrap();
        assert_eq!(
            live,
            Generator::LiveInput {
                device: String::new(),
                size: LiveSize::Auto,
                rate: LiveRate::Auto,
                low_bandwidth: false,
                sound: true,
                people_only: false,
                background: Background::Clear,
            }
        );
        let asked: Generator = serde_json::from_str(
            r#"{"kind":"liveInput","device":"x","size":"1920x1080","rate":"59.94"}"#,
        )
        .unwrap();
        assert_eq!(
            asked,
            Generator::LiveInput {
                device: "x".into(),
                size: LiveSize::P1080,
                rate: LiveRate::F59_94,
                low_bandwidth: false,
                sound: true,
                people_only: false,
                background: Background::Clear,
            }
        );
        assert_eq!(serde_json::to_value(&asked).unwrap()["rate"], "59.94");
        for bad in [r#""size":"640x480""#, r#""rate":"24""#] {
            let text = format!(r#"{{"kind":"liveInput",{bad}}}"#);
            assert!(serde_json::from_str::<Generator>(&text).is_err(), "{bad}");
        }
        let named: Generator =
            serde_json::from_str(r#"{"kind":"liveInput","device":"/dev/video0"}"#).unwrap();
        assert!(named.validate().is_ok());
        assert!(named.numbers().is_empty());
        assert_eq!(
            LiveSource::of("/dev/video0"),
            LiveSource::Device("/dev/video0")
        );
        assert_eq!(
            LiveSource::of("ndi:STAGE (Camera 1)"),
            LiveSource::Ndi("STAGE (Camera 1)")
        );
        assert_eq!(LiveSource::of("spout:Arena").label(), "Spout · Arena");
        assert_eq!(
            LiveSource::of("web:Ana's phone"),
            LiveSource::Web("Ana's phone")
        );
        let bad = Generator::LiveInput {
            device: "a\nb".into(),
            size: LiveSize::Auto,
            rate: LiveRate::Auto,
            low_bandwidth: false,
            sound: true,
            people_only: false,
            background: Background::Clear,
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn a_kind_alone_should_read_with_the_default_parameters() {
        let strobe: Generator = serde_json::from_str(r#"{"kind":"strobe"}"#).unwrap();
        assert_eq!(
            strobe,
            Generator::Strobe {
                colour: "#ffffff".into(),
                rate: 8.0,
                width: 0.5
            }
        );
        assert!(strobe.validate().is_ok());
        let bars: Generator = serde_json::from_str(r#"{"kind":"bars"}"#).unwrap();
        assert_eq!(bars, Generator::Bars);
    }

    #[test]
    fn validate_should_refuse_bad_colours_and_rates() {
        let colour = Generator::Solid {
            colour: "red".into(),
        };
        assert!(colour.validate().is_err());
        for rate in [0.0, MAX_RATE + 1.0, f32::NAN] {
            let noise = Generator::Noise {
                colour: "#ffffff".into(),
                rate,
            };
            assert!(noise.validate().is_err(), "{rate}");
        }
    }

    #[test]
    fn tidy_should_bring_numbers_into_range() {
        let fast = Generator::Strobe {
            colour: "#ffffff".into(),
            rate: 100.0,
            width: -1.0,
        };
        assert!(fast.clone().tidy().validate().is_ok());
        let nan = Generator::Gradient {
            from: "#000000".into(),
            to: "#ffffff".into(),
            angle: f32::NAN,
        };
        assert!(nan.tidy().validate().is_err());
    }

    fn text(text: &str) -> Generator {
        serde_json::from_value(serde_json::json!({ "kind": "text", "text": text })).unwrap()
    }

    #[test]
    fn a_text_block_should_read_with_its_defaults_and_round_trip() {
        let block: Generator = serde_json::from_str(r#"{"kind":"text"}"#).unwrap();
        assert_eq!(
            block,
            Generator::Text {
                text: "Text".into(),
                font: "Inter".into(),
                style: "Bold".into(),
                size: 0.12,
                colour: "#ffffff".into(),
                opacity: 1.0,
                align: TextAlign::Center,
                position_x: 0.5,
                position_y: 0.5,
                rotation: 0.0,
                tracking: 0.0,
                leading: 0.0,
                lines: TextLines::All,
                line: 0,
                advance: 0,
            }
        );
        assert!(block.validate().is_ok());
        let json = serde_json::to_value(&block).unwrap();
        assert_eq!(json["positionX"], 0.5);
        assert_eq!(json["align"], "center");
        assert_eq!(serde_json::from_value::<Generator>(json).unwrap(), block);
    }

    #[test]
    fn validate_should_refuse_a_long_text_and_numbers_out_of_range() {
        assert!(text(&"a".repeat(MAX_TEXT)).validate().is_ok());
        assert!(text(&"a".repeat(MAX_TEXT + 1)).validate().is_err());
        assert!(text("a\u{7}b").validate().is_err());
        let bad = |field: &str, value: serde_json::Value| {
            let mut json = serde_json::json!({ "kind": "text" });
            json[field] = value;
            serde_json::from_value::<Generator>(json)
                .unwrap()
                .validate()
        };
        assert!(bad("size", 0.0.into()).is_err());
        assert!(bad("opacity", 1.5.into()).is_err());
        assert!(bad("advance", 3.into()).is_err());
        assert!(bad("positionX", 9.0.into()).is_err());
        assert!(bad("font", "x".repeat(200).into()).is_err());
        assert!(bad("size", 0.5.into()).is_ok());
    }

    #[test]
    fn tidy_should_clean_a_text_and_bring_its_numbers_in() {
        let Generator::Text {
            text,
            size,
            advance,
            ..
        } = serde_json::from_value::<Generator>(serde_json::json!({
            "kind": "text", "text": "a\r\nb\tc\u{7}", "size": 9.0, "advance": 5
        }))
        .unwrap()
        .tidy()
        else {
            unreachable!()
        };
        assert_eq!((text.as_str(), size, advance), ("a\nb c", 2.0, 4));
    }

    #[test]
    fn lines_should_step_by_hand_skipping_empty_ones_and_wrapping() {
        let text = "one\n\ntwo\n  \nthree";
        assert_eq!(step_line(text, 0, 1), 2);
        assert_eq!(step_line(text, 2, 1), 4);
        assert_eq!(step_line(text, 4, 1), 0, "wraps");
        assert_eq!(step_line(text, 0, -1), 4, "wraps back");
        assert_eq!(
            step_line(text, 1, 1),
            4,
            "from an empty line, the next one is two's successor"
        );
        assert_eq!(step_line("\n\n", 1, 1), 1, "nothing to step to");
    }

    #[test]
    fn a_single_line_should_follow_the_beats_by_its_advance() {
        let block = |advance: u32, line: u32| {
            serde_json::from_value::<Generator>(serde_json::json!({
                "kind": "text", "text": "a\n\nb\nc", "lines": "one", "line": line, "advance": advance
            }))
            .unwrap()
        };
        let shown = |g: &Generator, beats: f64| g.shown_text(beats).unwrap();
        let manual = block(0, 2);
        assert_eq!(
            (shown(&manual, 0.0), shown(&manual, 99.0)),
            ("b".into(), "b".into())
        );
        let every_two = block(2, 0);
        let seen: Vec<String> = [0.0, 1.9, 2.0, 4.0, 6.0, 8.0]
            .map(|b| shown(&every_two, b))
            .into();
        assert_eq!(
            seen,
            ["a", "a", "b", "c", "a", "b"],
            "steps, skipping the empty line, wrapping"
        );
        assert_eq!(shown(&block(1, 3), 1.0), "a", "from the last line it wraps");
        assert_eq!(shown(&block(1, 0), -4.0), "a", "no beats before the start");
        assert_eq!(text("   ").shown_text(0.0), None);
        assert_eq!(
            text("x\ny").shown_text(0.0).as_deref(),
            Some("x\ny"),
            "all lines"
        );
    }

    #[test]
    fn shown_line_should_say_which_line_is_on_screen_only_for_one_line_at_a_time() {
        let block = |lines: &str| {
            serde_json::from_value::<Generator>(serde_json::json!({
                "kind": "text", "text": "a\n\nc", "lines": lines, "advance": 1
            }))
            .unwrap()
        };
        let one = block("one");
        assert_eq!(
            [0.0, 1.0, 2.0, 3.0].map(|b| one.shown_line(b)),
            [Some(0), Some(2), Some(0), Some(2)],
            "skips the empty line, wraps"
        );
        assert_eq!(block("all").shown_line(1.0), None);
        assert_eq!(Generator::Bars.shown_line(1.0), None);
    }

    #[test]
    fn modulated_numbers_should_be_rounded_to_their_step_and_kept_in_range() {
        let mut block = text("x");
        block.set_modulated("size", 0.123_456);
        block.set_modulated("rotation", 9999.0);
        block.set_modulated("rate", 3.0);
        let Generator::Text { size, rotation, .. } = block else {
            panic!("text");
        };
        assert!((size - 0.123).abs() < 1e-6, "{size}");
        assert_eq!(rotation, 360.0);
        // A text block has no rate, and every number has a range.
        assert!(!text("x").numbers().contains(&"rate"));
        for name in text("x").numbers() {
            assert!(number_range(name).is_some());
        }
    }

    #[test]
    fn an_animated_text_should_be_tidied_and_checked() {
        let made = |json: serde_json::Value| {
            let mut all = serde_json::json!({ "kind": "animatedText" });
            all.as_object_mut()
                .unwrap()
                .extend(json.as_object().unwrap().clone());
            serde_json::from_value::<Generator>(all).unwrap()
        };
        let plain = made(serde_json::json!({}));
        assert!(plain.validate().is_ok());
        let json = serde_json::to_value(&plain).unwrap();
        assert_eq!(
            (&json["enter"], &json["exit"]),
            (&"up".into(), &"fade".into())
        );
        let tidied =
            made(serde_json::json!({ "text": "a\r\nb\tc", "stagger": 3.0, "amount": -1.0 })).tidy();
        assert!(tidied.validate().is_ok());
        assert!(matches!(
            &tidied,
            Generator::AnimatedText { text, stagger: 1.0, amount: 0.0, .. } if text == "a\nb c"
        ));
        assert!(
            made(serde_json::json!({ "transition": 0.0 }))
                .validate()
                .is_err()
        );
        let long = "x".repeat(MAX_ANIMATED_TEXT + 1);
        assert!(
            made(serde_json::json!({ "text": long }))
                .validate()
                .is_err()
        );
        // One that rains has the settings of the rain beside its own.
        let rain = made(serde_json::json!({
            "motion": "rain", "density": 3.0, "turnsX": 2.4, "tilt": 45.0
        }))
        .tidy();
        assert!(rain.rains() && rain.validate().is_ok() && !plain.rains());
        let json = serde_json::to_value(&rain).unwrap();
        assert_eq!(
            ["density", "turnsX", "tilt", "light"].map(|name| json[name].as_f64().unwrap() as f32),
            [1.0, 2.0, 45.0, 0.6]
        );
        assert_eq!(serde_json::from_value::<Generator>(json).unwrap(), rain);
        assert!(
            made(serde_json::json!({ "turnsX": 2.4 }))
                .validate()
                .is_err()
        );
        // Where a part is comes from these, so moving them would make it jump.
        for name in ["transition", "stagger", "cycle"] {
            assert!(!plain.numbers().contains(&name));
        }
    }

    #[test]
    fn a_qr_code_should_hold_a_text_that_fits_and_a_whole_margin() {
        let code = |text: &str, margin: f32| {
            serde_json::from_value::<Generator>(
                serde_json::json!({ "kind": "qrCode", "text": text, "margin": margin }),
            )
            .unwrap()
        };
        assert!(code("https://xhape.app", 4.0).validate().is_ok());
        assert!(code(&"ñ".repeat(MAX_QR / 2), 0.0).validate().is_ok());
        assert!(code(&"ñ".repeat(MAX_QR / 2 + 1), 0.0).validate().is_err());
        assert!(code("x", 2.5).validate().is_err());
        assert!(code("x", 2.5).tidy().validate().is_ok());
    }

    #[test]
    fn an_outline_should_read_with_its_defaults_round_trip_and_be_checked() {
        let outline: Generator = serde_json::from_str(r#"{"kind":"outline"}"#).unwrap();
        assert_eq!(
            outline,
            Generator::Outline {
                colour: "#ffffff".into(),
                line_width: 4.0,
                radius: 0.0,
                fill: 0.0,
                length: 1.0,
                offset: 0.0,
                position: OutlinePosition::Inside,
                motion: OutlineMotion::Static,
                mirror: false,
                cycle: 4.0,
                scope: OutlineScope::Together,
                slices: Vec::new(),
            }
        );
        assert!(outline.validate().is_ok());
        let json = serde_json::to_value(&outline).unwrap();
        assert_eq!(json["lineWidth"], 4.0);
        assert_eq!(json["position"], "inside");
        assert_eq!(serde_json::from_value::<Generator>(json).unwrap(), outline);
        let bad = |field: &str, value: serde_json::Value| {
            let mut json = serde_json::json!({ "kind": "outline" });
            json[field] = value;
            serde_json::from_value::<Generator>(json)
                .unwrap()
                .validate()
        };
        assert!(bad("lineWidth", 0.5.into()).is_err());
        assert!(bad("lineWidth", 201.0.into()).is_err());
        assert!(bad("radius", 501.0.into()).is_err());
        assert!(bad("fill", 1.5.into()).is_err());
        assert!(bad("length", (-0.1).into()).is_err());
        assert!(bad("offset", 2.0.into()).is_err());
        assert!(bad("colour", "red".into()).is_err());
        assert!(bad("lineWidth", 200.0.into()).is_ok());
        let mut moved = outline.clone();
        moved.set_modulated("offset", 1.7);
        moved.set_modulated("lineWidth", 0.0);
        let Generator::Outline {
            offset, line_width, ..
        } = moved
        else {
            unreachable!()
        };
        assert_eq!((offset, line_width), (1.0, 1.0));
        for name in outline.numbers() {
            assert!(number_range(name).is_some(), "{name}");
        }
    }

    #[test]
    fn a_chaser_should_read_with_its_defaults_round_trip_and_be_checked() {
        let chaser: Generator = serde_json::from_str(r#"{"kind":"chaser"}"#).unwrap();
        assert_eq!(
            chaser,
            Generator::Chaser {
                colour: "#ffffff".into(),
                beats: 1.0,
                flash: 0.5,
                fade: 0.0,
                echoes: 0.0,
                pattern: ChaserPattern::Forward,
                order: ChaserOrder::List,
                slices: Vec::new(),
            }
        );
        assert!(chaser.validate().is_ok());
        let json = serde_json::to_value(&chaser).unwrap();
        assert_eq!(json["pattern"], "forward");
        assert_eq!(serde_json::from_value::<Generator>(json).unwrap(), chaser);
        let pong: Generator =
            serde_json::from_str(r#"{"kind":"chaser","pattern":"pingPong","order":"leftToRight"}"#)
                .unwrap();
        assert!(matches!(
            pong,
            Generator::Chaser {
                pattern: ChaserPattern::PingPong,
                order: ChaserOrder::LeftToRight,
                ..
            }
        ));
        let bad = |field: &str, value: serde_json::Value| {
            let mut json = serde_json::json!({ "kind": "chaser" });
            json[field] = value;
            serde_json::from_value::<Generator>(json)
                .unwrap()
                .validate()
        };
        assert!(bad("beats", 0.01.into()).is_err());
        assert!(bad("beats", 17.0.into()).is_err());
        assert!(bad("flash", 0.0.into()).is_err());
        assert!(bad("fade", 1.5.into()).is_err());
        assert!(bad("echoes", 9.0.into()).is_err());
        assert!(bad("echoes", 1.5.into()).is_err());
        assert!(bad("colour", "red".into()).is_err());
        assert!(bad("echoes", 8.0.into()).is_ok());
        let mut moved = chaser.clone();
        moved.set_modulated("echoes", 3.4);
        moved.set_modulated("beats", 99.0);
        let Generator::Chaser { echoes, beats, .. } = moved else {
            unreachable!()
        };
        assert_eq!((echoes, beats), (3.0, 16.0));
        for name in chaser.numbers() {
            assert!(number_range(name).is_some(), "{name}");
        }
    }

    #[test]
    fn rgb_should_read_a_hex_triplet() {
        assert_eq!(rgb("#ff8000"), Some([255, 128, 0]));
        assert_eq!(rgb("#ff80"), None);
        assert_eq!(rgb("ff8000"), None);
        assert_eq!(rgb("#ééé"), None);
    }

    #[test]
    fn the_generators_that_hear_should_read_with_defaults_and_be_checked() {
        for (kind, bad) in [
            ("spectrum", serde_json::json!({ "bars": 3 })),
            ("spectrum", serde_json::json!({ "bars": 20.5 })),
            ("spectrum", serde_json::json!({ "to": "red" })),
            ("waveform", serde_json::json!({ "gain": 5 })),
            ("particles", serde_json::json!({ "count": 1001 })),
            ("particles", serde_json::json!({ "speed": -1 })),
        ] {
            let mut json = serde_json::json!({ "kind": kind });
            let generator: Generator = serde_json::from_value(json.clone()).unwrap();
            assert!(generator.validate().is_ok() && generator.hears(), "{kind}");
            assert_eq!(generator.clone().tidy(), generator);
            let back = serde_json::to_value(&generator).unwrap();
            assert_eq!(
                serde_json::from_value::<Generator>(back).unwrap(),
                generator
            );
            json.as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            let generator: Generator = serde_json::from_value(json).unwrap();
            assert!(generator.validate().is_err(), "{kind} {bad}");
            if bad.get("to").is_none() {
                assert!(generator.tidy().validate().is_ok(), "{kind} {bad}");
            }
        }
    }

    #[test]
    fn the_speed_of_particles_should_not_be_modulatable() {
        let particles: Generator = serde_json::from_str(r#"{"kind":"particles"}"#).unwrap();
        assert!(!particles.numbers().contains(&"speed"));
        assert!(!particles.numbers().contains(&"push"));
        for name in particles.numbers() {
            assert!(particles.clone().number_mut(name).is_some(), "{name}");
        }
    }

    fn countdown(time: &str) -> Generator {
        serde_json::from_value(serde_json::json!({ "kind": "countdown", "time": time })).unwrap()
    }

    #[test]
    fn a_countdown_should_take_the_formats_of_a_time_and_refuse_the_rest() {
        for (typed, time, seconds) in [
            ("45", "45", 45),
            ("60", "1:00", 60),
            ("120", "2:00", 120),
            ("7200", "2:00:00", 7200),
            ("2:00", "2:00", 120),
            ("02:00", "2:00", 120),
            ("0:45", "0:45", 45),
            ("90:00", "1:30:00", 5400),
            (" 2:00:00 ", "2:00:00", 7200),
            ("00:05:00", "0:05:00", 300),
            ("99:59:59", "99:59:59", 359_999),
        ] {
            let tidy = countdown(typed).tidy();
            assert!(tidy.validate().is_ok(), "{typed:?}");
            assert_eq!(tidy, countdown(time), "{typed:?}");
            assert_eq!(tidy.countdown(), Some(seconds), "{typed:?}");
        }
        for typed in [
            "",
            "soon",
            "0",
            "0:00",
            "1:",
            ":30",
            "1:5",
            "1:60",
            "1:60:00",
            "1:00:75",
            "1:005",
            "-5",
            "1.5",
            "1:2:3:4",
            "100:00:00",
            "360000",
            "99999999999",
        ] {
            assert!(countdown(typed).tidy().validate().is_err(), "{typed:?}");
        }
    }

    #[test]
    fn a_countdown_should_show_the_parts_of_its_time_down_to_zero() {
        let shown = |time: &str, ms| {
            countdown(time)
                .time_left(Duration::from_millis(ms))
                .unwrap()
        };
        assert_eq!(
            [0, 999, 1000, 1001, 2000, 61_000, 120_000, 900_000].map(|ms| shown("120", ms)),
            [
                "2:00", "2:00", "1:59", "1:59", "1:58", "0:59", "0:00", "0:00"
            ]
        );
        assert_eq!(
            [0, 1000, 2000, 7_199_001, 7_200_000].map(|ms| shown("2:00:00", ms)),
            ["2:00:00", "1:59:59", "1:59:58", "0:00:01", "0:00:00"]
        );
        assert_eq!(
            [0, 36_000, 45_000].map(|ms| shown("45", ms)),
            ["45", "9", "0"]
        );
        assert_eq!(Generator::Bars.time_left(Duration::ZERO), None);
    }

    #[test]
    fn a_clock_should_show_the_time_it_is_asked_for() {
        let clock = |json: serde_json::Value| -> Generator {
            let mut all = serde_json::json!({ "kind": "clock" });
            all.as_object_mut()
                .unwrap()
                .extend(json.as_object().unwrap().clone());
            serde_json::from_value(all).unwrap()
        };
        let at = |h: u64, m: u64, s: u64| Clocks {
            day: Duration::from_secs(h * 3600 + m * 60 + s),
            timecode: Some((90_000, FrameRate::Fps25)),
        };
        let shown = |json, clocks| {
            clock(json)
                .shown_time(Duration::from_secs(65), &clocks)
                .unwrap()
        };
        let day = serde_json::json!({});
        assert_eq!(shown(day.clone(), at(21, 5, 9)), "21:05:09");
        assert_eq!(shown(day, at(0, 0, 0)), "00:00:00");
        let twelve = serde_json::json!({ "hours12": true });
        assert_eq!(shown(twelve.clone(), at(21, 5, 9)), "9:05:09 PM");
        assert_eq!(shown(twelve.clone(), at(0, 5, 9)), "12:05:09 AM");
        assert_eq!(shown(twelve, at(12, 0, 0)), "12:00:00 PM");
        let short = serde_json::json!({ "seconds": false });
        assert_eq!(shown(short, at(9, 5, 9)), "09:05");
        let timecode = serde_json::json!({ "shows": "timecode" });
        assert_eq!(shown(timecode.clone(), at(0, 0, 0)), "01:00:00:00");
        assert_eq!(shown(timecode, Clocks::default()), "--:--:--:--");
        let elapsed = clock(serde_json::json!({ "shows": "elapsed" }));
        let after = |s| elapsed.shown_time(Duration::from_secs(s), &Clocks::default());
        assert_eq!(
            [0, 65, 3599, 3600, 36_000].map(|s| after(s).unwrap()),
            ["0:00", "1:05", "59:59", "1:00:00", "10:00:00"]
        );
        assert!(elapsed.is_endless());
        assert!(elapsed.tidy().validate().is_ok());
    }
}
