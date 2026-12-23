//! The controls a graph exposes to the VJ window ("Expose in VJ" of the Graph Editor): a number over the range of
//! the control, or a switch. A clip, an effect, a layer and a group keep their own value of each, by the control's
//! key; the mixer of the composition is one for the show, so its controls change the graph itself.

use std::collections::BTreeMap;
use std::rc::Rc;

use xhape_project::graph::{ExposedInput, Patch, PatchKind};
use xhape_project::vj::{
    Clip, Effect, Generator, Group, Layer, LayerMixer, ModTarget, Modulation, Vj, VjOp,
};
use xhape_project::vj_effects::EffectKind;
use xhape_project::vj_mapping::Target;
use xhape_project::vj_modulation::{GENERATOR_FIELD, MIXER_FIELD};

use super::super::library::graph_word;
use super::build::number_row;
use super::modulation::Range;
use super::{Control, Head, Number, Row, State, Word};

type Values = BTreeMap<String, f32>;
/// What a modulation of a number is set on, and the one it has.
type Modulated = (ModTarget, Option<Modulation>);

/// Whoever keeps values of its own for the controls of a graph.
struct Owner<'a> {
    id: String,
    patch: Option<&'a Patch>,
    values: &'a Values,
    /// The edit that keeps these values.
    set: Rc<dyn Fn(Values) -> VjOp>,
    map: &'a dyn Fn(String) -> Target,
    /// What drives the number of a key by itself; `None` where nothing can.
    modulation: &'a dyn Fn(&str) -> Option<Modulated>,
}

/// The value the graph gives a control, the default of those who never changed it.
fn default_of(patch: &Patch, field: &ExposedInput) -> Option<f32> {
    patch
        .nodes
        .iter()
        .find(|node| node.id == field.node)?
        .values
        .get(&field.input)
        .copied()
}

fn toggle(
    id: String,
    field: &ExposedInput,
    value: f32,
    set: impl Fn(f32) -> VjOp + 'static,
) -> Row {
    Row::new(
        id,
        Word::raw(&field.name),
        Control::Flag {
            on: value >= 0.5,
            set: Rc::new(move |on| Some(set(f32::from(on)))),
        },
    )
}

/// `default` is what a double click goes back to.
fn number(
    field: &ExposedInput,
    value: f32,
    default: f32,
    set: impl Fn(f32) -> VjOp + 'static,
) -> Number {
    let (min, max) = field.range();
    Number::new(
        Word::raw("↔"),
        f64::from(value),
        (f64::from(min), f64::from(max)),
        f64::from(default),
        move |value| Some(set(value as f32)),
    )
    .step(0.01)
}

fn rows(owner: &Owner<'_>, state: &State) -> Vec<Row> {
    let Some(patch) = owner.patch else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for field in &patch.exposed {
        let Some(default) = default_of(patch, field) else {
            continue;
        };
        let key = field.key();
        let value = field.fit(owner.values.get(&key).copied().unwrap_or(default));
        let id = format!("{}/graph/{key}", owner.id);
        let (values, set, name) = (owner.values.clone(), owner.set.clone(), key.clone());
        let edit = move |value| {
            let mut next = values.clone();
            next.insert(name.clone(), value);
            set(next)
        };
        if field.is_toggle() {
            out.push(toggle(id, field, value, edit).mapped((owner.map)(key)));
            continue;
        }
        let (min, max) = field.range();
        let modulated = (owner.modulation)(&key)
            .map(|(target, now)| (target, now, Range::new(min, max, 1.0, "", 2)));
        let number = number(field, value, default, edit).mapped((owner.map)(key));
        out.extend(number_row(
            id,
            Word::raw(&field.name),
            vec![(number, modulated)],
            state,
        ));
    }
    out
}

/// The controls of the graph a generator clip draws.
pub(super) fn clip(vj: &Vj, clip: &Clip, state: &State) -> Vec<Row> {
    let Some(Generator::Graph { patch, values }) = &clip.generator else {
        return Vec::new();
    };
    let (id, graph) = (clip.id.clone(), patch.clone());
    rows(
        &Owner {
            id: format!("{id}/generator"),
            patch: vj.graphs.generator(patch),
            values,
            set: Rc::new(move |values| VjOp::ClipGenerator {
                clip: id.clone(),
                generator: Generator::Graph {
                    patch: graph.clone(),
                    values,
                },
            }),
            map: &|name| Target::GeneratorNumber {
                clip: clip.id.clone(),
                name,
            },
            modulation: &|key| {
                let field = format!("{GENERATOR_FIELD}{key}");
                let now = clip.modulation.get(&field).copied();
                let clip = clip.id.clone();
                Some((ModTarget::Clip { clip, field }, now))
            },
        },
        state,
    )
}

