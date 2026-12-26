//! What the SELECTION panel lists of how a video clip looks: the text it shows, when it shows one, and its effects. The
//! ranges and defaults are those of the project's catalog, and the words those of the same settings in a VJ show.

use serde_json::Value;
use xhape_project::vj_effects::{Effect, ParamSpec, spec_of};
use xhape_project::{
    CLIP_TEXT_SIZE, CLIP_TEXT_TRANSITION, ClipText, ItemOp, VideoClip, clip_effects,
};

use super::super::edit::Request;
use super::{Outcome, Panel, Row, Say, Shape, Target, decimal};
use crate::vj_view::inspector::{Word, beat_label};

/// What the panel edits of the look of a clip.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Look {
    text: Option<ClipText>,
    effects: Vec<Effect>,
}

impl From<&VideoClip> for Look {
    fn from(clip: &VideoClip) -> Self {
        Self {
            text: clip.text.clone(),
            effects: clip.effects.clone(),
        }
    }
}

/// How a slider was moved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Slide {
    /// To this part of its way, 0 to 1.
    To(f32),
    /// By an arrow key, up (1) or down (-1): 0 a step, 1 a fine one, 2 a coarse one, 3 to the end.
    Nudge(i32, i32),
    /// Back to its default.
    Reset,
}

/// A number of the panel: its range on the slider, its default, and how it is written.
struct Number {
    min: f32,
    max: f32,
    step: f32,
    default: f32,
    /// What the number written is of the value.
    shown: f32,
    unit: &'static str,
    decimals: usize,
}

impl Number {
    fn of(param: &ParamSpec) -> Option<Self> {
        let ParamSpec::Number {
            min,
            max,
            step,
            default,
            whole,
            unit,
            ..
        } = param
        else {
            return None;
        };
        let percent = *unit == "%";
        let step = if *whole { 1.0 } else { *step };
        Some(Self {
            min: *min,
            max: *max,
            step,
            default: *default,
            shown: if percent { 100.0 } else { 1.0 },
            unit,
            decimals: match step {
                _ if percent || *whole => 0,
                0.1.. => 1,
                _ => 2,
            },
        })
    }

