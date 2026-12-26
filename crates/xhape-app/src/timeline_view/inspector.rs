//! The SELECTION panel of the editor (`src/components/Inspector.tsx`, `CueEventPanel.tsx`): what it lists for the
//! item or the track that is selected, what a typed or picked value means, and the edit it asks of the project.
//! The window draws the [`Row`]s and says which one the user used; nothing here knows the toolkit.

use xhape_core::{FrameRate, Timecode};
use xhape_project::routing::{self, AudioAssignment};
use xhape_project::{
    AudioClip, ClipCurve, CueOp, CurvePoint, DmxChannel, EnvCurve, ItemOp, MAX_BPM, MIN_BPM,
    MidiEvent, MidiMessage, MidiPortRef, MscCommand, Note, OscArg, OscEvent, Project, Speed,
    Timeline, Track, TrackKind, VideoClip, VideoClipOp, VideoFit,
};

use super::blocks::{typed_value, value_text};
use super::context::curve_keys;
use super::edit::Request;
use super::lanes::{heard_bpm, percent};

mod look;
mod more;
mod takes;
pub use look::Slide;
pub use more::{Converting, Job, Live};
pub use takes::{Take, Takes};

/// Says a message of the language of the window, by key, with the values of its placeholders.
pub type Say<'a> = &'a dyn Fn(&str, &[&str]) -> String;

/// How a row is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shape {
    /// A paragraph of help (`.field-note`).
    #[default]
    Note,
    /// The heading of the panel.
    Title,
    /// A fact that cannot be edited: the label and its value.
    Fact,
    /// A text field.
    Text,
    /// A text field in the measure face: a timecode or a number.
    Mono,
    /// A field of several lines.
    Area,
    /// A list of `choices`, `current` of them chosen.
    Choice,
    /// A switch, on when `current` is 1.
    Check,
    /// A button.
    Button,
    /// The button that deletes.
    Danger,
    /// The colours a track can have (`choices` are `#rrggbb`, `cells` their names) and a button, `value`, for the
    /// default one.
    Swatches,
    /// A line of numbers in `cells`, with a button that removes it (`label` says which); a heading when disabled.
    Cells,
    /// How far something has got, `current` percent.
    Progress,
    /// A paragraph that warns.
    Warning,
    /// A number, written as `value`: a slider at `fraction`, whose default is at `unity`, and a field to type it.
    Slider,
    /// A colour, `value` as `#rrggbb`.
    Colour,
    /// The head of an effect, used while `current` is 1; `cells` say what its keys do: skip it, move it up and down (off
    /// when it is the `first` or the `last`) and remove it.
    Effect,
}

/// A row of the panel. `key` says which field it is, for [`Panel::commit`], [`Panel::pick`] and [`Panel::press`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub shape: Shape,
    pub key: String,
    pub label: String,
    pub value: String,
    pub note: String,
    pub choices: Vec<String>,
    /// For a list, the one chosen (-1 none); for a switch 1 when on; for a text area 1 when the cursor starts in it.
    pub current: i32,
    pub disabled: bool,
    pub cells: Vec<String>,
    /// A fact that tells something is wrong.
    pub fault: bool,
    pub fraction: f32,
    pub unity: f32,
    pub first: bool,
    pub last: bool,
    /// Which of the `choices` name the group under them and cannot be chosen; none when empty.
    pub headings: Vec<bool>,
    /// The choices are fonts, each drawn in itself.
    pub fonts: bool,
}

impl Row {
    fn new(shape: Shape, key: &str, label: String) -> Self {
        Self {
            shape,
            key: key.into(),
            label,
            current: -1,
            ..Self::default()
        }
    }

    fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    fn note(mut self, note: String) -> Self {
        self.note = note;
        self
    }

    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    fn choose(mut self, choices: Vec<String>, current: usize) -> Self {
        self.choices = choices;
        self.current = current as i32;
        self
    }
}

/// What using a row asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// The edit to make; the project answers with the panel's next state.
    Edit(Request),
    /// Delete what is selected, as the Delete key does (with its ripple).
    Delete,
    /// The text typed is not a value of the field: the message to show under it.
    Invalid(String),
    /// Work for the window to run, off the UI thread when it is long.
    Run(Job),
    /// Draw that curve over the pictures of the clips.
    Show(ClipCurve),
    /// Nothing to do (the value is the one it was).
    Nothing,
}

/// What the panel is about.
#[derive(Debug, Clone, PartialEq)]
enum Target {
    Takes(Vec<(String, Take)>),
    Many,
    Track {
        id: String,
        routes: Vec<String>,
    },
    Clip {
        id: String,
        track: String,
        asset: String,
        bpm: Option<f64>,
        routes: Vec<String>,
        /// The point of a curve that is selected, if any.
        point: Option<(ClipCurve, usize)>,
    },
    Video {
        id: String,
        track: String,
        asset: String,
        start: u64,
        point: Option<(ClipCurve, usize)>,
        look: look::Look,
    },
    Note {
        id: String,
        track: String,
    },
    Midi {
        id: String,
        track: String,
        message: MidiMessage,
        /// What each choice of the port picker is.
        ports: Vec<Option<MidiPortRef>>,
    },
    Dmx {
        id: String,
        track: String,
        name: String,
        fade: u64,
        release: bool,
        channels: Vec<DmxChannel>,
        destinations: Vec<String>,
    },
    Order {
        id: String,
        track: String,
        at: u64,
        routes: Vec<String>,
    },
    Osc {
        id: String,
        track: String,
        address: String,
        args: Vec<OscArg>,
        destinations: Vec<String>,
    },
}

/// The rows of the panel and what they edit.
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub rows: Vec<Row>,
    target: Target,
    rate: FrameRate,
    start: u64,
}

/// The names of the shapes to pick and the place of `current`. One bent by hand is not in the list: it is shown after
/// them, and picking it changes nothing.
fn shapes<T: Copy + PartialEq>(say: Say, list: &[(T, &str)], current: T) -> (Vec<String>, usize) {
    let mut labels: Vec<String> = list.iter().map(|(_, key)| say(key, &[])).collect();
    let at = list.iter().position(|(shape, _)| *shape == current);
    if at.is_none() {
        labels.push(say("curve.byHand", &[]));
    }
    (labels, at.unwrap_or(list.len()))
}

/// The rows of the curves drawn over a clip: how to edit them, the curve of the point selected, and a button to take
/// away each one that has points.
fn curve_rows(
    say: Say,
    hint: &str,
    selected: Option<(ClipCurve, usize)>,
    curves: &[(ClipCurve, &[CurvePoint])],
) -> Vec<Row> {
    let mut rows = vec![Row::new(Shape::Note, "", say(hint, &[]))];
    for (of, points) in curves {
        let (title, remove) = curve_keys(*of);
        if let Some((_, at)) = selected.filter(|(which, _)| which == of)
            && let Some(point) = points.get(at)
        {
            let (labels, current) = shapes(say, &ENV_CURVES, point.curve);
            rows.push(
                Row::new(Shape::Choice, "env.curve", say(title, &[])).choose(labels, current),
            );
        }
        // The one point of a picture that does not move is the value of its field.
        if points.len() > usize::from(!of.fades()) {
            rows.push(Row::new(Shape::Button, remove, say(remove, &[])));
        }
    }
    rows
}

/// The colours a track can be drawn in, as `src/timeline/palette.ts` lists them.
pub const TRACK_COLORS: [(&str, &str); 8] = [
    ("teal", "#66d5ba"),
    ("cyan", "#5cd0ea"),
    ("blue", "#92c1fd"),
    ("violet", "#c3b0fd"),
    ("magenta", "#eaa3da"),
    ("rose", "#f89fbb"),
    ("lime", "#c8c26b"),
    ("steel", "#b4bfca"),
];

/// The curves of where a picture is, which have a field while they are one value.
const MOTION: [ClipCurve; 4] = [
    ClipCurve::X,
    ClipCurve::Y,
    ClipCurve::Scale,
    ClipCurve::Rotation,
];

const ENV_CURVES: [(EnvCurve, &str); 5] = [
    (EnvCurve::Linear, "envelope.curve.linear"),
    (EnvCurve::Smooth, "envelope.curve.smooth"),
    (EnvCurve::Fast, "envelope.curve.fast"),
    (EnvCurve::Slow, "envelope.curve.slow"),
    (EnvCurve::Hold, "envelope.curve.hold"),
];

const MIDI_TYPES: [&str; 6] = [
    "noteOn",
    "noteOff",
    "controlChange",
    "programChange",
    "msc",
    "sysEx",
];
const MSC_COMMANDS: [(MscCommand, &str); 3] = [
    (MscCommand::Go, "msc.go"),
    (MscCommand::Stop, "msc.stop"),
    (MscCommand::Resume, "msc.resume"),
];
const OSC_TYPES: [&str; 4] = ["int", "float", "string", "bool"];
const VIDEO_FITS: [(VideoFit, &str); 4] = [
    (VideoFit::Fit, "videoClip.fit.fit"),
    (VideoFit::Fill, "videoClip.fit.fill"),
    (VideoFit::Stretch, "videoClip.fit.stretch"),
    (VideoFit::None, "videoClip.fit.none"),
];

/// The name of an audio output, for a track header and the picker.
pub fn output_name(project: &Project, id: Option<&str>, say: Say) -> String {
    match id {
        None => say("routing.silent", &[]),
        Some(routing::PROGRAMME) => say("routing.programme", &[]),
        Some(routing::OPERATOR) => say("routing.operator", &[]),
        Some(id) => project
            .output
            .audio
            .iter()
            .find(|bus| bus.id == id)
            .map_or_else(|| say("routing.missing", &[]), |bus| bus.name.clone()),
    }
}

/// Where a track sends its sound, as its header says (nothing for a track without sound).
pub fn track_output(project: &Project, track: &Track, say: Say) -> Option<String> {
    routing::audible(track).then(|| output_name(project, routing::target(track), say))
}