/// The controls of the graph an effect runs.
pub(super) fn effect(vj: &Vj, effect: &Effect, state: &State) -> Vec<Row> {
    let EffectKind::Graph { patch, values } = &effect.kind else {
        return Vec::new();
    };
    let (id, graph) = (effect.id.clone(), patch.clone());
    rows(
        &Owner {
            id: id.clone(),
            patch: vj.graphs.effect(patch),
            values,
            set: Rc::new(move |values| VjOp::EffectParams {
                effect: id.clone(),
                kind: EffectKind::Graph {
                    patch: graph.clone(),
                    values,
                },
            }),
            map: &|param| Target::EffectParam {
                effect: effect.id.clone(),
                param,
            },
            modulation: &|key| {
                let target = ModTarget::Effect {
                    effect: effect.id.clone(),
                    param: key.to_owned(),
                };
                Some((target, effect.modulation.get(key).copied()))
            },
        },
        state,
    )
}

/// The controls of the mixer graph a layer is mixed with.
pub(super) fn layer(vj: &Vj, layer: &Layer, state: &State) -> Vec<Row> {
    let Some(LayerMixer { patch, values }) = &layer.mixer else {
        return Vec::new();
    };
    let (id, graph) = (layer.id.clone(), patch.clone());
    rows(
        &Owner {
            id: format!("{id}/mixer"),
            patch: vj.graphs.mixer(patch),
            values,
            set: Rc::new(move |values| VjOp::LayerMixer {
                layer: id.clone(),
                mixer: Some(LayerMixer {
                    patch: graph.clone(),
                    values,
                }),
            }),
            map: &|name| Target::LayerMixer {
                layer: layer.id.clone(),
                name,
            },
            modulation: &|key| {
                let field = format!("{MIXER_FIELD}{key}");
                let now = layer.modulation.get(&field).copied();
                let layer = layer.id.clone();
                Some((ModTarget::Layer { layer, field }, now))
            },
        },
        state,
    )
}

/// The controls of the mixer graph a group is mixed with; they can be mapped but not modulated.
pub(super) fn group(vj: &Vj, group: &Group, state: &State) -> Vec<Row> {
    let Some(LayerMixer { patch, values }) = &group.mixer else {
        return Vec::new();
    };
    let (id, graph) = (group.id.clone(), patch.clone());
    rows(
        &Owner {
            id: format!("{id}/mixer"),
            patch: vj.graphs.mixer(patch),
            values,
            set: Rc::new(move |values| VjOp::GroupMixer {
                group: id.clone(),
                mixer: Some(LayerMixer {
                    patch: graph.clone(),
                    values,
                }),
            }),
            map: &|name| Target::GroupMixer {
                group: group.id.clone(),
                name,
            },
            modulation: &|_| None,
        },
        state,
    )
}

/// The controls of the mixer of the composition, one for the show: they change the graph itself.
pub(super) fn composition(vj: &Vj) -> Vec<Row> {
    let Some(patch) = vj
        .graphs
        .active
        .get(&PatchKind::Mixer)
        .and_then(|id| vj.graphs.patches.iter().find(|patch| patch.id == *id))
    else {
        return Vec::new();
    };
    let controls: Vec<Row> = patch
        .exposed
        .iter()
        .filter_map(|field| {
            let value = field.fit(default_of(patch, field)?);
            let id = format!("composition/graph/{}", field.key());
            let (patch, node, input) = (patch.id.clone(), field.node.clone(), field.input.clone());
            let set = move |value| VjOp::SetGraphParameter {
                patch: patch.clone(),
                node: node.clone(),
                input: input.clone(),
                value,
            };
            Some(if field.is_toggle() {
                toggle(id, field, value, set)
            } else {
                Row::numbers(
                    id,
                    Word::raw(&field.name),
                    vec![number(field, value, value, set)],
                )
            })
        })
        .collect();
    if controls.is_empty() {
        return Vec::new();
    }
    let mut out = vec![
        Row::section(
            "composition/graph",
            graph_word(&patch.id, &patch.name),
            Head::default(),
        ),
        Row::note(
            "composition/graph/note",
            Word::key("graph.sharedParameters"),
        ),
    ];
    out.extend(controls);
    out
}
