//! The modulation of a number (an LFO or the sound moving it between a minimum and a maximum): the button on
//! the number and the rows under it. The shapes, bands, limits and what a new one starts as are the backend's
//! (`xhape_project::vj_modulation`).

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::OnceLock;

use xhape_project::vj::{ModTarget, Modulation, VjOp};
use xhape_project::vj_effects::{BEAT_CYCLES, Pace, Sync};
use xhape_project::vj_modulation::{
    self, Band, Curve, Envelope, MAX_ENVELOPE, MAX_GAIN, MAX_POINTS, MAX_RATE, MAX_SMOOTHING,
    MIN_ENVELOPE, Run, Shape, Source,
};

use super::{Button, Choice, Control, Do, Mod, Number, Row, Word};

/// How a setting is counted, for the limits of its modulation.
#[derive(Debug, Clone, Copy)]
pub struct Range {
    pub lo: f64,
    pub hi: f64,
    /// Where a new modulation of it starts.
    pub start: (f64, f64),
    pub shown: f64,
    pub unit: &'static str,
    pub decimals: usize,
}

impl Range {
    pub fn new(lo: f32, hi: f32, shown: f64, unit: &'static str, decimals: usize) -> Self {
        Self {
            lo: f64::from(lo),
            hi: f64::from(hi),
            start: (f64::from(lo), f64::from(hi)),
            shown,
            unit,
            decimals,
        }
    }

    pub fn starting(mut self, start: Option<(f32, f32)>) -> Self {
        if let Some(start) = start {
            self.start = (f64::from(start.0), f64::from(start.1));
        }
        self
    }
}

/// What the backend says a new modulation is.
struct Catalog {
    start: Modulation,
    audio: Source,
    json: serde_json::Value,
}

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let json = vj_modulation::catalog();
        let take = |name: &str| json.get(name).cloned().unwrap_or_default();
        Catalog {
            start: serde_json::from_value(take("start")).unwrap_or(Modulation {
                source: Source::Lfo {
                    shape: Shape::Sine,
                    pace: Pace {
                        sync: Sync::Beats,
                        rate: 0.5,
                        beats: 1.0,
                    },
                    phase: 0.0,
                },
                min: 0.0,
                max: 1.0,
            }),
            audio: serde_json::from_value(take("audio")).unwrap_or(Source::Audio {
                band: Band::Low,
                gain: 1.0,
                attack: 0.02,
                release: 0.25,
            }),
            json,
        }
    })
}

/// Where a new modulation of the field `name` of `holder` (`layer`, `clip` or `generator`) starts, as the backend
/// lists it.
pub fn start_range(holder: &str, name: &str) -> Option<(f32, f32)> {
    let start = catalog().json.get(holder)?.get(name)?.get("start")?;
    Some((
        start.get(0)?.as_f64()? as f32,
        start.get(1)?.as_f64()? as f32,
    ))
}

/// What a modulation is set on, as the screen keeps its open rows by.
pub fn key(target: &ModTarget) -> String {
    match target {
        ModTarget::Effect { effect, param } => format!("e:{effect}:{param}"),
        ModTarget::Layer { layer, field } => format!("l:{layer}:{field}"),
        ModTarget::Clip { clip, field } => format!("c:{clip}:{field}"),
        ModTarget::Group { group, field } => format!("g:{group}:{field}"),
        ModTarget::LayerKnob { layer, knob } => format!("lk:{layer}:{knob}"),
        ModTarget::ClipKnob { clip, knob } => format!("ck:{clip}:{knob}"),
        ModTarget::Knob { knob } => format!("k:{knob}"),
    }
}

/// The button of a setting: lit while it is modulated.
pub fn button(
    target: &ModTarget,
    current: Option<&Modulation>,
    range: &Range,
    open: &HashSet<String>,
) -> Mod {
    let key = key(target);
    let mut start = catalog().start;
    start.min = range.start.0 as f32;
    start.max = range.start.1 as f32;
    Mod {
        on: current.is_some(),
        open: open.contains(&key),
        start: Some(VjOp::SetModulation {
            target: target.clone(),
            modulation: Some(start),
        }),
        key,
    }
}

fn set(target: &ModTarget, modulation: Option<Modulation>) -> Option<VjOp> {
    Some(VjOp::SetModulation {
        target: target.clone(),
        modulation,
    })
}

/// How long a cycle of `beats` is written, as a musician writes it: 1/4, 1/2, 1, 2...
pub fn beat_label(beats: f32) -> String {
    if beats < 1.0 {
        format!("1/{}", (1.0 / beats).round())
    } else {
        format!("{beats}")
    }
}

