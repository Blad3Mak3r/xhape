//! The settings of an effect or of a generator as rows, each drawn as its description says (a number with its
//! range and unit, a choice, a colour, a switch, a text). The effect catalogue is the backend's
//! (`xhape_project::vj_effects::catalog`); a generator's numbers come from its own table
//! (`xhape_project::generator::NUMBERS`), so no range lives here.

use std::collections::HashSet;
use std::rc::Rc;

use crate::luts::LutFile;
use serde_json::{Map, Value};
use xhape_project::generator::{
    self, ClockTime, LiveSource, SpectrumStyle, TextEntrance, TextMotion,
};
use xhape_project::lut::Lut;
use xhape_project::mapping::VideoScreen;
use xhape_project::vj::{Clip, Effect, Generator, MasterColour, ModTarget, Modulation, Vj, VjOp};
use xhape_project::vj_effects::{EffectKind, ParamSpec};
use xhape_project::vj_mapping::{ColourOwner, Target};

use super::colour;
use super::modulation::{self, Range, beat_label};
use super::{Choice, Control, Do, MenuItem, Number, Row, Setter, State, Word};

/// A number a setting takes.
pub(super) struct NumSpec {
    key: String,
    min: f32,
    max: f32,
    step: f32,
    default: f32,
    whole: bool,
    unit: &'static str,
    shown: f64,
    decimals: usize,
    modulatable: bool,
}

/// What a setting takes.
pub(super) enum Spec {
    Number(NumSpec),
    /// Only these values are taken.
    Snap {
        key: String,
        values: Vec<f32>,
        off: bool,
    },
    Choice {
        key: String,
        options: Vec<String>,
    },
    Colour(String),
    /// One of the things that there are now, as `(name, label)`: the cameras of a Live input, the tables of a LUT.
    /// One that is not there any more (or none yet) is still shown, as `missing`.
    Named {
        key: String,
        options: Vec<(String, Word)>,
        missing: Word,
    },
    Flag(String),
    Text(String),
    Font(String),
}

impl Spec {
    fn key(&self) -> &str {
        match self {
            Self::Number(number) => &number.key,
            Self::Snap { key, .. } | Self::Choice { key, .. } | Self::Named { key, .. } => key,
            Self::Colour(key) | Self::Flag(key) | Self::Text(key) | Self::Font(key) => key,
        }
    }
}

impl From<&ParamSpec> for Spec {
    fn from(param: &ParamSpec) -> Self {
        match param {
            ParamSpec::Number {
                key,
                min,
                max,
                step,
                default,
                whole,
                unit,
                snap,
                modulatable,
            } => {
                if !snap.is_empty() {
                    return Self::Snap {
                        key: (*key).into(),
                        values: snap.clone(),
                        off: false,
                    };
                }
                let percent = *unit == "%";
                Self::Number(NumSpec {
                    key: (*key).into(),
                    min: *min,
                    max: *max,
                    step: if *whole { 1.0 } else { *step },
                    default: *default,
                    whole: *whole,
                    unit,
                    shown: if percent { 100.0 } else { 1.0 },
                    decimals: if percent || *whole {
                        0
                    } else if *step >= 0.1 {
                        1
                    } else {
                        2
                    },
                    modulatable: *modulatable,
                })
            }
            ParamSpec::Choice { key, options, .. } => Self::Choice {
                key: (*key).into(),
                options: options.iter().map(|o| (*o).into()).collect(),
            },
            ParamSpec::Colour { key, .. } => Self::Colour((*key).into()),
            ParamSpec::Flag { key, .. } => Self::Flag((*key).into()),
            ParamSpec::Lut { key } => lut_spec(key, &[]),
        }
    }
}

/// The choice of one of the tables of the project.
fn lut_spec(key: &str, luts: &[&Lut]) -> Spec {
    Spec::Named {
        key: key.into(),
        options: luts
            .iter()
            .map(|lut| (lut.id.clone(), Word::raw(&lut.name)))
            .collect(),
        missing: Word::key("vj.lut.missing"),
    }
}

