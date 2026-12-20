use super::*;

fn solid(colour: &str) -> Generator {
    Generator::Solid {
        colour: colour.into(),
    }
}

fn colour_of(vj: &Vj) -> String {
    match &vj.layers[0].clips[0].generator {
        Some(Generator::Solid { colour }) => colour.clone(),
        other => panic!("not a solid colour: {other:?}"),
    }
}

/// A grid with one master and two solid clips that follow it.
fn following() -> Project {
    let (mut project, mut new_id) = vj_project();
    let add = VjOp::MasterColourAdd {
        id: "m1".into(),
        name: "Brand".into(),
        colour: "#ff0000".into(),
    };
    run(&mut project, add, &mut new_id);
    for (layer, column) in [("g1", "g5"), ("g2", "g5")] {
        let op = VjOp::PlaceGenerator {
            generator: solid(&reference("m1")),
            layer: layer.into(),
            column: column.into(),
        };
        run(&mut project, op, &mut new_id);
    }
    project
}

#[test]
fn a_field_that_follows_a_master_should_draw_its_colour() {
    let (mut project, new_id) = (following(), ids());
    assert_eq!(colour_of(&project.vj), "@master:m1");
    assert_eq!(colour_of(&resolved(&project.vj)), "#ff0000");
    let op = VjOp::MasterColourSet {
        id: "m1".into(),
        colour: "#00ff80".into(),
    };
    run(&mut project, op, new_id);
    let drawn = resolved(&project.vj);
    assert_eq!(colour_of(&drawn), "#00ff80");
    assert!(matches!(
        &drawn.layers[1].clips[0].generator,
        Some(Generator::Solid { colour }) if colour == "#00ff80"
    ));
    // The stored grid still follows it.
    assert_eq!(colour_of(&project.vj), "@master:m1");
}

#[test]
fn removing_a_master_should_leave_its_colour_in_the_fields() {
    let (mut project, new_id) = (following(), ids());
    let op = VjOp::MasterColourRemove { id: "m1".into() };
    run(&mut project, op, new_id);
    assert!(project.vj.master_colours.is_empty());
    assert_eq!(colour_of(&project.vj), "#ff0000");
}

#[test]
fn a_master_should_have_a_name_a_colour_and_a_room() {
    let (mut project, mut new_id) = vj_project();
    let add = |id: &str, name: &str, colour: &str| VjOp::MasterColourAdd {
        id: id.into(),
        name: name.into(),
        colour: colour.into(),
    };
    assert!(apply(&mut project, add("m1", " ", "#ffffff"), &mut new_id).is_err());
    assert!(apply(&mut project, add("m1", "A", "red"), &mut new_id).is_err());
    run(&mut project, add("m1", "A", "#ffffff"), &mut new_id);
    assert!(
        apply(&mut project, add("m1", "B", "#000000"), &mut new_id)
            .and_then(|()| project.validate())
            .is_err()
    );
}

#[test]
fn an_effect_should_follow_a_master_too() {
    let (mut project, mut new_id) = vj_project();
    let add = VjOp::MasterColourAdd {
        id: "m1".into(),
        name: "Brand".into(),
        colour: "#ff0000".into(),
    };
    run(&mut project, add, &mut new_id);
    let op = VjOp::AddEffect {
        target: EffectTarget::Layer("g1".into()),
        kind: "tint".into(),
    };
    run(&mut project, op, &mut new_id);
    let effect = project.vj.layers[0].effects[0].id.clone();
    let kind: EffectKind = serde_json::from_value(
        serde_json::json!({"effect": "tint", "colour": "@master:m1", "amount": 0.5}),
    )
    .unwrap();
    run(
        &mut project,
        VjOp::EffectParams { effect, kind },
        &mut new_id,
    );
    let drawn = resolved(&project.vj);
    assert!(matches!(
        &drawn.layers[0].effects[0].kind,
        EffectKind::Tint { colour, .. } if colour == "#ff0000"
    ));
}
