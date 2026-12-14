//! The dashboard of the composition, of a layer or of a clip: eight knobs, each moving one or more numbers at
//! once. The backend keeps the knobs and moves what they are linked to (`xhape_project::vj_dashboard`); a knob
//! is linked to a number from the map mode (V7), so here the links of the knob picked are shown, their limits set
//! and a link taken away.

use xhape_project::VideoAsset;
use xhape_project::vj::{Knob, ModTarget, Scope, Vj, VjOp};
use xhape_project::vj_mapping::{KNOBS, Target};

use super::mappings::{target_word, units};
use super::modulation::{self, Range};
use super::{Button, Control, Do, Head, Number, Row, State, Word};

fn target(scope: &Scope, knob: usize) -> ModTarget {
    match scope {
        Scope::Composition => ModTarget::Knob { knob },
        Scope::Layer { layer } => ModTarget::LayerKnob {
            layer: layer.clone(),
            knob,
        },
        Scope::Clip { clip } => ModTarget::ClipKnob {
            clip: clip.clone(),
            knob,
        },
    }
}

/// What a mapping of the knob `knob` of the dashboard of `scope` drives.
fn knob_target(scope: &Scope, knob: usize) -> Target {
    match scope {
        Scope::Composition => Target::Dashboard { knob },
        Scope::Layer { layer } => Target::LayerDashboard {
            layer: layer.clone(),
            knob,
        },
        Scope::Clip { clip } => Target::ClipDashboard {
            clip: clip.clone(),
            knob,
        },
    }
}

/// The rows of the dashboard of `scope`, whose knobs are `knobs`.
pub(super) fn rows(
    vj: &Vj,
    videos: &[VideoAsset],
    scope: &Scope,
    knobs: &[Knob],
    state: &State,
) -> Vec<Row> {
    let (id, title, note) = match scope {
        Scope::Composition => (
            "dashboard".to_owned(),
            "vj.dashboard.title",
            "vj.dashboard.note",
        ),
        Scope::Layer { layer } => (
            format!("{layer}/dashboard"),
            "vj.dashboard.layerTitle",
            "vj.dashboard.layerNote",
        ),
        Scope::Clip { clip } => (
            format!("{clip}/dashboard"),
            "vj.dashboard.clipTitle",
            "vj.dashboard.clipNote",
        ),
    };
    let picked = state.knob.min(KNOBS - 1);
    let mut out = vec![
        Row::section(id.clone(), Word::key(title), Head::default()),
        Row::note(format!("{id}/note"), Word::key(note)),
    ];
    let empty = Knob::default();
    for at in 0..KNOBS {
        let knob = knobs.get(at).unwrap_or(&empty);
        let label = knob
            .name
            .as_ref()
            .filter(|name| !name.is_empty())
            .map_or_else(|| Word::with("vj.dashboard.knob", at + 1), Word::raw);
        let map = knob_target(scope, at);
        let (scope, here) = (scope.clone(), at);
        let number = Number::new(
            Word::raw((at + 1).to_string()),
            f64::from(knob.value),
            (0.0, 1.0),
            0.0,
            move |value| {
                Some(VjOp::DashboardValue {
                    scope: scope.clone(),
                    knob: here,
                    value: value as f32,
                })
            },
        )
        .percent()
        .mapped(map);
        out.push(Row::numbers(format!("{id}/knob/{at}"), label, vec![number]));
    }
    // The knob picked: which, its name, what turns it by itself, and what it moves.
    let buttons = (0..KNOBS)
        .map(|at| {
            Button::text(
                &(at + 1).to_string(),
                Word::with("vj.dashboard.knob", at + 1),
                Do::Knob(scope.clone(), at),
            )
            .on(at == picked)
        })
        .collect();
    out.push(Row::new(
        format!("{id}/pick"),
        // The eight keys are the row: it has no label of its own, and the field below is the one that names a knob.
        Word::raw(""),
        Control::Buttons(buttons),
    ));
    out.extend(picked_rows(
        vj,
        videos,
        scope,
        knobs.get(picked).unwrap_or(&empty),
        picked,
        &id,
        state,
    ));
    out
}