/// How the number `name` of a generator is counted and written.
fn generator_number(name: &str) -> Option<Spec> {
    let &(key, min, max, step) = generator::NUMBERS.iter().find(|n| n.0 == name)?;
    let (unit, shown, decimals) = match key {
        "rate" => ("Hz", 1.0, 1),
        "angle" | "rotation" | "tilt" => ("°", 1.0, 1),
        "width" | "opacity" | "fill" | "length" | "offset" | "flash" | "fade" | "positionX"
        | "positionY" | "gap" | "gain" | "softness" | "pulse" | "stagger" | "amount"
        | "density" | "depth" | "sway" | "rockX" | "rockY" | "thickness" | "light" => {
            ("%", 100.0, 0)
        }
        "size" | "particleSize" => ("%", 100.0, 1),
        "transition" => ("s", 1.0, 2),
        "lineWidth" => ("px", 1.0, 1),
        "radius" => ("px", 1.0, 0),
        "echoes" | "bars" | "count" | "margin" | "turnsX" | "turnsY" | "turnsZ" => ("", 1.0, 0),
        _ => ("", 1.0, 2),
    };
    let whole = generator::is_whole(key);
    Some(Spec::Number(NumSpec {
        key: key.into(),
        min,
        max,
        step: if whole { 1.0 } else { step.max(0.01) },
        default: min,
        whole,
        unit,
        shown,
        decimals,
        modulatable: true,
    }))
}

fn choice(key: &str, options: &[&str]) -> Spec {
    Spec::Choice {
        key: key.into(),
        options: options.iter().map(|o| (*o).into()).collect(),
    }
}

