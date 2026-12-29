//! The controls a graph exposes to the VJ window ("Expose in VJ" of the Graph Editor): a number over the range of
//! the control, or a switch. A clip, an effect, a layer and a group keep their own value of each, by the control's
//! key; the mixer of the composition is one for the show, so its controls change the graph itself.

use std::collections::BTreeMap;
use std::rc::Rc;

use xhape_project::VideoAsset;
use xhape_project::graph::{ExposedInput, NodeKind, NodeMedia, Patch, PatchKind};
use xhape_project::vj::{
    Clip, Effect, Generator, Group, Layer, LayerMixer, ModTarget, Modulation, Vj, VjOp,
};
use xhape_project::vj_effects::EffectKind;
use xhape_project::vj_mapping::Target;
use xhape_project::vj_modulation::{GENERATOR_FIELD, MIXER_FIELD};

use super::super::library::graph_word;
use super::build::number_row;
use super::modulation::Range;
use super::{Button, Choice, Control, Do, Head, Number, Row, State, Word};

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
pub(super) fn clip(vj: &Vj, videos: &[VideoAsset], clip: &Clip, state: &State) -> Vec<Row> {
    let Some(Generator::Graph {
        patch,
        values,
        media,
    }) = &clip.generator
    else {
        return Vec::new();
    };
    let (id, graph, own) = (clip.id.clone(), patch.clone(), media.clone());
    let mut out = images(vj, videos, clip);
    out.extend(rows(
        &Owner {
            id: format!("{id}/generator"),
            patch: vj.graphs.generator(patch),
            values,
            set: Rc::new(move |values| VjOp::ClipGenerator {
                clip: id.clone(),
                generator: Generator::Graph {
                    patch: graph.clone(),
                    values,
                    media: own.clone(),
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
    ));
    out
}

/// What the clip shows in each Media node that makes the picture of its graph, to pick from the
/// media of the show or from a file.
fn images(vj: &Vj, videos: &[VideoAsset], clip: &Clip) -> Vec<Row> {
    let Some(generator @ Generator::Graph { patch, media, .. }) = &clip.generator else {
        return Vec::new();
    };
    let Some(patch) = vj.graphs.generator(patch) else {
        return Vec::new();
    };
    let nodes = patch.media_nodes().into_iter();
    let nodes: Vec<_> = nodes.filter(|node| node.kind == NodeKind::Media).collect();
    let mut out = Vec::new();
    for (at, node) in nodes.iter().enumerate() {
        let shown = media.get(&node.id).or(match &node.media {
            Some(NodeMedia::Asset { asset }) => Some(asset),
            _ => None,
        });
        let mut listed: Vec<(String, Word)> = videos
            .iter()
            .filter(|video| !video.is_sound())
            .map(|video| (video.id.clone(), Word::raw(&video.name)))
            .collect();
        let current = shown.and_then(|id| listed.iter().position(|(listed, _)| listed == id));
        let current = current.unwrap_or_else(|| {
            // None yet, or one the show no longer has.
            let word = match shown {
                Some(_) => "output.state.missing",
                None => "vj.card.logoNone",
            };
            listed.insert(0, (String::new(), Word::key(word)));
            0
        });
        let id = format!("{}/generator/media/{}", clip.id, node.id);
        let image = Word::key("graph.input.image");
        let label = if nodes.len() == 1 {
            image
        } else {
            Word::join(vec![image, Word::raw((at + 1).to_string())], " ")
        };
        let options = listed
            .iter()
            .map(|(_, word)| Choice {
                word: word.clone(),
                heading: false,
            })
            .collect();
        let (clip_id, generator, node_id) = (clip.id.clone(), generator.clone(), node.id.clone());
        out.push(Row::new(
            id.clone(),
            label,
            Control::Select {
                options,
                current: Some(current),
                pick: Rc::new(move |at| {
                    let (asset, _) = listed.get(at).filter(|(id, _)| !id.is_empty())?;
                    Some(VjOp::ClipGenerator {
                        clip: clip_id.clone(),
                        generator: generator.clone().showing(&node_id, asset),
                    })
                }),
            },
        ));
        out.push(Row::new(
            format!("{id}/import"),
            Word::raw(""),
            Control::Buttons(vec![Button::text(
                "",
                Word::key("vj.card.logoImport"),
                Do::ImportGraphImage {
                    clip: clip.id.clone(),
                    node: node.id.clone(),
                },
            )]),
        ));
    }
    out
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

/// The controls of the mixer graph of a layer's transitions; they can be mapped but not modulated.
pub(super) fn transition(vj: &Vj, layer: &Layer, state: &State) -> Vec<Row> {
    let Some(patch) = &layer.transition_mixer else {
        return Vec::new();
    };
    let (id, graph) = (layer.id.clone(), patch.clone());
    rows(
        &Owner {
            id: format!("{id}/transitionMixer"),
            patch: vj.graphs.mixer(patch),
            values: &layer.transition_values,
            set: Rc::new(move |values| VjOp::LayerTransitionMixer {
                layer: id.clone(),
                mixer: Some(LayerMixer {
                    patch: graph.clone(),
                    values,
                }),
            }),
            map: &|name| Target::LayerTransitionMixer {
                layer: layer.id.clone(),
                name,
            },
            modulation: &|_| None,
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
