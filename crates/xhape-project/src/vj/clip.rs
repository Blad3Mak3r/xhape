use super::*;

/// A video, or a generator, in a cell of the grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub id: String,
    /// On a deck layer, the id of the column the clip is in; the layer is the one that lists it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// On a global layer, the place of the clip from the left, the same in every deck.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<usize>,
    /// Id of an entry in `Project::videos`; empty (absent) for a generator.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub asset: String,
    /// The clip has no audio voice, without changing its source video or the layer's volume.
    #[serde(default, skip_serializing_if = "is_false")]
    pub audio_removed: bool,
    /// What makes the clip's picture when it is not a video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<Generator>,
    /// Absent is the video's name, or the generator's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What the clip does when it reaches its end; absent is [`Playback::Loop`].
    #[serde(default, skip_serializing_if = "Playback::is_loop")]
    pub playback: Playback,
    /// What a press on the clip does; absent is [`Trigger::Normal`].
    #[serde(default, skip_serializing_if = "Trigger::is_normal")]
    pub trigger: Trigger,
    /// Column launches leave the clip alone: they neither start it nor replace it while it plays.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ignore_column: bool,
    /// How long the clip takes to come in, in seconds, 0 to [`MAX_TRANSITION`]; absent is the
    /// layer's [`Layer::transition`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<f32>,
    /// The timecode (`HH:MM:SS:FF`) that launches the clip when the show's clock reaches it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timecode: Option<String>,
    /// The place in the video, 0 to 1 of its length, whose frame is the clip's picture on the grid;
    /// absent is the one made from its start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<f32>,
    /// How fast the clip plays when its [`tempo`](Self::tempo) is free: 1 is its own speed, from
    /// [`MIN_SPEED`] to [`MAX_SPEED`]. Absent is 1.
    #[serde(default = "full", skip_serializing_if = "is_full")]
    pub speed: f32,
    /// The clip's sound keeps its pitch whatever pace it plays at, instead of following it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_pitch: bool,
    /// How long a still image or a generator lasts, in seconds, from [`MIN_DURATION`] to
    /// [`MAX_DURATION`]: the length its transport (region, cues, loop, once, tempo) runs over, as
    /// a video's file does for a video, which ignores it. A countdown lasts the time it counts, as long as that is.
    /// Absent is [`DEFAULT_DURATION`].
    #[serde(
        default = "default_duration",
        skip_serializing_if = "is_default_duration"
    )]
    pub duration: f32,
    /// Which way the clip plays; absent is [`Direction::Forward`].
    #[serde(default, skip_serializing_if = "Direction::is_forward")]
    pub direction: Direction,
    /// Whether a pass lasts as long as the clip says or a number of beats; absent is
    /// [`Tempo::Free`].
    #[serde(default, skip_serializing_if = "Tempo::is_free")]
    pub tempo: Tempo,
    /// The part of the clip that plays and repeats, as fractions of its length; absent is all of it.
    #[serde(default, skip_serializing_if = "Region::is_whole")]
    pub region: Region,
    /// Places the clip jumps to, as fractions of its length; absent are all empty.
    #[serde(default, skip_serializing_if = "no_cues")]
    pub cues: [Option<f32>; CUES],
    /// How the video is sized into the composition; absent inherits the layer's [`Layer::fit`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<VideoFit>,
    #[serde(flatten)]
    pub transform: Transform,
    /// Fractions cut from the left, top, right and bottom of the source.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub crop: [f32; 4],
    /// The clip's effects, first applied first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    /// Blend from the stack input (0) to its processed output (1).
    #[serde(default = "full", skip_serializing_if = "is_full")]
    pub effects_wet: f32,
    /// What drives `scale`, `positionX` or `positionY` by itself (see [`crate::vj_modulation`]), by
    /// field.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub modulation: BTreeMap<String, Modulation>,
    /// The clip's dashboard, as the layer's; it goes wherever the clip is moved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dashboard: Vec<Knob>,
}

/// The timecode `text` stands for, if it is one at any rate.
pub(super) fn launch_timecode(text: &str) -> Option<Timecode> {
    let frame = Timecode::parse_frames(text, FrameRate::Fps30)?;
    Some(Timecode::from_frames(frame, FrameRate::Fps30))
}

