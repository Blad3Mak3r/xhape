//! The rows of each panel of the inspector, from the project and what is selected.

use std::path::Path;
use std::rc::Rc;

use xhape_project::vj::{
    Autopilot, Clip, CropEdge, Direction, EffectTarget, Generator, Group, Layer, MAX_OFFSET,
    MAX_SCALE, MAX_SPEED, MAX_TRANSITION, MIN_SPEED, MaskBy, ModTarget, Playback, Scope, Tempo,
    Transform, TransformField, Trigger, Vj, VjOp,
};
use xhape_project::vj_mapping::{ColourOwner, Target};
use xhape_project::{MediaKind, VideoAsset, VideoFit, media_kind};

use super::colour;
use super::dashboard;
use super::effects::stack;
use super::graph;
use super::modulation::{self, Range};
use super::params::generator_rows;
use super::{Button, Choice, Control, Do, Focus, Head, Number, Row, State, Tab, Word};
use crate::vj_view::grid::{self, BlendRow, ClipLabel, Pick};

/// The rows of the panel `state.tab` shows.
pub fn rows(vj: &Vj, videos: &[VideoAsset], focus: &Focus<'_>, state: &State) -> Vec<Row> {
    let mut rows = match state.tab {
        Tab::Clip => clip(vj, videos, focus, state),
        Tab::Layer => layer(vj, videos, focus, state),
        Tab::Group => group(vj, state),
        Tab::Composition => composition(vj, state),
        Tab::Dashboard => dashboard::rows(vj, videos, &Scope::Composition, &vj.dashboard, state),
        Tab::Mappings => super::mappings::rows(vj, videos, state),
    };
    // Keep each section's header and omit its body, including nested effect/modulation rows.
    let mut hidden = false;
    rows.retain_mut(|row| {
        if let Control::Head(head) = &mut row.control
            && let Some((id, folded)) = &mut head.fold
            && id.starts_with("section:")
        {
            *folded = state.folded.contains(id);
            hidden = *folded;
            return true;
        }
        !hidden
    });
    rows
}

fn empty(key: &str) -> Vec<Row> {
    vec![Row::note("empty", Word::key(key))]
}

/// What the tempo row of a clip picks.
#[derive(Clone, Copy, PartialEq)]
enum Pace {
    Free,
    Sync,
    Beats(u32),
}

fn section(id: &str, key: &str) -> Row {
    Row::section(id, Word::key(key), Head::default())
}

fn text_row(
    id: String,
    label: &str,
    value: String,
    placeholder: Word,
    set: impl Fn(String) -> VjOp + 'static,
) -> Row {
    Row::new(
        id,
        Word::key(label),
        Control::Text {
            value,
            placeholder,
            set: Rc::new(move |text| Some(set(text))),
        },
    )
}

fn segments<T: Copy + PartialEq + 'static>(
    id: String,
    label: &str,
    options: &[(T, Word)],
    current: T,
    set: impl Fn(T) -> VjOp + 'static,
) -> Row {
    let values: Vec<T> = options.iter().map(|(value, _)| *value).collect();
    Row::new(
        id,
        Word::key(label),
        Control::Segments {
            options: options.iter().map(|(_, word)| word.clone()).collect(),
            current: values.iter().position(|v| *v == current).unwrap_or(0),
            pick: Rc::new(move |at| values.get(at).map(|value| set(*value))),
        },
    )
}

fn keyed<T: Copy>(prefix: &str, options: &[(T, &str)]) -> Vec<(T, Word)> {
    options
        .iter()
        .map(|(value, name)| (*value, Word::key(format!("{prefix}.{name}"))))
        .collect()
}

fn flag(id: String, label: &str, on: bool, set: impl Fn(bool) -> VjOp + 'static) -> Row {
    Row::new(
        id,
        Word::key(label),
        Control::Flag {
            on,
            set: Rc::new(move |on| Some(set(on))),
        },
    )
}

// ---- Names ----

pub(super) fn layer_word(vj: &Vj, layer: &Layer) -> Word {
    match &layer.name {
        Some(name) => Word::raw(name),
        None => Word::with(
            "vj.layer.default",
            vj.layers.iter().position(|l| l.id == layer.id).unwrap_or(0) + 1,
        ),
    }
}

pub(super) fn clip_word(label: &ClipLabel) -> Word {
    match label {
        ClipLabel::Named(name) | ClipLabel::Video(name) => Word::raw(name),
        ClipLabel::Generator(kind) => Word::key(format!("vj.generator.{kind}")),
        ClipLabel::Graph(Some(name)) => Word::raw(name),
        ClipLabel::Graph(None) => Word::key("vj.generator.graphMissing"),
    }
}

// ---- Selects of the blend and of other layers ----

fn blend_select(
    id: String,
    label: &str,
    listed: Vec<(BlendRow, Option<String>)>,
    current: &Pick,
    edit: impl Fn(&BlendRow) -> Option<VjOp> + 'static,
) -> Row {
    let options = listed
        .iter()
        .map(|(row, word)| match row {
            BlendRow::Heading(group) => Choice {
                word: Word::key(grid::group_key(group)),
                heading: true,
            },
            BlendRow::Random => Choice {
                word: Word::key("vj.blend.random"),
                heading: false,
            },
            BlendRow::Blend(blend) => Choice {
                word: Word::key(format!("vj.blend.{}", Pick::key(*blend))),
                heading: false,
            },
            BlendRow::Mixer { name, .. } => Choice {
                word: word.as_deref().map_or_else(|| Word::raw(name), Word::key),
                heading: false,
            },
        })
        .collect();
    let current = listed.iter().position(|(row, _)| match (current, row) {
        (Pick::Blend(a), BlendRow::Blend(b)) => a == b,
        (Pick::Mixer(a), BlendRow::Mixer { id, .. }) => a == id,
        (Pick::Random, BlendRow::Random) => true,
        _ => false,
    });
    let rows: Vec<BlendRow> = listed.into_iter().map(|(row, _)| row).collect();
    Row::new(
        id,
        Word::key(label),
        Control::Select {
            options,
            current,
            pick: Rc::new(move |at| edit(rows.get(at)?)),
        },
    )
}