fn track_kind_key(track: &Track) -> &'static str {
    match track.kind {
        TrackKind::Audio { .. } => "track.kind.audio",
        TrackKind::Operator { .. } => "track.kind.operator",
        TrackKind::Notes { .. } => "track.kind.notes",
        TrackKind::Midi { .. } => "track.kind.midi",
        TrackKind::Osc { .. } => "track.kind.osc",
        TrackKind::Dmx { .. } => "track.kind.dmx",
        TrackKind::Video { .. } => "track.kind.video",
    }
}

/// The picker of a track's output (inherit, silent, then the outputs of the project; the ids of the last ones) and what
/// the running output says of it.
fn route_rows(project: &Project, track: &Track, live: &Live, say: Say) -> (Vec<Row>, Vec<String>) {
    let choices = routing::choices(project);
    let ids: Vec<String> = choices.iter().map(|c| c.id.clone()).collect();
    let mut labels = vec![say("routing.inherit", &[]), say("routing.silent", &[])];
    labels.extend(ids.iter().map(|id| output_name(project, Some(id), say)));
    let current = match &track.audio_output {
        AudioAssignment::Inherit => 0,
        AudioAssignment::Silent => 1,
        AudioAssignment::Output { id } => ids.iter().position(|i| i == id).map_or(0, |at| at + 2),
    };
    let effective = output_name(project, routing::target(track), say);
    let note = if live.audition {
        say("routing.previewActive", &[&effective])
    } else {
        say("routing.effective", &[&effective])
    };
    let mut rows = vec![
        Row::new(Shape::Choice, "route", say("routing.trackOutput", &[]))
            .choose(labels, current)
            .note(note),
    ];
    rows.extend(more::routing_rows(
        project,
        track,
        live.routing.as_ref(),
        say,
    ));
    (rows, ids)
}

fn colour_row(track: &Track, say: Say) -> Row {
    let mut row = Row::new(Shape::Swatches, "color", say("track.color", &[]))
        .value(say("track.color.default", &[]));
    row.choices = TRACK_COLORS
        .iter()
        .map(|(_, hex)| (*hex).to_owned())
        .collect();
    row.cells = TRACK_COLORS
        .iter()
        .map(|(id, _)| say(&format!("track.color.{id}"), &[]))
        .collect();
    row.current = track
        .color
        .as_deref()
        .and_then(|c| row.choices.iter().position(|hex| hex == c))
        .map_or(-1, |at| at as i32);
    row
}

fn name_row(track: &Track, say: Say) -> Row {
    Row::new(Shape::Text, "track.name", say("track.name", &[])).value(track.name.clone())
}

fn delete_row(say: Say) -> Row {
    Row::new(Shape::Danger, "delete", say("inspector.delete", &[]))
}

fn timecode(frame: u64, rate: FrameRate) -> String {
    Timecode::from_frames(frame, rate).display(rate)
}

fn decimal(text: &str) -> Option<f64> {
    text.trim()
        .replace(',', ".")
        .parse()
        .ok()
        .filter(|n: &f64| n.is_finite())
}

fn integer(text: &str) -> Option<i64> {
    text.trim().parse().ok()
}

/// A whole number that goes into a byte; one that does not fit is cut to the nearest, which the project refuses
/// with the reason when it is out of range.
fn byte(n: i64) -> u8 {
    n.clamp(0, 255) as u8
}

impl Panel {
    /// The panel of what is selected on the active `timeline`: the items `ids`, or the track `track` when no item
    /// is. `None` for what has no panel (an empty selection, an item that is gone), which the window summarises.
    pub fn of(
        project: &Project,
        timeline: &Timeline,
        ids: &[String],
        track: Option<&str>,
        live: &Live,
        say: Say,
    ) -> Option<Self> {
        let (rate, start) = (timeline.timecode.frame_rate, timeline.timecode.start);
        let panel = |rows, target| Self {
            rows,
            target,
            rate,
            start,
        };
        if let Some(takes) = &live.takes {
            let (rows, actions) = takes.rows(live.stopped, say);
            return Some(panel(rows, Target::Takes(actions)));
        }
        match ids {
            [] => {
                let track = timeline
                    .tracks
                    .iter()
                    .find(|t| Some(t.id.as_str()) == track)?;
                Some(Self::of_track(project, track, live, say, rate, start))
            }
            [id] => {
                let track = timeline.tracks.iter().find(|t| holds(t, id))?;
                Some(match &track.kind {
                    TrackKind::Audio { clips } => {
                        let clip = clips.iter().find(|c| &c.id == id)?;
                        Self::of_clip(project, track, clip, live, say, rate, start)
                    }
                    TrackKind::Video { clips } => {
                        let clip = clips.iter().find(|c| &c.id == id)?;
                        Self::of_video(project, track, clip, live, say, rate, start)
                    }
                    TrackKind::Notes { notes } => {
                        let note = notes.iter().find(|n| &n.id == id)?;
                        Self::of_note(track, note, say, rate, start)
                    }
                    TrackKind::Midi { events, port } => {
                        let event = events.iter().find(|e| &e.id == id)?;
                        Self::of_midi(track, port.as_ref(), event, live, say, rate, start)
                    }
                    TrackKind::Osc {
                        events,
                        destination,
                    } => {
                        let event = events.iter().find(|e| &e.id == id)?;
                        Self::of_osc(
                            project,
                            track,
                            destination.as_deref(),
                            event,
                            say,
                            rate,
                            start,
                        )
                    }
                    TrackKind::Operator { orders, .. } => {
                        let order = orders.iter().find(|o| &o.id == id)?;
                        Self::of_order(project, track, order, live, say, rate, start)
                    }
                    TrackKind::Dmx { scenes, .. } => {
                        let scene = scenes.iter().find(|s| &s.id == id)?;
                        Self::of_dmx(project, track, scene, say, rate, start)
                    }
                })
            }
            many => Some(panel(
                vec![
                    Row::new(
                        Shape::Title,
                        "",
                        say("inspector.manySelected", &[&many.len().to_string()]),
                    ),
                    Row::new(Shape::Note, "", say("inspector.manyHint", &[])),
                    delete_row(say),
                ],
                Target::Many,
            )),
        }
    }

    fn of_track(
        project: &Project,
        track: &Track,
        live: &Live,
        say: Say,
        rate: FrameRate,
        start: u64,
    ) -> Self {
        let mut rows = vec![
            Row::new(Shape::Title, "", say(track_kind_key(track), &[])),
            name_row(track, say),
        ];
        let mut routes = Vec::new();
        if routing::audible(track) {
            let (route, ids) = route_rows(project, track, live, say);
            rows.extend(route);
            routes = ids;
        }
        rows.extend([colour_row(track, say), delete_row(say)]);
        Self {
            rows,
            target: Target::Track {
                id: track.id.clone(),
                routes,
            },
            rate,
            start,
        }
    }

    fn of_clip(
        project: &Project,
        track: &Track,
        clip: &AudioClip,
        live: &Live,
        say: Say,
        rate: FrameRate,
        start: u64,
    ) -> Self {
        let asset = project.assets.iter().find(|a| a.id == clip.asset);
        let file = asset.map_or(clip.asset.as_str(), |a| a.name.as_str());
        let (route, routes) = route_rows(project, track, live, say);
        let mut rows = vec![
            Row::new(Shape::Title, "", say("clip.title", &[])),
            Row::new(Shape::Fact, "", say("clip.name", &[])).value(file),
        ];
        rows.extend(more::media_rows(live, &clip.asset, say));
        rows.extend([
            Row::new(Shape::Text, "name", say("clip.label", &[]))
                .value(clip.name.clone().unwrap_or_default())
                .note(say("clip.label.hint", &[file])),
            name_row(track, say),
        ]);
        rows.extend(route);
        rows.extend([
            Row::new(Shape::Mono, "start", say("clip.start", &[]))
                .value(timecode(start + clip.start, rate)),
            gain_row(clip.gain_db, say),
            speed_row(clip.speed, say),
        ]);
        let envelope: Vec<CurvePoint> = clip.envelope.iter().map(Into::into).collect();
        rows.extend(curve_rows(
            say,
            "envelope.hint",
            live.point,
            &[(ClipCurve::Volume, &envelope)],
        ));
        let bpm = asset.and_then(|a| a.bpm);
        if asset.is_some() {
            rows.push(
                Row::new(Shape::Mono, "bpm", say("clip.bpm", &[]))
                    .value(bpm.map(|b| b.to_string()).unwrap_or_default())
                    .note(say("clip.bpm.hint", &[])),
            );
            rows.push(
                Row::new(Shape::Button, "bpm.detect", say("clip.bpm.detect", &[]))
                    .disabled(live.detecting.is_some()),
            );
            rows.push(
                Row::new(Shape::Button, "bpm.use", say("clip.bpm.use", &[]))
                    .disabled(bpm.is_none()),
            );
        }
        rows.extend([colour_row(track, say), delete_row(say)]);
        let target = Target::Clip {
            id: clip.id.clone(),
            track: track.id.clone(),
            asset: clip.asset.clone(),
            bpm: bpm.map(|bpm| heard_bpm(bpm, clip.speed)),
            routes,
            point: live.point,
        };
        Self {
            rows,
            target,
            rate,
            start,
        }
    }