impl Clip {
    /// The frame, at `rate`, whose timecode launches the clip. A frame number the rate does not
    /// have is the nearest one it has, as the clock coming in can run at another rate.
    pub fn launch_frame(&self, rate: FrameRate) -> Option<u64> {
        let mut timecode = launch_timecode(self.timecode.as_deref()?)?;
        timecode.frames = timecode.frames.min(rate.nominal_fps() - 1);
        timecode
            .to_frames(rate)
            .or_else(|_| {
                // Dropped: the first frame of the minute is number 2.
                timecode.frames = 2;
                timecode.to_frames(rate)
            })
            .ok()
    }
}

fn default_duration() -> f32 {
    DEFAULT_DURATION
}

fn is_default_duration(duration: &f32) -> bool {
    *duration == DEFAULT_DURATION
}

fn no_cues(cues: &[Option<f32>; CUES]) -> bool {
    cues.iter().all(Option::is_none)
}

/// Slowest and fastest a clip plays, times its own speed.
pub const MIN_SPEED: f32 = 0.05;

pub const MAX_SPEED: f32 = 8.0;

/// The length of a still image or a generator, in seconds: the shortest, the longest and the one a
/// new clip has.
pub const MIN_DURATION: f32 = 0.1;

pub const MAX_DURATION: f32 = 3600.0;

pub const DEFAULT_DURATION: f32 = 10.0;

/// The shortest region of a clip, as a fraction of its length.
pub const MIN_REGION: f32 = 0.001;

/// How many cues a clip has.
pub const CUES: usize = 8;

/// The lengths, in beats, that one pass of a clip can be made to last.
pub const TEMPO_BEATS: [u32; 8] = [1, 2, 4, 8, 16, 32, 64, 128];

/// Which way a clip plays through its region.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    #[default]
    Forward,
    Reverse,
    /// Holds the picture where it is, and is silent.
    Pause,
    /// Plays the region forward cut in [`SLICES`](crate::playhead::SLICES) equal slices, each once a
    /// pass, in an order that changes with every pass.
    Random,
}

impl Direction {
    fn is_forward(&self) -> bool {
        *self == Self::Forward
    }

    /// 1 forwards, -1 backwards, 0 paused.
    pub fn sign(self) -> f64 {
        match self {
            Self::Forward | Self::Random => 1.0,
            Self::Reverse => -1.0,
            Self::Pause => 0.0,
        }
    }
}

/// How long one pass through a clip's region lasts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Tempo {
    /// As long as the clip's speed makes it.
    #[default]
    Free,
    /// Exactly this many beats of the composition's tempo, one of [`TEMPO_BEATS`]; the speed does
    /// not count.
    Beats { beats: u32 },
    /// Follows the composition's tempo as the video's own beats do: it plays at its natural pace
    /// when the composition runs at `centi_bpm` (hundredths of a BPM, the source tempo of the
    /// video), and faster or slower in proportion to the composition's tempo. The speed still
    /// counts, as a multiplier. The source tempo is copied from the video when this is chosen and
    /// whenever the video's tempo is set (see `VjOp::SetVideoBpm`).
    Sync { centi_bpm: u32 },
}

impl Tempo {
    fn is_free(&self) -> bool {
        *self == Self::Free
    }

    /// Whether the clip's pace follows the composition's tempo.
    pub fn follows_tempo(&self) -> bool {
        !self.is_free()
    }

    /// The source tempo of a [`Tempo::Sync`] clip, in BPM.
    pub fn source_bpm(&self) -> Option<f64> {
        match self {
            Self::Sync { centi_bpm } => Some(f64::from(*centi_bpm) / 100.0),
            _ => None,
        }
    }
}

/// The part of a clip that plays, as fractions of its length: `start` below `end`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub start: f32,
    pub end: f32,
}

impl Default for Region {
    fn default() -> Self {
        Self {
            start: 0.0,
            end: 1.0,
        }
    }
}

impl Region {
    fn is_whole(&self) -> bool {
        *self == Self::default()
    }

    /// The region with both ends brought into 0 to 1 and at least [`MIN_REGION`] apart: the start
    /// is kept unless there is no room for the end after it, and the end gives way to it.
    pub fn tidy(start: f32, end: f32) -> Result<Self> {
        if !start.is_finite() || !end.is_finite() {
            return Err(ProjectError::Invalid("a region is made of numbers".into()));
        }
        let start = start.clamp(0.0, 1.0 - MIN_REGION);
        let end = end.clamp(start + MIN_REGION, 1.0);
        Ok(Self { start, end })
    }