/// A select of the other layers, with a first row for none.
fn layer_select(
    id: String,
    label: &str,
    none: &str,
    vj: &Vj,
    own: &str,
    current: Option<&String>,
    set: impl Fn(Option<String>) -> VjOp + 'static,
) -> Row {
    let others: Vec<&Layer> = vj.layers.iter().filter(|layer| layer.id != own).collect();
    let mut options = vec![Choice {
        word: Word::key(none),
        heading: false,
    }];
    options.extend(others.iter().map(|layer| Choice {
        word: layer_word(vj, layer),
        heading: false,
    }));
    let ids: Vec<String> = others.iter().map(|layer| layer.id.clone()).collect();
    let at = current.and_then(|id| ids.iter().position(|other| other == id));
    Row::new(
        id,
        Word::key(label),
        Control::Select {
            options,
            current: Some(at.map_or(0, |at| at + 1)),
            pick: Rc::new(move |at| match at {
                0 => Some(set(None)),
                at => Some(set(Some(ids.get(at - 1)?.clone()))),
            }),
        },
    )
}

// ---- Numbers of a transform and of the levels ----

/// What modulates a number: the target, the modulation it has, and its range.
type Modulated = (ModTarget, Option<xhape_project::vj::Modulation>, Range);

/// The rows of the modulation of the numbers, for those that are open.
fn panels(id: &str, numbers: &[Option<Modulated>], state: &State) -> Vec<Row> {
    let mut out = Vec::new();
    for (target, current, range) in numbers.iter().flatten() {
        if let Some(current) = current
            && state.open.contains(&modulation::key(target))
        {
            out.extend(modulation::rows(
                &format!("{id}/{}", modulation::key(target)),
                target,
                *current,
                range,
            ));
        }
    }
    out
}

fn with_button(number: Number, modulated: &Option<Modulated>, state: &State) -> Number {
    number.modulated(modulated.as_ref().map(|(target, current, range)| {
        modulation::button(target, current.as_ref(), range, &state.open)
    }))
}

/// One row of numbers, and the rows of the modulation of the ones that are modulated.
pub(super) fn number_row(
    id: String,
    label: Word,
    numbers: Vec<(Number, Option<Modulated>)>,
    state: &State,
) -> Vec<Row> {
    let mods: Vec<Option<Modulated>> = numbers.iter().map(|(_, m)| m.clone()).collect();
    let numbers = numbers
        .into_iter()
        .map(|(number, modulated)| with_button(number, &modulated, state))
        .collect();
    let mut out = vec![Row::numbers(id.clone(), label, numbers)];
    out.extend(panels(&id, &mods, state));
    out
}

fn transform_op(id: &str, clip: bool, field: TransformField, value: f32) -> VjOp {
    if clip {
        VjOp::ClipTransform {
            clip: id.to_owned(),
            field,
            value,
        }
    } else {
        VjOp::LayerTransform {
            layer: id.to_owned(),
            field,
            value,
        }
    }
}

enum Holder<'a> {
    Clip(&'a Clip),
    Layer(&'a Layer),
}

impl Holder<'_> {
    fn id(&self) -> &str {
        match self {
            Self::Clip(clip) => &clip.id,
            Self::Layer(layer) => &layer.id,
        }
    }

    fn transform(&self) -> &Transform {
        match self {
            Self::Clip(clip) => &clip.transform,
            Self::Layer(layer) => &layer.transform,
        }
    }

    /// What modulates the field `name` of a clip, which only its scale and position have.
    fn modulated(&self, name: &str) -> Option<Modulated> {
        let Self::Clip(clip) = self else { return None };
        let (lo, hi) = xhape_project::vj_modulation::clip_range(name)?;
        Some((
            ModTarget::Clip {
                clip: clip.id.clone(),
                field: name.into(),
            },
            clip.modulation.get(name).copied(),
            Range::new(lo, hi, 100.0, "%", 0).starting(modulation::start_range("clip", name)),
        ))
    }
}