/// The settings of a generator, by its kind.
fn generator_specs(generator: &Generator, cameras: &[(String, String)]) -> Vec<Spec> {
    let colour = |key: &str| Spec::Colour(key.into());
    let number = |name: &str| generator_number(name);
    let kind = serde_json::to_value(generator)
        .ok()
        .and_then(|json| json.get("kind").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    let specs: Vec<Option<Spec>> = match kind.as_str() {
        "solid" => vec![Some(colour("colour"))],
        "strobe" => vec![Some(colour("colour")), number("rate"), number("width")],
        "gradient" => vec![Some(colour("from")), Some(colour("to")), number("angle")],
        "noise" => vec![Some(colour("colour")), number("rate")],
        "text" => vec![
            Some(Spec::Text("text".into())),
            Some(Spec::Font("font".into())),
            Some(Spec::Font("style".into())),
            number("size"),
            Some(colour("colour")),
            number("opacity"),
            Some(choice("align", &["left", "center", "right"])),
            number("positionX"),
            number("positionY"),
            number("rotation"),
            number("tracking"),
            number("leading"),
            Some(choice("lines", &["all", "one"])),
            Some(Spec::Number(NumSpec {
                key: "line".into(),
                min: 0.0,
                max: 999.0,
                step: 1.0,
                default: 0.0,
                whole: true,
                unit: "",
                shown: 1.0,
                decimals: 0,
                modulatable: false,
            })),
            Some(Spec::Snap {
                key: "advance".into(),
                values: vec![0.0, 1.0, 2.0, 4.0, 8.0, 16.0],
                off: true,
            }),
        ],
        "animatedText" => {
            let (comes, moves, rains) = match generator {
                Generator::AnimatedText {
                    enter,
                    motion,
                    exit,
                    ..
                } => (
                    !generator.rains()
                        && (*enter != TextEntrance::None || *exit != TextEntrance::None),
                    !matches!(motion, TextMotion::None | TextMotion::Rain) && !motion.crosses(),
                    generator.rains(),
                ),
                _ => (false, false, false),
            };
            // The settings of an entrance, an exit or a motion there is not.
            let timing = |spec: Option<Spec>| spec.filter(|_| comes);
            let beat = |spec: Option<Spec>| spec.filter(|_| moves);
            // Copies that rain fill the composition, and do not come in or leave.
            let placed = |spec: Option<Spec>| spec.filter(|_| !rains);
            let rain = |name: &str| number(name).filter(|_| rains);
            const ENTRANCES: [&str; 15] = [
                "none", "type", "fade", "up", "down", "left", "right", "grow", "shrink", "pop",
                "bounce", "spin", "flip", "scatter", "scramble",
            ];
            vec![
                Some(Spec::Text("text".into())),
                placed(Some(choice("enter", &ENTRANCES))),
                Some(choice(
                    "motion",
                    &[
                        "none",
                        "wave",
                        "bounce",
                        "pulse",
                        "swing",
                        "shake",
                        "spin",
                        "flip",
                        "float",
                        "blink",
                        "shimmer",
                        "rainbow",
                        "scrollLeft",
                        "scrollRight",
                        "scrollUp",
                        "scrollDown",
                        "rain",
                    ],
                )),
                placed(Some(choice("exit", &ENTRANCES))),
                (comes || moves || rains)
                    .then(|| choice("by", &["letter", "word", "line", "block"])),
                timing(Some(choice(
                    "order",
                    &["forward", "backward", "outwards", "inwards", "random"],
                ))),
                timing(number("transition")),
                timing(number("stagger")),
                beat(number("cycle")),
                beat(number("amount")),
                rain("density"),
                rain("depth"),
                rain("tilt"),
                rain("sway"),
                rain("turnsX"),
                rain("turnsY"),
                rain("turnsZ"),
                rain("rockX"),
                rain("rockY"),
                rain("thickness"),
                rain("light"),
                Some(Spec::Font("font".into())),
                Some(Spec::Font("style".into())),
                number("size"),
                Some(colour("colour")),
                number("opacity"),
                Some(choice("align", &["left", "center", "right"])),
                placed(number("positionX")),
                placed(number("positionY")),
                placed(number("rotation")),
                number("tracking"),
                number("leading"),
            ]
        }
        "qrCode" => vec![
            Some(Spec::Text("text".into())),
            Some(colour("colour")),
            Some(colour("background")),
            number("size"),
            number("margin"),
            Some(Spec::Flag("icon".into())),
            // With the icon it is always the highest.
            (!matches!(generator, Generator::QrCode { icon: true, .. }))
                .then(|| choice("correction", &["low", "medium", "quartile", "high"])),
            number("opacity"),
            number("positionX"),
            number("positionY"),
        ],
        "countdown" => vec![
            Some(Spec::Text("time".into())),
            Some(Spec::Font("font".into())),
            Some(Spec::Font("style".into())),
            number("size"),
            Some(colour("colour")),
            number("opacity"),
            number("positionX"),
            number("positionY"),
            number("rotation"),
            number("tracking"),
        ],
        "clock" => {
            let day = matches!(
                generator,
                Generator::Clock {
                    shows: ClockTime::Day,
                    ..
                }
            );
            // Only the time of day has a format to choose.
            let flag = |key: &str| day.then(|| Spec::Flag(key.into()));
            vec![
                Some(choice("shows", &["day", "elapsed", "timecode"])),
                flag("hours12"),
                flag("seconds"),
                Some(Spec::Font("font".into())),
                Some(Spec::Font("style".into())),
                number("size"),
                Some(colour("colour")),
                number("opacity"),
                number("positionX"),
                number("positionY"),
                number("rotation"),
                number("tracking"),
            ]
        }
        "outline" => vec![
            Some(colour("colour")),
            number("lineWidth"),
            number("radius"),
            number("fill"),
            number("length"),
            number("offset"),
            Some(choice("position", &["inside", "center", "outside"])),
            Some(choice(
                "motion",
                &[
                    "static",
                    "clockwise",
                    "anticlockwise",
                    "leftToRight",
                    "rightToLeft",
                    "topToBottom",
                    "bottomToTop",
                ],
            )),
            Some(Spec::Flag("mirror".into())),
            number("cycle"),
            Some(choice("scope", &["together", "chase"])),
        ],
        "chaser" => vec![
            Some(colour("colour")),
            number("beats"),
            number("flash"),
            number("fade"),
            number("echoes"),
            Some(choice(
                "pattern",
                &[
                    "forward", "backward", "pingPong", "random", "oddEven", "all",
                ],
            )),
            Some(choice("order", &["list", "leftToRight", "topToBottom"])),
        ],
        "spectrum" => {
            let line = matches!(
                generator,
                Generator::Spectrum {
                    style: SpectrumStyle::Line,
                    ..
                }
            );
            vec![
                Some(colour("from")),
                Some(colour("to")),
                Some(choice("style", &["bars", "line", "radial"])),
                number("bars"),
                // A line has a width, and bars a gap between them.
                number(if line { "lineWidth" } else { "gap" }),
                number("gain"),
                Some(Spec::Flag("mirror".into())),
            ]
        }
        "waveform" => vec![
            Some(colour("colour")),
            Some(choice("style", &["line", "circle"])),
            number("lineWidth"),
            number("gain"),
        ],
        "particles" => vec![
            Some(colour("from")),
            Some(colour("to")),
            number("count"),
            number("particleSize"),
            number("softness"),
            Some(choice(
                "flow",
                &["up", "down", "left", "right", "out", "in", "drift"],
            )),
            number("speed"),
            Some(choice("band", &modulation::BANDS.map(|(_, name)| name))),
            number("push"),
            number("pulse"),
        ],
        // An NDI or Spout source sends the format it wants, and NDI its sound and a small preview.
        "liveInput" => {
            let camera = matches!(generator, Generator::LiveInput { device, .. }
                if matches!(LiveSource::of(device), LiveSource::Device(_)));
            let asked = |spec| camera.then_some(spec);
            let ndi = matches!(generator, Generator::LiveInput { device, .. }
                if matches!(LiveSource::of(device), LiveSource::Ndi(_)));
            let flag = |key: &str| ndi.then(|| Spec::Flag(key.into()));
            vec![
                Some(if cameras.is_empty() {
                    // Nothing to pick from: the name can still be typed.
                    Spec::Text("device".into())
                } else {
                    let options = cameras.iter();
                    Spec::Named {
                        key: "device".into(),
                        options: options.map(|(n, l)| (n.clone(), Word::raw(l))).collect(),
                        missing: match generator {
                            Generator::LiveInput { device, .. } => {
                                Word::raw(LiveSource::of(device).label())
                            }
                            _ => Word::raw(""),
                        },
                    }
                }),
                asked(choice(
                    "size",
                    &["auto", "1280x720", "1920x1080", "3840x2160"],
                )),
                asked(choice("rate", &["auto", "25", "30", "50", "59.94", "60"])),
                Some(Spec::Flag("peopleOnly".into())),
                matches!(
                    generator,
                    Generator::LiveInput {
                        people_only: true,
                        ..
                    }
                )
                .then(|| choice("background", &["clear", "blurred", "veryBlurred"])),
                flag("sound"),
                flag("lowBandwidth"),
            ]
        }
        _ => Vec::new(),
    };
    specs.into_iter().flatten().collect()
}

/// What the settings belong to: an effect, or the generator of a clip.
pub(super) enum Owner<'a> {
    Effect(&'a Effect),
    Generator(&'a Clip, &'a Generator),
}

impl Owner<'_> {
    fn id(&self) -> String {
        match self {
            Self::Effect(effect) => effect.id.clone(),
            Self::Generator(clip, _) => format!("{}/generator", clip.id),
        }
    }

    fn settings(&self) -> Map<String, Value> {
        let json = match self {
            Self::Effect(effect) => serde_json::to_value(&effect.kind),
            Self::Generator(_, generator) => serde_json::to_value(generator),
        };
        match json {
            Ok(Value::Object(map)) => map,
            _ => Map::new(),
        }
    }

    /// The edit of the whole settings, as a map of them.
    fn maker(&self) -> Rc<dyn Fn(Map<String, Value>) -> Option<VjOp>> {
        match self {
            Self::Effect(effect) => {
                let id = effect.id.clone();
                Rc::new(move |map| {
                    let kind: EffectKind = serde_json::from_value(Value::Object(map)).ok()?;
                    Some(VjOp::EffectParams {
                        effect: id.clone(),
                        kind,
                    })
                })
            }
            Self::Generator(clip, _) => {
                let id = clip.id.clone();
                Rc::new(move |map| {
                    let generator: Generator = serde_json::from_value(Value::Object(map)).ok()?;
                    Some(VjOp::ClipGenerator {
                        clip: id.clone(),
                        generator,
                    })
                })
            }
        }
    }

    /// The colour setting `key` of the owner, as a mapping names it.
    fn colour_owner(&self, key: &str) -> ColourOwner {
        match self {
            Self::Effect(effect) => ColourOwner::Effect {
                effect: effect.id.clone(),
                param: key.into(),
            },
            Self::Generator(clip, _) => ColourOwner::Generator {
                clip: clip.id.clone(),
                name: key.into(),
            },
        }
    }

    fn label(&self, key: &str) -> Word {
        match self {
            Self::Effect(effect) => {
                let name = effect.kind.name();
                Word::first(
                    &[
                        format!("vj.effect.{name}.{key}"),
                        format!("vj.effect.param.{key}"),
                    ],
                    key,
                )
            }
            Self::Generator(..) => {
                Word::first(&[format!("vj.gen.{key}"), format!("vj.mod.{key}")], key)
            }
        }
    }

    fn option(&self, key: &str, option: &str) -> Word {
        match self {
            Self::Effect(effect) => {
                let name = effect.kind.name();
                Word::first(
                    &[
                        format!("vj.effect.{name}.{key}.{option}"),
                        format!("vj.effect.param.{key}.{option}"),
                    ],
                    option,
                )
            }
            // A live input's size and rate are written as they are, but for `auto`.
            Self::Generator(..) if matches!(key, "size" | "rate") => {
                if option == "auto" {
                    Word::key("vj.gen.auto")
                } else {
                    Word::raw(option)
                }
            }
            Self::Generator(..) => Word::first(
                &[
                    format!("vj.gen.{key}.{option}"),
                    format!("vj.mod.{key}.{option}"),
                ],
                option,
            ),
        }
    }

    /// What a mapping of the number `key` drives, when it can be mapped.
    fn map(&self, key: &str) -> Option<Target> {
        match self {
            Self::Effect(effect) => Some(Target::EffectParam {
                effect: effect.id.clone(),
                param: key.to_owned(),
            }),
            Self::Generator(clip, generator) => {
                generator
                    .numbers()
                    .contains(&key)
                    .then(|| Target::GeneratorNumber {
                        clip: clip.id.clone(),
                        name: key.to_owned(),
                    })
            }
        }
    }

    /// What drives the number `key` by itself: what a modulation of it is set on, and what it is now.
    fn modulation(&self, spec: &NumSpec) -> Option<(ModTarget, Option<Modulation>, Range)> {
        if !spec.modulatable {
            return None;
        }
        let range = Range::new(spec.min, spec.max, spec.shown, spec.unit, spec.decimals);
        match self {
            Self::Effect(effect) => Some((
                ModTarget::Effect {
                    effect: effect.id.clone(),
                    param: spec.key.clone(),
                },
                effect.modulation.get(&spec.key).copied(),
                range,
            )),
            Self::Generator(clip, generator) => {
                if !generator.numbers().contains(&spec.key.as_str()) {
                    return None;
                }
                let field = format!("generator.{}", spec.key);
                Some((
                    ModTarget::Clip {
                        clip: clip.id.clone(),
                        field: field.clone(),
                    },
                    clip.modulation.get(&field).copied(),
                    range.starting(modulation::start_range("generator", &spec.key)),
                ))
            }
        }
    }
}