    fn fraction(&self, value: f32) -> f32 {
        ((value - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
    }

    fn text(&self, value: f32) -> String {
        let apart = if self.unit.is_empty() || self.unit == "°" {
            ""
        } else {
            " "
        };
        format!(
            "{:.*}{apart}{}",
            self.decimals,
            value * self.shown,
            self.unit
        )
    }

    /// The value a typed text says, with or without the unit.
    fn typed(&self, text: &str) -> Option<f32> {
        let number = text.trim().trim_end_matches(self.unit);
        Some(decimal(number)? as f32 / self.shown)
    }

    fn slid(&self, value: f32, slide: Slide) -> f32 {
        let to = match slide {
            Slide::To(fraction) => self.min + fraction.clamp(0.0, 1.0) * (self.max - self.min),
            Slide::Nudge(way, 3) => {
                return if way < 0 { self.min } else { self.max };
            }
            Slide::Nudge(way, size) => {
                // A step of the slider that is seen, whatever the number.
                let large = ((self.max - self.min) / 100.0).max(self.step);
                let by = match size {
                    1 => self.step,
                    2 => large * 10.0,
                    _ => large,
                };
                value + way as f32 * by
            }
            Slide::Reset => return self.default,
        };
        ((to / self.step).round() * self.step).clamp(self.min, self.max)
    }

    fn row(&self, key: &str, label: String, value: f32) -> Row {
        let mut row = Row::new(Shape::Slider, key, label).value(self.text(value));
        row.fraction = self.fraction(value);
        row.unity = self.fraction(self.default);
        row
    }
}

const TEXT_SIZE: Number = Number {
    min: CLIP_TEXT_SIZE.0,
    // Larger ones are typed.
    max: 1.0,
    step: 0.01,
    default: 0.12,
    shown: 100.0,
    unit: "%",
    decimals: 0,
};
const TEXT_TRANSITION: Number = Number {
    min: CLIP_TEXT_TRANSITION.0,
    max: CLIP_TEXT_TRANSITION.1,
    step: 0.05,
    default: 1.0,
    shown: 1.0,
    unit: "s",
    decimals: 2,
};

const ENTRANCES: &[&str] = &[
    "none", "type", "fade", "up", "down", "left", "right", "grow", "shrink", "pop", "bounce",
    "spin", "flip", "scatter", "scramble",
];
/// The settings of a text that are one of a list, by their names in the file, which their words end in.
const LISTS: [(&str, &[&str]); 5] = [
    ("align", &["left", "center", "right"]),
    ("enter", ENTRANCES),
    (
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
        ],
    ),
    ("exit", ENTRANCES),
    ("by", &["letter", "word", "line", "block"]),
];

/// The setting `key` of anything that is written as an object.
fn setting(of: &impl serde::Serialize, key: &str) -> Value {
    let json = serde_json::to_value(of).unwrap_or_default();
    json.get(key).cloned().unwrap_or_default()
}

fn names(of: &impl serde::Serialize, key: &str) -> String {
    setting(of, key).as_str().unwrap_or_default().to_owned()
}

/// The text with its setting `key` changed; `None` when it cannot be that.
fn with(text: &ClipText, key: &str, value: Value) -> Option<ClipText> {
    let mut json = serde_json::to_value(text).ok()?;
    json.as_object_mut()?.insert(key.to_owned(), value);
    serde_json::from_value(json).ok()
}

/// The faces of the family `font`, and the place of `style` among them; one that is not there is kept, first.
fn styles(font: &str, style: &str) -> (Vec<String>, usize) {
    let family = xhape_text::catalog()
        .iter()
        .find(|family| family.name.eq_ignore_ascii_case(font));
    let faces = family.map_or_else(
        || vec!["Regular".into(), "Bold".into()],
        |family| family.styles.clone(),
    );
    listed(faces, style)
}

fn families(font: &str) -> (Vec<String>, usize) {
    let all = xhape_text::catalog().iter().map(|f| f.name.clone());
    listed(all.collect(), font)
}

fn listed(mut names: Vec<String>, current: &str) -> (Vec<String>, usize) {
    let at = names
        .iter()
        .position(|name| name.eq_ignore_ascii_case(current))
        .unwrap_or_else(|| {
            names.insert(0, current.to_owned());
            0
        });
    (names, at)
}

/// The rows of the text itself.
pub(super) fn text_row(text: &ClipText, say: Say) -> Row {
    Row::new(Shape::Area, "text/text", say("note.text", &[])).value(text.text.clone())
}

/// The rows of how a text looks and moves.
pub(super) fn text_rows(text: &ClipText, say: Say) -> Vec<Row> {
    let word = |key: &str| say(&format!("vj.gen.{key}"), &[]);
    let list = |key: &str| {
        let options = LISTS.iter().find(|(name, _)| *name == key);
        let options = options.map_or(&[][..], |(_, options)| options);
        let own = names(text, key);
        // The file leaves out the first one, which is the default, but for the alignment.
        let current = options.iter().position(|option| *option == own);
        let missing = usize::from(key == "align");
        let labels = options.iter().map(|o| word(&format!("{key}.{o}")));
        Row::new(Shape::Choice, &format!("text/{key}"), word(key))
            .choose(labels.collect(), current.unwrap_or(missing))
    };
    let still = Default::default();
    let comes = text.enter != still || text.exit != still;
    let (fonts, font) = families(&text.font);
    let (faces, face) = styles(&text.font, &text.style);
    let mut font = Row::new(Shape::Choice, "text/font", word("font")).choose(fonts, font);
    font.fonts = true;
    let mut rows = vec![
        font,
        Row::new(Shape::Choice, "text/style", word("style")).choose(faces, face),
        TEXT_SIZE.row("text/size", word("size"), text.size),
        Row::new(Shape::Colour, "text/colour", word("colour")).value(text.colour.clone()),
        list("align"),
        list("enter"),
        list("motion"),
        list("exit"),
    ];
    if comes || text.motion != Default::default() {
        rows.push(list("by"));
    }
    if comes {
        rows.push(TEXT_TRANSITION.row("text/transition", word("transition"), text.transition));
    }
    rows
}

/// The list to add an effect from: a heading for each category and its effects, by name.
fn offered() -> Vec<(String, Option<&'static str>)> {
    let mut rows = Vec::new();
    let mut last = "";
    for spec in clip_effects() {
        if spec.category != last {
            last = spec.category;
            rows.push((format!("vj.effect.cat.{last}"), None));
        }
        rows.push((format!("vj.effect.{}", spec.name), Some(spec.name)));
    }
    rows
}

/// The rows of the effects of a clip: the heading, one to add more, and each effect with its settings.
pub(super) fn effect_rows(effects: &[Effect], say: Say) -> Vec<Row> {
    let offered = offered();
    let mut add =
        Row::new(Shape::Choice, "fx.add", say("vj.effects", &[])).value(say("vj.effect.add", &[]));
    add.choices = offered.iter().map(|(key, _)| say(key, &[])).collect();
    add.headings = offered.iter().map(|(_, name)| name.is_none()).collect();
    let mut rows = vec![add];
    for (at, effect) in effects.iter().enumerate() {
        let name = effect.kind.name();
        let key = format!("fx/{}", effect.id);
        let title = say(&format!("vj.effect.{name}"), &[]);
        let mut head = Row::new(Shape::Effect, &key, title);
        head.current = i32::from(!effect.bypass);
        (head.first, head.last) = (at == 0, at + 1 == effects.len());
        head.cells = ["bypass", "up", "down", "remove"]
            .map(|word| say(&format!("vj.effect.{word}"), &[]))
            .to_vec();
        rows.push(head);
        let Ok(spec) = spec_of(&name) else { continue };
        let sync = names(&effect.kind, "sync");
        for param in &spec.params {
            rows.extend(param_row(effect, &name, param, &sync, say));
        }
    }
    rows
}

/// The row of one setting of an effect; none for the pace that is not in use.
fn param_row(effect: &Effect, name: &str, param: &ParamSpec, sync: &str, say: Say) -> Option<Row> {
    let words = |tail: &str, fallback: &str| {
        let keys = [
            format!("vj.effect.{name}.{tail}"),
            format!("vj.effect.param.{tail}"),
        ];
        Word::first(&keys, fallback).text(&|key| say(key, &[]), &|_, _| String::new())
    };
    let row =
        |shape, key: &str| Row::new(shape, &format!("fx/{}/{key}", effect.id), words(key, key));
    Some(match param {
        ParamSpec::Number { key: "rate", .. } if sync == "beats" => return None,
        ParamSpec::Number { key: "beats", .. } if sync == "free" => return None,
        ParamSpec::Number { key, snap, .. } if !snap.is_empty() => {
            let value = setting(&effect.kind, key).as_f64().unwrap_or(0.0) as f32;
            let at = snap.iter().position(|v| (v - value).abs() < 1e-4);
            let labels = snap.iter().map(|beats| beat_label(*beats)).collect();
            row(Shape::Choice, key).choose(labels, at.unwrap_or(0))
        }
        ParamSpec::Number { key, .. } => {
            let value = setting(&effect.kind, key).as_f64().unwrap_or(0.0) as f32;
            let label = words(key, key);
            Number::of(param)?.row(&format!("fx/{}/{key}", effect.id), label, value)
        }
        ParamSpec::Choice { key, options, .. } => {
            let own = names(&effect.kind, key);
            let labels = options.iter().map(|o| words(&format!("{key}.{o}"), o));
            let at = options.iter().position(|option| *option == own);
            row(Shape::Choice, key).choose(labels.collect(), at.unwrap_or(0))
        }
        ParamSpec::Colour { key, .. } => row(Shape::Colour, key).value(names(&effect.kind, key)),
        ParamSpec::Flag { key, .. } => {
            let mut row = row(Shape::Check, key);
            row.current = i32::from(setting(&effect.kind, key).as_bool().unwrap_or(false));
            row
        }
        // No clip of a timeline has one.
        ParamSpec::Lut { .. } => return None,
    })
}

/// `#rrggbb` of what was typed, with or without the `#`.
fn colour(text: &str) -> Option<String> {
    let digits = text.trim().trim_start_matches('#').to_lowercase();
    let good = digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit());
    good.then(|| format!("#{digits}"))
}