/// The scale, position, rotation, anchor and crop of a clip or a layer.
fn transform(holder: &Holder<'_>, state: &State) -> Vec<Row> {
    let id = holder.id();
    let t = holder.transform();
    let is_clip = matches!(holder, Holder::Clip(_));
    let field = |field: TransformField,
                 name: Option<&str>,
                 tag: &str,
                 value: f32,
                 default: f64,
                 range: (f32, f32),
                 degrees: bool| {
        let owner = id.to_owned();
        let number = Number::new(
            Word::raw(tag),
            f64::from(value),
            (f64::from(range.0), f64::from(range.1)),
            default,
            move |v| Some(transform_op(&owner, is_clip, field, v as f32)),
        );
        let number = if degrees {
            number.unit("°", 0).step(1.0)
        } else {
            number.percent()
        };
        (number, name.and_then(|name| holder.modulated(name)))
    };
    let mut out = vec![section(
        &format!("{id}/transform"),
        "vj.inspector.transform",
    )];
    let scale = (0.0, MAX_SCALE);
    let offset = (-MAX_OFFSET, MAX_OFFSET);
    out.extend(number_row(
        format!("{id}/scale"),
        Word::key("vj.clip.scale"),
        vec![field(
            TransformField::Scale,
            Some("scale"),
            "%",
            t.scale,
            1.0,
            scale,
            false,
        )],
        state,
    ));
    out.extend(number_row(
        format!("{id}/scaleXY"),
        Word::key("vj.transform.axisScale"),
        vec![
            field(
                TransformField::ScaleX,
                None,
                "X",
                t.scale_x,
                1.0,
                scale,
                false,
            ),
            field(
                TransformField::ScaleY,
                None,
                "Y",
                t.scale_y,
                1.0,
                scale,
                false,
            ),
        ],
        state,
    ));
    out.extend(number_row(
        format!("{id}/position"),
        Word::key("vj.clip.position"),
        vec![
            field(
                TransformField::PositionX,
                Some("positionX"),
                "X",
                t.position[0],
                0.0,
                offset,
                false,
            ),
            field(
                TransformField::PositionY,
                Some("positionY"),
                "Y",
                t.position[1],
                0.0,
                offset,
                false,
            ),
        ],
        state,
    ));
    out.extend(number_row(
        format!("{id}/rotation"),
        Word::key("vj.transform.rotation"),
        vec![field(
            TransformField::Rotation,
            None,
            "°",
            t.rotation,
            0.0,
            (-360.0, 360.0),
            true,
        )],
        state,
    ));
    out.extend(number_row(
        format!("{id}/anchor"),
        Word::key("vj.transform.anchor"),
        vec![
            field(
                TransformField::AnchorX,
                None,
                "X",
                t.anchor[0],
                0.0,
                offset,
                false,
            ),
            field(
                TransformField::AnchorY,
                None,
                "Y",
                t.anchor[1],
                0.0,
                offset,
                false,
            ),
        ],
        state,
    ));
    if let Holder::Clip(clip) = holder {
        let edge = |edge: CropEdge, at: usize, name: &str| {
            let clip_id = clip.id.clone();
            Number::new(
                Word::key(format!("vj.transform.{name}Short")),
                f64::from(clip.crop[at]),
                (0.0, 1.0),
                0.0,
                move |value| {
                    Some(VjOp::ClipCrop {
                        clip: clip_id.clone(),
                        edge,
                        value: value as f32,
                    })
                },
            )
            .percent()
        };
        out.push(Row::numbers(
            format!("{id}/crop-a"),
            Word::key("vj.transform.crop"),
            vec![
                edge(CropEdge::Left, 0, "left"),
                edge(CropEdge::Top, 1, "top"),
            ],
        ));
        out.push(Row::numbers(
            format!("{id}/crop-b"),
            Word::key("vj.transform.crop"),
            vec![
                edge(CropEdge::Right, 2, "right"),
                edge(CropEdge::Bottom, 3, "bottom"),
            ],
        ));
    }
    out
}

// ---- Clip ----

const DIRECTIONS: [(Direction, &str); 4] = [
    (Direction::Reverse, "reverse"),
    (Direction::Pause, "pause"),
    (Direction::Forward, "forward"),
    (Direction::Random, "random"),
];

/// The place of the random slices in `DIRECTIONS`.
const RANDOM: usize = 3;

const DIRECTION_ICONS: &[&str] = &["play-back", "pause", "play", "shuffle"];

const PLAYBACKS: [(Playback, &str); 3] = [
    (Playback::Loop, "loop"),
    (Playback::Once, "once"),
    (Playback::PingPong, "pingPong"),
];

/// A countdown only runs or waits, and never goes back.
const COUNTDOWN_DIRECTIONS: [(Direction, &str); 2] =
    [(Direction::Pause, "pause"), (Direction::Forward, "forward")];

/// An animated text can also stay once it is in.
const TEXT_PLAYBACKS: [(Playback, &str); 4] = [
    (Playback::Loop, "loop"),
    (Playback::Hold, "hold"),
    (Playback::Once, "once"),
    (Playback::PingPong, "pingPong"),
];

const COUNTDOWN_PLAYBACKS: [(Playback, &str); 3] = [
    (Playback::Hold, "hold"),
    (Playback::Once, "once"),
    (Playback::Loop, "loop"),
];

const FITS: [(VideoFit, &str); 4] = [
    (VideoFit::Fit, "fit"),
    (VideoFit::Fill, "fill"),
    (VideoFit::Stretch, "stretch"),
    (VideoFit::None, "none"),
];

/// A clip's fit: its layer's first, then the four fits.
const CLIP_FITS: [(Option<VideoFit>, &str); 5] = [
    (None, "inherit"),
    (Some(VideoFit::Fit), "fit"),
    (Some(VideoFit::Fill), "fill"),
    (Some(VideoFit::Stretch), "stretch"),
    (Some(VideoFit::None), "none"),
];

