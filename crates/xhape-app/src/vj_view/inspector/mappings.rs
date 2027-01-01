//! The Mappings panel of the inspector (plan item V7b): the mappings of the show as rows, what each is driven by and
//! what it drives, the range of a level, the way a button acts, how a slot is followed and the colours of a pad, and
//! the header with the filter, the files and the OSC feedback. The backend keeps and checks the mappings; every row
//! here comes to one of its edits (`VjOp::SetMapping` and the rest), which the screen makes as one step of undo.

use std::collections::BTreeMap;
use std::rc::Rc;

use xhape_project::VideoAsset;
use xhape_project::vj::{Vj, VjOp};
use xhape_project::vj_feedback::Lights;
use xhape_project::vj_mapfile::Controller;
use xhape_project::vj_mapping::{
    ButtonMode, Channel, Class, ColourOwner, Follow, Knob, Mapping, Source, Target,
};

use super::build::{clip_word, layer_word};
use super::effects;
use super::params::units_of;
use super::{Button, Choice, Control, Do, Head, MenuItem, Number, Row, State, Word};
use crate::vj_view::Name;
use crate::vj_view::grid::clip_label;
use crate::vj_view::map::source_label;

/// The kind of source the list shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Midi,
    Osc,
    Dmx,
    Key,
}

impl Filter {
    pub const EVERY: [Self; 5] = [Self::All, Self::Midi, Self::Osc, Self::Dmx, Self::Key];

    /// The key of the words of the filter.
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "vj.mappings.filter.all",
            Self::Midi => "vj.mappings.filter.midi",
            Self::Osc => "vj.mappings.filter.osc",
            Self::Dmx => "vj.mappings.filter.dmx",
            Self::Key => "vj.mappings.filter.key",
        }
    }

    /// Whether a mapping driven by `source` is listed.
    pub fn keeps(self, source: &Source) -> bool {
        matches!(
            (self, source),
            (Self::All, _)
                | (Self::Midi, Source::Midi { .. })
                | (Self::Osc, Source::Osc { .. })
                | (Self::Dmx, Source::Artnet { .. })
                | (Self::Key, Source::Key { .. })
        )
    }
}