    fn of_video(
        project: &Project,
        track: &Track,
        clip: &VideoClip,
        live: &Live,
        say: Say,
        rate: FrameRate,
        start: u64,
    ) -> Self {
        let label = |hint: String| {
            Row::new(Shape::Text, "name", say("clip.label", &[]))
                .value(clip.name.clone().unwrap_or_default())
                .note(hint)
        };
        let placed = Row::new(Shape::Mono, "start", say("clip.start", &[]))
            .value(timecode(start + clip.start, rate));
        let mut convert = Vec::new();
        let mut rows = if let Some(text) = &clip.text {
            let mut rows = vec![
                Row::new(Shape::Title, "", say("textClip.title", &[])),
                look::text_row(text, say),
            ];
            rows.extend(look::text_rows(text, say));
            rows.extend([
                label(say("textClip.label.hint", &[])),
                name_row(track, say),
                placed,
                Row::new(Shape::Mono, "length", say("note.length", &[]))
                    .value(timecode(clip.played_frames(0), rate)),
            ]);
            rows
        } else {
            let file = project
                .videos
                .iter()
                .find(|v| v.id == clip.asset)
                .map_or(clip.asset.as_str(), |v| v.name.as_str());
            let at = VIDEO_FITS
                .iter()
                .position(|(f, _)| *f == clip.fit)
                .unwrap_or(0);
            let mut rows = vec![
                Row::new(Shape::Title, "", say("videoClip.title", &[])),
                Row::new(Shape::Fact, "", say("videoClip.file", &[])).value(file),
            ];
            let mut hap = more::hap_rows(live, &clip.asset, say);
            convert = hap.split_off(hap.len().min(1));
            rows.extend(hap);
            rows.extend(more::media_rows(live, &clip.asset, say));
            rows.extend([
                label(say("clip.label.hint", &[file])),
                name_row(track, say),
                placed,
                gain_row(clip.gain_db, say),
                speed_row(clip.speed, say),
                Row::new(Shape::Choice, "fit", say("videoClip.fit", &[]))
                    .choose(VIDEO_FITS.iter().map(|(_, k)| say(k, &[])).collect(), at)
                    .note(say("videoClip.fitHint", &[])),
            ]);
            rows
        };
        rows.extend(MOTION.map(|of| {
            let points = clip.picture(of);
            let row = Row::new(Shape::Mono, curve_keys(of).0, say(curve_keys(of).0, &[]));
            match points {
                [] => row.value(value_text(of, of.untouched())),
                [only] => row.value(value_text(of, only.value)),
                _ => row.value(say("motion.moves", &[])).disabled(true),
            }
        }));
        let shown = ClipCurve::PICTURE.iter().position(|of| *of == live.picture);
        rows.push(
            Row::new(Shape::Choice, "curves.shown", say("curves.shown", &[]))
                .choose(
                    ClipCurve::PICTURE
                        .map(|of| say(curve_keys(of).0, &[]))
                        .to_vec(),
                    shown.unwrap_or(0),
                )
                .note(say("curves.shownHint", &[])),
        );
        let envelope: Vec<CurvePoint> = clip.envelope.iter().map(Into::into).collect();
        let mut curves: Vec<_> = ClipCurve::PICTURE.map(|of| (of, clip.picture(of))).into();
        let hint = if clip.text.is_some() {
            "textClip.curvesHint"
        } else {
            curves.push((ClipCurve::Volume, &envelope));
            "videoClip.curvesHint"
        };
        rows.extend(curve_rows(say, hint, live.point, &curves));
        rows.extend(look::effect_rows(&clip.effects, say));
        rows.extend(convert);
        rows.push(delete_row(say));
        Self {
            rows,
            target: Target::Video {
                id: clip.id.clone(),
                track: track.id.clone(),
                asset: clip.asset.clone(),
                start: clip.start,
                point: live.point,
                look: clip.into(),
            },
            rate,
            start,
        }
    }

    fn of_note(track: &Track, note: &Note, say: Say, rate: FrameRate, start: u64) -> Self {
        let rows = vec![
            Row::new(Shape::Title, "", say("note.title", &[])),
            name_row(track, say),
            {
                // A new note is selected to be written: it opens with the cursor in the text.
                let mut text =
                    Row::new(Shape::Area, "text", say("note.text", &[])).value(note.text.clone());
                text.current = i32::from(note.text.is_empty());
                text
            },
            Row::new(Shape::Mono, "at", say("note.at", &[])).value(timecode(start + note.at, rate)),
            Row::new(Shape::Mono, "length", say("note.length", &[]))
                .value(timecode(note.length.unwrap_or(0), rate))
                .note(say("note.length.hint", &[])),
            colour_row(track, say),
            delete_row(say),
        ];
        Self {
            rows,
            target: Target::Note {
                id: note.id.clone(),
                track: track.id.clone(),
            },
            rate,
            start,
        }
    }

    fn of_midi(
        track: &Track,
        port: Option<&MidiPortRef>,
        event: &MidiEvent,
        live: &Live,
        say: Say,
        rate: FrameRate,
        start: u64,
    ) -> Self {
        let message = &event.message;
        let (port_row, ports) = more::port_row(port, live, say);
        let number = |key: &str, label: &str, value: u8| {
            Row::new(Shape::Mono, key, say(label, &[])).value(value.to_string())
        };
        let mut rows = vec![
            Row::new(Shape::Title, "", say("event.title.midi", &[])),
            repeat_row(event.first_turn_only, say),
            port_row,
            Row::new(Shape::Mono, "at", say("event.at", &[]))
                .value(timecode(start + event.at, rate)),
            Row::new(Shape::Choice, "midi.type", say("midi.type", &[])).choose(
                MIDI_TYPES
                    .iter()
                    .map(|t| say(&format!("midi.type.{t}"), &[]))
                    .collect(),
                MIDI_TYPES
                    .iter()
                    .position(|t| *t == type_of(message))
                    .unwrap_or(0),
            ),
        ];
        match message {
            MidiMessage::NoteOn {
                channel,
                note,
                velocity,
                length,
            } => {
                rows.extend([
                    number("channel", "midi.channel", *channel),
                    number("note", "midi.note", *note),
                    number("velocity", "midi.velocity", *velocity),
                    Row::new(Shape::Mono, "length", say("midi.length", &[]))
                        .value(timecode(length.unwrap_or(0), rate))
                        .note(say("midi.length.hint", &[])),
                ]);
            }
            MidiMessage::NoteOff { channel, note } => {
                rows.extend([
                    number("channel", "midi.channel", *channel),
                    number("note", "midi.note", *note),
                ]);
            }
            MidiMessage::ControlChange {
                channel,
                controller,
                value,
            } => rows.extend([
                number("channel", "midi.channel", *channel),
                number("controller", "midi.controller", *controller),
                number("value", "midi.value", *value),
            ]),
            MidiMessage::ProgramChange { channel, program } => {
                rows.extend([
                    number("channel", "midi.channel", *channel),
                    number("program", "midi.program", *program),
                ]);
            }
            MidiMessage::Msc {
                device_id,
                format,
                command,
                cue,
                list,
            } => {
                rows.extend([
                    number("device", "msc.device", *device_id).note(say("msc.device.hint", &[])),
                    number("format", "msc.format", *format).note(say("msc.format.hint", &[])),
                    Row::new(Shape::Choice, "command", say("msc.command", &[])).choose(
                        MSC_COMMANDS.iter().map(|(_, k)| say(k, &[])).collect(),
                        MSC_COMMANDS
                            .iter()
                            .position(|(c, _)| c == command)
                            .unwrap_or(0),
                    ),
                    Row::new(Shape::Mono, "cue", say("msc.cue", &[]))
                        .value(cue.clone().unwrap_or_default())
                        .note(say("msc.cue.hint", &[])),
                ]);
                if cue.is_some() {
                    rows.push(
                        Row::new(Shape::Mono, "list", say("msc.list", &[]))
                            .value(list.clone().unwrap_or_default()),
                    );
                }
            }
            MidiMessage::SysEx { data } => rows.push(
                Row::new(Shape::Mono, "sysex", say("sysex.data", &[]))
                    .value(hex(data))
                    .note(say("sysex.data.hint", &[])),
            ),
        }
        rows.push(delete_row(say));
        Self {
            rows,
            target: Target::Midi {
                id: event.id.clone(),
                track: track.id.clone(),
                message: message.clone(),
                ports,
            },
            rate,
            start,
        }
    }

    fn of_osc(
        project: &Project,
        track: &Track,
        destination: Option<&str>,
        event: &OscEvent,
        say: Say,
        rate: FrameRate,
        start: u64,
    ) -> Self {
        let destinations: Vec<String> = project.output.osc.iter().map(|d| d.id.clone()).collect();
        let mut labels = vec![say("osc.destination.none", &[])];
        labels.extend(project.output.osc.iter().map(|d| d.name.clone()));
        let current = destination
            .and_then(|id| destinations.iter().position(|d| d == id))
            .map_or(0, |at| at + 1);
        let mut rows = vec![
            Row::new(Shape::Title, "", say("event.title.osc", &[])),
            repeat_row(event.first_turn_only, say),
            Row::new(Shape::Choice, "destination", say("osc.destination", &[]))
                .choose(labels, current)
                .note(say("osc.destination.hint", &[])),
            Row::new(Shape::Mono, "at", say("event.at", &[]))
                .value(timecode(start + event.at, rate)),
            Row::new(Shape::Mono, "address", say("osc.address", &[]))
                .value(event.address.clone())
                .note(say("osc.address.hint", &[])),
            Row::new(Shape::Fact, "", say("osc.args", &[])),
        ];
        if event.args.is_empty() {
            rows.push(Row::new(Shape::Note, "", say("osc.args.empty", &[])));
        }
        for (index, arg) in event.args.iter().enumerate() {
            let number = (index + 1).to_string();
            let kind = OSC_TYPES
                .iter()
                .position(|t| *t == arg_type(arg))
                .unwrap_or(0);
            let types = OSC_TYPES
                .iter()
                .map(|t| say(&format!("osc.type.{t}"), &[]))
                .collect();
            rows.push(
                Row::new(
                    Shape::Choice,
                    &format!("arg.type.{index}"),
                    say("osc.arg.type", &[&number]),
                )
                .choose(types, kind),
            );
            let label = say("osc.arg.value", &[&number]);
            rows.push(match arg {
                OscArg::Bool(on) => Row::new(Shape::Choice, &format!("arg.value.{index}"), label)
                    .choose(
                        vec![say("osc.bool.true", &[]), say("osc.bool.false", &[])],
                        usize::from(!on),
                    ),
                OscArg::Int(n) => {
                    Row::new(Shape::Mono, &format!("arg.value.{index}"), label).value(n.to_string())
                }
                OscArg::Float(n) => {
                    Row::new(Shape::Mono, &format!("arg.value.{index}"), label).value(n.to_string())
                }
                OscArg::String(text) => {
                    Row::new(Shape::Text, &format!("arg.value.{index}"), label).value(text.clone())
                }
            });
            rows.push(Row::new(
                Shape::Button,
                &format!("arg.remove.{index}"),
                say("osc.arg.remove", &[&number]),
            ));
        }
        rows.push(Row::new(Shape::Button, "arg.add", say("osc.arg.add", &[])));
        rows.push(delete_row(say));
        let target = Target::Osc {
            id: event.id.clone(),
            track: track.id.clone(),
            address: event.address.clone(),
            args: event.args.clone(),
            destinations,
        };
        Self {
            rows,
            target,
            rate,
            start,
        }
    }