fn transport(clip: &Clip, timed: bool, heavy: bool, heard: bool) -> Vec<Row> {
    let id = clip.id.clone();
    let mut out = vec![
        section(&format!("{id}/transport"), "vj.transport.title"),
        Row::new(
            format!("{id}/strip"),
            Word::key("vj.transport.bar"),
            Control::Transport,
        ),
    ];
    let countdown = clip.is_countdown();
    if countdown {
        out.push(Row::note(
            format!("{id}/countdown"),
            Word::key("vj.transport.countdown"),
        ));
    }
    if timed && !countdown {
        out.push(duration(clip, "vj.transport.durationHint"));
    }
    out.push(if countdown {
        direction(clip, clip.direction, &COUNTDOWN_DIRECTIONS).icons(&["pause", "play"])
    } else {
        direction(clip, clip.direction, &DIRECTIONS).icons(DIRECTION_ICONS)
    });
    if !countdown {
        out.extend(pace(clip, timed, heavy, heard));
    }
    out.push(cues(clip));
    out
}

fn duration(clip: &Clip, hint: &'static str) -> Row {
    let clip_id = clip.id.clone();
    Row::numbers(
        format!("{}/duration", clip.id),
        Word::key("vj.transport.duration"),
        vec![
            Number::new(
                Word::raw("⏱"),
                f64::from(clip.duration),
                (0.1, 3600.0),
                10.0,
                move |value| {
                    Some(VjOp::ClipDuration {
                        clip: clip_id.clone(),
                        value: value as f32,
                    })
                },
            )
            .unit("s", 1)
            .step(1.0)
            .by_ratio(),
        ],
    )
    .hint(Word::key(hint))
}

/// The transport of a clip made of particles, which has no strip as it has no end: the same buttons turn its flow round
/// or hold it, `now` being how it goes, and it has no slices to play at random.
fn flow_transport(clip: &Clip, now: Direction) -> Vec<Row> {
    vec![
        section(&format!("{}/transport", clip.id), "vj.transport.title"),
        duration(clip, "vj.transport.autopilotHint"),
        direction(clip, now, &DIRECTIONS)
            .icons(DIRECTION_ICONS)
            .off(&[RANDOM]),
        speed(clip),
    ]
}

/// Which way the clip plays, `now` being the one shown as chosen.
fn direction(clip: &Clip, now: Direction, ways: &[(Direction, &str)]) -> Row {
    let clip_id = clip.id.clone();
    segments(
        format!("{}/direction", clip.id),
        "vj.transport.direction",
        &keyed("vj.transport.direction", ways),
        now,
        move |direction| VjOp::ClipDirection {
            clip: clip_id.clone(),
            direction,
        },
    )
}

fn speed(clip: &Clip) -> Row {
    let clip_id = clip.id.clone();
    Row::numbers(
        format!("{}/speed", clip.id),
        Word::key("vj.transport.speed"),
        vec![
            Number::new(
                Word::raw("×"),
                f64::from(clip.speed),
                (f64::from(MIN_SPEED), f64::from(MAX_SPEED)),
                1.0,
                move |value| {
                    Some(VjOp::ClipSpeed {
                        clip: clip_id.clone(),
                        value: value as f32,
                    })
                },
            )
            .unit("×", 2)
            .step(0.05)
            .mapped(Target::ClipSpeed {
                clip: clip.id.clone(),
            }),
        ],
    )
}

/// How fast the clip plays and which part of it: what a countdown, which lasts its time, does not have.
fn pace(clip: &Clip, timed: bool, heavy: bool, heard: bool) -> Vec<Row> {
    let id = clip.id.clone();
    let mut out = Vec::new();
    // Reverse, fast and random play of a long-GOP clip decode forward from a keyframe for a picture.
    let seeks = matches!(clip.direction, Direction::Reverse | Direction::Random);
    if heavy && (seeks || clip.speed >= 2.0) {
        out.push(Row::note(
            format!("{id}/heavy"),
            Word::key("vj.transport.heavyCodec"),
        ));
        out.push(Row::new(
            format!("{id}/heavy-convert"),
            Word::key("vj.convert.open"),
            Control::Buttons(vec![Button::text(
                "HAP",
                Word::key("vj.convert.open"),
                Do::ConvertHap(clip.asset.clone()),
            )]),
        ));
    }
    let beats = matches!(clip.tempo, Tempo::Beats { .. });
    let mut speed = speed(clip);
    if beats {
        speed = speed.hint(Word::key("vj.transport.speedOff"));
    }
    out.push(speed);
    let clip_id = id.clone();
    // A generator or a picture has no tempo of its own to follow. A length in beats is not offered, but a clip that
    // came with one shows it, so that it can be left.
    let picks: Vec<Pace> = [Pace::Free]
        .into_iter()
        .chain((!timed).then_some(Pace::Sync))
        .chain(match clip.tempo {
            Tempo::Beats { beats } => Some(Pace::Beats(beats)),
            _ => None,
        })
        .collect();
    let current = match clip.tempo {
        Tempo::Free => Pace::Free,
        Tempo::Sync { .. } => Pace::Sync,
        Tempo::Beats { beats } => Pace::Beats(beats),
    };
    if picks.len() > 1 {
        out.push(
            segments(
                format!("{id}/tempo"),
                "vj.transport.tempo",
                &picks
                    .iter()
                    .map(|pace| {
                        (
                            *pace,
                            match pace {
                                Pace::Free => Word::key("vj.transport.free"),
                                Pace::Sync => Word::key("vj.transport.sync"),
                                Pace::Beats(b) => Word::raw(b.to_string()),
                            },
                        )
                    })
                    .collect::<Vec<_>>(),
                current,
                move |pace| VjOp::ClipTempo {
                    clip: clip_id.clone(),
                    tempo: match pace {
                        Pace::Free => Tempo::Free,
                        // The backend fills in the video's tempo.
                        Pace::Sync => Tempo::Sync { centi_bpm: 0 },
                        Pace::Beats(beats) => Tempo::Beats { beats },
                    },
                },
            )
            .hint(Word::key("vj.transport.tempoHint")),
        );
    }
    if heard && !timed && !clip.audio_removed {
        let clip_id = id.clone();
        out.push(
            flag(
                format!("{id}/keepPitch"),
                "vj.transport.keepPitch",
                clip.keep_pitch,
                move |on| VjOp::ClipKeepPitch {
                    clip: clip_id.clone(),
                    on,
                },
            )
            .hint(Word::key("vj.transport.keepPitchHint")),
        );
    }
    // The region as two numbers, in percent of the clip's length.
    let region = |end: bool| {
        let clip_id = id.clone();
        let (start, stop) = (clip.region.start, clip.region.end);
        Number::new(
            Word::key(if end {
                "vj.transport.out"
            } else {
                "vj.transport.in"
            }),
            f64::from(if end { stop } else { start }),
            (0.0, 1.0),
            if end { 1.0 } else { 0.0 },
            move |value| {
                let value = value as f32;
                let (start, end) = if end { (start, value) } else { (value, stop) };
                Some(VjOp::ClipRegion {
                    clip: clip_id.clone(),
                    start,
                    end,
                })
            },
        )
        .unit("%", 1)
        .scaled(100.0)
    };
    out.push(Row::numbers(
        format!("{id}/region"),
        Word::key("vj.transport.region"),
        vec![region(false), region(true)],
    ));
    out
}