/// The serde name of a kind of target, which its words and its class are found by.
fn kind_of(target: &Target) -> String {
    serde_json::to_value(target)
        .ok()
        .and_then(|value| value["kind"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Whether the target names a clip, layer, column, deck, group or effect, which a mapping can follow by slot.
fn has_slot(target: &Target) -> bool {
    let kind = kind_of(target);
    [
        "clip",
        "column",
        "layer",
        "group",
        "deck",
        "effect",
        "generator",
    ]
    .iter()
    .any(|start| kind.starts_with(start))
}

fn missing() -> Word {
    Word::raw("?")
}

fn knob_word(knobs: &[Knob], at: usize) -> Word {
    let number = Word::with("vj.dashboard.knob", at + 1);
    match knobs
        .get(at)
        .and_then(|knob| knob.name.as_ref())
        .filter(|name| !name.is_empty())
    {
        Some(name) => Word::join(vec![number, Word::raw(name)], " "),
        None => number,
    }
}

fn group_word(vj: &Vj, id: &str) -> Word {
    match vj.groups.iter().position(|g| g.id == id) {
        Some(at) => match Name::of(vj.groups[at].name.as_ref(), at + 1) {
            Name::Own(name) => Word::raw(name),
            Name::Numbered(n) => Word::with("vj.group.default", n),
        },
        None => missing(),
    }
}

fn layer_named(vj: &Vj, id: &str) -> Word {
    vj.layers
        .iter()
        .find(|layer| layer.id == id)
        .map_or_else(missing, |layer| layer_word(vj, layer))
}

/// What each DMX channel of `universe` drives, as its source and its target, for the DMX viewer. A 16-bit mapping is
/// under both of its channels; one that waits for its slot to be filled drives nothing.
pub fn dmx_uses(vj: &Vj, videos: &[VideoAsset], universe: u16) -> BTreeMap<u16, Vec<Word>> {
    let mut uses = BTreeMap::<u16, Vec<Word>>::new();
    for mapping in vj.mappings.iter().filter(|mapping| !mapping.parked) {
        let Source::Artnet {
            universe: of,
            channel,
            fine,
        } = mapping.source
        else {
            continue;
        };
        if of != universe {
            continue;
        }
        let target = target_word(vj, videos, &mapping.target);
        let word = Word::join(vec![source_label(&mapping.source), target], " → ");
        for channel in [Some(channel), fine].into_iter().flatten() {
            uses.entry(channel).or_default().push(word.clone());
        }
    }
    uses
}

/// What a target is called in the list: where it is, then what of it.
pub fn target_word(vj: &Vj, videos: &[VideoAsset], target: &Target) -> Word {
    let what = || Word::key(format!("vj.map.target.{}", kind_of(target)));
    let of = |place: Word, last: Word| Word::join(vec![place, last], " · ");
    let clip = |id: &str| match vj.find_clip(id) {
        Some((layer, clip)) => of(
            layer_word(vj, layer),
            clip_word(&clip_label(clip, videos, &vj.graphs)),
        ),
        None => missing(),
    };
    let numbered = |name: Option<&String>, at: Option<usize>| {
        at.map_or_else(
            || Word::raw("1"),
            |at| name.map_or_else(|| Word::raw((at + 1).to_string()), Word::raw),
        )
    };
    match target {
        Target::ClipLaunch { clip: id } => clip(id),
        Target::ClipSpeed { clip: id } => of(clip(id), what()),
        Target::GeneratorNumber { clip: id, name } => {
            let exposed = vj
                .find_clip(id)
                .and_then(|(_, clip)| clip.generator.as_ref())
                .and_then(|generator| generator.graph_control(&vj.graphs, name));
            let last = exposed.map_or_else(
                || Word::first(&[format!("vj.gen.{name}")], name),
                |control| Word::raw(&control.name),
            );
            of(clip(id), last)
        }
        Target::ColumnLaunch { column } => {
            let columns: Vec<_> = vj.columns().collect();
            let at = columns.iter().position(|c| &c.id == column);
            let name = at.and_then(|at| columns[at].name.as_ref());
            Word::join(vec![what(), numbered(name, at)], " ")
        }
        Target::DeckSelect { deck } => {
            let at = vj.decks.iter().position(|d| &d.id == deck);
            let name = at.and_then(|at| vj.decks[at].name.as_ref());
            Word::join(vec![what(), numbered(name, at)], " ")
        }
        Target::EffectBypass { effect } | Target::EffectParam { effect, .. } => {
            let Some(found) = vj.find_effect(effect) else {
                return of(missing(), what());
            };
            let name = effects::name(vj, found);
            match target {
                Target::EffectParam { param, .. } => {
                    let exposed = found.kind.graph_control(&vj.graphs, param);
                    let last = exposed.map_or_else(
                        || {
                            Word::first(
                                &[
                                    format!("vj.effect.{}.{param}", found.kind.name()),
                                    format!("vj.effect.param.{param}"),
                                ],
                                param,
                            )
                        },
                        |control| Word::raw(&control.name),
                    );
                    of(name, last)
                }
                _ => of(name, what()),
            }
        }
        Target::Colour { owner, channel } => {
            let place = match owner {
                ColourOwner::Master { master } => vj
                    .master(master)
                    .map_or_else(missing, |master| Word::raw(&master.name)),
                ColourOwner::Effect { effect, param } => {
                    let name = vj
                        .find_effect(effect)
                        .map_or_else(missing, |found| effects::name(vj, found));
                    of(
                        name,
                        Word::first(&[format!("vj.effect.param.{param}")], param),
                    )
                }
                ColourOwner::Generator { clip: id, name } => {
                    of(clip(id), Word::first(&[format!("vj.gen.{name}")], name))
                }
            };
            of(place, Word::key(format!("vj.colour.{}", channel.name())))
        }
        Target::Dashboard { knob } => knob_word(&vj.dashboard, *knob),
        Target::LayerDashboard { layer, knob } => {
            let knobs = vj
                .layers
                .iter()
                .find(|l| &l.id == layer)
                .map(|l| &l.dashboard);
            of(
                layer_named(vj, layer),
                knob_word(knobs.map_or(&[], |k| k.as_slice()), *knob),
            )
        }
        Target::ClipDashboard { clip: id, knob } => {
            let knobs = vj.find_clip(id).map(|(_, clip)| &clip.dashboard);
            of(
                clip(id),
                knob_word(knobs.map_or(&[], |k| k.as_slice()), *knob),
            )
        }
        Target::LayerStop { layer }
        | Target::LayerAutopilot { layer }
        | Target::LayerBypass { layer }
        | Target::LayerSolo { layer }
        | Target::LayerMaster { layer }
        | Target::LayerVolume { layer }
        | Target::LayerOpacity { layer }
        | Target::LayerTransition { layer } => of(layer_named(vj, layer), what()),
        Target::LayerMixer { layer, name } => {
            let control = vj
                .layers
                .iter()
                .find(|l| &l.id == layer)
                .and_then(|l| l.mixer.as_ref())
                .and_then(|mixer| vj.graphs.control(&mixer.patch, name));
            of(
                layer_named(vj, layer),
                Word::raw(control.map_or(name.as_str(), |c| c.name.as_str())),
            )
        }
        Target::LayerTransitionMixer { layer, name } => {
            let control = vj
                .layers
                .iter()
                .find(|l| &l.id == layer)
                .and_then(|l| l.transition_mixer.as_ref())
                .and_then(|patch| vj.graphs.control(patch, name));
            of(
                layer_named(vj, layer),
                Word::raw(control.map_or(name.as_str(), |c| c.name.as_str())),
            )
        }
        Target::GroupMixer { group, name } => {
            let control = vj
                .group(group)
                .and_then(|g| g.mixer.as_ref())
                .and_then(|mixer| vj.graphs.control(&mixer.patch, name));
            of(
                group_word(vj, group),
                Word::raw(control.map_or(name.as_str(), |c| c.name.as_str())),
            )
        }
        Target::GroupBypass { group }
        | Target::GroupSolo { group }
        | Target::GroupMaster { group }
        | Target::GroupOpacity { group } => of(group_word(vj, group), what()),
        _ => what(),
    }
}

/// How the number a continuous target takes is counted: the shown number is the value times the first, then its unit
/// and its decimals.
pub(super) fn units(vj: &Vj, target: &Target) -> (f64, String, usize) {
    match target {
        Target::LayerMaster { .. }
        | Target::LayerVolume { .. }
        | Target::LayerOpacity { .. }
        | Target::GroupMaster { .. }
        | Target::GroupOpacity { .. }
        | Target::Crossfader
        | Target::CompositionMaster
        | Target::Dashboard { .. }
        | Target::LayerDashboard { .. }
        | Target::ClipDashboard { .. } => (100.0, "%".into(), 0),
        Target::Colour { channel, .. } => match channel {
            Channel::Red | Channel::Green | Channel::Blue => (255.0, String::new(), 0),
            Channel::Hue => (360.0, "°".into(), 0),
            Channel::Saturation | Channel::Value => (100.0, "%".into(), 0),
        },
        Target::LayerTransition { .. } => (1.0, "s".into(), 1),
        Target::Bpm => (1.0, "BPM".into(), 0),
        Target::ClipSpeed { .. } => (1.0, "×".into(), 2),
        other => units_of(vj, other).unwrap_or((1.0, String::new(), 2)),
    }
}

// ---- Pads ----

/// A state of a pad that has a colour of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pad {
    Off,
    Loaded,
    On,
}

impl Pad {
    fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Loaded => "loaded",
            Self::On => "on",
        }
    }

    fn of(self, lights: Lights) -> u8 {
        match self {
            Self::Off => lights.off,
            Self::Loaded => lights.loaded,
            Self::On => lights.on,
        }
    }

    fn put(self, mut lights: Lights, value: u8) -> Lights {
        match self {
            Self::Off => lights.off = value,
            Self::Loaded => lights.loaded = value,
            Self::On => lights.on = value,
        }
        lights
    }
}