    /// Its length, as a fraction of the clip's.
    pub fn span(&self) -> f32 {
        self.end - self.start
    }

    pub(super) fn valid(&self) -> bool {
        self.start.is_finite()
            && self.end.is_finite()
            && self.start >= 0.0
            && self.end <= 1.0
            && self.end - self.start >= MIN_REGION * 0.999
    }
}

/// Largest scale of a clip: 1000%.
pub const MAX_SCALE: f32 = 10.0;

/// Farthest a clip's centre moves from its place, in compositions.
pub const MAX_OFFSET: f32 = 2.0;

/// What a launched clip does when it reaches the end of its video.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Playback {
    /// Starts again from the beginning.
    #[default]
    Loop,
    /// Stops, and the layer shows nothing.
    Once,
    /// Plays backwards to the beginning, then forwards again.
    PingPong,
    /// Stays at the end: what a new countdown does.
    Hold,
}

impl Playback {
    fn is_loop(&self) -> bool {
        *self == Self::Loop
    }
}

impl Clip {
    /// Whether the clip is a countdown, whose transport is fixed: it lasts the time it counts, forwards at its own
    /// speed and whole, and can only be paused.
    pub fn is_countdown(&self) -> bool {
        matches!(self.generator, Some(Generator::Countdown { .. }))
    }

    /// The assets it shows in the Media nodes of its graph.
    pub fn graph_media(&self) -> impl Iterator<Item = &str> {
        let media = match &self.generator {
            Some(Generator::Graph { media, .. }) => Some(media),
            _ => None,
        };
        media.into_iter().flatten().map(|(_, asset)| asset.as_str())
    }

    /// Fits the transport to the generator the clip has now, `before` telling whether it was a countdown until now:
    /// a countdown lasts the time it counts, and a clip that becomes one, or stops being one, starts from the
    /// transport of a new clip.
    pub(super) fn follow_time(&mut self, before: bool) {
        if before != self.is_countdown() {
            self.speed = 1.0;
            self.duration = DEFAULT_DURATION;
            self.direction = Direction::Forward;
            self.tempo = Tempo::Free;
            self.region = Region::default();
            self.playback = if before {
                Playback::Loop
            } else {
                Playback::Hold
            };
        }
        if let Some(seconds) = self.generator.as_ref().and_then(Generator::countdown) {
            self.duration = seconds as f32;
        }
    }

    /// Whether the transport is one a countdown can have; always, for any other clip.
    pub(super) fn keeps_time(&self) -> bool {
        !self.is_countdown()
            || (self.speed == 1.0
                && self.tempo.is_free()
                && self.region.is_whole()
                && matches!(self.direction, Direction::Forward | Direction::Pause)
                && self.playback != Playback::PingPong
                && self.generator.as_ref().and_then(Generator::countdown)
                    == Some(self.duration as u32))
    }
}

/// Where a clip sits: a column of a deck, or a slot of a global layer.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Cell {
    Column(String),
    Slot(usize),
}

impl Clip {
    pub(super) fn cell(&self) -> Option<Cell> {
        match (&self.column, self.slot) {
            (Some(column), None) => Some(Cell::Column(column.clone())),
            (None, Some(slot)) => Some(Cell::Slot(slot)),
            _ => None,
        }
    }

    pub(super) fn put(&mut self, cell: Cell) {
        match cell {
            Cell::Column(column) => (self.column, self.slot) = (Some(column), None),
            Cell::Slot(slot) => (self.column, self.slot) = (None, Some(slot)),
        }
    }
}

pub(crate) fn new_clip(id: String, asset: String, generator: Option<Generator>) -> Clip {
    Clip {
        id,
        column: None,
        slot: None,
        asset,
        audio_removed: false,
        generator,
        name: None,
        playback: Playback::Loop,
        trigger: Trigger::Normal,
        ignore_column: false,
        transition: None,
        timecode: None,
        thumbnail: None,
        speed: 1.0,
        keep_pitch: false,
        duration: DEFAULT_DURATION,
        direction: Direction::Forward,
        tempo: Tempo::Free,
        region: Region::default(),
        cues: [None; CUES],
        fit: None,
        transform: Transform::default(),
        crop: [0.0; 4],
        effects: Vec::new(),
        effects_wet: 1.0,
        modulation: BTreeMap::new(),
        dashboard: Vec::new(),
    }
}