fn cues(clip: &Clip) -> Row {
    let id = &clip.id;
    let cues = (0..clip.cues.len())
        .map(|index| {
            let set = clip.cues[index].is_some();
            let n = index + 1;
            let mut button = Button::text(
                &n.to_string(),
                Word::with(
                    if set {
                        "vj.transport.cue.jump"
                    } else {
                        "vj.transport.cue.set"
                    },
                    n,
                ),
                if set {
                    Do::Jump {
                        clip: id.clone(),
                        index,
                    }
                } else {
                    Do::SetCue {
                        clip: id.clone(),
                        index,
                    }
                },
            )
            .on(set);
            if set {
                button.alt = Some(Do::Edit(VjOp::ClipCue {
                    clip: id.clone(),
                    index,
                    position: None,
                }));
            }
            button
        })
        .collect();
    Row::new(
        format!("{id}/cues"),
        Word::key("vj.transport.cues"),
        Control::Buttons(cues),
    )
}

fn clip(vj: &Vj, videos: &[VideoAsset], focus: &Focus<'_>, state: &State) -> Vec<Row> {
    let Some((layer, clip)) = focus.clip.and_then(|id| vj.find_clip(id)) else {
        return empty("vj.inspector.noClip");
    };
    let id = clip.id.clone();
    let video = videos.iter().find(|video| video.id == clip.asset);
    let still = video.is_some_and(|video| {
        media_kind(Path::new(&video.file)).or_else(|| media_kind(Path::new(&video.name)))
            == Some(MediaKind::Image)
    });
    // Heard and not seen: it has nothing to size, place or put effects on.
    let sound = video.is_some_and(VideoAsset::is_sound);
    let endless = clip.generator.as_ref().is_some_and(Generator::is_endless);
    let flows = vj.flows(clip);
    let mut out = Vec::new();
    if flows {
        out.extend(flow_transport(clip, vj.motion(clip).direction));
    } else if !endless {
        let heavy = state.heavy.contains(&clip.asset);
        let timed = clip.generator.is_some() || still;
        out.extend(transport(clip, timed, heavy, state.heard));
    }
    out.push(section(&format!("{id}/properties"), "vj.inspector.clip"));
    let mut unnamed = clip.clone();
    unnamed.name = None;
    let clip_id = id.clone();
    out.push(text_row(
        format!("{id}/name"),
        "vj.clip.name",
        clip.name.clone().unwrap_or_default(),
        clip_word(&grid::clip_label(&unnamed, videos, &vj.graphs)),
        move |name| VjOp::RenameClip {
            clip: clip_id.clone(),
            name,
        },
    ));
    if clip.generator.is_none()
        && !still
        && let Some(video) = video
    {
        let asset = video.id.clone();
        out.push(
            text_row(
                format!("{id}/sourceBpm"),
                "vj.clip.sourceBpm",
                video.bpm.map(|bpm| bpm.to_string()).unwrap_or_default(),
                Word::raw("—"),
                move |value| VjOp::SetVideoBpm {
                    asset: asset.clone(),
                    value,
                },
            )
            .hint(Word::key("vj.clip.sourceBpmHint")),
        );
        out.push(Row::new(
            format!("{id}/sourceBpmDetect"),
            Word::key("vj.clip.sourceBpm"),
            Control::Buttons(vec![Button::icon(
                "wave",
                "vj.clip.detectBpm",
                Do::DetectBpm(video.id.clone()),
            )]),
        ));
    }
    let clip_id = id.clone();
    out.push(
        segments(
            format!("{id}/trigger"),
            "vj.clip.trigger",
            &keyed(
                "vj.trigger",
                &[
                    (Trigger::Normal, "normal"),
                    (Trigger::Piano, "piano"),
                    (Trigger::Toggle, "toggle"),
                ],
            ),
            clip.trigger,
            move |trigger| VjOp::ClipTrigger {
                clip: clip_id.clone(),
                trigger,
            },
        )
        .icons(&["play", "piano", "power"]),
    );
    let clip_id = id.clone();
    out.push(
        flag(
            format!("{id}/ignoreColumn"),
            "vj.clip.ignoreColumn",
            clip.ignore_column,
            move |on| VjOp::ClipIgnoreColumn {
                clip: clip_id.clone(),
                on,
            },
        )
        .hint(Word::key("vj.clip.ignoreColumnHint")),
    );
    let clip_id = id.clone();
    out.push(
        text_row(
            format!("{id}/transition"),
            "vj.clip.transition",
            clip.transition
                .map(|seconds| seconds.to_string())
                .unwrap_or_default(),
            Word::raw(layer.transition.to_string()),
            move |value| VjOp::ClipTransition {
                clip: clip_id.clone(),
                value,
            },
        )
        .hint(Word::key("vj.clip.transitionHint")),
    );
    let clip_id = id.clone();
    out.push(
        text_row(
            format!("{id}/timecode"),
            "vj.clip.timecode",
            clip.timecode.clone().unwrap_or_default(),
            Word::raw("--:--:--:--"),
            move |value| VjOp::ClipTimecode {
                clip: clip_id.clone(),
                value,
            },
        )
        .hint(Word::key("vj.clip.timecodeHint")),
    );
    if !endless && !flows {
        let clip_id = id.clone();
        let (playbacks, icons): (&[_], &'static [_]) = if clip.is_countdown() {
            (&COUNTDOWN_PLAYBACKS, &["hold", "play-once", "loop"])
        } else if matches!(clip.generator, Some(Generator::AnimatedText { .. })) {
            (&TEXT_PLAYBACKS, &["loop", "hold", "play-once", "ping-pong"])
        } else {
            (&PLAYBACKS, &["loop", "play-once", "ping-pong"])
        };
        out.push(
            segments(
                format!("{id}/playback"),
                "vj.clip.playback",
                &keyed("vj.playback", playbacks),
                clip.playback,
                move |playback| VjOp::ClipPlayback {
                    clip: clip_id.clone(),
                    playback,
                },
            )
            .icons(icons),
        );
    }
    // A live input's picture has a shape of its own, as a video's; any other generator fills the composition.
    if !sound && matches!(clip.generator, None | Some(Generator::LiveInput { .. })) {
        let clip_id = id.clone();
        out.push(
            segments(
                format!("{id}/fit"),
                "vj.clip.fit",
                &keyed("vj.fit", &CLIP_FITS),
                clip.fit,
                move |fit| VjOp::ClipFit {
                    clip: clip_id.clone(),
                    fit,
                },
            )
            .icons(&[
                "layers",
                "fit-inside",
                "fit-fill",
                "fit-stretch",
                "fit-original",
            ]),
        );
    }
    if let Some(generator) = &clip.generator {
        let mut settings =
            generator_rows(clip, generator, &Rc::new(vj.master_colours.clone()), state);
        settings.extend(graph::clip(vj, videos, clip, state));
        if !settings.is_empty() {
            out.push(section(
                &format!("{id}/generator-section"),
                "vj.inspector.generator",
            ));
            out.extend(settings);
        }
    }
    if !sound {
        out.extend(transform(&Holder::Clip(clip), state));
        out.extend(stack(
            vj,
            &EffectTarget::Clip(id.clone()),
            &clip.effects,
            clip.effects_wet,
            state,
        ));
    }
    out.extend(dashboard::rows(
        vj,
        videos,
        &Scope::Clip { clip: id },
        &clip.dashboard,
        state,
    ));
    out
}