/// The states a target's pad shows: a clip or a column is dark, loaded or playing; a switch is off or on; `None` when
/// the target has no light.
fn pads_of(target: &Target) -> Option<&'static [Pad]> {
    match target {
        Target::ClipLaunch { .. } | Target::ColumnLaunch { .. } => {
            Some(&[Pad::Off, Pad::Loaded, Pad::On])
        }
        Target::LayerStop { .. }
        | Target::DeckSelect { .. }
        | Target::StopAll
        | Target::Blackout
        | Target::LayerBypass { .. }
        | Target::LayerSolo { .. }
        | Target::GroupBypass { .. }
        | Target::GroupSolo { .. }
        | Target::EffectBypass { .. }
        | Target::BpmPause => Some(&[Pad::Off, Pad::On]),
        _ => None,
    }
}

/// What the pads of one place show: a fold head that opens their colours (the fold set holds the ones that are open,
/// the opposite of an effect's), and a row for each state, as a colour name for a controller with a colour table and
/// as a number for one without.
struct Pads<'a> {
    id: &'a str,
    title: &'a str,
    pads: &'static [Pad],
    shown: Lights,
    /// The colours that apply when the pad has none of its own, to go back to.
    custom: bool,
    palette: bool,
    set: Rc<dyn Fn(Option<Lights>) -> VjOp>,
}

impl Pads<'_> {
    fn rows(&self, state: &State) -> Vec<Row> {
        let fold = format!("pads:{}", self.id);
        let open = state.folded.contains(&fold);
        let mut rows = vec![Row::head(
            format!("{}/pads", self.id),
            Word::key(self.title),
            Head {
                fold: Some((fold, !open)),
                ..Head::default()
            },
        )];
        if !open {
            return rows;
        }
        for &pad in self.pads {
            let id = format!("{}/pad/{}", self.id, pad.key());
            let label = Word::key(format!("vj.lights.{}", pad.key()));
            let (value, shown, set) = (pad.of(self.shown), self.shown, self.set.clone());
            let row = if self.palette {
                let mut values: Vec<u8> = (0..=6).collect();
                if !values.contains(&value) {
                    values.push(value);
                }
                let options = values
                    .iter()
                    .map(|v| Choice {
                        word: if *v <= 6 {
                            Word::key(format!("vj.lights.apc.{v}"))
                        } else {
                            Word::raw(v.to_string())
                        },
                        heading: false,
                    })
                    .collect();
                let current = values.iter().position(|v| *v == value);
                Row::new(
                    id,
                    label,
                    Control::Select {
                        options,
                        current,
                        pick: Rc::new(move |at| {
                            values.get(at).map(|v| set(Some(pad.put(shown, *v))))
                        }),
                    },
                )
            } else {
                let number = Number::new(
                    Word::raw(""),
                    f64::from(value),
                    (0.0, 127.0),
                    0.0,
                    move |v| Some(set(Some(pad.put(shown, v as u8)))),
                )
                .whole();
                Row::numbers(id, label, vec![number])
            };
            rows.push(row.deep());
        }
        if self.custom {
            rows.push(
                Row::new(
                    format!("{}/pads-reset", self.id),
                    Word::raw(""),
                    Control::Buttons(vec![Button::text(
                        "",
                        Word::key("vj.lights.reset"),
                        Do::Edit((self.set)(None)),
                    )]),
                )
                .deep(),
            );
        }
        rows
    }
}

// ---- Rows ----