fn picked_rows(
    vj: &Vj,
    videos: &[VideoAsset],
    scope: &Scope,
    knob: &Knob,
    at: usize,
    id: &str,
    state: &State,
) -> Vec<Row> {
    let mut out = Vec::new();
    let renamer = {
        let scope = scope.clone();
        std::rc::Rc::new(move |name: String| {
            Some(VjOp::RenameKnob {
                scope: scope.clone(),
                knob: at,
                name,
            })
        })
    };
    out.push(Row::new(
        format!("{id}/name/{at}"),
        Word::key("vj.dashboard.name"),
        Control::Text {
            value: knob.name.clone().unwrap_or_default(),
            placeholder: Word::with("vj.dashboard.knob", at + 1),
            set: renamer,
        },
    ));
    // Linking turns map mode on: the numbers the knob moves are picked from their marks.
    let linking = state.linking.as_ref() == Some(&(scope.clone(), at));
    out.push(Row::new(
        format!("{id}/link-key/{at}"),
        Word::raw(""),
        Control::Buttons(vec![
            Button::text(
                "",
                Word::key(if linking {
                    "vj.dashboard.linking"
                } else {
                    "vj.dashboard.link"
                }),
                Do::Link(scope.clone(), at),
            )
            .on(linking),
        ]),
    ));
    let range = Range::new(0.0, 1.0, 100.0, "%", 0);
    let mod_target = target(scope, at);
    let button = modulation::button(&mod_target, knob.modulation.as_ref(), &range, &state.open);
    let open = button.open;
    out.push(Row::new(
        format!("{id}/mod/{at}"),
        Word::key("vj.mod.label"),
        Control::Buttons(vec![
            Button::icon(
                "modulation",
                if knob.modulation.is_some() {
                    "vj.mod.edit"
                } else {
                    "vj.mod.add"
                },
                button.press(),
            )
            .on(knob.modulation.is_some()),
        ]),
    ));
    if let (true, Some(current)) = (open, knob.modulation) {
        out.extend(modulation::rows(
            &format!("{id}/mod/{at}"),
            &mod_target,
            current,
            &range,
        ));
    }
    if knob.links.is_empty() {
        out.push(Row::note(
            format!("{id}/links/{at}"),
            Word::key("vj.dashboard.noLinks"),
        ));
    }
    for (index, link) in knob.links.iter().enumerate() {
        let row = format!("{id}/link/{at}/{index}");
        let fold = format!("dashboard-link:{id}:{at}:{:?}", link.target);
        let folded = state.folded.contains(&fold);
        out.push(Row::head(
            row.clone(),
            target_word(vj, videos, &link.target),
            Head {
                buttons: vec![Button::icon(
                    "close",
                    "vj.dashboard.unlink",
                    Do::Edit(VjOp::DashboardUnlink {
                        scope: scope.clone(),
                        knob: at,
                        target: link.target.clone(),
                    }),
                )],
                fold: Some((fold, folded)),
                ..Head::default()
            },
        ));
        if folded {
            continue;
        }
        let Some((lo, hi)) = link.target.range(vj) else {
            continue;
        };
        let (shown, unit, decimals) = units(vj, &link.target);
        let bound = |max: bool| {
            let (scope, target, other) = (
                scope.clone(),
                link.target.clone(),
                if max { link.min } else { link.max },
            );
            Number::new(
                Word::raw(if max { "1" } else { "0" }),
                f64::from(if max { link.max } else { link.min }),
                (f64::from(lo), f64::from(hi)),
                f64::from(if max { hi } else { lo }),
                move |value| {
                    let value = value as f32;
                    let (min, max_) = if max { (other, value) } else { (value, other) };
                    Some(VjOp::DashboardLink {
                        scope: scope.clone(),
                        knob: at,
                        target: target.clone(),
                        min: Some(min),
                        max: Some(max_),
                    })
                },
            )
            .unit(&unit, decimals)
            .scaled(shown)
        };
        out.push(Row::numbers(
            format!("{row}/range"),
            Word::key("vj.dashboard.atMin"),
            vec![bound(false), bound(true)],
        ));
    }
    out
}