    /// The text of a field was typed.
    pub fn commit(&self, key: &str, text: &str, say: Say) -> Outcome {
        let bad = |key: &str| Outcome::Invalid(say(key, &[]));
        let edit = |request| Outcome::Edit(request);
        let item = |op| Outcome::Edit(Request::Item(op));
        let cue = |op| Outcome::Edit(Request::Cue(op));
        let frames = |text: &str| Timecode::parse_frames(text, self.rate);
        if matches!(self.target, Target::Dmx { .. } | Target::Order { .. }) {
            return self.commit_more(key, text, say);
        }
        if let Some(outcome) = self.commit_look(key, text, say) {
            return outcome;
        }
        match (&self.target, key) {
            (Target::Track { id, .. }, "track.name")
            | (Target::Clip { track: id, .. }, "track.name")
            | (Target::Video { track: id, .. }, "track.name")
            | (Target::Note { track: id, .. }, "track.name") => edit(Request::RenameTrack {
                id: id.clone(),
                name: text.to_owned(),
            }),
            (Target::Clip { id, .. } | Target::Video { id, .. }, "name") => {
                edit(Request::RenameClip {
                    id: id.clone(),
                    name: text.to_owned(),
                })
            }
            (Target::Clip { id, .. } | Target::Note { id, .. }, "start" | "at") => {
                match frames(text) {
                    Some(frame) => item(ItemOp::MoveItem {
                        id: id.clone(),
                        at: frame.saturating_sub(self.start) as f64,
                    }),
                    None => bad("field.timecodeInvalid"),
                }
            }
            (Target::Video { id, .. }, "start") => match frames(text) {
                Some(frame) => edit(Request::VideoClip {
                    id: id.clone(),
                    op: VideoClipOp::Move,
                    frame: frame.saturating_sub(self.start),
                }),
                None => bad("field.timecodeInvalid"),
            },
            (Target::Video { id, start, .. }, "length") => match frames(text) {
                Some(length) if length > 0 => edit(Request::Trim {
                    id: id.clone(),
                    video: true,
                    end: true,
                    frame: start + length,
                }),
                _ => bad("field.timecodeInvalid"),
            },
            (Target::Clip { id, .. } | Target::Video { id, .. }, "gain") => match decimal(text) {
                Some(db) => item(ItemOp::SetClipGain {
                    id: id.clone(),
                    gain_db: db as f32,
                }),
                None => bad("field.numberInvalid"),
            },
            (Target::Video { id, .. }, key) if MOTION.iter().any(|of| curve_keys(*of).0 == key) => {
                let of = MOTION.into_iter().find(|of| curve_keys(*of).0 == key);
                match of.and_then(|of| Some((of, typed_value(of, text)?))) {
                    Some((of, value)) => item(ItemOp::SetCurveValue {
                        id: id.clone(),
                        of,
                        value,
                    }),
                    None => bad("field.numberInvalid"),
                }
            }
            (Target::Clip { id, .. } | Target::Video { id, .. }, "speed") => {
                let percent = text.trim().trim_end_matches('%');
                match decimal(percent).filter(|percent| *percent > 0.0) {
                    Some(percent) => Outcome::Edit(Request::Speed {
                        id: id.clone(),
                        video: matches!(self.target, Target::Video { .. }),
                        speed: Speed::near(percent / 100.0),
                    }),
                    None => bad("field.numberInvalid"),
                }
            }
            (Target::Clip { asset, .. }, "bpm") => {
                if text.trim().is_empty() {
                    return item(ItemOp::SetAssetBpm {
                        id: asset.clone(),
                        bpm: None,
                    });
                }
                match decimal(text).filter(|b| (MIN_BPM..=MAX_BPM).contains(b)) {
                    Some(bpm) => item(ItemOp::SetAssetBpm {
                        id: asset.clone(),
                        bpm: Some(bpm),
                    }),
                    None => Outcome::Invalid(say(
                        "tempo.bpm.invalid",
                        &[&MIN_BPM.to_string(), &MAX_BPM.to_string()],
                    )),
                }
            }
            (Target::Note { id, .. }, "text") => item(ItemOp::SetNoteText {
                id: id.clone(),
                text: text.to_owned(),
            }),
            (Target::Note { id, .. }, "length") => match frames(text) {
                Some(length) => item(ItemOp::SetNoteLength {
                    id: id.clone(),
                    length: (length > 0).then_some(length as f64),
                }),
                None => bad("field.timecodeInvalid"),
            },
            (Target::Midi { id, .. } | Target::Osc { id, .. }, "at") => match frames(text) {
                Some(frame) => cue(CueOp::MoveEvent {
                    id: id.clone(),
                    at: frame.saturating_sub(self.start),
                }),
                None => bad("field.timecodeInvalid"),
            },
            (Target::Midi { id, message, .. }, key) => {
                self.commit_midi(id, message, key, text, say)
            }
            (
                Target::Osc {
                    id, address, args, ..
                },
                key,
            ) => {
                let send = |address: String, args: Vec<OscArg>| {
                    cue(CueOp::SetOsc {
                        id: id.clone(),
                        address,
                        args,
                    })
                };
                if key == "address" {
                    return send(text.trim().to_owned(), args.clone());
                }
                let Some(index) = key
                    .strip_prefix("arg.value.")
                    .and_then(|i| i.parse::<usize>().ok())
                else {
                    return Outcome::Nothing;
                };
                let mut next = args.clone();
                let Some(arg) = next.get_mut(index) else {
                    return Outcome::Nothing;
                };
                match arg {
                    OscArg::String(value) => *value = text.to_owned(),
                    OscArg::Int(value) => match integer(text).and_then(|n| i32::try_from(n).ok()) {
                        Some(n) => *value = n,
                        None => return bad("field.integerInvalid"),
                    },
                    OscArg::Float(value) => match decimal(text) {
                        Some(n) => *value = n as f32,
                        None => return bad("field.numberInvalid"),
                    },
                    OscArg::Bool(_) => return Outcome::Nothing,
                }
                send(address.clone(), next)
            }
            _ => Outcome::Nothing,
        }
    }

    fn commit_midi(
        &self,
        id: &str,
        message: &MidiMessage,
        key: &str,
        text: &str,
        say: Say,
    ) -> Outcome {
        let send = |message| {
            Outcome::Edit(Request::Cue(CueOp::SetMidi {
                id: id.to_owned(),
                message,
            }))
        };
        let mut next = message.clone();
        // Most fields are one byte each.
        if let Some(set) = byte_setter(key) {
            return match integer(text) {
                Some(n) => {
                    set(&mut next, byte(n));
                    send(next)
                }
                None => Outcome::Invalid(say("field.integerInvalid", &[])),
            };
        }
        match (&mut next, key) {
            (MidiMessage::NoteOn { length, .. }, "length") => {
                match Timecode::parse_frames(text, self.rate) {
                    Some(frames) => *length = (frames > 0).then_some(frames),
                    None => return Outcome::Invalid(say("field.timecodeInvalid", &[])),
                }
            }
            (MidiMessage::Msc { cue, list, .. }, "cue") => {
                let text = text.trim();
                if text.is_empty() {
                    *cue = None;
                    *list = None;
                } else {
                    *cue = Some(text.to_owned());
                }
            }
            (MidiMessage::Msc { list, .. }, "list") => {
                let text = text.trim();
                *list = (!text.is_empty()).then(|| text.to_owned());
            }
            (MidiMessage::SysEx { data }, "sysex") => {
                let parsed: Option<Vec<u8>> = text
                    .split_whitespace()
                    .map(|byte| {
                        u8::from_str_radix(byte, 16)
                            .ok()
                            .filter(|b| byte.len() <= 2 && *b < 0x80)
                    })
                    .collect();
                match parsed.filter(|d| !d.is_empty()) {
                    Some(bytes) => *data = bytes,
                    None => return Outcome::Invalid(say("sysex.invalid", &[])),
                }
            }
            _ => return Outcome::Nothing,
        }
        send(next)
    }