fn set_mapping(
    m: &Mapping,
) -> impl Fn(Option<f32>, Option<f32>, Option<bool>, Option<ButtonMode>) -> VjOp + 'static {
    let (id, min, max, invert, mode) = (m.id.clone(), m.min, m.max, m.invert, m.mode);
    move |new_min, new_max, new_invert, new_mode| VjOp::SetMapping {
        mapping: id.clone(),
        min: new_min.unwrap_or(min),
        max: new_max.unwrap_or(max),
        invert: new_invert.unwrap_or(invert),
        mode: new_mode.unwrap_or(mode),
    }
}

fn range_row(vj: &Vj, m: &Mapping) -> Row {
    let (lo, hi) = m.target.range(vj).unwrap_or((0.0, 1.0));
    let (shown, unit, decimals) = units(vj, &m.target);
    let set = Rc::new(set_mapping(m));
    let number = |tag: &str, value: f32, reset: f32, is_min: bool| {
        let set = set.clone();
        Number::new(
            Word::raw(tag),
            f64::from(value),
            (f64::from(lo), f64::from(hi)),
            f64::from(reset),
            move |v| {
                Some(if is_min {
                    set(Some(v as f32), None, None, None)
                } else {
                    set(None, Some(v as f32), None, None)
                })
            },
        )
        .unit(&unit, decimals)
        .scaled(shown)
    };
    Row::numbers(
        format!("{}/range", m.id),
        Word::key("vj.mappings.range"),
        vec![number("↓", m.min, lo, true), number("↑", m.max, hi, false)],
    )
}

fn invert_row(m: &Mapping) -> Row {
    let set = set_mapping(m);
    Row::new(
        format!("{}/invert", m.id),
        Word::key("vj.mappings.invert"),
        Control::Flag {
            on: m.invert,
            set: Rc::new(move |on| Some(set(None, None, Some(on), None))),
        },
    )
}

fn mode_row(m: &Mapping) -> Row {
    let modes: Vec<(ButtonMode, &str)> = if m.target.class() == Class::Switch {
        vec![
            (ButtonMode::Trigger, "trigger"),
            (ButtonMode::Toggle, "toggle"),
            (ButtonMode::Hold, "hold"),
        ]
    } else {
        vec![(ButtonMode::Trigger, "trigger"), (ButtonMode::Hold, "hold")]
    };
    let set = set_mapping(m);
    Row::new(
        format!("{}/mode", m.id),
        Word::key("vj.mappings.mode"),
        Control::Select {
            options: modes
                .iter()
                .map(|(_, name)| Choice {
                    word: Word::key(format!("vj.mappings.mode.{name}")),
                    heading: false,
                })
                .collect(),
            current: Some(
                modes
                    .iter()
                    .position(|(mode, _)| *mode == m.mode)
                    .unwrap_or(0),
            ),
            pick: Rc::new(move |at| {
                modes
                    .get(at)
                    .map(|(mode, _)| set(None, None, None, Some(*mode)))
            }),
        },
    )
}

fn follow_row(m: &Mapping) -> Row {
    let id = m.id.clone();
    let follows = [(Follow::Position, "position"), (Follow::Id, "id")];
    Row::new(
        format!("{}/follow", m.id),
        Word::key("vj.mappings.followLabel"),
        Control::Select {
            options: follows
                .iter()
                .map(|(_, name)| Choice {
                    word: Word::key(format!("vj.mappings.follow.{name}")),
                    heading: false,
                })
                .collect(),
            current: follows.iter().position(|(follow, _)| *follow == m.follow),
            pick: Rc::new(move |at| {
                follows.get(at).map(|(follow, _)| VjOp::SetMappingFollow {
                    mapping: id.clone(),
                    follow: *follow,
                })
            }),
        },
    )
}

/// The channel of the low byte of a 16-bit DMX value, typed; empty is 8 bits.
fn fine_row(m: &Mapping, fine: Option<u16>) -> Row {
    let id = m.id.clone();
    Row::new(
        format!("{}/fine", m.id),
        Word::key("vj.mappings.fine"),
        Control::Text {
            value: fine.map(|f| f.to_string()).unwrap_or_default(),
            placeholder: Word::raw("–"),
            set: Rc::new(move |text| {
                let text = text.trim();
                let fine = if text.is_empty() {
                    None
                } else {
                    Some(text.parse::<u16>().ok()?)
                };
                Some(VjOp::SetMappingFine {
                    mapping: id.clone(),
                    fine,
                })
            }),
        },
    )
}

/// The colours the pad of a MIDI mapping starts from: the grid's, then the controller's.
fn pad_colours(vj: &Vj, port: Option<&str>) -> (Lights, bool) {
    let port = port.unwrap_or_default();
    (
        vj.lights.unwrap_or_else(|| Lights::preset(port)),
        Lights::palette(port).is_some(),
    )
}