const SHAPES: [(Shape, &str); 7] = [
    (Shape::Sine, "sine"),
    (Shape::Triangle, "triangle"),
    (Shape::SawUp, "sawUp"),
    (Shape::SawDown, "sawDown"),
    (Shape::Square, "square"),
    (Shape::Random, "random"),
    (Shape::SmoothRandom, "smoothRandom"),
];

pub(super) const BANDS: [(Band, &str); 10] = [
    (Band::Low, "low"),
    (Band::Mid, "mid"),
    (Band::High, "high"),
    (Band::Level, "level"),
    (Band::Sub, "sub"),
    (Band::Bass, "bass"),
    (Band::LowMid, "lowMid"),
    (Band::HighMid, "highMid"),
    (Band::Presence, "presence"),
    (Band::Air, "air"),
];

fn words(prefix: &str, names: &[&str]) -> Vec<Word> {
    names
        .iter()
        .map(|name| Word::key(format!("{prefix}.{name}")))
        .collect()
}

fn number(
    tag: Word,
    value: f32,
    max: f32,
    default: f64,
    set: impl Fn(f32) -> Option<VjOp> + 'static,
) -> Number {
    Number::new(
        tag,
        f64::from(value),
        (0.0, f64::from(max)),
        default,
        move |v| set(v as f32),
    )
}

const RUNS: [(Run, &str); 3] = [
    (Run::Once, "once"),
    (Run::Loop, "loop"),
    (Run::Clip, "clip"),
];

/// The rows of an envelope: how it runs, how long it lasts and its keyframes, with buttons that add one and take
/// one away.
fn envelope_rows(
    id: &str,
    target: &ModTarget,
    modulation: Modulation,
    envelope: Envelope,
) -> Vec<Row> {
    let change = {
        let target = target.clone();
        Rc::new(move |envelope: Envelope| {
            set(
                &target,
                Some(Modulation {
                    source: Source::Envelope(envelope),
                    ..modulation
                }),
            )
        })
    };
    let row = |name: &str, label: Word, control: Control| {
        Row::new(format!("{id}/{name}"), label, control).deep()
    };
    let button = |label: &str, curve: Option<Curve>| {
        let edit = curve.and_then(|points| change(Envelope { points, ..envelope }));
        edit.map(|edit| Button::text("", Word::key(label), Do::Edit(edit)))
    };
    let pick = change.clone();
    let mut out = vec![
        row(
            "run",
            Word::key("vj.mod.run"),
            Control::Segments {
                options: words("vj.mod.run", &RUNS.map(|(_, name)| name)),
                current: RUNS
                    .iter()
                    .position(|(run, _)| *run == envelope.run)
                    .unwrap_or(0),
                pick: Rc::new(move |at| {
                    pick(Envelope {
                        run: RUNS.get(at)?.0,
                        ..envelope
                    })
                }),
            },
        )
        .icons(&["play-once", "loop", "video"]),
    ];
    if envelope.run != Run::Clip {
        let pick = change.clone();
        out.push(row(
            "sync",
            Word::key("vj.mod.lasts"),
            Control::Segments {
                options: words("vj.mod.lasts", &["seconds", "beats"]),
                current: usize::from(envelope.sync == Sync::Beats),
                pick: Rc::new(move |at| {
                    let sync = if at == 0 { Sync::Free } else { Sync::Beats };
                    pick(Envelope { sync, ..envelope })
                }),
            },
        ));
        let pick = change.clone();
        out.push(if envelope.sync == Sync::Free {
            let seconds = Number::new(
                Word::raw("↔"),
                f64::from(envelope.seconds),
                (f64::from(MIN_ENVELOPE), f64::from(MAX_ENVELOPE)),
                1.0,
                move |v| {
                    pick(Envelope {
                        seconds: v as f32,
                        ..envelope
                    })
                },
            );
            row(
                "seconds",
                Word::key("vj.mod.length"),
                Control::Numbers(vec![seconds.unit("s", 2).step(0.05)]),
            )
        } else {
            row(
                "beats",
                Word::key("vj.mod.length"),
                Control::Segments {
                    options: BEAT_CYCLES
                        .iter()
                        .map(|b| Word::raw(beat_label(*b)))
                        .collect(),
                    current: BEAT_CYCLES
                        .iter()
                        .position(|b| (*b - envelope.beats).abs() < 1e-3)
                        .unwrap_or(0),
                    pick: Rc::new(move |at| {
                        pick(Envelope {
                            beats: *BEAT_CYCLES.get(at)?,
                            ..envelope
                        })
                    }),
                },
            )
        });
    }
    let pick = change.clone();
    out.push(row(
        "smooth",
        Word::key("vj.mod.smooth"),
        Control::Flag {
            on: envelope.smooth,
            set: Rc::new(move |smooth| pick(Envelope { smooth, ..envelope })),
        },
    ));
    let points = envelope.points;
    let pick = change.clone();
    out.push(row(
        "curve",
        Word::raw(""),
        Control::Curve {
            curve: points,
            smooth: envelope.smooth,
            set: Rc::new(move |points| pick(Envelope { points, ..envelope })),
        },
    ));
    out.push(Row::note(format!("{id}/curveHint"), Word::key("vj.mod.curve.hint")).deep());
    for (at, [x, y]) in points.points().iter().copied().enumerate() {
        let coordinate = |tag: &str, value: f32, across: bool| {
            let pick = change.clone();
            number(Word::key(tag), value, 1.0, f64::from(value), move |v| {
                let to = if across { [v, y] } else { [x, v] };
                pick(Envelope {
                    points: points.moved(at, to)?,
                    ..envelope
                })
            })
            .percent()
        };
        out.push(row(
            &format!("point{at}"),
            Word::with("vj.mod.point", at + 1),
            Control::Numbers(vec![
                coordinate("vj.mod.point.time", x, true),
                coordinate("vj.mod.point.value", y, false),
            ]),
        ));
    }
    let mut buttons: Vec<Button> = Vec::new();
    if points.points().len() < MAX_POINTS {
        buttons.extend(button("vj.mod.point.add", points.with_point()));
    }
    // The last one goes: the others keep their numbers.
    let last = points.points().len() - 1;
    buttons.extend(button("vj.mod.point.remove", points.without_point(last)));
    out.push(row("points", Word::raw(""), Control::Buttons(buttons)));
    out
}

