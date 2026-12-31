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
    for _ in 0..13 {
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
        "animatedText",
        "countdown",
        "clock",
        "qrCode",
        "outline",
        "chaser",
        "spectrum",
        "waveform",
        "particles",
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

/// Collects the keys of `word` that have no words.
fn lacking(
    word: &Word,
    say: &dyn Fn(&str) -> String,
    with: &dyn Fn(&str, &str) -> String,
    missing: &mut std::collections::BTreeSet<String>,
) {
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
        Word::Join(parts, _) => {
            for part in parts {
                lacking(part, say, with, missing);
            }
        }
    }
}

fn words_of(row: &Row) -> Vec<&Word> {
    let mut found = vec![&row.label];
    found.extend(row.hint.as_ref());
    match &row.control {
        Control::Segments { options, .. } => found.extend(options),
        Control::Select { options, .. } => found.extend(options.iter().map(|o| &o.word)),
        Control::Numbers(numbers) => found.extend(numbers.iter().map(|n| &n.tag)),
        Control::Text { placeholder, .. } => found.push(placeholder),
        Control::Head(head) => {
            found.extend(head.buttons.iter().map(|b| &b.label));
            found.extend(head.count.as_ref());
        }
        Control::Buttons(buttons) => found.extend(buttons.iter().map(|b| &b.label)),
        Control::Menu { title, items, .. } => {
            found.push(title);
            found.extend(items.iter().map(|i| &i.word));
        }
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
                    lacking(word, &say, &with, &mut missing);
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

/// The Mappings panel, with a mapping of every kind of target the show has and every fold open, has its words.
#[test]
fn every_word_the_mappings_panel_asks_for_should_have_its_text() {
    use xhape_project::vj_mapping::{MidiKind, Source, Target};
    i_slint_backend_testing::init_no_event_loop();
    let window = VjWindow::new().unwrap();
    let words = window.global::<Words>();
    let say = |key: &str| words.invoke_label(key.into()).to_string();
    let with = |key: &str, value: &str| words.invoke_label1(key.into(), value.into()).to_string();
    let (mut project, clips, layer, _) = everything();
    let group = project.vj.groups[0].id.clone();
    let column = project.vj.decks[0].columns[0].id.clone();
    let deck = project.vj.decks[0].id.clone();
    let mut targets = vec![
        Target::LayerOpacity {
            layer: layer.clone(),
        },
        Target::LayerBypass {
            layer: layer.clone(),
        },
        Target::LayerStop {
            layer: layer.clone(),
        },
        Target::LayerTransition {
            layer: layer.clone(),
        },
        Target::GroupMaster {
            group: group.clone(),
        },
        Target::GroupBypass { group },
        Target::ColumnLaunch { column },
        Target::DeckSelect { deck },
        Target::Dashboard { knob: 0 },
        Target::LayerDashboard {
            layer: layer.clone(),
            knob: 1,
        },
        Target::ClipDashboard {
            clip: clips[0].clone(),
            knob: 2,
        },
        Target::ClipSpeed {
            clip: clips[0].clone(),
        },
        Target::Crossfader,
        Target::Bpm,
        Target::StopAll,
        Target::Blackout,
        Target::BpmTap,
    ];
    targets.extend(
        clips
            .iter()
            .map(|clip| Target::ClipLaunch { clip: clip.clone() }),
    );
    for effect in project.vj.layers[0].effects.clone() {
        targets.push(Target::EffectBypass {
            effect: effect.id.clone(),
        });
    }
    for (at, target) in targets.into_iter().enumerate() {
        // MIDI, with a controller that has a colour table now and then, so that the pads are of both kinds.
        let source = Source::Midi {
            port: (at % 2 == 0).then(|| "APC40".to_owned()),
            channel: 1,
            kind: MidiKind::Note,
            number: (at % 100) as u8,
        };
        put(&mut project, VjOp::AddMapping { source, target });
    }
    let mut state = State {
        tab: Tab::Mappings,
        ..State::default()
    };
    // Every fold of the panel open: the pads show, a mapping is not folded.
    for row in rows(&project.vj, &project.videos, &Focus::default(), &state) {
        if let Control::Head(head) = &row.control
            && let Some((id, _)) = &head.fold
            && id.starts_with("pads:")
        {
            state.folded.insert(id.clone());
        }
    }
    let mut missing = std::collections::BTreeSet::new();
    let listed = rows(&project.vj, &project.videos, &Focus::default(), &state);
    assert!(listed.len() > 100, "{} rows", listed.len());
    for row in &listed {
        for word in words_of(row) {
            lacking(word, &say, &with, &mut missing);
        }
    }
    assert!(
        missing.is_empty(),
        "no words in ui/words.slint for: {missing:#?}"
    );
}

/// The words of linking a dashboard knob, in the bar of map mode and on the marks, have their text.
#[test]
fn the_words_of_linking_a_knob_should_have_their_text() {
    i_slint_backend_testing::init_no_event_loop();
    let window = VjWindow::new().unwrap();
    let words = window.global::<Words>();
    for key in ["vj.map.linked", "vj.dashboard.link", "vj.dashboard.linking"] {
        let text = words.invoke_label(key.into()).to_string();
        assert_ne!(text, key, "{key}");
    }
    let bar = words.invoke_label1("vj.map.linkingKnob".into(), "3".into());
    assert!(bar.contains('3') && !bar.contains("vj.map"), "{bar}");
}

#[test]
fn inspector_headers_should_toggle_real_rows_in_the_native_view() {
    use i_slint_backend_testing::ElementHandle;
    use slint::{Model, ModelRc, PhysicalSize, VecModel};
    use std::cell::RefCell;
    use std::rc::Rc;
    use xhape_ui::live::Say;
    use xhape_ui::vj_inspector::InspectorView;
    use xhape_ui::{DockData, DockLeaf, DockTabItem, InspectorData};

    i_slint_backend_testing::init_no_event_loop();
    let window = VjWindow::new().unwrap();
    let (project, clips, layer, _) = everything();
    let view = Rc::new(RefCell::new(InspectorView::default()));
    view.borrow_mut().set_visible(&[Tab::Clip]);
    let project = Rc::new(project);
    let redraw = {
        let view = view.clone();
        let project = project.clone();
        let clip = clips[0].clone();
        let layer = layer.clone();
        let window = window.as_weak();
        move || {
            let window = window.unwrap();
            let words = window.global::<Words>();
            let plain = |key: &str| words.invoke_label(key.into()).to_string();
            let with =
                |key: &str, value: &str| words.invoke_label1(key.into(), value.into()).to_string();
            let mut view = view.borrow_mut();
            view.changed();
            view.draw(
                &project,
                &Focus {
                    clip: Some(&clip),
                    layer: Some(&layer),
                },
                &Default::default(),
                false,
                &Say {
                    plain: &plain,
                    with: &with,
                },
            );
        }
    };
    redraw();
    let model = view.borrow().model(Tab::Clip);
    let count = model.row_count();
    let open = |label: &str| model.iter().find(|row| row.label == label).unwrap().fold == 0;
    let click = |label: &str| {
        ElementHandle::find_by_accessible_label(&window, label)
            .next()
            .expect("section header is visible")
            .invoke_accessible_default_action();
    };
    {
        let view = view.clone();
        window.global::<InspectorData>().on_folded(move |row| {
            let mut view = view.borrow_mut();
            let action = view.row(row).unwrap().fold();
            assert!(view.state.apply(&action));
            drop(view);
            redraw();
        });
    }
    window.show().unwrap();
    window.window().set_size(PhysicalSize::new(1280, 800));
    let dock = window.global::<DockData>();
    for width in [460.0, 300.0] {
        dock.set_leaves(ModelRc::new(VecModel::from(vec![DockLeaf {
            width,
            height: 650.0,
            kind: 1,
            tab: Tab::Clip.index(),
            rows: model.clone(),
            tabs: ModelRc::new(VecModel::from(vec![DockTabItem {
                panel: "clip".into(),
                title: "Test inspector".into(),
                on: true,
            }])),
            ..Default::default()
        }])));
        assert!(open("Clip") && open("Transform"));
        click("Clip");
        assert!(!open("Clip") && open("Transform"));
        assert!(model.row_count() < count);
        click("Transform");
        assert!(!open("Clip") && !open("Transform"));
        click("Clip");
        assert!(open("Clip") && !open("Transform"));
        click("Transform");
        assert!(open("Clip") && open("Transform"));
        assert_eq!(model.row_count(), count);
    }
}

/// Every way an error is told, and every key a mapping can name, has its words.
#[test]
fn every_error_and_every_named_key_should_have_its_words() {
    i_slint_backend_testing::init_no_event_loop();
    let window = VjWindow::new().unwrap();
    let words = window.global::<Words>();
    let missing: Vec<&str> = xhape_app::messages::keys()
        .filter(|key| {
            words.invoke_label((*key).into()) == *key
                && words.invoke_label1((*key).into(), "x".into()) == *key
        })
        .collect();
    assert!(
        missing.is_empty(),
        "no words in ui/words.slint for: {missing:#?}"
    );
    for code in [
        "Space",
        "Home",
        "End",
        "PageUp",
        "PageDown",
        "Delete",
        "Backspace",
        "Enter",
        "Insert",
    ] {
        let key = format!("vj.map.key.{code}");
        assert_ne!(words.invoke_label(key.as_str().into()), key.as_str());
    }
}