fn mapping_rows(vj: &Vj, videos: &[VideoAsset], m: &Mapping, state: &State) -> Vec<Row> {
    let fold = format!("map:{}", m.id);
    let folded = state.folded.contains(&fold);
    let label = if m.parked {
        Word::key("vj.mappings.parked")
    } else {
        target_word(vj, videos, &m.target)
    };
    let mut rows = vec![Row::head(
        format!("{}/head", m.id),
        label,
        Head {
            buttons: vec![Button::icon(
                "trash",
                "vj.mappings.delete",
                Do::Edit(VjOp::RemoveMapping {
                    mapping: m.id.clone(),
                }),
            )],
            fold: Some((fold, folded)),
            dim: m.parked,
            count: Some(source_label(&m.source)),
        },
    )];
    if folded {
        return rows;
    }
    if m.parked {
        rows.push(Row::note(
            format!("{}/parked", m.id),
            Word::key("vj.mappings.parkedNote"),
        ));
    }
    match m.target.class() {
        Class::Continuous => {
            rows.push(range_row(vj, m));
            rows.push(invert_row(m));
        }
        _ => rows.push(mode_row(m)),
    }
    if let Source::Artnet { fine, .. } = &m.source {
        rows.push(fine_row(m, *fine));
    }
    if let (Source::Midi { port, .. }, Some(pads)) = (&m.source, pads_of(&m.target)) {
        let (base, palette) = pad_colours(vj, port.as_deref());
        let id = m.id.clone();
        rows.extend(
            Pads {
                id: &m.id,
                title: "vj.lights.title",
                pads,
                shown: m.lights.unwrap_or(base),
                custom: m.lights.is_some(),
                palette,
                set: Rc::new(move |lights| VjOp::SetMappingLights {
                    mapping: id.clone(),
                    lights,
                }),
            }
            .rows(state),
        );
    }
    if has_slot(&m.target) {
        rows.push(follow_row(m));
    }
    rows
}