/// The value as the settings write it: a whole number is an integer.
fn written(value: f64, whole: bool) -> Value {
    if whole || value.fract() == 0.0 {
        Value::from(value as i64)
    } else {
        Value::from(value)
    }
}

/// How the number a mapping drives is counted when its target has a setting of its own: what the shown number is the
/// value times, its unit and its decimals.
pub(super) fn units_of(vj: &Vj, target: &Target) -> Option<(f64, String, usize)> {
    let counted = |spec: Spec| match spec {
        Spec::Number(n) => Some((n.shown, n.unit.to_owned(), n.decimals)),
        _ => None,
    };
    match target {
        Target::GeneratorNumber { name, .. } => generator_number(name).and_then(counted),
        Target::EffectParam { effect, param } => {
            let name = vj.find_effect(effect)?.kind.name();
            let spec = xhape_project::vj_effects::catalog()
                .iter()
                .find(|spec| spec.name == name)?;
            spec.params
                .iter()
                .map(Spec::from)
                .find(|spec| spec.key() == param)
                .and_then(counted)
        }
        _ => None,
    }
}

/// The settings of an effect, as rows.
pub(super) fn effect_rows(
    effect: &Effect,
    (luts, library): (&[&Lut], &[LutFile]),
    masters: &Rc<Vec<MasterColour>>,
    open: &HashSet<String>,
) -> Vec<Row> {
    let name = effect.kind.name();
    let Some(spec) = xhape_project::vj_effects::catalog()
        .iter()
        .find(|spec| spec.name == name)
    else {
        return Vec::new();
    };
    let specs: Vec<Spec> = spec
        .params
        .iter()
        .map(|param| match param {
            ParamSpec::Lut { key } => lut_spec(key, luts),
            param => param.into(),
        })
        .collect();
    let mut rows = rows(&Owner::Effect(effect), &specs, spec.animated, masters, open);
    if matches!(effect.kind, EffectKind::Lut { .. }) {
        list_library(&mut rows[0], &effect.id, library);
        let load = Word::key("vj.lut.load");
        rows.insert(
            1,
            Row::new(
                format!("{}/load", effect.id),
                Word::raw(""),
                Control::Buttons(vec![
                    super::Button::text("", load, Do::LoadLut(effect.id.clone())),
                    super::Button::text("", Word::key("vj.lut.folder"), Do::OpenLutFolder),
                ]),
            ),
        );
    }
    rows
}

