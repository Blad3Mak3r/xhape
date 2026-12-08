//! The words of the VJ inspector, on the testing backend (no display): every text the rows of every panel ask for
//! has its words in `ui/words.slint`, for each effect and each generator the backend describes.

use slint::ComponentHandle;
use xhape_app::vj_view::inspector::{Control, Focus, Row, State, Tab, Word, rows};
use xhape_core::FrameRate;
use xhape_project::vj::{EffectTarget, Vj, VjOp};
use xhape_project::{Project, ProjectMode};
use xhape_ui::{VjWindow, Words};

fn put(project: &mut Project, op: VjOp) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    xhape_project::vj::apply(project, op, || {
        format!("id{}", NEXT.fetch_add(1, Ordering::Relaxed))
    })
    .unwrap_or_else(|e| panic!("{e}"));
}

/// A show with a clip of every kind of generator, and every kind of effect on a stack that takes it.
fn everything() -> (Project, Vec<String>, String, String) {
    let mut project = Project::new("Show", FrameRate::Fps25);
    project.mode = ProjectMode::Vj;
    let mut n = 0;
    project.vj = Vj::starting(&mut || {
        n += 1;
        format!("g{n}")
    });
    let layer = project.vj.layers[0].id.clone();
    for _ in 0..8 {
        put(&mut project, VjOp::AddColumn);
    }
    let columns: Vec<String> = project.vj.decks[0]
        .columns
        .iter()
        .map(|c| c.id.clone())
        .collect();
    let kinds = [
        "solid",
        "strobe",
        "gradient",
        "bars",
        "noise",
        "text",
        "outline",
        "chaser",
        "liveInput",
    ];
    for (kind, column) in kinds.iter().zip(&columns) {
        put(
            &mut project,
            VjOp::PlaceGenerator {
                generator: serde_json::from_value(serde_json::json!({ "kind": kind })).unwrap(),
                layer: layer.clone(),
                column: column.clone(),
            },
        );
    }
    let clips: Vec<String> = project.vj.layers[0]
        .clips
        .iter()
        .map(|c| c.id.clone())
        .collect();
    let layers: Vec<String> = project
        .vj
        .layers
        .iter()
        .take(2)
        .map(|l| l.id.clone())
        .collect();
    put(&mut project, VjOp::GroupLayers { layers });
    let group = project.vj.groups[0].id.clone();
    let targets = [
        EffectTarget::Clip(clips[0].clone()),
        EffectTarget::Layer(layer.clone()),
        EffectTarget::Group(group),
    ];
    let mut at = 0;
    for spec in xhape_project::vj_effects::catalog() {
        let target = if spec.composition_only {
            EffectTarget::Composition
        } else {
            at += 1;
            targets[at % targets.len()].clone()
        };
        put(
            &mut project,
            VjOp::AddEffect {
                target,
                kind: spec.name.into(),
            },
        );
    }
    let first = project.vj.layers[0].effects[0].id.clone();
    (project, clips, layer, first)
}

fn words_of(row: &Row) -> Vec<&Word> {
    let mut found = vec![&row.label];
    found.extend(row.hint.as_ref());
    match &row.control {
        Control::Segments { options, .. } => found.extend(options),
        Control::Select { options, .. } => found.extend(options.iter().map(|o| &o.word)),
        Control::Numbers(numbers) => found.extend(numbers.iter().map(|n| &n.tag)),
        Control::Text { placeholder, .. } => found.push(placeholder),
        Control::Head(head) => found.extend(head.buttons.iter().map(|b| &b.label)),
        Control::Buttons(buttons) => found.extend(buttons.iter().map(|b| &b.label)),
        _ => {}
    }
    found
}

#[test]
fn every_word_the_inspector_asks_for_should_have_its_text() {
    i_slint_backend_testing::init_no_event_loop();
    let window = VjWindow::new().unwrap();
    let words = window.global::<Words>();
    let say = |key: &str| words.invoke_label(key.into()).to_string();
    let with = |key: &str, value: &str| words.invoke_label1(key.into(), value.into()).to_string();
    let (project, clips, layer, _) = everything();
    let group = project.vj.groups[0].id.clone();
    let mut missing = std::collections::BTreeSet::new();
    let mut count = 0;
    for tab in [
        Tab::Clip,
        Tab::Layer,
        Tab::Group,
        Tab::Composition,
        Tab::Dashboard,
    ] {
        for clip in &clips {
            let mut state = State {
                tab,
                group: Some(group.clone()),
                ..State::default()
            };
            // Every modulation open, so its rows are asked of too.
            for row in rows(
                &project.vj,
                &project.videos,
                &Focus {
                    clip: Some(clip),
                    layer: Some(&layer),
                },
                &state,
            ) {
                if let Some(n) = row.number(0).and_then(|n| n.modulation.as_ref()) {
                    state.apply(&n.press());
                }
            }
            let focus = Focus {
                clip: Some(clip),
                layer: Some(&layer),
            };
            for row in rows(&project.vj, &project.videos, &focus, &state) {
                count += 1;
                for word in words_of(&row) {
                    match word {
                        Word::Raw(_) => {}
                        Word::Key(key) => {
                            if say(key) == *key {
                                missing.insert(key.clone());
                            }
                        }
                        Word::With(key, value) => {
                            if with(key, value) == *key {
                                missing.insert(key.clone());
                            }
                        }
                        Word::First(keys, _) => {
                            if keys.iter().all(|key| say(key) == *key) {
                                missing.insert(keys.join(" | "));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(count > 500, "{count} rows");
    assert!(
        missing.is_empty(),
        "no words in ui/words.slint for: {missing:#?}"
    );
}