// ---- Layer ----

const MASKS: [(MaskBy, &str); 2] = [(MaskBy::Luminance, "luminance"), (MaskBy::Shape, "shape")];

const AUTOPILOTS: [(Autopilot, &str); 4] = [
    (Autopilot::Off, "off"),
    (Autopilot::Previous, "previous"),
    (Autopilot::Next, "next"),
    (Autopilot::Random, "random"),
];

/// The faders of a layer, each with what modulates it.
fn level(layer: &Layer, field: &'static str, tag: &str, label: &str, state: &State) -> Vec<Row> {
    let id = layer.id.clone();
    let value = match field {
        "master" => layer.master,
        "opacity" => layer.opacity,
        _ => layer.volume,
    };
    let layer_id = id.clone();
    let number = Number::new(
        Word::raw(tag),
        f64::from(value),
        (0.0, 1.0),
        1.0,
        move |value| {
            let (layer, value) = (layer_id.clone(), value as f32);
            Some(match field {
                "master" => VjOp::LayerMaster { layer, value },
                "opacity" => VjOp::LayerOpacity { layer, value },
                _ => VjOp::LayerVolume { layer, value },
            })
        },
    )
    .percent();
    let modulated = Some((
        ModTarget::Layer {
            layer: id.clone(),
            field: field.into(),
        },
        layer.modulation.get(field).copied(),
        Range::new(0.0, 1.0, 100.0, "%", 0).starting(modulation::start_range("layer", field)),
    ));
    number_row(
        format!("{id}/{field}"),
        Word::key(label),
        vec![(number, modulated)],
        state,
    )
}

