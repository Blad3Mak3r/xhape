//! The stack of effects of a clip, a layer, a group or the composition: adding, removing, ordering, bypassing,
//! and the settings of each. The kinds, their category and settings are the backend's catalogue; the limit and
//! the order are its too.

use std::rc::Rc;
use xhape_project::vj::{Effect, EffectKind, EffectTarget, MAX_EFFECTS, Vj, VjOp};
use xhape_project::vj_effects::{CATEGORIES, catalog};
use xhape_project::vj_mapping::Target;

use super::super::library::graph_word;
use super::super::presets;
use super::graph;
use super::params::effect_rows;
use super::{Button, Choice, Control, Do, Head, Number, Row, State, Word};

/// The words of an effect: its name, or the graph's it uses.
pub(super) fn name(vj: &Vj, effect: &Effect) -> Word {
    match &effect.kind {
        EffectKind::Graph { patch, .. } => vj.graphs.effect(patch).map_or_else(
            || Word::key("vj.effect.graphMissing"),
            |p| graph_word(&p.id, &p.name),
        ),
        kind => Word::key(format!("vj.effect.{}", kind.name())),
    }
}

/// The rows of the effects of `target`: the head with the select that adds one, the mix, and each effect with its
/// buttons and settings.
pub(super) fn stack(
    vj: &Vj,
    target: &EffectTarget,
    effects: &[Effect],
    wet: f32,
    state: &State,
) -> Vec<Row> {
    let composition = *target == EffectTarget::Composition;
    let id = match target {
        EffectTarget::Clip(id) | EffectTarget::Layer(id) | EffectTarget::Group(id) => id.clone(),
        EffectTarget::Composition => "composition".into(),
    };
    let full = effects.len() >= MAX_EFFECTS;
    let mut out = vec![Row::section(
        format!("{id}/fx"),
        Word::key(if composition {
            "vj.composition.effects"
        } else {
            "vj.effects"
        }),
        Head {
            count: Some(Word::raw(format!("{}/{MAX_EFFECTS}", effects.len()))),
            buttons: vec![Button::icon(
                "preset",
                "vj.preset.button",
                Do::Presets(presets::Menu {
                    target: presets::Target::Stack(target.clone()),
                    suggestion: Word::key(if composition {
                        "vj.composition.effects"
                    } else {
                        "vj.effects"
                    }),
                    only: None,
                    can_save: !effects.is_empty(),
                }),
            )],
            ..Head::default()
        },
    )];
    if composition {
        let on = vj.composition_bypass;
        out.push(Row::new(
            "composition/bypass",
            Word::key("vj.composition.bypass"),
            Control::Flag {
                on,
                set: std::rc::Rc::new(move |bypass| Some(VjOp::CompositionBypass { bypass })),
            },
        ));
    }
    if full {
        out.push(Row::note(
            format!("{id}/full"),
            Word::with("vj.effect.full", MAX_EFFECTS),
        ));
    } else {
        // Each category with the kinds this stack takes: only the composition takes those that need its frames.
        let mut options = Vec::new();
        let mut kinds: Vec<Option<&'static str>> = Vec::new();
        for category in CATEGORIES {
            let listed: Vec<_> = catalog()
                .iter()
                .filter(|spec| spec.category == category && (composition || !spec.composition_only))
                .collect();
            if listed.is_empty() {
                continue;
            }
            options.push(Choice {
                word: Word::key(format!("vj.effect.cat.{category}")),
                heading: true,
            });
            kinds.push(None);
            for spec in listed {
                options.push(Choice {
                    word: Word::key(format!("vj.effect.{}", spec.name)),
                    heading: false,
                });
                kinds.push(Some(spec.name));
            }
        }
        let target = target.clone();
        out.push(Row::new(
            format!("{id}/add"),
            Word::key("vj.effect.add"),
            Control::Select {
                options,
                current: None,
                pick: std::rc::Rc::new(move |at| {
                    Some(VjOp::AddEffect {
                        target: target.clone(),
                        kind: (*kinds.get(at)?)?.to_owned(),
                    })
                }),
            },
        ));
    }
    if effects.is_empty() {
        out.push(Row::note(
            format!("{id}/none"),
            Word::key(if composition {
                "vj.composition.empty"
            } else {
                "vj.effect.empty"
            }),
        ));
        return out;
    }
    let target = target.clone();
    out.push(Row::numbers(
        format!("{id}/wet"),
        Word::key("vj.effect.mix"),
        vec![
            Number::new(
                Word::key("vj.effect.mix"),
                f64::from(wet),
                (0.0, 1.0),
                1.0,
                move |wet| {
                    Some(VjOp::EffectWet {
                        target: target.clone(),
                        wet: wet as f32,
                    })
                },
            )
            .percent(),
        ],
    ));
    for (index, effect) in effects.iter().enumerate() {
        out.extend(effect_head_and_settings(
            vj,
            effect,
            index,
            effects.len(),
            full,
            state,
        ));
    }
    out
}