/// Puts the files of the LUT library after the tables of the show, each folder under its name.
fn list_library(row: &mut Row, effect: &str, library: &[LutFile]) {
    let Control::Select { options, .. } = &mut row.control else {
        return;
    };
    for (at, file) in library.iter().enumerate() {
        if at == 0 || library[at - 1].folder != file.folder {
            options.push(Choice {
                word: if file.folder.is_empty() {
                    Word::key("vj.lut.library")
                } else {
                    Word::raw(&file.folder)
                },
                heading: true,
            });
        }
        row.asks.push((
            options.len(),
            Do::UseLut {
                effect: effect.to_owned(),
                path: file.path.clone(),
            },
        ));
        options.push(Choice {
            word: Word::raw(&file.name),
            heading: false,
        });
    }
}

/// The slices an outline or a chaser draws, as ticks: every one of them while none is chosen.
fn slices_row(owner: &Owner<'_>, chosen: &[String], screens: &[VideoScreen]) -> Row {
    let id = format!("{}/slices", owner.id());
    let several = screens.iter().filter(|s| !s.slices.is_empty()).count() > 1;
    let all: Vec<(&str, String)> = screens
        .iter()
        .flat_map(|screen| screen.slices.iter().map(move |slice| (screen, slice)))
        .map(|(screen, slice)| {
            let name = if several {
                format!("{} · {}", screen.name, slice.name)
            } else {
                slice.name.clone()
            };
            (slice.id.as_str(), name)
        })
        .collect();
    if all.is_empty() {
        return Row::note(id, Word::key("vj.gen.slicesNone"));
    }
    let (settings, make) = (owner.settings(), owner.maker());
    let edit = |slices: Vec<&str>| {
        let mut next = settings.clone();
        next.insert("slices".into(), Value::from(slices));
        make(next).map_or(Do::Nothing, Do::Edit)
    };
    let is_on = |slice: &str| chosen.iter().any(|id| id == slice);
    let on: Vec<Word> = all
        .iter()
        .filter(|(slice, _)| is_on(slice))
        .map(|(_, name)| Word::raw(name))
        .collect();
    let title = if chosen.is_empty() {
        Word::key("vj.gen.slicesAll")
    } else if on.is_empty() {
        Word::key("vj.gen.slicesGone")
    } else {
        Word::join(on, ", ")
    };
    let mut items = vec![MenuItem {
        word: Word::key("vj.gen.slicesAll"),
        on: chosen.is_empty(),
        act: edit(Vec::new()),
    }];
    items.extend(all.iter().map(|(slice, name)| {
        MenuItem {
            word: Word::raw(name),
            on: is_on(slice),
            // The chosen slices that are no longer in the show go with the first change.
            act: edit(
                all.iter()
                    .map(|(other, _)| *other)
                    .filter(|other| is_on(other) != (other == slice))
                    .collect(),
            ),
        }
    }));
    Row::new(
        id,
        owner.label("slices"),
        Control::Menu {
            title,
            items,
            ticks: true,
        },
    )
}