fn layer(vj: &Vj, videos: &[VideoAsset], focus: &Focus<'_>, state: &State) -> Vec<Row> {
    let found = focus
        .layer
        .and_then(|id| vj.layers.iter().find(|layer| layer.id == id))
        .or_else(|| {
            focus
                .clip
                .and_then(|id| vj.find_clip(id))
                .map(|(layer, _)| layer)
        });
    let Some(layer) = found else {
        return empty("vj.inspector.noLayer");
    };
    let id = layer.id.clone();
    let mut out = vec![section(&format!("{id}/properties"), "vj.inspector.layer")];
    let layer_id = id.clone();
    out.push(text_row(
        format!("{id}/name"),
        "vj.layer.name",
        layer.name.clone().unwrap_or_default(),
        layer_word(
            vj,
            &Layer {
                name: None,
                ..layer.clone()
            },
        ),
        move |name| VjOp::RenameLayer {
            layer: layer_id.clone(),
            name,
        },
    ));
    let layer_id = id.clone();
    out.push(layer_select(
        format!("{id}/source"),
        "vj.layer.source",
        "vj.layer.ownClips",
        vj,
        &id,
        layer.source_layer.as_ref(),
        move |source| VjOp::LayerSource {
            layer: layer_id.clone(),
            source,
        },
    ));
    let layer_id = id.clone();
    out.push(layer_select(
        format!("{id}/mask"),
        "vj.layer.mask",
        "vj.layer.noMask",
        vj,
        &id,
        layer.mask_layer.as_ref(),
        move |mask| VjOp::LayerMask {
            layer: layer_id.clone(),
            mask,
        },
    ));
    if layer.mask_layer.is_some() {
        let layer_id = id.clone();
        out.push(segments(
            format!("{id}/maskBy"),
            "vj.layer.maskBy",
            &keyed("vj.layer.maskBy", &MASKS),
            layer.mask_by,
            move |by| VjOp::LayerMaskBy {
                layer: layer_id.clone(),
                by,
            },
        ));
    }
    let layer_id = id.clone();
    out.push(
        segments(
            format!("{id}/fit"),
            "vj.layer.fit",
            &keyed("vj.fit", &FITS),
            layer.fit,
            move |fit| VjOp::LayerFit {
                layer: layer_id.clone(),
                fit,
            },
        )
        .icons(&["fit-inside", "fit-fill", "fit-stretch", "fit-original"]),
    );
    let layer_id = id.clone();
    out.push(flag(
        format!("{id}/routeOnly"),
        "vj.layer.routeOnly",
        layer.route_only,
        move |enabled| VjOp::LayerRouteOnly {
            layer: layer_id.clone(),
            enabled,
        },
    ));
    let (blend_pick, transition_pick) = (Pick::of(layer), Pick::of_transition(layer));
    let mixer = |pick: &Pick| match pick {
        Pick::Mixer(id) => vec![id.clone()],
        _ => Vec::new(),
    };
    let blend_mixers = mixer(&blend_pick);
    let blend_mixers: Vec<&str> = blend_mixers.iter().map(String::as_str).collect();
    let layer_id = id.clone();
    out.push(blend_select(
        format!("{id}/blend"),
        "vj.layer.blend",
        grid::blend_rows(&vj.graphs, &blend_mixers),
        &blend_pick,
        move |row| grid::blend_edit(&layer_id, row),
    ));
    out.extend(graph::layer(vj, layer, state));
    let transition_mixers = mixer(&transition_pick);
    let transition_mixers: Vec<&str> = transition_mixers.iter().map(String::as_str).collect();
    let own = layer.clone();
    out.push(blend_select(
        format!("{id}/transitionEffect"),
        "vj.layer.transitionEffect",
        grid::transition_rows(&vj.graphs, &transition_mixers),
        &transition_pick,
        move |row| grid::transition_edit(&own, row),
    ));
    out.extend(graph::transition(vj, layer, state));
    let layer_id = id.clone();
    out.push(
        segments(
            format!("{id}/autopilot"),
            "vj.layer.autopilot",
            &keyed("vj.autopilot", &AUTOPILOTS),
            layer.autopilot,
            move |mode| VjOp::LayerAutopilot {
                layer: layer_id.clone(),
                mode,
            },
        )
        .icons(&["off", "skip-back", "skip-forward", "shuffle"])
        .mapped(Target::LayerAutopilot { layer: id.clone() }),
    );
    let layer_id = id.clone();
    out.push(Row::numbers(
        format!("{id}/transition"),
        Word::key("vj.layer.transition"),
        vec![
            Number::new(
                Word::raw("T"),
                f64::from(layer.transition),
                (0.0, f64::from(MAX_TRANSITION)),
                0.0,
                move |value| {
                    Some(VjOp::LayerTransition {
                        layer: layer_id.clone(),
                        value: value as f32,
                    })
                },
            )
            .unit("s", 1)
            .step(0.1),
        ],
    ));
    out.push(Row::new(
        format!("{id}/kind"),
        Word::key("vj.layer.kind"),
        Control::Value(Word::key(if layer.global {
            "vj.layer.kindGlobal"
        } else {
            "vj.layer.kindDeck"
        })),
    ));
    out.extend(level(layer, "master", "M", "vj.fader.master", state));
    out.extend(level(layer, "volume", "A", "vj.fader.audio", state));
    out.extend(level(layer, "opacity", "V", "vj.fader.video", state));
    out.extend(transform(&Holder::Layer(layer), state));
    out.extend(stack(
        vj,
        &EffectTarget::Layer(id.clone()),
        &layer.effects,
        layer.effects_wet,
        state,
    ));
    out.extend(dashboard::rows(
        vj,
        videos,
        &Scope::Layer { layer: id },
        &layer.dashboard,
        state,
    ));
    out
}