fn effect_head_and_settings(
    vj: &Vj,
    effect: &Effect,
    index: usize,
    count: usize,
    full: bool,
    state: &State,
) -> Vec<Row> {
    let id = &effect.id;
    let folded = state.folded.contains(id);
    let edit = |op: VjOp| Do::Edit(op);
    let buttons = vec![
        Button::icon(
            if effect.bypass { "eye-off" } else { "eye" },
            "vj.effect.bypass",
            edit(VjOp::EffectBypass {
                effect: id.clone(),
                bypass: !effect.bypass,
            }),
        )
        .on(effect.bypass)
        .mapped(Target::EffectBypass { effect: id.clone() }),
        Button::text(
            "S",
            Word::key("vj.effect.solo"),
            edit(VjOp::EffectSolo {
                effect: id.clone(),
                on: !effect.solo,
            }),
        )
        .on(effect.solo)
        .disabled(effect.bypass),
        Button::icon(
            "preset",
            "vj.preset.button",
            Do::Presets(presets::Menu {
                target: presets::Target::Effect(id.clone()),
                suggestion: name(vj, effect),
                only: Some(effect.kind.name()),
                can_save: true,
            }),
        ),
        Button::icon(
            "duplicate",
            "vj.effect.duplicate",
            edit(VjOp::DuplicateEffect { effect: id.clone() }),
        )
        .disabled(full),
        Button::icon(
            "refresh",
            "vj.effect.reset",
            edit(VjOp::ResetEffect { effect: id.clone() }),
        ),
        Button::icon(
            "arrow-up",
            "vj.effect.up",
            edit(VjOp::MoveEffect {
                effect: id.clone(),
                index: index.saturating_sub(1),
            }),
        )
        .disabled(index == 0),
        Button::icon(
            "arrow-down",
            "vj.effect.down",
            edit(VjOp::MoveEffect {
                effect: id.clone(),
                index: index + 1,
            }),
        )
        .disabled(index + 1 >= count),
        Button::icon(
            "close",
            "vj.effect.remove",
            edit(VjOp::RemoveEffect { effect: id.clone() }),
        ),
    ];
    let mut out = vec![Row::head(
        id.clone(),
        name(vj, effect),
        Head {
            buttons,
            fold: Some((id.clone(), folded)),
            dim: effect.bypass,
            count: None,
        },
    )];
    if !folded {
        // Not those left behind while the looks of the library were tried.
        let luts: Vec<_> = if matches!(effect.kind, EffectKind::Lut { .. }) {
            let used = vj.used_luts();
            let luts = vj.graphs.luts.iter();
            luts.filter(|lut| used.contains(&lut.id)).collect()
        } else {
            Vec::new()
        };
        out.extend(effect_rows(
            effect,
            (&luts, &state.luts),
            &Rc::new(vj.master_colours.clone()),
            &state.open,
        ));
        out.extend(graph::effect(vj, effect, state));
    }
    out
}