/// The settings of a generator clip, as rows.
pub(super) fn generator_rows(
    clip: &Clip,
    generator: &Generator,
    masters: &Rc<Vec<MasterColour>>,
    state: &State,
) -> Vec<Row> {
    let cameras = &state.cameras;
    let owner = Owner::Generator(clip, generator);
    let mut rows = rows(
        &owner,
        &generator_specs(generator, cameras),
        false,
        masters,
        &state.open,
    );
    if let Generator::Outline { slices, .. } | Generator::Chaser { slices, .. } = generator {
        rows.push(slices_row(&owner, slices, &state.screens));
    }
    // NDI asks for this link wherever it is chosen.
    let ndi = |device: &str| matches!(LiveSource::of(device), LiveSource::Ndi(_));
    if let Generator::LiveInput { device, .. } = generator
        && (ndi(device) || cameras.iter().any(|(name, _)| ndi(name)))
    {
        rows.push(Row::new(
            format!("{}/ndi", owner.id()),
            Word::raw("NDI®"),
            Control::Buttons(vec![super::Button::text(
                "ndi.video",
                Word::raw("ndi.video"),
                Do::Web("ndi"),
            )]),
        ));
    }
    rows
}

fn rows(
    owner: &Owner<'_>,
    specs: &[Spec],
    animated: bool,
    masters: &Rc<Vec<MasterColour>>,
    open: &HashSet<String>,
) -> Vec<Row> {
    let settings = Rc::new(owner.settings());
    let make = owner.maker();
    let id = owner.id();
    let text = |key: &str| {
        settings
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let number_of = |spec: &NumSpec, tag: &str| {
        let value = settings
            .get(&spec.key)
            .and_then(Value::as_f64)
            .unwrap_or(f64::from(spec.default));
        let (settings, make, key, whole) =
            (settings.clone(), make.clone(), spec.key.clone(), spec.whole);
        let mut number = Number::new(
            Word::raw(tag),
            value,
            (f64::from(spec.min), f64::from(spec.max)),
            f64::from(spec.default),
            move |v| {
                let mut next = (*settings).clone();
                next.insert(key.clone(), written(v, whole));
                make(next)
            },
        );
        number.shown = spec.shown;
        number.unit = spec.unit.into();
        number.decimals = spec.decimals;
        number.step = f64::from(spec.step);
        number.whole = spec.whole;
        if spec.whole {
            number.per_pixel = ((f64::from(spec.max) - f64::from(spec.min)) / 160.0).max(0.05);
        }
        if let Some((target, current, range)) = owner.modulation(spec) {
            number.modulation = Some(modulation::button(&target, current.as_ref(), &range, open));
        }
        number.map = owner.map(&spec.key);
        number
    };
    // The rows of the modulation of a number, under the row that holds it.
    let panel = |spec: &NumSpec, out: &mut Vec<Row>| {
        if let Some((target, Some(current), range)) = owner.modulation(spec)
            && open.contains(&modulation::key(&target))
        {
            out.extend(modulation::rows(
                &format!("{id}/{}/mod", spec.key),
                &target,
                current,
                &range,
            ));
        }
    };
    let mut out = Vec::new();
    let mut at = 0;
    while at < specs.len() {
        let spec = &specs[at];
        at += 1;
        let key = spec.key();
        let sync = settings.get("sync").and_then(Value::as_str);
        if animated
            && ((key == "rate" && sync != Some("free"))
                || (key == "beats" && sync != Some("beats")))
        {
            continue;
        }
        let row_id = format!("{id}/{key}");
        match spec {
            Spec::Number(first) => {
                let pair = match (specs.get(at), key) {
                    (Some(Spec::Number(next)), "x" | "columns" | "positionX")
                        if matches!(
                            (key, next.key.as_str()),
                            ("x", "y") | ("columns", "rows") | ("positionX", "positionY")
                        ) =>
                    {
                        Some(next)
                    }
                    _ => None,
                };
                if let Some(second) = pair {
                    at += 1;
                    let tags = if key == "columns" {
                        ("C", "R")
                    } else {
                        ("X", "Y")
                    };
                    let label = if key == "positionX" {
                        Word::first(&["vj.gen.position".into()], "position")
                    } else {
                        owner.label(&format!("{key}{}", second.key))
                    };
                    out.push(Row::numbers(
                        row_id,
                        label,
                        vec![number_of(first, tags.0), number_of(second, tags.1)],
                    ));
                    panel(first, &mut out);
                    panel(second, &mut out);
                } else {
                    out.push(Row::numbers(
                        row_id,
                        owner.label(key),
                        vec![number_of(first, "↔")],
                    ));
                    panel(first, &mut out);
                }
            }
            Spec::Snap { key, values, off } => {
                let value = settings.get(key).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let current = values
                    .iter()
                    .position(|v| (*v - value).abs() < 1e-4)
                    .unwrap_or(0);
                let (settings, make, name, values) =
                    (settings.clone(), make.clone(), key.clone(), values.clone());
                let options = values
                    .iter()
                    .map(|v| {
                        if *off && *v == 0.0 {
                            Word::key("vj.gen.advance.off")
                        } else {
                            Word::raw(beat_label(*v))
                        }
                    })
                    .collect();
                out.push(Row::new(
                    row_id,
                    owner.label(key),
                    Control::Segments {
                        options,
                        current,
                        pick: Rc::new(move |at| {
                            let mut next = (*settings).clone();
                            next.insert(name.clone(), written(f64::from(*values.get(at)?), false));
                            make(next)
                        }),
                    },
                ));
            }
            Spec::Choice { key, options } => {
                let current = options.iter().position(|o| *o == text(key)).unwrap_or(0);
                let words: Vec<_> = options.iter().map(|o| owner.option(key, o)).collect();
                let (settings, make, name, options) =
                    (settings.clone(), make.clone(), key.clone(), options.clone());
                let pick: Setter<usize> = Rc::new(move |at| {
                    let mut next = (*settings).clone();
                    next.insert(name.clone(), Value::from(options.get(at)?.as_str()));
                    make(next)
                });
                // Segments that many would not fit the inspector's width: a dropdown.
                let control = if words.len() > 6 {
                    Control::Select {
                        options: words
                            .into_iter()
                            .map(|word| Choice {
                                word,
                                heading: false,
                            })
                            .collect(),
                        current: Some(current),
                        pick,
                    }
                } else {
                    Control::Segments {
                        options: words,
                        current,
                        pick,
                    }
                };
                out.push(Row::new(row_id, owner.label(key), control));
            }
            Spec::Colour(key) => {
                let (settings, make, name) = (settings.clone(), make.clone(), key.clone());
                let value = text(key);
                let set: Setter<String> = Rc::new(move |colour| {
                    let mut next = (*settings).clone();
                    next.insert(name.clone(), Value::from(colour));
                    make(next)
                });
                out.extend(colour::colour_rows(
                    &format!("{id}/{key}"),
                    owner.label(key),
                    &owner.colour_owner(key),
                    &value,
                    &set,
                    Some(masters),
                    open,
                ));
            }
            Spec::Flag(key) => {
                let (settings, make, name) = (settings.clone(), make.clone(), key.clone());
                out.push(Row::new(
                    row_id,
                    owner.label(key),
                    Control::Flag {
                        on: settings.get(key).and_then(Value::as_bool).unwrap_or(false),
                        set: Rc::new(move |on| {
                            let mut next = (*settings).clone();
                            next.insert(name.clone(), Value::from(on));
                            make(next)
                        }),
                    },
                ));
            }
            Spec::Font(key) => {
                let catalog = xhape_text::catalog();
                let family = text("font");
                let current_value = text(key);
                let mut options: Vec<String> = if key == "font" {
                    catalog.iter().map(|font| font.name.clone()).collect()
                } else {
                    catalog
                        .iter()
                        .find(|font| font.name.eq_ignore_ascii_case(&family))
                        .map_or_else(
                            || vec!["Regular".into(), "Bold".into()],
                            |font| font.styles.clone(),
                        )
                };
                // Keep an unavailable saved face visible without modifying the project.
                let current = options
                    .iter()
                    .position(|option| option.eq_ignore_ascii_case(&current_value))
                    .unwrap_or_else(|| {
                        options.insert(0, current_value.clone());
                        0
                    });
                let choices = options
                    .iter()
                    .map(|option| Choice {
                        word: Word::raw(option),
                        heading: false,
                    })
                    .collect();
                let (settings, make, name) = (settings.clone(), make.clone(), key.clone());
                out.push(Row::new(
                    row_id,
                    owner.label(key),
                    Control::Select {
                        options: choices,
                        current: Some(current),
                        pick: Rc::new(move |at| {
                            let selected = options.get(at)?;
                            let mut next = (*settings).clone();
                            next.insert(name.clone(), Value::from(selected.as_str()));
                            if name == "font"
                                && let Some(font) =
                                    catalog.iter().find(|font| font.name == *selected)
                            {
                                let style = next.get("style").and_then(Value::as_str).unwrap_or("");
                                if !font.styles.iter().any(|candidate| candidate == style)
                                    && let Some(fallback) = font
                                        .styles
                                        .iter()
                                        .find(|candidate| candidate.as_str() == "Regular")
                                        .or_else(|| font.styles.first())
                                {
                                    next.insert("style".into(), Value::from(fallback.as_str()));
                                }
                            }
                            make(next)
                        }),
                    },
                ));
            }
            Spec::Named {
                key,
                options,
                missing,
            } => {
                let current_value = text(key);
                let mut named = options.clone();
                // Keep one that is not there (or none yet) visible without changing the project.
                let current = named
                    .iter()
                    .position(|(name, _)| *name == current_value)
                    .unwrap_or_else(|| {
                        let label = if current_value.is_empty() {
                            Word::raw("—")
                        } else {
                            missing.clone()
                        };
                        named.insert(0, (current_value.clone(), label));
                        0
                    });
                let choices = named
                    .iter()
                    .map(|(_, label)| Choice {
                        word: label.clone(),
                        heading: false,
                    })
                    .collect();
                let (settings, make, key) = (settings.clone(), make.clone(), key.clone());
                out.push(Row::new(
                    row_id,
                    owner.label(&key),
                    Control::Select {
                        options: choices,
                        current: Some(current),
                        pick: Rc::new(move |at| {
                            let (name, _) = named.get(at)?;
                            let mut next = (*settings).clone();
                            next.insert(key.clone(), Value::from(name.as_str()));
                            make(next)
                        }),
                    },
                ));
            }
            Spec::Text(key) => {
                let (settings, make, name) = (settings.clone(), make.clone(), key.clone());
                out.push(Row::new(
                    row_id,
                    owner.label(key),
                    Control::Text {
                        value: text(key),
                        placeholder: Word::raw(""),
                        set: Rc::new(move |value| {
                            let mut next = (*settings).clone();
                            next.insert(name.clone(), Value::from(value));
                            make(next)
                        }),
                    },
                ));
            }
        }
    }
    out
}