/// The rows under a modulated setting: its source, what the source does and the limits it moves between.
pub fn rows(id: &str, target: &ModTarget, modulation: Modulation, range: &Range) -> Vec<Row> {
    let cat = catalog();
    let source = {
        let target = target.clone();
        Rc::new(move |source: Source| {
            set(
                &target,
                Some(Modulation {
                    source,
                    ..modulation
                }),
            )
        })
    };
    let row = |name: &str, label: &str, control: Control| {
        Row::new(format!("{id}/{name}"), Word::key(label), control).deep()
    };
    let mut out = Vec::new();
    let current = match modulation.source {
        Source::Lfo { .. } => 0,
        Source::Audio { .. } => 1,
        Source::Envelope(_) => 2,
    };
    out.push(row(
        "source",
        "vj.mod.source",
        Control::Segments {
            options: words("vj.mod.source", &["lfo", "audio", "envelope", "off"]),
            current,
            pick: {
                let target = target.clone();
                let starts = [
                    cat.start.source,
                    cat.audio,
                    Source::Envelope(Envelope::default()),
                ];
                Rc::new(move |at| {
                    let Some(start) = starts.get(at) else {
                        return set(&target, None);
                    };
                    (at != current)
                        .then(|| {
                            set(
                                &target,
                                Some(Modulation {
                                    source: *start,
                                    ..modulation
                                }),
                            )
                        })
                        .flatten()
                })
            },
        },
    ));
    match modulation.source {
        Source::Lfo { shape, pace, phase } => {
            let change = source.clone();
            out.push(row(
                "shape",
                "vj.mod.shape",
                Control::Select {
                    options: SHAPES
                        .iter()
                        .map(|(_, name)| Choice {
                            word: Word::key(format!("vj.mod.shape.{name}")),
                            heading: false,
                        })
                        .collect(),
                    current: SHAPES.iter().position(|(s, _)| *s == shape),
                    pick: Rc::new(move |at| {
                        change(Source::Lfo {
                            shape: SHAPES.get(at)?.0,
                            pace,
                            phase,
                        })
                    }),
                },
            ));
            let change = source.clone();
            out.push(row(
                "pace",
                "vj.mod.pace",
                Control::Segments {
                    options: words("vj.effect.param.sync", &["free", "beats"]),
                    current: usize::from(pace.sync == Sync::Beats),
                    pick: Rc::new(move |at| {
                        let sync = if at == 0 { Sync::Free } else { Sync::Beats };
                        change(Source::Lfo {
                            shape,
                            pace: Pace { sync, ..pace },
                            phase,
                        })
                    }),
                },
            ));
            if pace.sync == Sync::Free {
                let change = source.clone();
                out.push(row(
                    "rate",
                    "vj.mod.rate",
                    Control::Numbers(vec![
                        number(Word::raw("↔"), pace.rate, MAX_RATE, 0.5, move |v| {
                            change(Source::Lfo {
                                shape,
                                pace: Pace { rate: v, ..pace },
                                phase,
                            })
                        })
                        .unit("Hz", 2)
                        .step(0.01),
                    ]),
                ));
            } else {
                let change = source.clone();
                out.push(row(
                    "beats",
                    "vj.mod.beats",
                    Control::Segments {
                        options: BEAT_CYCLES
                            .iter()
                            .map(|b| Word::raw(beat_label(*b)))
                            .collect(),
                        current: BEAT_CYCLES
                            .iter()
                            .position(|b| (*b - pace.beats).abs() < 1e-3)
                            .unwrap_or(0),
                        pick: Rc::new(move |at| {
                            change(Source::Lfo {
                                shape,
                                pace: Pace {
                                    beats: *BEAT_CYCLES.get(at)?,
                                    ..pace
                                },
                                phase,
                            })
                        }),
                    },
                ));
            }
            let change = source.clone();
            out.push(row(
                "phase",
                "vj.mod.phase",
                Control::Numbers(vec![
                    number(Word::raw("↔"), phase, 1.0, 0.0, move |v| {
                        change(Source::Lfo {
                            shape,
                            pace,
                            phase: v,
                        })
                    })
                    .percent(),
                ]),
            ));
        }
        // Its rows are below: they have buttons, which name an edit instead of a change.
        Source::Envelope(_) => {}
        Source::Audio {
            band,
            gain,
            attack,
            release,
        } => {
            let change = source.clone();
            out.push(row(
                "band",
                "vj.mod.band",
                Control::Select {
                    options: words("vj.mod.band", &BANDS.map(|(_, name)| name))
                        .into_iter()
                        .map(|word| Choice {
                            word,
                            heading: false,
                        })
                        .collect(),
                    current: BANDS.iter().position(|(b, _)| *b == band),
                    pick: Rc::new(move |at| {
                        change(Source::Audio {
                            band: BANDS.get(at)?.0,
                            gain,
                            attack,
                            release,
                        })
                    }),
                },
            ));
            let change = source.clone();
            out.push(row(
                "gain",
                "vj.mod.gain",
                Control::Numbers(vec![
                    number(Word::raw("×"), gain, MAX_GAIN, 1.0, move |v| {
                        change(Source::Audio {
                            band,
                            gain: v,
                            attack,
                            release,
                        })
                    })
                    .step(0.05),
                ]),
            ));
            let (on_attack, on_release) = (source.clone(), source.clone());
            out.push(row(
                "smoothing",
                "vj.mod.smoothing",
                Control::Numbers(vec![
                    number(
                        Word::key("vj.mod.attack"),
                        attack,
                        MAX_SMOOTHING,
                        0.02,
                        move |v| {
                            on_attack(Source::Audio {
                                band,
                                gain,
                                attack: v,
                                release,
                            })
                        },
                    )
                    .unit("s", 2)
                    .step(0.01),
                    number(
                        Word::key("vj.mod.release"),
                        release,
                        MAX_SMOOTHING,
                        0.25,
                        move |v| {
                            on_release(Source::Audio {
                                band,
                                gain,
                                attack,
                                release: v,
                            })
                        },
                    )
                    .unit("s", 2)
                    .step(0.01),
                ]),
            ));
        }
    }
    if let Source::Envelope(envelope) = modulation.source {
        out.extend(envelope_rows(id, target, modulation, envelope));
    }
    let bound = |max: bool| {
        let target = target.clone();
        let (tag, value, default) = if max {
            ("vj.mod.max", modulation.max, range.start.1)
        } else {
            ("vj.mod.min", modulation.min, range.start.0)
        };
        let mut number = Number::new(
            Word::key(tag),
            f64::from(value),
            (range.lo, range.hi),
            default,
            move |v| {
                let mut next = modulation;
                if max {
                    next.max = v as f32;
                } else {
                    next.min = v as f32;
                }
                set(&target, Some(next))
            },
        );
        number.shown = range.shown;
        number.unit = range.unit.into();
        number.decimals = range.decimals;
        number
    };
    out.push(row(
        "between",
        "vj.mod.between",
        Control::Numbers(vec![bound(false), bound(true)]),
    ));
    out
}