// ---- Group and composition ----

fn group(vj: &Vj, state: &State) -> Vec<Row> {
    let Some(group) = state
        .group
        .as_ref()
        .and_then(|id| vj.groups.iter().find(|group| group.id == *id))
    else {
        return empty("vj.inspector.noGroup");
    };
    group_rows(vj, group, state)
}

fn group_rows(vj: &Vj, group: &Group, state: &State) -> Vec<Row> {
    let id = group.id.clone();
    let number = vj.groups.iter().position(|g| g.id == id).unwrap_or(0) + 1;
    let mut out = vec![section(&format!("{id}/properties"), "vj.inspector.group")];
    let group_id = id.clone();
    out.push(text_row(
        format!("{id}/name"),
        "vj.group.name",
        group.name.clone().unwrap_or_default(),
        Word::with("vj.group.default", number),
        move |name| VjOp::RenameGroup {
            group: group_id.clone(),
            name,
        },
    ));
    let pick = Pick::of_group(group);
    let mixers = match &pick {
        Pick::Mixer(id) => vec![id.as_str()],
        _ => Vec::new(),
    };
    let group_id = id.clone();
    out.push(blend_select(
        format!("{id}/blend"),
        "vj.layer.blend",
        grid::blend_rows(&vj.graphs, &mixers),
        &pick,
        move |row| grid::group_blend_edit(&group_id, row),
    ));
    out.extend(graph::group(vj, group, state));
    for (field, tag, label, value) in [
        ("master", "M", "vj.fader.master", group.master),
        ("opacity", "V", "vj.fader.video", group.opacity),
    ] {
        let group_id = id.clone();
        let number = Number::new(
            Word::raw(tag),
            f64::from(value),
            (0.0, 1.0),
            1.0,
            move |value| {
                let (group, value) = (group_id.clone(), value as f32);
                Some(if field == "master" {
                    VjOp::GroupMaster { group, value }
                } else {
                    VjOp::GroupOpacity { group, value }
                })
            },
        )
        .percent();
        let modulated = Some((
            ModTarget::Group {
                group: id.clone(),
                field: field.into(),
            },
            group.modulation.get(field).copied(),
            // As the fader of the same name of a layer.
            Range::new(0.0, 1.0, 100.0, "%", 0).starting(modulation::start_range("layer", field)),
        ));
        out.extend(number_row(
            format!("{id}/{field}"),
            Word::key(label),
            vec![(number, modulated)],
            state,
        ));
    }
    out.push(Row::note(format!("{id}/note"), Word::key("vj.group.note")));
    out.extend(stack(
        vj,
        &EffectTarget::Group(id),
        &group.effects,
        group.effects_wet,
        state,
    ));
    out
}

/// The master colours of the grid: each with its name and colour, and a button that adds one. The fields of effects
/// and generators follow them from their palette.
fn masters(vj: &Vj, open: &std::collections::HashSet<String>) -> Vec<Row> {
    let mut out = vec![section("masters", "vj.inspector.masters")];
    for master in &vj.master_colours {
        let id = format!("masters/{}", master.id);
        let remove = Button::icon(
            "close",
            "vj.master.remove",
            Do::Edit(VjOp::MasterColourRemove {
                id: master.id.clone(),
            }),
        );
        out.push(
            Row::head(
                id.clone(),
                Word::raw(&master.name),
                Head {
                    buttons: vec![remove],
                    ..Head::default()
                },
            )
            .deep(),
        );
        let name_of = master.id.clone();
        out.push(text_row(
            format!("{id}/name"),
            "vj.master.name",
            master.name.clone(),
            Word::key("vj.master.name"),
            move |name| VjOp::MasterColourRename {
                id: name_of.clone(),
                name,
            },
        ));
        let colour_of = master.id.clone();
        let set: super::Setter<String> = Rc::new(move |colour| {
            Some(VjOp::MasterColourSet {
                id: colour_of.clone(),
                colour,
            })
        });
        out.extend(colour::colour_rows(
            &format!("{id}/colour"),
            Word::key("vj.master.colour"),
            &ColourOwner::Master {
                master: master.id.clone(),
            },
            &master.colour,
            &set,
            None,
            open,
        ));
    }
    // The first number no master has, so that the id stays the same until a master is added.
    let free = (1..)
        .map(|n| format!("m{n}"))
        .find(|id| vj.master(id).is_none())
        .unwrap_or_default();
    out.push(Row::new(
        "masters/new",
        Word::raw(""),
        Control::Buttons(vec![
            Button::text(
                "",
                Word::key("vj.master.add"),
                Do::Edit(VjOp::MasterColourAdd {
                    id: free,
                    name: format!("Master {}", vj.master_colours.len() + 1),
                    colour: "#ffffff".into(),
                }),
            )
            .disabled(vj.master_colours.len() >= xhape_project::vj::MAX_MASTERS),
        ]),
    ));
    out
}

fn composition(vj: &Vj, state: &State) -> Vec<Row> {
    let mut out = vec![Row::note(
        "composition/note",
        Word::key("vj.composition.note"),
    )];
    out.extend(masters(vj, &state.open));
    out.extend(graph::composition(vj));
    out.extend(stack(
        vj,
        &EffectTarget::Composition,
        &vj.composition_effects,
        vj.composition_effects_wet,
        state,
    ));
    out
}