    /// A choice of a list was made.
    pub fn pick(&self, key: &str, index: usize, say: Say) -> Outcome {
        let _ = say;
        let cue = |op| Outcome::Edit(Request::Cue(op));
        let item = |op| Outcome::Edit(Request::Item(op));
        if matches!(self.target, Target::Dmx { .. } | Target::Order { .. }) {
            return self.pick_more(key, index);
        }
        if let Some(outcome) = self.pick_look(key, index) {
            return outcome;
        }
        let assign = |track: &String, routes: &Vec<String>| {
            let output = match index {
                0 => AudioAssignment::Inherit,
                1 => AudioAssignment::Silent,
                n => match routes.get(n - 2) {
                    Some(id) => AudioAssignment::Output { id: id.clone() },
                    None => return Outcome::Nothing,
                },
            };
            Outcome::Edit(Request::Assign {
                track: track.clone(),
                output,
            })
        };
        match (&self.target, key) {
            (Target::Track { id, routes }, "route") => assign(id, routes),
            (Target::Clip { track, routes, .. }, "route") => assign(track, routes),
            (Target::Track { id, .. }, "color")
            | (Target::Clip { track: id, .. } | Target::Note { track: id, .. }, "color") => {
                item(ItemOp::SetTrackColor {
                    id: id.clone(),
                    color: TRACK_COLORS.get(index).map(|(_, hex)| (*hex).to_owned()),
                })
            }
            (Target::Video { id, .. }, "fit") => match VIDEO_FITS.get(index) {
                Some((fit, _)) => Outcome::Edit(Request::VideoClip {
                    id: id.clone(),
                    op: VideoClipOp::Fit(*fit),
                    frame: 0,
                }),
                None => Outcome::Nothing,
            },
            (
                Target::Clip {
                    id,
                    point: Some((of, at)),
                    ..
                }
                | Target::Video {
                    id,
                    point: Some((of, at)),
                    ..
                },
                "env.curve",
            ) => match ENV_CURVES.get(index) {
                Some((curve, _)) => Outcome::Edit(Request::EnvelopeCurve {
                    id: id.clone(),
                    of: *of,
                    index: *at,
                    curve: *curve,
                }),
                None => Outcome::Nothing,
            },
            (Target::Midi { track, ports, .. }, "port") => match ports.get(index) {
                Some(port) => cue(CueOp::SetMidiPort {
                    track_id: track.clone(),
                    port: port.clone(),
                }),
                None => Outcome::Nothing,
            },
            (Target::Video { .. }, "curves.shown") => ClipCurve::PICTURE
                .get(index)
                .map_or(Outcome::Nothing, |of| Outcome::Show(*of)),
            (Target::Midi { id, message, .. }, "midi.type") => match MIDI_TYPES.get(index) {
                Some(kind) => cue(CueOp::SetMidi {
                    id: id.clone(),
                    message: starting(kind, channel_of(message)),
                }),
                None => Outcome::Nothing,
            },
            (Target::Midi { id, message, .. }, "command") => {
                match (message, MSC_COMMANDS.get(index)) {
                    (
                        MidiMessage::Msc {
                            device_id,
                            format,
                            cue: c,
                            list,
                            ..
                        },
                        Some((command, _)),
                    ) => cue(CueOp::SetMidi {
                        id: id.clone(),
                        message: MidiMessage::Msc {
                            device_id: *device_id,
                            format: *format,
                            command: *command,
                            cue: c.clone(),
                            list: list.clone(),
                        },
                    }),
                    _ => Outcome::Nothing,
                }
            }
            (
                Target::Osc {
                    track,
                    destinations,
                    ..
                },
                "destination",
            ) => cue(CueOp::SetOscDestination {
                track_id: track.clone(),
                destination: index
                    .checked_sub(1)
                    .and_then(|at| destinations.get(at))
                    .cloned(),
            }),
            (
                Target::Osc {
                    id, address, args, ..
                },
                key,
            ) => {
                let send = |args: Vec<OscArg>| {
                    cue(CueOp::SetOsc {
                        id: id.clone(),
                        address: address.clone(),
                        args,
                    })
                };
                let mut next = args.clone();
                if let Some(at) = key
                    .strip_prefix("arg.type.")
                    .and_then(|i| i.parse::<usize>().ok())
                {
                    let (Some(arg), Some(kind)) = (next.get_mut(at), OSC_TYPES.get(index)) else {
                        return Outcome::Nothing;
                    };
                    *arg = blank(kind);
                    return send(next);
                }
                if let Some(at) = key
                    .strip_prefix("arg.value.")
                    .and_then(|i| i.parse::<usize>().ok())
                    && let Some(arg @ OscArg::Bool(_)) = next.get_mut(at)
                {
                    *arg = OscArg::Bool(index == 0);
                    return send(next);
                }
                Outcome::Nothing
            }
            _ => Outcome::Nothing,
        }
    }

    /// A button was pressed, or a switch flipped to `on`.
    pub fn press(&self, key: &str, on: bool) -> Outcome {
        if let Target::Takes(actions) = &self.target {
            return actions
                .iter()
                .find(|(k, _)| k == key)
                .map_or(Outcome::Nothing, |(_, action)| {
                    Outcome::Run(Job::Take(action.clone()))
                });
        }
        let item = |op| Outcome::Edit(Request::Item(op));
        if matches!(self.target, Target::Dmx { .. } | Target::Order { .. }) {
            return self.press_more(key, on);
        }
        if let Some(outcome) = self.press_look(key, on) {
            return outcome;
        }
        match (&self.target, key) {
            (Target::Clip { asset, .. } | Target::Video { asset, .. }, "relink") => {
                Outcome::Run(Job::Relink(asset.clone()))
            }
            (Target::Clip { asset, .. }, "bpm.detect") => Outcome::Run(Job::Detect(asset.clone())),
            (Target::Video { asset, .. }, "hap.convert") => {
                Outcome::Run(Job::Convert(asset.clone()))
            }
            (Target::Video { .. }, "hap.cancel") => Outcome::Run(Job::CancelConvert),
            (Target::Track { id, .. }, "delete") => {
                Outcome::Edit(Request::RemoveTrack { id: id.clone() })
            }
            (_, "delete") => Outcome::Delete,
            (Target::Clip { id, .. } | Target::Video { id, .. }, key)
                if curve_of(key).is_some() =>
            {
                curve_of(key).map_or(Outcome::Nothing, |of| {
                    item(ItemOp::ClearCurve { id: id.clone(), of })
                })
            }
            (Target::Clip { bpm: Some(bpm), .. }, "bpm.use") => Outcome::Edit(Request::Tempo {
                bpm: Some(*bpm),
                beats_per_bar: None,
                click: None,
            }),
            (Target::Midi { id, .. } | Target::Osc { id, .. }, "repeat") => {
                Outcome::Edit(Request::Cue(CueOp::SetFirstTurnOnly {
                    id: id.clone(),
                    first_turn_only: on,
                }))
            }
            (
                Target::Osc {
                    id, address, args, ..
                },
                key,
            ) => {
                let mut next = args.clone();
                if key == "arg.add" {
                    next.push(blank("int"));
                } else if let Some(at) = key
                    .strip_prefix("arg.remove.")
                    .and_then(|i| i.parse::<usize>().ok())
                {
                    if at < next.len() {
                        next.remove(at);
                    }
                } else {
                    return Outcome::Nothing;
                }
                Outcome::Edit(Request::Cue(CueOp::SetOsc {
                    id: id.clone(),
                    address: address.clone(),
                    args: next,
                }))
            }
            _ => Outcome::Nothing,
        }
    }
}

/// The curve the button `key` removes.
fn curve_of(key: &str) -> Option<ClipCurve> {
    ClipCurve::PICTURE
        .into_iter()
        .chain([ClipCurve::Volume])
        .find(|of| curve_keys(*of).1 == key)
}

fn gain_row(db: f32, say: Say) -> Row {
    Row::new(Shape::Mono, "gain", say("clip.gain", &[]))
        .value(db.to_string())
        .note(say("clip.gain.hint", &[]))
}

fn speed_row(speed: Speed, say: Say) -> Row {
    Row::new(Shape::Mono, "speed", say("clip.speed", &[]))
        .value(percent(speed))
        .note(say("clip.speed.hint", &[]))
}

fn repeat_row(on: bool, say: Say) -> Row {
    let mut row = Row::new(Shape::Check, "repeat", say("show.firstTurnOnly", &[]));
    row.current = i32::from(on);
    row
}

fn holds(track: &Track, id: &str) -> bool {
    match &track.kind {
        TrackKind::Audio { clips } => clips.iter().any(|c| c.id == id),
        TrackKind::Video { clips } => clips.iter().any(|c| c.id == id),
        TrackKind::Notes { notes } => notes.iter().any(|n| n.id == id),
        TrackKind::Midi { events, .. } => events.iter().any(|e| e.id == id),
        TrackKind::Osc { events, .. } => events.iter().any(|e| e.id == id),
        TrackKind::Operator { orders, .. } => orders.iter().any(|o| o.id == id),
        TrackKind::Dmx { scenes, .. } => scenes.iter().any(|s| s.id == id),
    }
}

fn hex(data: &[u8]) -> String {
    data.iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn type_of(message: &MidiMessage) -> &'static str {
    match message {
        MidiMessage::NoteOn { .. } => "noteOn",
        MidiMessage::NoteOff { .. } => "noteOff",
        MidiMessage::ControlChange { .. } => "controlChange",
        MidiMessage::ProgramChange { .. } => "programChange",
        MidiMessage::Msc { .. } => "msc",
        MidiMessage::SysEx { .. } => "sysEx",
    }
}

fn channel_of(message: &MidiMessage) -> u8 {
    match message {
        MidiMessage::NoteOn { channel, .. }
        | MidiMessage::NoteOff { channel, .. }
        | MidiMessage::ControlChange { channel, .. }
        | MidiMessage::ProgramChange { channel, .. } => *channel,
        _ => 1,
    }
}

/// What a one-byte field of a message sets.
fn byte_setter(key: &str) -> Option<fn(&mut MidiMessage, u8)> {
    Some(match key {
        "channel" => set_channel,
        "note" => |m, n| match m {
            MidiMessage::NoteOn { note, .. } | MidiMessage::NoteOff { note, .. } => *note = n,
            _ => {}
        },
        "velocity" => |m, n| {
            if let MidiMessage::NoteOn { velocity, .. } = m {
                *velocity = n;
            }
        },
        "controller" => |m, n| {
            if let MidiMessage::ControlChange { controller, .. } = m {
                *controller = n;
            }
        },
        "value" => |m, n| {
            if let MidiMessage::ControlChange { value, .. } = m {
                *value = n;
            }
        },
        "program" => |m, n| {
            if let MidiMessage::ProgramChange { program, .. } = m {
                *program = n;
            }
        },
        "device" => |m, n| {
            if let MidiMessage::Msc { device_id, .. } = m {
                *device_id = n;
            }
        },
        "format" => |m, n| {
            if let MidiMessage::Msc { format, .. } = m {
                *format = n;
            }
        },
        _ => return None,
    })
}

fn set_channel(message: &mut MidiMessage, to: u8) {
    if let MidiMessage::NoteOn { channel, .. }
    | MidiMessage::NoteOff { channel, .. }
    | MidiMessage::ControlChange { channel, .. }
    | MidiMessage::ProgramChange { channel, .. } = message
    {
        *channel = to;
    }
}

/// The message a type starts from when the user switches to it.
fn starting(kind: &str, channel: u8) -> MidiMessage {
    match kind {
        "noteOn" => MidiMessage::NoteOn {
            channel,
            note: 60,
            velocity: 100,
            length: None,
        },
        "noteOff" => MidiMessage::NoteOff { channel, note: 60 },
        "controlChange" => MidiMessage::ControlChange {
            channel,
            controller: 1,
            value: 0,
        },
        "programChange" => MidiMessage::ProgramChange {
            channel,
            program: 0,
        },
        "msc" => MidiMessage::Msc {
            device_id: 127,
            format: 1,
            command: MscCommand::Go,
            cue: None,
            list: None,
        },
        _ => MidiMessage::SysEx { data: vec![0x7f] },
    }
}