/// The rows of the Mappings panel.
pub(super) fn rows(vj: &Vj, videos: &[VideoAsset], state: &State) -> Vec<Row> {
    let all = &vj.mappings;
    let mut rows = vec![
        Row::section(
            "count",
            Word::with("vj.mappings.count", all.len()),
            Head::default(),
        ),
        Row::new(
            "map-mode",
            Word::key("vj.map.mode"),
            Control::Switch {
                on: state.map_on,
                act: Do::MapMode,
            },
        ),
        Row::new(
            "filter",
            Word::key("vj.mappings.source"),
            Control::Menu {
                title: Word::key(state.filter.key()),
                items: Filter::EVERY
                    .iter()
                    .map(|filter| MenuItem {
                        word: Word::key(filter.key()),
                        on: *filter == state.filter,
                        act: Do::Filter(*filter),
                    })
                    .collect(),
                ticks: false,
            },
        ),
    ];
    let nothing_to_write = all.is_empty() && vj.dashboard.iter().all(|knob| knob.links.is_empty());
    rows.push(Row::new(
        "files",
        Word::raw(""),
        Control::Buttons(vec![
            Button::text("", Word::key("vj.mapfile.import"), Do::ImportMappings),
            Button::text("", Word::key("vj.mapfile.export"), Do::ExportMappings)
                .disabled(nothing_to_write),
        ]),
    ));
    rows.push(Row::new(
        "controller",
        Word::key("vj.controllers"),
        Control::Menu {
            title: Word::key("vj.controllers.pick"),
            items: Controller::ALL
                .iter()
                .map(|controller| MenuItem {
                    word: Word::raw(controller.name()),
                    on: false,
                    act: Do::ControllerPreset(*controller),
                })
                .collect(),
            ticks: false,
        },
    ));
    let osc = vj.osc_feedback.join(", ");
    rows.push(
        Row::new(
            "osc-feedback",
            Word::key("vj.oscFeedback"),
            Control::Text {
                value: osc,
                placeholder: Word::key("vj.oscFeedback.placeholder"),
                set: Rc::new(|text| Some(VjOp::SetOscFeedback { destinations: text })),
            },
        )
        .hint(Word::key("vj.oscFeedback.note")),
    );
    if all
        .iter()
        .any(|m| matches!(m.source, Source::Midi { .. }) && pads_of(&m.target).is_some())
    {
        let (base, palette) = pad_colours(vj, None);
        rows.extend(
            Pads {
                id: "grid",
                title: "vj.lights.grid",
                pads: &[Pad::Off, Pad::Loaded, Pad::On],
                shown: vj.lights.unwrap_or(base),
                custom: vj.lights.is_some(),
                palette,
                set: Rc::new(|lights| VjOp::SetLights { lights }),
            }
            .rows(state),
        );
    }
    let listed: Vec<&Mapping> = all
        .iter()
        .filter(|m| state.filter.keeps(&m.source))
        .collect();
    if listed.is_empty() {
        let key = if all.is_empty() {
            "vj.mappings.empty"
        } else {
            "vj.mappings.emptyFilter"
        };
        rows.push(Row::note("empty", Word::key(key)));
    }
    for m in listed {
        rows.extend(mapping_rows(vj, videos, m, state));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use xhape_core::FrameRate;
    use xhape_project::vj::apply;
    use xhape_project::vj_mapping::MidiKind;
    use xhape_project::{Project, ProjectMode};

    fn show() -> Project {
        let mut project = Project::new("Show", FrameRate::Fps25);
        project.mode = ProjectMode::Vj;
        let mut n = 0;
        project.vj = Vj::starting(&mut || {
            n += 1;
            format!("g{n}")
        });
        project
    }

    fn midi(kind: MidiKind, number: u8, port: Option<&str>) -> Source {
        Source::Midi {
            port: port.map(str::to_owned),
            channel: 1,
            kind,
            number,
        }
    }

    fn map(project: &mut Project, source: Source, target: Target) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        apply(project, VjOp::AddMapping { source, target }, || {
            format!(
                "m{}",
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            )
        })
        .unwrap();
    }

    fn mapped(project: &Project, target: &Target) -> String {
        project
            .vj
            .mappings
            .iter()
            .find(|m| &m.target == target)
            .expect("mapped")
            .id
            .clone()
    }

    fn of(project: &Project, state: &State) -> Vec<Row> {
        rows(&project.vj, &project.videos, state)
    }

    fn find<'a>(rows: &'a [Row], id: &str) -> &'a Row {
        rows.iter()
            .find(|row| row.id == id)
            .unwrap_or_else(|| panic!("no row {id}"))
    }

    fn has(rows: &[Row], id: &str) -> bool {
        rows.iter().any(|row| row.id == id)
    }

    fn apply_op(project: &mut Project, op: VjOp) {
        apply(project, op, String::new).unwrap();
    }

    #[test]
    fn an_empty_show_should_say_so_and_a_filter_with_nothing_should_say_that() {
        let mut project = show();
        let state = State::default();
        let rows = of(&project, &state);
        assert_eq!(
            find(&rows, "count").label,
            Word::with("vj.mappings.count", 0)
        );
        assert_eq!(find(&rows, "empty").label, Word::key("vj.mappings.empty"));
        // Nothing to write: the export key is off.
        let Control::Buttons(files) = &find(&rows, "files").control else {
            panic!("keys")
        };
        assert!(!files[0].disabled && files[1].disabled);
        let layer = project.vj.layers[0].id.clone();
        map(
            &mut project,
            midi(MidiKind::Cc, 7, None),
            Target::LayerOpacity { layer },
        );
        let state = State {
            filter: Filter::Osc,
            ..State::default()
        };
        let rows = of(&project, &state);
        assert_eq!(
            find(&rows, "empty").label,
            Word::key("vj.mappings.emptyFilter")
        );
        assert_eq!(
            find(&rows, "count").label,
            Word::with("vj.mappings.count", 1)
        );
    }

    #[test]
    fn the_header_should_show_map_mode_the_filter_and_the_feedback() {
        let mut project = show();
        apply_op(
            &mut project,
            VjOp::SetOscFeedback {
                destinations: "10.0.0.2:9000, 10.0.0.3:9001".into(),
            },
        );
        let state = State {
            map_on: true,
            filter: Filter::Dmx,
            ..State::default()
        };
        let rows = of(&project, &state);
        let Control::Switch { on, act } = &find(&rows, "map-mode").control else {
            panic!("a switch")
        };
        assert!(*on && *act == Do::MapMode);
        let Control::Menu { title, items, .. } = &find(&rows, "filter").control else {
            panic!("a menu")
        };
        assert_eq!(*title, Word::key("vj.mappings.filter.dmx"));
        assert_eq!(items.len(), 5);
        assert_eq!(items.iter().filter(|i| i.on).count(), 1);
        // A pick of the menu asks for that filter.
        assert_eq!(
            find(&rows, "filter").press(1, false),
            Do::Filter(Filter::Midi)
        );
        let Control::Text { value, set, .. } = &find(&rows, "osc-feedback").control else {
            panic!("text")
        };
        assert_eq!(value, "10.0.0.2:9000, 10.0.0.3:9001");
        assert_eq!(
            set("".into()),
            Some(VjOp::SetOscFeedback {
                destinations: String::new()
            })
        );
    }

    #[test]
    fn a_level_should_have_a_range_in_its_own_units_and_an_invert_switch() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        let target = Target::LayerOpacity { layer };
        map(&mut project, midi(MidiKind::Cc, 7, None), target.clone());
        let id = mapped(&project, &target);
        let rows = of(&project, &State::default());
        let range = find(&rows, &format!("{id}/range"));
        let (min, max) = (range.number(0).unwrap(), range.number(1).unwrap());
        assert_eq!((min.min, min.max, min.unit.as_str()), (0.0, 1.0, "%"));
        assert_eq!((min.text(), max.text()), ("0".into(), "100".into()));
        // Setting the top to a half keeps the rest.
        assert_eq!(
            max.at(0.5),
            Some(VjOp::SetMapping {
                mapping: id.clone(),
                min: 0.0,
                max: 0.5,
                invert: false,
                mode: ButtonMode::Trigger,
            })
        );
        assert_eq!(min.default, 0.0);
        assert_eq!(max.default, 1.0);
        assert_eq!(
            find(&rows, &format!("{id}/invert")).flag(true),
            Some(VjOp::SetMapping {
                mapping: id.clone(),
                min: 0.0,
                max: 1.0,
                invert: true,
                mode: ButtonMode::Trigger,
            })
        );
        assert!(!has(&rows, &format!("{id}/mode")));
        // The edit is one the backend takes.
        let mut moved = project.clone();
        apply_op(&mut moved, max.at(0.5).unwrap());
        assert_eq!(moved.vj.mappings[0].max, 0.5);
    }

    #[test]
    fn a_tempo_and_a_transition_should_be_counted_in_their_units() {
        let project = show();
        let (shown, unit, decimals) = units(&project.vj, &Target::Bpm);
        assert_eq!((shown, unit.as_str(), decimals), (1.0, "BPM", 0));
        let layer = project.vj.layers[0].id.clone();
        let (_, unit, decimals) = units(&project.vj, &Target::LayerTransition { layer });
        assert_eq!((unit.as_str(), decimals), ("s", 1));
    }

    #[test]
    fn a_button_should_pick_its_mode_among_those_its_target_takes() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        let bypass = Target::LayerBypass {
            layer: layer.clone(),
        };
        let stop = Target::LayerStop { layer };
        map(&mut project, midi(MidiKind::Note, 36, None), bypass.clone());
        map(&mut project, midi(MidiKind::Note, 37, None), stop.clone());
        let (a, b) = (mapped(&project, &bypass), mapped(&project, &stop));
        let rows = of(&project, &State::default());
        let switch = find(&rows, &format!("{a}/mode"));
        let Control::Select {
            options, current, ..
        } = &switch.control
        else {
            panic!("a select")
        };
        // A switch is added toggling.
        assert_eq!((options.len(), *current), (3, Some(1)));
        let Control::Select { options, .. } = &find(&rows, &format!("{b}/mode")).control else {
            panic!("a select")
        };
        assert_eq!(options.len(), 2);
        let hold = switch.pick(2).unwrap();
        let mut held = project.clone();
        apply_op(&mut held, hold);
        assert!(
            held.vj
                .mappings
                .iter()
                .any(|m| m.id == a && m.mode == ButtonMode::Hold)
        );
        assert!(find(&rows, &format!("{b}/mode")).pick(1).is_some());
        assert!(find(&rows, &format!("{b}/mode")).pick(2).is_none());
    }

    #[test]
    fn a_slot_should_be_followed_by_position_or_by_id() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        let target = Target::LayerStop { layer };
        map(&mut project, midi(MidiKind::Note, 36, None), target.clone());
        map(
            &mut project,
            midi(MidiKind::Note, 37, None),
            Target::StopAll,
        );
        let id = mapped(&project, &target);
        let all = mapped(&project, &Target::StopAll);
        let rows = of(&project, &State::default());
        assert!(!has(&rows, &format!("{all}/follow")));
        let follow = find(&rows, &format!("{id}/follow"));
        assert_eq!(
            follow.pick(0),
            Some(VjOp::SetMappingFollow {
                mapping: id.clone(),
                follow: Follow::Position
            })
        );
        let mut moved = project.clone();
        apply_op(&mut moved, follow.pick(0).unwrap());
        assert_eq!(moved.vj.mappings[0].follow, Follow::Position);
    }

    #[test]
    fn a_dmx_mapping_should_type_its_fine_channel() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        let target = Target::LayerMaster { layer };
        let source = Source::Artnet {
            universe: 0,
            channel: 10,
            fine: None,
        };
        map(&mut project, source, target.clone());
        let id = mapped(&project, &target);
        let rows = of(&project, &State::default());
        let row = find(&rows, &format!("{id}/fine"));
        assert_eq!(
            row.text("11".into()),
            Some(VjOp::SetMappingFine {
                mapping: id.clone(),
                fine: Some(11)
            })
        );
        assert_eq!(
            row.text(" ".into()),
            Some(VjOp::SetMappingFine {
                mapping: id.clone(),
                fine: None
            })
        );
        assert_eq!(row.text("eleven".into()), None);
        // Another source has none.
        let mut other = show();
        let layer = other.vj.layers[0].id.clone();
        map(
            &mut other,
            midi(MidiKind::Cc, 1, None),
            Target::LayerMaster { layer },
        );
        assert!(
            !of(&other, &State::default())
                .iter()
                .any(|r| r.id.ends_with("/fine"))
        );
    }

    #[test]
    fn the_pads_of_a_controller_should_be_coloured_by_name_or_by_number() {
        let mut project = show();
        let column = project.vj.decks[0].columns[0].id.clone();
        let target = Target::ColumnLaunch { column };
        map(
            &mut project,
            midi(MidiKind::Note, 52, Some("APC40")),
            target.clone(),
        );
        let id = mapped(&project, &target);
        let mut state = State::default();
        // Shut until the head is opened.
        let shut = of(&project, &state);
        assert!(has(&shut, &format!("{id}/pads")) && !has(&shut, &format!("{id}/pad/on")));
        assert!(has(&shut, "grid/pads"));
        state.folded.insert(format!("pads:{id}"));
        let rows = of(&project, &state);
        // An APC has a colour table: a select of names, the clip yellow and playing green.
        let on = find(&rows, &format!("{id}/pad/on"));
        let Control::Select {
            options, current, ..
        } = &on.control
        else {
            panic!("a colour name")
        };
        assert_eq!(options[1].word, Word::key("vj.lights.apc.1"));
        assert_eq!(*current, Some(1));
        let red = on.pick(3).unwrap();
        assert_eq!(
            red,
            VjOp::SetMappingLights {
                mapping: id.clone(),
                lights: Some(Lights {
                    off: 0,
                    loaded: 5,
                    on: 3
                }),
            }
        );
        // No colours of its own yet, so nothing to go back to.
        assert!(!has(&rows, &format!("{id}/pads-reset")));
        let mut coloured = project.clone();
        apply_op(&mut coloured, red);
        let rows = of(&coloured, &state);
        assert!(has(&rows, &format!("{id}/pads-reset")));
        let reset = find(&rows, &format!("{id}/pads-reset")).press(0, false);
        assert_eq!(
            reset,
            Do::Edit(VjOp::SetMappingLights {
                mapping: id.clone(),
                lights: None
            })
        );
        // Another controller takes numbers of 0 to 127.
        let mut plain = show();
        let column = plain.vj.decks[0].columns[0].id.clone();
        let target = Target::ColumnLaunch { column };
        map(
            &mut plain,
            midi(MidiKind::Note, 52, Some("Launchpad")),
            target.clone(),
        );
        let id = mapped(&plain, &target);
        let mut state = State::default();
        state.folded.insert(format!("pads:{id}"));
        let rows = of(&plain, &state);
        let number = find(&rows, &format!("{id}/pad/loaded")).number(0).unwrap();
        assert_eq!((number.value, number.max), (32.0, 127.0));
        assert_eq!(
            number.at(40.0),
            Some(VjOp::SetMappingLights {
                mapping: id,
                lights: Some(Lights {
                    off: 0,
                    loaded: 40,
                    on: 127
                }),
            })
        );
    }

    #[test]
    fn the_pads_of_the_grid_should_be_there_only_when_a_pad_is_mapped() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        map(
            &mut project,
            midi(MidiKind::Cc, 7, None),
            Target::LayerMaster { layer },
        );
        assert!(!has(&of(&project, &State::default()), "grid/pads"));
        let mut state = State::default();
        state.folded.insert("pads:grid".into());
        map(
            &mut project,
            midi(MidiKind::Note, 36, None),
            Target::StopAll,
        );
        let rows = of(&project, &state);
        assert!(has(&rows, "grid/pad/loaded"));
        assert_eq!(
            find(&rows, "grid/pad/on").number(0).unwrap().at(100.0),
            Some(VjOp::SetLights {
                lights: Some(Lights {
                    off: 0,
                    loaded: 32,
                    on: 100
                })
            })
        );
    }

    #[test]
    fn a_mapping_should_fold_and_go_with_one_edit() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        let target = Target::LayerOpacity { layer };
        map(&mut project, midi(MidiKind::Cc, 7, None), target.clone());
        let id = mapped(&project, &target);
        let rows = of(&project, &State::default());
        let head = find(&rows, &format!("{id}/head"));
        let Control::Head(shown) = &head.control else {
            panic!("a head")
        };
        assert_eq!(
            shown.count,
            Some(source_label(&midi(MidiKind::Cc, 7, None)))
        );
        assert_eq!(
            head.press(0, false),
            Do::Edit(VjOp::RemoveMapping {
                mapping: id.clone()
            })
        );
        assert_eq!(head.fold(), Do::Fold(format!("map:{id}")));
        let mut state = State::default();
        assert!(state.apply(&head.fold()));
        let folded = of(&project, &state);
        assert!(has(&folded, &format!("{id}/head")) && !has(&folded, &format!("{id}/range")));
        // A removed mapping is out of the list.
        let mut gone = project.clone();
        let Do::Edit(remove) = head.press(0, false) else {
            panic!("an edit")
        };
        apply_op(&mut gone, remove);
        assert_eq!(
            find(&of(&gone, &State::default()), "empty").label,
            Word::key("vj.mappings.empty")
        );
    }

    #[test]
    fn a_parked_mapping_should_say_its_slot_is_empty() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        map(
            &mut project,
            midi(MidiKind::Note, 36, None),
            Target::LayerStop { layer },
        );
        project.vj.mappings[0].parked = true;
        let rows = of(&project, &State::default());
        let id = project.vj.mappings[0].id.clone();
        assert_eq!(
            find(&rows, &format!("{id}/head")).label,
            Word::key("vj.mappings.parked")
        );
        assert!(has(&rows, &format!("{id}/parked")));
    }

    #[test]
    fn a_target_should_be_named_by_where_it_is_and_what_of_it() {
        let mut project = show();
        let layer = project.vj.layers[0].id.clone();
        let say = |key: &str| key.to_owned();
        let with = |key: &str, value: &str| format!("{key}({value})");
        let word =
            |target: &Target| target_word(&project.vj, &project.videos, target).text(&say, &with);
        assert_eq!(
            word(&Target::LayerOpacity {
                layer: layer.clone()
            }),
            "vj.layer.default(1) · vj.map.target.layerOpacity"
        );
        assert_eq!(word(&Target::StopAll), "vj.map.target.stopAll");
        assert_eq!(
            word(&Target::LayerStop {
                layer: "gone".into()
            }),
            "? · vj.map.target.layerStop"
        );
        assert_eq!(word(&Target::Dashboard { knob: 2 }), "vj.dashboard.knob(3)");
        let column = project.vj.decks[0].columns[1].id.clone();
        assert_eq!(
            word(&Target::ColumnLaunch { column }),
            "vj.map.target.columnLaunch 2"
        );
        apply_op(
            &mut project,
            VjOp::RenameLayer {
                layer: layer.clone(),
                name: "Back".into(),
            },
        );
        let word =
            |target: &Target| target_word(&project.vj, &project.videos, target).text(&say, &with);
        assert_eq!(
            word(&Target::LayerBypass { layer }),
            "Back · vj.map.target.layerBypass"
        );
    }
}