fn param_of(effect: &Effect, key: &str) -> Option<&'static ParamSpec> {
    let spec = spec_of(&effect.kind.name()).ok()?;
    spec.params.iter().find(|param| match param {
        ParamSpec::Number { key: own, .. }
        | ParamSpec::Choice { key: own, .. }
        | ParamSpec::Colour { key: own, .. }
        | ParamSpec::Flag { key: own, .. }
        | ParamSpec::Lut { key: own } => *own == key,
    })
}

/// What a key of these rows is of.
enum Part<'a> {
    Text(&'a ClipText, &'a str),
    Effect(&'a Effect, &'a str),
}

impl Panel {
    /// The clip, and the part of its look the row `key` edits.
    fn part<'a>(&'a self, key: &'a str) -> Option<(&'a String, Part<'a>)> {
        let Target::Video { id, look, .. } = &self.target else {
            return None;
        };
        let part = match key.split_once('/')? {
            ("text", key) => Part::Text(look.text.as_ref()?, key),
            ("fx", rest) => {
                let (effect, key) = rest.split_once('/')?;
                Part::Effect(look.effects.iter().find(|e| e.id == effect)?, key)
            }
            _ => return None,
        };
        Some((id, part))
    }

    /// The edit that gives a setting a value.
    fn set(id: &str, part: &Part, value: Value) -> Outcome {
        let id = id.to_owned();
        Outcome::Edit(Request::Item(match part {
            Part::Text(text, key) => match with(text, key, value) {
                Some(text) => ItemOp::SetClipText { id, text },
                None => return Outcome::Nothing,
            },
            Part::Effect(effect, key) => ItemOp::SetClipEffect {
                id,
                effect: effect.id.clone(),
                param: (*key).to_owned(),
                value,
            },
        }))
    }

    /// A field of the look was typed; `None` when `key` is none of them.
    pub(super) fn commit_look(&self, key: &str, text: &str, say: Say) -> Option<Outcome> {
        let (id, part) = self.part(key)?;
        let number = |number: &Number| match number.typed(text) {
            Some(value) => Self::set(id, &part, Value::from(value)),
            None => Outcome::Invalid(say("field.numberInvalid", &[])),
        };
        let hex = || match colour(text) {
            Some(hex) => Self::set(id, &part, Value::from(hex)),
            None => Outcome::Invalid(say("field.colourInvalid", &[])),
        };
        Some(match &part {
            Part::Text(_, "text") if text.trim().is_empty() => {
                Outcome::Invalid(say("textClip.blank", &[]))
            }
            Part::Text(_, "text") => Self::set(id, &part, Value::from(text)),
            Part::Text(_, "size") => number(&TEXT_SIZE),
            Part::Text(_, "transition") => number(&TEXT_TRANSITION),
            Part::Text(_, "colour") => hex(),
            Part::Text(..) => Outcome::Nothing,
            Part::Effect(effect, key) => match param_of(effect, key)? {
                ParamSpec::Colour { .. } => hex(),
                param => number(&Number::of(param)?),
            },
        })
    }

    pub(super) fn pick_look(&self, key: &str, index: usize) -> Option<Outcome> {
        if key == "fx.add"
            && let Target::Video { id, .. } = &self.target
        {
            let effect = offered().get(index)?.1?.to_owned();
            let id = id.clone();
            return Some(Outcome::Edit(Request::Item(ItemOp::AddClipEffect {
                id,
                effect,
            })));
        }
        let (id, part) = self.part(key)?;
        let value = match &part {
            Part::Text(text, "font") => {
                let font = families(&text.font).0.get(index)?.clone();
                // A family without the face in use shows its plain one.
                let (faces, at) = styles(&font, &text.style);
                let own = xhape_text::catalog().iter().find(|f| f.name == font);
                let there = own.is_none_or(|f| f.styles.contains(&faces[at]));
                let plain = own.and_then(|f| {
                    let regular = f.styles.iter().find(|style| *style == "Regular");
                    regular.or(f.styles.first())
                });
                let style = plain.filter(|_| !there).unwrap_or(&faces[at]).clone();
                let text = ClipText {
                    font,
                    style,
                    ..(*text).clone()
                };
                let id = id.clone();
                let op = ItemOp::SetClipText { id, text };
                return Some(Outcome::Edit(Request::Item(op)));
            }
            Part::Text(text, "style") => {
                Value::from(styles(&text.font, &text.style).0.get(index)?.as_str())
            }
            Part::Text(_, key) => {
                let options = LISTS.iter().find(|(name, _)| name == key)?.1;
                Value::from(*options.get(index)?)
            }
            Part::Effect(effect, key) => match param_of(effect, key)? {
                ParamSpec::Choice { options, .. } => Value::from(*options.get(index)?),
                ParamSpec::Number { snap, .. } => Value::from(*snap.get(index)?),
                _ => return None,
            },
        };
        Some(Self::set(id, &part, value))
    }

    /// A button of an effect was pressed, or one of its switches flipped to `on`.
    pub(super) fn press_look(&self, key: &str, on: bool) -> Option<Outcome> {
        let (id, part) = self.part(key)?;
        let Part::Effect(of, key) = &part else {
            return None;
        };
        let (id, effect) = (id.clone(), of.id.clone());
        let op = match *key {
            "~bypass" => ItemOp::ToggleClipEffect { id, effect },
            "~up" => ItemOp::MoveClipEffect { id, effect, by: -1 },
            "~down" => ItemOp::MoveClipEffect { id, effect, by: 1 },
            "~remove" => ItemOp::RemoveClipEffect { id, effect },
            _ => return Some(Self::set(&id, &part, Value::from(on))),
        };
        Some(Outcome::Edit(Request::Item(op)))
    }

    /// The slider of a number was moved.
    pub fn slide(&self, key: &str, slide: Slide) -> Outcome {
        let to = || {
            let (id, part) = self.part(key)?;
            let (number, value) = match &part {
                Part::Text(text, "size") => (TEXT_SIZE, text.size),
                Part::Text(text, "transition") => (TEXT_TRANSITION, text.transition),
                Part::Text(..) => return None,
                Part::Effect(effect, key) => (
                    Number::of(param_of(effect, key)?)?,
                    setting(&effect.kind, key).as_f64()? as f32,
                ),
            };
            Some(Self::set(id, &part, Value::from(number.slid(value, slide))))
        };
        to().unwrap_or(Outcome::Nothing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(name: &str) -> Effect {
        let kind = xhape_project::vj_effects::EffectKind::default_of(name).unwrap();
        Effect {
            id: "e1".into(),
            bypass: false,
            solo: false,
            modulation: Default::default(),
            kind,
        }
    }

    fn panel(text: Option<ClipText>, effects: Vec<Effect>) -> Panel {
        Panel {
            rows: Vec::new(),
            target: Target::Video {
                id: "c".into(),
                track: "t".into(),
                asset: String::new(),
                start: 0,
                point: None,
                look: Look { text, effects },
            },
            rate: xhape_core::FrameRate::Fps25,
            start: 0,
        }
    }

    fn say(key: &str, _: &[&str]) -> String {
        key.to_owned()
    }

    fn hello() -> ClipText {
        ClipText {
            text: "Hello".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_text_should_list_what_it_uses_and_every_choice_be_taken() {
        let rows = |text: &ClipText| -> Vec<String> {
            text_rows(text, &say).into_iter().map(|r| r.key).collect()
        };
        let still = rows(&hello());
        assert!(!still.iter().any(|key| key == "text/transition"));
        let panel = panel(Some(hello()), Vec::new());
        for (key, options) in LISTS {
            for (index, name) in options.iter().enumerate() {
                let Some(Outcome::Edit(Request::Item(ItemOp::SetClipText { text, .. }))) =
                    panel.pick_look(&format!("text/{key}"), index)
                else {
                    panic!("{key} {name} is not taken");
                };
                let row = text_rows(&text, &say)
                    .into_iter()
                    .find(|row| row.key == format!("text/{key}"));
                let current = row.map(|row| row.current);
                assert!(current.is_none_or(|at| at == index as i32), "{key} {name}");
            }
        }
    }

    #[test]
    fn typed_and_slid_numbers_should_be_counted_as_they_are_written() {
        let panel = panel(Some(hello()), vec![effect("hue")]);
        let size = |outcome| match outcome {
            Outcome::Edit(Request::Item(ItemOp::SetClipText { text, .. })) => text.size,
            other => panic!("{other:?}"),
        };
        let typed = |text| panel.commit_look("text/size", text, &say).unwrap();
        assert_eq!(size(typed("25 %")), 0.25);
        assert_eq!(size(typed("150")), 1.5);
        assert!(matches!(typed("big"), Outcome::Invalid(_)));
        assert_eq!(size(panel.slide("text/size", Slide::Reset)), 0.12);
        let Outcome::Edit(Request::Item(ItemOp::SetClipEffect { value, param, .. })) =
            panel.slide("fx/e1/degrees", Slide::To(0.75))
        else {
            panic!("the hue is not set");
        };
        assert_eq!((param.as_str(), value.as_f64()), ("degrees", Some(90.0)));
        let bad = panel.commit_look("text/colour", "red", &say).unwrap();
        assert!(matches!(bad, Outcome::Invalid(_)));
    }

    #[test]
    fn every_effect_should_list_all_its_settings_but_the_pace_not_in_use() {
        for spec in clip_effects() {
            let rows = effect_rows(&[effect(spec.name)], &say);
            // The list to add one, the head, and beats while the pace is in Hz.
            let settings = spec.params.len() - usize::from(spec.animated);
            assert_eq!(rows.len(), 2 + settings, "{}", spec.name);
        }
    }

    #[test]
    fn an_effect_should_be_picked_from_under_its_category() {
        let panel = panel(None, Vec::new());
        let rows = effect_rows(&[], &say);
        assert!(rows[0].headings[0] && !rows[0].headings[1]);
        assert_eq!(panel.pick_look("fx.add", 0), None);
        let Some(Outcome::Edit(Request::Item(ItemOp::AddClipEffect { effect, .. }))) =
            panel.pick_look("fx.add", 1)
        else {
            panic!("the effect is not added");
        };
        assert_eq!(rows[0].choices[1], format!("vj.effect.{effect}"));
    }
}