fn arg_type(arg: &OscArg) -> &'static str {
    match arg {
        OscArg::Int(_) => "int",
        OscArg::Float(_) => "float",
        OscArg::String(_) => "string",
        OscArg::Bool(_) => "bool",
    }
}

fn blank(kind: &str) -> OscArg {
    match kind {
        "float" => OscArg::Float(0.0),
        "string" => OscArg::String(String::new()),
        "bool" => OscArg::Bool(true),
        _ => OscArg::Int(0),
    }
}

#[cfg(test)]
mod tests {
    use xhape_project::AudioAsset;

    use super::*;

    fn say(key: &str, values: &[&str]) -> String {
        if values.is_empty() {
            key.to_owned()
        } else {
            format!("{key}:{}", values.join(","))
        }
    }

    fn track(id: &str, kind: TrackKind) -> Track {
        Track {
            audio_output: Default::default(),
            collapsed: false,
            solo: false,
            locked: false,
            id: id.into(),
            name: id.into(),
            muted: false,
            gain_db: None,
            color: None,
            kind,
        }
    }

    fn project() -> Project {
        let mut project = Project::new("Show", FrameRate::Fps25);
        project.assets.push(AudioAsset {
            id: "a".into(),
            name: "song.wav".into(),
            file: "audio/a.wav".into(),
            link: None,
            bpm: Some(120.0),
        });
        let t = &mut project.timelines[0];
        t.timecode.start = 90_000;
        let mut clip = AudioClip::new("c", "a", 50);
        clip.length = Some(100);
        t.tracks
            .push(track("audio", TrackKind::Audio { clips: vec![clip] }));
        t.tracks.push(track(
            "notes",
            TrackKind::Notes {
                notes: vec![Note {
                    id: "n".into(),
                    at: 25,
                    length: None,
                    text: "hi".into(),
                }],
            },
        ));
        t.tracks.push(track(
            "midi",
            TrackKind::Midi {
                port: None,
                events: vec![MidiEvent {
                    first_turn_only: false,
                    id: "m".into(),
                    at: 10,
                    message: MidiMessage::NoteOn {
                        channel: 1,
                        note: 60,
                        velocity: 100,
                        length: None,
                    },
                }],
            },
        ));
        t.tracks.push(track(
            "osc",
            TrackKind::Osc {
                destination: None,
                events: vec![OscEvent {
                    first_turn_only: false,
                    id: "o".into(),
                    at: 5,
                    address: "/a".into(),
                    args: vec![OscArg::Int(1)],
                }],
            },
        ));
        t.tracks.push(track(
            "dmx",
            TrackKind::Dmx {
                destination: None,
                scenes: vec![xhape_project::DmxScene {
                    id: "d".into(),
                    at: 50,
                    name: "Wash".into(),
                    fade: 25,
                    release_others: false,
                    channels: vec![DmxChannel {
                        universe: 0,
                        channel: 1,
                        value: 255,
                    }],
                }],
            },
        ));
        t.tracks.push(track(
            "voice",
            TrackKind::Operator {
                voice: None,
                orders: vec![xhape_project::VoiceOrder {
                    mode: Default::default(),
                    synthesis_text: None,
                    trim_start: 0,
                    trim_end: 0,
                    id: "v".into(),
                    at: 100,
                    dialogue: "Hello".into(),
                    alignment: Default::default(),
                    generated: None,
                }],
            },
        ));
        project
    }

    fn with_live(ids: &[&str], live: &Live) -> Panel {
        let project = project();
        let ids: Vec<String> = ids.iter().map(|s| (*s).to_owned()).collect();
        Panel::of(&project, &project.timelines[0], &ids, None, live, &say).unwrap()
    }

    fn panel(ids: &[&str], track: Option<&str>) -> Option<Panel> {
        let project = project();
        let ids: Vec<String> = ids.iter().map(|s| (*s).to_owned()).collect();
        Panel::of(
            &project,
            &project.timelines[0],
            &ids,
            track,
            &Live::default(),
            &say,
        )
    }

    fn row<'a>(panel: &'a Panel, key: &str) -> &'a Row {
        panel.rows.iter().find(|r| r.key == key).unwrap()
    }

    #[test]
    fn a_clip_should_list_what_react_lists() {
        let panel = panel(&["c"], None).unwrap();
        let keys: Vec<_> = panel.rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "",
                "",
                "name",
                "track.name",
                "route",
                "start",
                "gain",
                "speed",
                "",
                "bpm",
                "bpm.detect",
                "bpm.use",
                "color",
                "delete"
            ]
        );
        // The start is shown with the offset of the timeline: 01:00:00:00 plus two seconds.
        assert_eq!(row(&panel, "start").value, "01:00:02:00");
        assert_eq!(row(&panel, "speed").value, "100 %");
        assert_eq!(
            panel.commit("speed", "125,5 %", &say),
            Outcome::Edit(Request::Speed {
                id: "c".into(),
                video: false,
                speed: Speed::near(1.255),
            })
        );
        assert!(matches!(
            panel.commit("speed", "0", &say),
            Outcome::Invalid(_)
        ));
        assert_eq!(row(&panel, "route").choices.len(), 4);
    }

    #[test]
    fn a_start_should_be_typed_with_the_offset_and_checked() {
        let panel = panel(&["c"], None).unwrap();
        assert_eq!(
            panel.commit("start", "01:00:04:00", &say),
            Outcome::Edit(Request::Item(ItemOp::MoveItem {
                id: "c".into(),
                at: 100.0
            }))
        );
        assert_eq!(
            panel.commit("start", "x", &say),
            Outcome::Invalid("field.timecodeInvalid".into())
        );
        assert_eq!(
            panel.commit("gain", "no", &say),
            Outcome::Invalid("field.numberInvalid".into())
        );
        assert_eq!(
            panel.commit("gain", "-3,5", &say),
            Outcome::Edit(Request::Item(ItemOp::SetClipGain {
                id: "c".into(),
                gain_db: -3.5
            }))
        );
    }

    #[test]
    fn a_tempo_should_be_within_range_or_empty() {
        let panel = panel(&["c"], None).unwrap();
        assert_eq!(
            panel.commit("bpm", "", &say),
            Outcome::Edit(Request::Item(ItemOp::SetAssetBpm {
                id: "a".into(),
                bpm: None
            }))
        );
        assert_eq!(
            panel.commit("bpm", "5", &say),
            Outcome::Invalid("tempo.bpm.invalid:20,400".into())
        );
        assert_eq!(
            panel.press("bpm.use", false),
            Outcome::Edit(Request::Tempo {
                bpm: Some(120.0),
                beats_per_bar: None,
                click: None
            })
        );
    }

    #[test]
    fn a_route_should_assign_inherit_silent_or_an_output() {
        let panel = panel(&["c"], None).unwrap();
        let assign = |output| {
            Outcome::Edit(Request::Assign {
                track: "audio".into(),
                output,
            })
        };
        assert_eq!(
            panel.pick("route", 0, &say),
            assign(AudioAssignment::Inherit)
        );
        assert_eq!(
            panel.pick("route", 1, &say),
            assign(AudioAssignment::Silent)
        );
        assert_eq!(
            panel.pick("route", 3, &say),
            assign(AudioAssignment::Output {
                id: routing::OPERATOR.into()
            })
        );
        assert_eq!(panel.pick("route", 9, &say), Outcome::Nothing);
    }

    #[test]
    fn a_track_should_list_its_name_route_colour_and_delete() {
        let panel = panel(&[], Some("audio")).unwrap();
        let keys: Vec<_> = panel.rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, ["", "track.name", "route", "color", "delete"]);
        assert_eq!(
            panel.pick("color", 1, &say),
            Outcome::Edit(Request::Item(ItemOp::SetTrackColor {
                id: "audio".into(),
                color: Some("#5cd0ea".into())
            }))
        );
        assert_eq!(
            panel.pick("color", TRACK_COLORS.len(), &say),
            Outcome::Edit(Request::Item(ItemOp::SetTrackColor {
                id: "audio".into(),
                color: None
            }))
        );
        assert_eq!(
            panel.press("delete", false),
            Outcome::Edit(Request::RemoveTrack { id: "audio".into() })
        );
        assert!(
            self::panel(&[], Some("notes"))
                .unwrap()
                .rows
                .iter()
                .all(|r| r.key != "route")
        );
    }

    #[test]
    fn a_note_should_show_its_length_without_the_offset() {
        let panel = panel(&["n"], None).unwrap();
        assert_eq!(row(&panel, "at").value, "01:00:01:00");
        assert_eq!(row(&panel, "length").value, "00:00:00:00");
        assert_eq!(
            panel.commit("length", "00:00:01:00", &say),
            Outcome::Edit(Request::Item(ItemOp::SetNoteLength {
                id: "n".into(),
                length: Some(25.0)
            }))
        );
        assert_eq!(
            panel.commit("length", "0", &say),
            Outcome::Edit(Request::Item(ItemOp::SetNoteLength {
                id: "n".into(),
                length: None
            }))
        );
        assert_eq!(panel.press("delete", false), Outcome::Delete);
    }

    #[test]
    fn a_midi_event_should_edit_its_message() {
        let panel = panel(&["m"], None).unwrap();
        assert_eq!(
            panel.commit("note", "64", &say),
            Outcome::Edit(Request::Cue(CueOp::SetMidi {
                id: "m".into(),
                message: MidiMessage::NoteOn {
                    channel: 1,
                    note: 64,
                    velocity: 100,
                    length: None
                }
            }))
        );
        assert_eq!(
            panel.commit("note", "x", &say),
            Outcome::Invalid("field.integerInvalid".into())
        );
        assert_eq!(
            panel.pick("midi.type", 3, &say),
            Outcome::Edit(Request::Cue(CueOp::SetMidi {
                id: "m".into(),
                message: MidiMessage::ProgramChange {
                    channel: 1,
                    program: 0
                }
            }))
        );
        assert_eq!(
            panel.commit("length", "00:00:01:00", &say),
            Outcome::Edit(Request::Cue(CueOp::SetMidi {
                id: "m".into(),
                message: MidiMessage::NoteOn {
                    channel: 1,
                    note: 60,
                    velocity: 100,
                    length: Some(25)
                }
            }))
        );
    }

    #[test]
    fn an_osc_event_should_edit_its_address_and_arguments() {
        let panel = panel(&["o"], None).unwrap();
        let send = |address: &str, args| {
            Outcome::Edit(Request::Cue(CueOp::SetOsc {
                id: "o".into(),
                address: address.into(),
                args,
            }))
        };
        assert_eq!(
            panel.commit("address", " /b ", &say),
            send("/b", vec![OscArg::Int(1)])
        );
        assert_eq!(
            panel.commit("arg.value.0", "7", &say),
            send("/a", vec![OscArg::Int(7)])
        );
        assert_eq!(
            panel.commit("arg.value.0", "7.5", &say),
            Outcome::Invalid("field.integerInvalid".into())
        );
        assert_eq!(
            panel.pick("arg.type.0", 2, &say),
            send("/a", vec![OscArg::String(String::new())])
        );
        assert_eq!(
            panel.press("arg.add", false),
            send("/a", vec![OscArg::Int(1), OscArg::Int(0)])
        );
        assert_eq!(panel.press("arg.remove.0", false), send("/a", vec![]));
    }

    #[test]
    fn several_items_should_offer_only_delete_and_no_panel_without_a_target() {
        let panel = panel(&["c", "n"], None).unwrap();
        assert_eq!(panel.rows.len(), 3);
        assert_eq!(panel.press("delete", false), Outcome::Delete);
        assert!(self::panel(&[], None).is_none());
        assert!(self::panel(&["missing"], None).is_none());
    }

    #[test]
    fn a_header_should_name_where_the_sound_goes() {
        let project = project();
        let audio = &project.timelines[0].tracks[0];
        assert_eq!(
            track_output(&project, audio, &say).as_deref(),
            Some("routing.programme")
        );
        assert_eq!(
            track_output(&project, &project.timelines[0].tracks[1], &say),
            None
        );
    }
    #[test]
    fn a_dmx_scene_should_edit_its_fields_and_channels() {
        let panel = panel(&["d"], None).unwrap();
        let keys: Vec<_> = panel.rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "",
                "destination",
                "at",
                "name",
                "fade",
                "release",
                "",
                "",
                "ch.0.1",
                "ch.add",
                "delete"
            ]
        );
        assert_eq!(row(&panel, "fade").value, "00:00:01:00");
        assert_eq!(row(&panel, "ch.0.1").cells, ["0", "1", "255"]);
        let set = |channel, value| {
            Outcome::Edit(Request::Dmx(xhape_project::DmxOp::SetChannel {
                id: "d".into(),
                from_universe: 0,
                from_channel: 1,
                universe: 0,
                channel,
                value,
            }))
        };
        assert_eq!(panel.commit("ch.0.1.channel", "7", &say), set(7, 255));
        assert_eq!(panel.commit("ch.0.1.value", "9", &say), set(1, 9));
        assert_eq!(panel.commit("ch.0.1.value", "9", &say), set(1, 9));
        assert_eq!(
            panel.commit("ch.0.1.value", "256", &say),
            Outcome::Invalid("field.integerInvalid".into())
        );
        assert_eq!(panel.commit("ch.0.1.value", "255", &say), Outcome::Nothing);
        assert_eq!(
            panel.commit("fade", "00:00:02:00", &say),
            Outcome::Edit(Request::Dmx(xhape_project::DmxOp::SetScene {
                id: "d".into(),
                name: "Wash".into(),
                fade: 50,
                release_others: false
            }))
        );
        assert_eq!(
            panel.press("release", true),
            Outcome::Edit(Request::Dmx(xhape_project::DmxOp::SetScene {
                id: "d".into(),
                name: "Wash".into(),
                fade: 25,
                release_others: true
            }))
        );
        assert_eq!(
            panel.press("ch.0.1.remove", false),
            Outcome::Edit(Request::Dmx(xhape_project::DmxOp::RemoveChannel {
                id: "d".into(),
                universe: 0,
                channel: 1
            }))
        );
        assert_eq!(
            panel.pick("destination", 0, &say),
            Outcome::Edit(Request::Dmx(xhape_project::DmxOp::SetDestination {
                track_id: "dmx".into(),
                destination: None
            }))
        );
    }

    #[test]
    fn manual_recording_requires_an_input_and_stopped_transport() {
        let mut project = project();
        let timeline = &mut project.timelines[0];
        let TrackKind::Operator { orders, .. } = &mut timeline.tracks.last_mut().unwrap().kind
        else {
            panic!()
        };
        orders[0].mode = xhape_project::operator::VoiceMode::Manual;
        let show = |live: &Live| {
            Panel::of(
                &project,
                &project.timelines[0],
                &["v".into()],
                None,
                live,
                &say,
            )
            .unwrap()
        };
        let mut live = Live {
            stopped: true,
            ..Live::default()
        };
        assert!(row(&show(&live), "record").disabled);
        live.microphone = Some("USB · 1".into());
        let panel = show(&live);
        assert!(!row(&panel, "record").disabled);
        assert_eq!(
            panel.press("record", false),
            Outcome::Run(Job::Take(Take::Record("v".into())))
        );
        assert_eq!(
            panel.press("retained", false),
            Outcome::Run(Job::Take(Take::List("v".into())))
        );
        live.stopped = false;
        assert!(row(&show(&live), "record").disabled);
        live.stopped = true;
        live.generating = Some("other".into());
        assert!(row(&show(&live), "record").disabled);
    }

    #[test]
    fn recorder_keeps_controls_when_selection_changes_and_requires_explicit_use() {
        let mut live = Live {
            takes: Some(Takes::Recording {
                duration: "1.5".into(),
                peak: 1.2,
            }),
            ..Live::default()
        };
        let panel = with_live(&[], &live);
        assert_eq!(row(&panel, "peak").current, 100);
        assert_eq!(row(&panel, "elapsed").value, "voice.duration:1.5");
        assert_eq!(
            panel.press("stop", false),
            Outcome::Run(Job::Take(Take::Stop))
        );
        assert_eq!(
            panel.press("cancel", false),
            Outcome::Run(Job::Take(Take::Cancel))
        );
        live.takes = Some(Takes::Review("take".into()));
        assert_eq!(
            with_live(&["c"], &live).press("use", false),
            Outcome::Nothing
        );
        live.stopped = true;
        let panel = with_live(&["c"], &live);
        assert_eq!(
            panel.press("use", false),
            Outcome::Run(Job::Take(Take::Attach {
                id: "take".into(),
                recover: false
            }))
        );
        assert_eq!(
            panel.press("discard", false),
            Outcome::Run(Job::Take(Take::Discard("take".into())))
        );
        assert_eq!(
            panel.press("close", false),
            Outcome::Run(Job::Take(Take::Close))
        );
        live.takes = Some(Takes::Unsaved);
        assert_eq!(
            with_live(&[], &live).press("retry", false),
            Outcome::Run(Job::Take(Take::Retry))
        );
    }

    #[test]
    fn retained_takes_are_scoped_to_the_order_and_warn_about_stale_dialogue() {
        let job = |id: &str, order: &str| crate::voice::jobs::RecoverableJob {
            id: id.into(),
            order_id: order.into(),
            dialogue: "Earlier version".into(),
            voice: "recorded".into(),
            can_attach: true,
            matching: false,
            created_millis: 10,
            duration: "2.50".into(),
            voice_name: None,
            origin: xhape_project::operator::RecordingOrigin::Recorded,
        };
        let live = Live {
            stopped: true,
            takes: Some(Takes::retained(
                "v",
                vec![job("one", "v"), job("two", "other")],
            )),
            ..Live::default()
        };
        let panel = with_live(&["v"], &live);
        assert!(
            panel
                .rows
                .iter()
                .any(|r| r.label == "voice.recoveredDifferent")
        );
        assert_eq!(panel.press("use.two", false), Outcome::Nothing);
        assert_eq!(
            panel.press("listen.one", false),
            Outcome::Run(Job::Take(Take::Listen("one".into())))
        );
        assert_eq!(
            panel.press("use.one", false),
            Outcome::Run(Job::Take(Take::Attach {
                id: "one".into(),
                recover: true
            }))
        );
    }

    #[test]
    fn a_voice_order_should_show_its_state_and_ask_for_work() {
        let mut live = Live::default();
        let panel = with_live(&["v"], &live);
        // Stopped is not known yet: nothing can be prepared, and it says why.
        assert!(row(&panel, "generate").disabled);
        assert!(panel.rows.iter().any(|r| r.label == "voice.stopToGenerate"));
        assert_eq!(row(&panel, "at").value, "01:00:04:00");
        live.stopped = true;
        live.views = xhape_project::operator::views(&project(), Some("voice-id"));
        let panel = with_live(&["v"], &live);
        assert!(!row(&panel, "generate").disabled);
        assert_eq!(
            panel.press("generate", false),
            Outcome::Run(Job::Generate("v".into()))
        );
        assert_eq!(
            panel.commit("at", "01:00:05:00", &say),
            Outcome::Edit(Request::Operator(xhape_project::OperatorOp::EditOrder {
                id: "v".into(),
                dialogue: None,
                at: Some(125),
                alignment: None
            }))
        );
        assert_eq!(
            panel.commit("at", "x", &say),
            Outcome::Invalid("voice.positionInvalid".into())
        );
        assert_eq!(
            panel.pick("mode", 1, &say),
            Outcome::Edit(Request::Operator(xhape_project::OperatorOp::SetMode {
                id: "v".into(),
                mode: xhape_project::operator::VoiceMode::Manual
            }))
        );
        assert_eq!(
            panel.press("add", false),
            Outcome::Edit(Request::AddOrder {
                track: "voice".into(),
                at: 100
            })
        );
        assert_eq!(
            panel.press("delete", false),
            Outcome::Edit(Request::RemoveOrder { id: "v".into() })
        );
        // Nothing was generated, so there is nothing to hear.
        assert!(row(&panel, "listen").disabled);
    }

    #[test]
    fn a_midi_event_should_pick_the_port_of_its_track() {
        let live = Live {
            ports: vec!["A".into(), "B".into(), "B".into()],
            ..Live::default()
        };
        let panel = with_live(&["m"], &live);
        let port = row(&panel, "port");
        assert_eq!(port.choices, ["midi.port.none", "A", "B (1)", "B (2)"]);
        assert_eq!(port.current, 0);
        assert_eq!(
            panel.pick("port", 3, &say),
            Outcome::Edit(Request::Cue(CueOp::SetMidiPort {
                track_id: "midi".into(),
                port: Some(MidiPortRef {
                    port_name: "B".into(),
                    port_index: 1
                })
            }))
        );
        assert_eq!(
            panel.pick("port", 0, &say),
            Outcome::Edit(Request::Cue(CueOp::SetMidiPort {
                track_id: "midi".into(),
                port: None
            }))
        );
    }

    #[test]
    fn a_linked_file_should_say_when_it_is_offline_and_relink() {
        use xhape_project::media::{MediaItem, MediaKind, MediaState};
        let item = |state| MediaItem {
            id: "a".into(),
            name: "song.wav".into(),
            kind: MediaKind::Audio,
            vector: false,
            state,
            path: Some("/x/song.wav".into()),
            uses: 1,
        };
        let online = Live {
            media: vec![item(MediaState::Online)],
            ..Live::default()
        };
        let panel = with_live(&["c"], &online);
        assert!(panel.rows.iter().any(|r| r.value == "/x/song.wav"));
        assert!(panel.rows.iter().all(|r| r.key != "relink"));
        let offline = Live {
            media: vec![item(MediaState::Offline)],
            ..Live::default()
        };
        let panel = with_live(&["c"], &offline);
        assert!(panel.rows.iter().any(|r| r.fault));
        assert_eq!(
            panel.press("relink", false),
            Outcome::Run(Job::Relink("a".into()))
        );
        let embedded = Live {
            media: vec![item(MediaState::Embedded)],
            ..Live::default()
        };
        assert!(
            with_live(&["c"], &embedded)
                .rows
                .iter()
                .all(|r| r.value != "/x/song.wav")
        );
    }

    #[test]
    fn the_buttons_of_the_tools_should_run_their_jobs() {
        let mut live = Live {
            detecting: Some("a".into()),
            ..Live::default()
        };
        let panel = with_live(&["c"], &live);
        assert!(row(&panel, "bpm.detect").disabled);
        live.detecting = None;
        let panel = with_live(&["c"], &live);
        assert_eq!(
            panel.press("bpm.detect", false),
            Outcome::Run(Job::Detect("a".into()))
        );
    }

    #[test]
    fn the_routing_of_the_running_output_should_warn_and_wait() {
        let project = project();
        let audio = &project.timelines[0].tracks[0];
        let state = |status, pending| crate::transport::AudioRoutingState {
            active: vec![xhape_engine::audio_routing::AudioRouteState {
                id: routing::PROGRAMME.into(),
                device: "d".into(),
                channels: vec![],
                status,
            }],
            active_tracks: vec![routing::TrackRoute {
                track_id: "audio".into(),
                output: Some(routing::PROGRAMME.into()),
            }],
            desired_tracks: vec![],
            pending,
        };
        use xhape_engine::audio_routing::AudioRouteStatus;
        let rows = |status, pending| {
            more::routing_rows(&project, audio, Some(&state(status, pending)), &say)
        };
        assert!(rows(AudioRouteStatus::Ready, false).is_empty());
        assert_eq!(
            rows(AudioRouteStatus::Lost, false)[0].label,
            "routing.state.lost"
        );
        assert_eq!(
            rows(AudioRouteStatus::Ready, true)[0].label,
            "routing.pending routing.active:routing.programme"
        );
        // Edit auditioning says so instead of the effective output.
        let live = Live {
            audition: true,
            ..Live::default()
        };
        let panel = with_live(&["c"], &live);
        assert_eq!(
            row(&panel, "route").note,
            "routing.previewActive:routing.programme"
        );
    }

    #[test]
    fn a_selected_envelope_point_should_pick_its_curve() {
        let mut project = project();
        if let TrackKind::Audio { clips } = &mut project.timelines[0].tracks[0].kind {
            clips[0].envelope = vec![
                xhape_project::EnvPoint {
                    at: 0,
                    gain_db: 0.0,
                    curve: Default::default(),
                },
                xhape_project::EnvPoint {
                    at: 1000,
                    gain_db: -6.0,
                    curve: EnvCurve::Hold,
                },
            ];
        }
        let live = Live {
            point: Some((ClipCurve::Volume, 1)),
            ..Live::default()
        };
        let ids = vec!["c".to_owned()];
        let panel = Panel::of(&project, &project.timelines[0], &ids, None, &live, &say).unwrap();
        assert_eq!(row(&panel, "env.curve").current, 4);
        assert_eq!(
            panel.pick("env.curve", 1, &say),
            Outcome::Edit(Request::EnvelopeCurve {
                id: "c".into(),
                of: ClipCurve::Volume,
                index: 1,
                curve: EnvCurve::Smooth
            })
        );
        // A point that is not there shows nothing.
        let live = Live {
            point: Some((ClipCurve::Volume, 9)),
            ..Live::default()
        };
        let panel = Panel::of(&project, &project.timelines[0], &ids, None, &live, &say).unwrap();
        assert!(panel.rows.iter().all(|r| r.key != "env.curve"));
    }

    #[test]
    fn a_video_clip_should_offer_the_curve_of_its_opacity_point_and_to_take_it_away() {
        let point = xhape_project::CurvePoint {
            at: 0,
            value: 0.5,
            curve: Default::default(),
        };
        let live = Live {
            point: Some((ClipCurve::Opacity, 0)),
            ..Live::default()
        };
        let curves = [
            (ClipCurve::Opacity, std::slice::from_ref(&point)),
            (ClipCurve::Volume, &[][..]),
        ];
        let rows = curve_rows(&say, "videoClip.curvesHint", live.point, &curves);
        let keys: Vec<_> = rows.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys, ["", "env.curve", "opacity.remove"]);
    }

    #[test]
    fn the_place_of_a_picture_should_be_typed_until_it_is_a_curve() {
        let clip = |xs: &[f32]| {
            let points = xs.iter().zip(0..).map(|(&value, at)| CurvePoint {
                at,
                value,
                curve: Default::default(),
            });
            let mut clip = VideoClip {
                id: "v".into(),
                ..Default::default()
            };
            clip.motion.x = points.collect();
            clip
        };
        let track = Track {
            kind: TrackKind::Video { clips: Vec::new() },
            ..project().timelines[0].tracks[0].clone()
        };
        let live = Live::default();
        let panel = |clip: &VideoClip| {
            Panel::of_video(&project(), &track, clip, &live, &say, FrameRate::Fps25, 0)
        };
        let still = panel(&clip(&[0.125]));
        let field = row(&still, "motion.x");
        assert_eq!((field.value.as_str(), field.disabled), ("12.5 %", false));
        assert_eq!(row(&still, "motion.scale").value, "100 %");
        assert!(!still.rows.iter().any(|row| row.key == "motion.x.remove"));
        let set = |of, value| {
            let id = "v".into();
            Outcome::Edit(Request::Item(ItemOp::SetCurveValue { id, of, value }))
        };
        assert_eq!(
            still.commit("motion.x", "-50", &say),
            set(ClipCurve::X, -0.5)
        );
        assert_eq!(
            still.commit("motion.rotation", "45,5°", &say),
            set(ClipCurve::Rotation, 45.5)
        );
        assert!(matches!(
            still.commit("motion.scale", "big", &say),
            Outcome::Invalid(_)
        ));
        assert_eq!(
            still.pick("curves.shown", 3, &say),
            Outcome::Show(ClipCurve::Scale)
        );
        let moves = panel(&clip(&[0.0, 1.0]));
        assert!(row(&moves, "motion.x").disabled);
        assert_eq!(
            moves.press("motion.x.remove", false),
            Outcome::Edit(Request::Item(ItemOp::ClearCurve {
                id: "v".into(),
                of: ClipCurve::X
            }))
        );
    }

    #[test]
    fn colours_should_be_named_and_an_empty_note_should_open_for_writing() {
        let panel = panel(&["n"], None).unwrap();
        assert_eq!(row(&panel, "color").cells[0], "track.color.teal");
        assert_eq!(row(&panel, "text").current, 0);
        let mut project = project();
        if let TrackKind::Notes { notes } = &mut project.timelines[0].tracks[1].kind {
            notes[0].text.clear();
        }
        let ids = vec!["n".to_owned()];
        let panel = Panel::of(
            &project,
            &project.timelines[0],
            &ids,
            None,
            &Live::default(),
            &say,
        )
        .unwrap();
        assert_eq!(row(&panel, "text").current, 1);
    }
    #[test]
    fn a_video_should_offer_hap_only_when_it_is_not_hap_and_show_the_progress() {
        let codecs = |codec: &str| [("v".to_owned(), codec.to_owned())].into();
        let keys = |live: &Live| -> Vec<String> {
            more::hap_rows(live, "v", &say)
                .into_iter()
                .map(|r| r.key)
                .collect()
        };
        let mut live = Live {
            codecs: codecs("h264"),
            hap: true,
            ..Live::default()
        };
        assert_eq!(keys(&live), ["", "hap.convert", ""]);
        live.converting = Some(Converting {
            asset: "v".into(),
            percent: 40,
            cancelled: false,
        });
        let rows = more::hap_rows(&live, "v", &say);
        assert_eq!(rows[1].label, "videoClip.hap.converting:40");
        assert_eq!(rows[2].current, 40);
        assert_eq!(rows[3].key, "hap.cancel");
        live.codecs = codecs("hap");
        assert_eq!(keys(&live), [""]);
        live.hap = false;
        live.codecs = codecs("h264");
        assert_eq!(keys(&live), [""]);
    }
}
